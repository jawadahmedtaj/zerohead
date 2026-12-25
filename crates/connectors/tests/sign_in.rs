//! Signing in to an app against a stand-in on loopback: discovery and its checks, the client,
//! the answer, the tokens, renewal, revocation, and what a signed-in connector does.

mod app_standin;
mod standin;

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use app_standin::{AppStandin, Faults};
use serde_json::{Value, json};
use standin::{hinted, tool};
use tokio_util::sync::CancellationToken;
use zerohead_connectors::{
    Access, AppClient, ApprovalRule, AuthScheme, CallOutcome, CallRequest, Connector,
    ConnectorConfig, Failure, FailureKind, Gateway, Grant, GrantScope, Limits, SecretKey,
    SignInAnswer, SignInClient, SignInProblem, SignInSecrets, SignInServer, SignedIn, app,
};

const BACK: &str = "http://127.0.0.1:4747/api/app-sign-in/return";

struct Rig {
    standin: AppStandin,
    gateway: Gateway,
    client: SignInClient,
    address: String,
}

async fn rig() -> Rig {
    let standin = AppStandin::start(vec![
        hinted("list_issues", true),
        hinted("save_issue", false),
        tool("echo", "e"),
    ])
    .await;
    let limits = Limits {
        connect_timeout: Duration::from_millis(1500),
        ..Limits::default()
    };
    let gateway = Gateway::with_app_standin(limits, standin.url.clone()).unwrap();
    let client = gateway.sign_in();
    let address = client.address(app("linear").unwrap());
    Rig {
        standin,
        gateway,
        client,
        address,
    }
}

struct Started {
    server: SignInServer,
    zerohead: AppClient,
    secrets: SignInSecrets,
    page: String,
}

impl Rig {
    async fn start(&self) -> Started {
        let server = self.client.discover(&self.address).await.unwrap();
        let zerohead = if server.takes_client_document {
            AppClient::document(BACK)
        } else {
            self.client
                .register(&server, &[BACK.to_owned()])
                .await
                .unwrap()
        };
        let secrets = SignInSecrets::new().unwrap();
        let page = self
            .client
            .page(&server, &zerohead, &secrets, BACK)
            .unwrap();
        Started {
            server,
            zerohead,
            secrets,
            page,
        }
    }

    async fn answer(&self, page: &str) -> SignInAnswer {
        let back = self.standin.visit(page).await;
        let (at, query) = back.split_once('?').unwrap();
        assert_eq!(at, BACK);
        SignInAnswer::read(query).unwrap()
    }

    async fn sign_in(&self) -> (SignInServer, SignedIn, Option<String>) {
        let started = self.start().await;
        let answer = self.answer(&started.page).await;
        assert_eq!(
            zerohead_connectors::state_hash(&answer.state),
            started.secrets.state_hash()
        );
        let code = answer.code(&started.server).unwrap().unwrap();
        let (tokens, account) = self
            .client
            .exchange(
                &started.server,
                &started.zerohead,
                &started.secrets,
                code,
                BACK,
            )
            .await
            .unwrap();
        (started.server, tokens, account)
    }

    async fn fails(&self, fault: impl FnOnce(&mut Faults)) -> SignInProblem {
        self.standin.fault(|f| {
            *f = Faults::default();
            fault(f);
        });
        self.client.discover(&self.address).await.unwrap_err()
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

#[tokio::test]
async fn an_app_is_signed_in_to_with_the_client_document_and_everything_the_standard_asks_for() {
    let rig = rig().await;
    rig.standin
        .fault(|f| f.token_extra = Some(json!({"workspace_name": "Acme\n Ltd\u{200b}"})));
    let started = rig.start().await;
    assert_eq!(started.server.resource, rig.address);
    assert_eq!(
        started.server.scope.as_deref(),
        Some("read write offline_access")
    );
    let answer = rig.answer(&started.page).await;
    let code = answer.code(&started.server).unwrap().unwrap();
    let (tokens, account) = rig
        .client
        .exchange(
            &started.server,
            &started.zerohead,
            &started.secrets,
            code.clone(),
            BACK,
        )
        .await
        .unwrap();
    assert_eq!(account.as_deref(), Some("Acme Ltd"));
    assert!(tokens.can_renew());
    assert!(!tokens.ends_within(Duration::from_secs(60), now_ms()));
    assert!(tokens.ends_within(Duration::from_secs(3700), now_ms()));

    let asked = &rig.standin.heard("/auth/token")[0];
    assert_eq!(asked["client_id"], zerohead_connectors::CLIENT_ID);
    assert_eq!(asked["resource"], rig.address);
    // The page never held what proves the code is ours.
    assert!(!started.page.contains(&asked["code_verifier"]));
    assert!(rig.standin.heard("/auth/register").is_empty());

    // A code works once.
    let again = rig
        .client
        .exchange(
            &started.server,
            &started.zerohead,
            &started.secrets,
            code,
            BACK,
        )
        .await;
    assert_eq!(again.unwrap_err(), SignInProblem::Refused);
    // Nothing that holds a secret prints it.
    let printed = format!(
        "{tokens:?} {:?} {:?} {answer:?}",
        started.secrets, started.zerohead
    );
    for token in rig.standin.every_token() {
        assert!(!printed.contains(&token));
    }
}

#[tokio::test]
async fn an_app_without_client_documents_is_introduced_to_and_its_kind_of_proof_is_used() {
    for (given, proof) in [
        (json!({}), "none"),
        (
            json!({"client_secret": "s3cr:t %+/", "token_endpoint_auth_method": "client_secret_post"}),
            "post",
        ),
        (
            json!({"client_secret": "s3cret-of-basic", "token_endpoint_auth_method": "client_secret_basic"}),
            "basic",
        ),
    ] {
        let rig = rig().await;
        rig.standin.fault(|f| {
            f.no_client_document = true;
            f.registration = Some(given);
        });
        // A secret that cannot travel as it is stands for one the app would not give.
        if proof == "post" {
            rig.standin.fault(|f| {
                f.registration = Some(json!({"client_secret": "s3cret&of=post", "token_endpoint_auth_method": "client_secret_post"}))
            });
        }
        let (server, tokens, _) = rig.sign_in().await;
        let renewed = rig.client.renew(&server, &tokens).await.unwrap();
        assert!(!renewed.same_access(&tokens));
        assert!(rig.client.revoke(&server, &renewed).await);
        assert_eq!(rig.standin.heard("/auth/register").len(), 1);
        let form = &rig.standin.heard("/auth/token")[0];
        assert_eq!(
            form.contains_key("client_secret"),
            proof == "post",
            "{proof}"
        );
        assert_eq!(form.contains_key("client_id"), proof != "basic", "{proof}");
    }
}

#[tokio::test]
async fn a_sign_in_that_is_not_safe_is_refused_with_plain_words() {
    let rig = rig().await;
    let unusable = |problem: &SignInProblem| {
        matches!(
            problem,
            SignInProblem::Unusable(_) | SignInProblem::Missing(_)
        )
    };
    for problem in [
        rig.fails(|f| f.no_resource_metadata = true).await,
        rig.fails(|f| f.no_server_metadata = true).await,
        rig.fails(|f| f.wrong_issuer = true).await,
        rig.fails(|f| f.wrong_resource = true).await,
        rig.fails(|f| f.no_pkce = true).await,
        rig.fails(|f| f.huge_metadata = true).await,
        rig.fails(|f| f.server_metadata = Some(json!({"code_challenge_methods_supported": null})))
            .await,
        rig.fails(|f| {
            f.server_metadata = Some(json!({"token_endpoint": "http://169.254.169.254/token"}))
        })
        .await,
        rig.fails(|f| {
            f.server_metadata = Some(json!({"token_endpoint": "https://10.0.0.1/token"}))
        })
        .await,
        rig.fails(|f| {
            f.server_metadata = Some(json!({"authorization_endpoint": "javascript:alert(1)"}))
        })
        .await,
        rig.fails(|f| f.server_metadata = Some(json!({"authorization_endpoint": null})))
            .await,
        rig.fails(|f| {
            f.server_metadata = Some(json!({"grant_types_supported": ["client_credentials"]}))
        })
        .await,
    ] {
        assert!(unusable(&problem), "{problem:?}");
        let words = problem.words("Linear");
        assert!(
            words.starts_with("Linear's sign-in") && !words.contains("127.0.0.1"),
            "{words}"
        );
    }
    // An app that does not say where its metadata is keeps it where the standard says.
    rig.standin.fault(|f| {
        *f = Faults {
            silent_challenge: true,
            ..Faults::default()
        };
    });
    assert_eq!(
        rig.client.discover(&rig.address).await.unwrap().resource,
        rig.address
    );
    // Nobody there at all is no reason to give up on the app.
    let nobody = rig
        .client
        .discover(&standin::closed_port().await)
        .await
        .unwrap_err();
    assert!(nobody.is_temporary(), "{nobody:?}");
    let slow = rig
        .client
        .discover(&standin::silent().await.url)
        .await
        .unwrap_err();
    assert!(slow.is_temporary(), "{slow:?}");
}

#[tokio::test]
async fn an_answer_is_taken_only_from_the_app_that_was_asked() {
    let rig = rig().await;
    let started = rig.start().await;
    for (iss, fine) in [
        (Some("https://evil.example".to_owned()), false),
        (Some(String::new()), false),
        (None, true),
    ] {
        rig.standin.fault(|f| f.answers_as = iss.clone());
        let answer = rig.answer(&started.page).await;
        assert_eq!(answer.code(&started.server).is_ok(), fine, "{iss:?}");
    }
    rig.standin.fault(|f| f.deny = true);
    let no = rig.answer(&started.page).await;
    assert!(no.code(&started.server).unwrap().is_none());

    // A fault of the page, a missing code, a second value, no state.
    let read = |query: &str| SignInAnswer::read(query);
    let iss = format!("iss={}", started.server.issuer);
    assert!(
        read(&format!("state=s&error=server_error&{iss}"))
            .unwrap()
            .code(&started.server)
            .unwrap_err()
            .is_temporary()
    );
    assert!(
        read(&format!("state=s&{iss}"))
            .unwrap()
            .code(&started.server)
            .is_err()
    );
    assert!(
        read(&format!("state=s&code=&{iss}"))
            .unwrap()
            .code(&started.server)
            .is_err()
    );
    assert!(read("state=s&state=t&code=c").is_none());
    assert!(read("code=c").is_none());
}

#[tokio::test]
async fn renewed_tokens_replace_the_old_ones_and_a_fault_is_told_from_a_refusal() {
    let rig = rig().await;
    let (server, first, account) = rig.sign_in().await;
    assert_eq!(account, None);
    let second = rig.client.renew(&server, &first).await.unwrap();
    let third = rig.client.renew(&server, &second).await.unwrap();
    assert!(!third.same_access(&second) && !second.same_access(&first));

    for fault in [
        Faults {
            token_status: Some(500),
            ..Faults::default()
        },
        Faults {
            token_status: Some(429),
            ..Faults::default()
        },
        Faults {
            token_status: Some(403),
            ..Faults::default()
        },
        Faults {
            token_status: Some(302),
            ..Faults::default()
        },
    ] {
        rig.standin.fault(|f| *f = fault.clone());
        let problem = rig.client.renew(&server, &third).await.unwrap_err();
        assert!(problem.is_temporary(), "{fault:?} {problem:?}");
    }
    rig.standin.fault(|f| {
        *f = Faults {
            huge_tokens: true,
            ..Faults::default()
        }
    });
    assert!(rig.client.renew(&server, &third).await.is_err());
    rig.standin.fault(|f| {
        *f = Faults {
            refuse_renewal: true,
            ..Faults::default()
        }
    });
    assert_eq!(
        rig.client.renew(&server, &third).await.unwrap_err(),
        SignInProblem::Refused
    );

    // An app that keeps the refresh token leaves the old one in use.
    rig.standin.fault(|f| {
        *f = Faults {
            no_refresh_token: true,
            ..Faults::default()
        }
    });
    let kept = rig.client.renew(&server, &third).await.unwrap();
    assert!(kept.can_renew());
}

#[tokio::test]
async fn a_renewal_that_may_have_arrived_is_told_from_one_that_did_not() {
    let rig = rig().await;
    let (server, tokens, _) = rig.sign_in().await;
    // The app answered, so it is tried again (a 500 is no proof, see DESIGN.md §14).
    for status in [500, 503, 429, 403, 302] {
        rig.standin.fault(|f| f.token_status = Some(status));
        let problem = rig.client.renew(&server, &tokens).await.unwrap_err();
        assert!(problem.is_temporary(), "{status} {problem:?}");
        assert!(!problem.may_have_arrived(), "{status} {problem:?}");
    }
    // A gateway that says that the app did not answer says nothing of the kind.
    for status in [502, 504, 520, 524] {
        rig.standin.fault(|f| f.token_status = Some(status));
        let problem = rig.client.renew(&server, &tokens).await.unwrap_err();
        assert!(problem.may_have_arrived(), "{status} {problem:?}");
    }
    // Nobody is there: the token never left this computer.
    let mut away = serde_json::to_value(&server).unwrap();
    away["token_endpoint"] = json!("http://127.0.0.1:9/token");
    let away: SignInServer = serde_json::from_value(away).unwrap();
    let problem = rig.client.renew(&away, &tokens).await.unwrap_err();
    assert!(
        problem.is_temporary() && !problem.may_have_arrived(),
        "{problem:?}"
    );

    // The answer comes too late, and the app used the token up.
    rig.standin.fault(|f| {
        f.token_status = None;
        f.token_delay_ms = 4000;
    });
    let problem = rig.client.renew(&server, &tokens).await.unwrap_err();
    assert!(problem.may_have_arrived(), "{problem:?}");
    rig.standin.fault(|f| f.token_delay_ms = 0);
    assert_eq!(
        rig.client.renew(&server, &tokens).await.unwrap_err(),
        SignInProblem::Refused
    );
}

#[tokio::test]
async fn a_sign_in_that_moved_is_noticed_before_a_token_is_sent() {
    let rig = rig().await;
    let (server, _, _) = rig.sign_in().await;
    rig.client.unchanged(&rig.address, &server).await.unwrap();
    for (fault, moved) in [
        (
            Faults {
                server_metadata: Some(
                    json!({"token_endpoint": format!("{}/auth/elsewhere", rig.standin.url)}),
                ),
                ..Faults::default()
            },
            true,
        ),
        (
            Faults {
                wrong_issuer: true,
                ..Faults::default()
            },
            true,
        ),
        (
            Faults {
                wrong_resource: true,
                ..Faults::default()
            },
            true,
        ),
        (
            Faults {
                no_server_metadata: true,
                ..Faults::default()
            },
            false,
        ),
        (
            Faults {
                no_resource_metadata: true,
                ..Faults::default()
            },
            false,
        ),
    ] {
        rig.standin.fault(|f| *f = fault.clone());
        let problem = rig
            .client
            .unchanged(&rig.address, &server)
            .await
            .unwrap_err();
        assert_eq!(
            matches!(problem, SignInProblem::Changed(_)),
            moved,
            "{fault:?} {problem:?}"
        );
        assert_eq!(problem.is_temporary(), !moved);
    }
}

#[tokio::test]
async fn what_is_kept_is_sealed_to_its_place() {
    let rig = rig().await;
    let (_, tokens, _) = rig.sign_in().await;
    let key = SecretKey::generate();
    let sealed = tokens.seal(&key, &["company", "connector"]).unwrap();
    for token in rig.standin.every_token() {
        assert!(!sealed.contains(&token));
    }
    let opened = SignedIn::open(&key, &["company", "connector"], &sealed).unwrap();
    assert!(opened.same_access(&tokens));
    assert!(SignedIn::open(&key, &["company", "other"], &sealed).is_err());
    assert!(AppClient::open(&key, &["company", "connector"], &sealed).is_err());

    let client = AppClient::document(BACK);
    let sealed = client.seal(&key, &["install"]).unwrap();
    let opened = AppClient::open(&key, &["install"], &sealed).unwrap();
    assert!(opened.fits(BACK, now_ms()) && !opened.fits("https://elsewhere.example/", now_ms()));
}

fn config(address: &str) -> ConnectorConfig {
    ConnectorConfig {
        id: "con-1".into(),
        slug: "linear".into(),
        name: "Linear".into(),
        url: address.into(),
        auth: AuthScheme::Bearer,
        headers: Default::default(),
        enabled: true,
        approval: ApprovalRule::AllExcept(BTreeSet::from(["list_issues".to_owned()])),
        disabled_tools: Default::default(),
        known_tools: Some(BTreeSet::from([
            "list_issues".to_owned(),
            "save_issue".to_owned(),
        ])),
    }
}

fn access(connector: Connector) -> Access {
    let grant = Grant {
        agent_id: "ada".into(),
        connector_id: "con-1".into(),
        scope: GrantScope::Connector,
    };
    Access::new(vec![connector], vec![grant]).unwrap()
}

fn call(tool: &str) -> CallRequest {
    CallRequest {
        agent_id: "ada".into(),
        tool: format!("x_linear_{tool}"),
        arguments: Value::Null,
    }
}

#[tokio::test]
async fn a_tool_the_app_added_later_is_not_offered_and_not_called() {
    let rig = rig().await;
    let (_, tokens, _) = rig.sign_in().await;
    let connector = Connector::signed_in(config(&rig.address), tokens.access(), None).unwrap();
    let cancel = CancellationToken::new();
    let catalog = rig.gateway.inspect(&connector, &cancel).await.unwrap();
    let hints: Vec<_> = catalog
        .tools
        .iter()
        .map(|t| (t.name.as_str(), t.read_hint))
        .collect();
    assert_eq!(
        hints,
        [
            ("list_issues", Some(true)),
            ("save_issue", Some(false)),
            ("echo", None)
        ]
    );

    let access = access(connector);
    let listing = rig.gateway.tools_for(&access, "ada", &cancel).await;
    let names: Vec<_> = listing
        .tools
        .iter()
        .map(|t| (t.tool.as_str(), t.needs_approval))
        .collect();
    assert_eq!(names, [("list_issues", false), ("save_issue", true)]);
    let refused = rig.gateway.call(&access, call("echo"), &cancel).await;
    assert!(matches!(refused.outcome, CallOutcome::Denied(_)));
    assert_eq!(rig.standin.mcp().calls(), 0);
    let read = rig
        .gateway
        .call(&access, call("list_issues"), &cancel)
        .await;
    assert!(
        matches!(read.outcome, CallOutcome::Completed(_)),
        "{:?}",
        read.outcome
    );
}

#[tokio::test]
async fn an_app_that_counts_calls_is_asked_only_for_the_call_itself() {
    let rig = rig().await;
    let (_, tokens, _) = rig.sign_in().await;
    let cancel = CancellationToken::new();
    let live = Connector::signed_in(config(&rig.address), tokens.access(), None).unwrap();
    let catalog = Arc::new(rig.gateway.inspect(&live, &cancel).await.unwrap());
    rig.standin.mcp().forget();

    let stored =
        Connector::signed_in(config(&rig.address), tokens.access(), Some(catalog)).unwrap();
    let access = access(stored);
    let listing = rig.gateway.tools_for(&access, "ada", &cancel).await;
    assert_eq!(listing.tools.len(), 2);
    assert!(rig.standin.mcp().methods().is_empty());
    let read = rig
        .gateway
        .call(&access, call("list_issues"), &cancel)
        .await;
    assert!(
        matches!(read.outcome, CallOutcome::Completed(_)),
        "{:?}",
        read.outcome
    );
    let methods = rig.standin.mcp().methods();
    assert_eq!(rig.standin.mcp().calls(), 1);
    assert!(
        !methods.iter().any(|method| method == "tools/list"),
        "{methods:?}"
    );
}

#[tokio::test]
async fn a_connector_that_is_signed_out_contacts_nobody_and_spends_nothing() {
    let rig = rig().await;
    let (_, tokens, _) = rig.sign_in().await;
    let cancel = CancellationToken::new();
    let connector = Connector::signed_in(config(&rig.address), tokens.access(), None)
        .unwrap()
        .out_of_use(Failure::unavailable(
            FailureKind::Unauthorized,
            "Linear is signed out.",
        ));
    let access = access(connector.clone());
    assert_eq!(
        rig.gateway
            .tools_for(&access, "ada", &cancel)
            .await
            .problems
            .len(),
        1
    );
    assert!(rig.gateway.inspect(&connector, &cancel).await.is_err());
    // Not even the owner is asked for a call that cannot be made.
    let report = rig.gateway.call(&access, call("save_issue"), &cancel).await;
    assert!(matches!(report.outcome, CallOutcome::Failed(_)));
    assert!(
        report
            .outcome
            .for_agent()
            .0
            .contains("Linear is signed out.")
    );
    assert!(rig.standin.mcp().methods().is_empty());

    // An access token that ended early is told from a request that is not allowed.
    rig.standin.forget_access();
    let live = Connector::signed_in(config(&rig.address), tokens.access(), None).unwrap();
    let failure = rig.gateway.inspect(&live, &cancel).await.unwrap_err();
    assert_eq!(
        (failure.kind, failure.http_status),
        (FailureKind::Unauthorized, Some(401))
    );
}

/// A release has no way to send a sign-in anywhere but to the apps themselves.
#[test]
fn the_stand_in_exists_only_in_tests() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for file in ["apps.rs", "sign_in.rs", "public_web.rs"] {
        let text = std::fs::read_to_string(root.join(file)).unwrap();
        for word in ["std::env", "env::var", "option_env", "getenv"] {
            assert!(!text.contains(word), "{file} reads the environment");
        }
    }
    for file in ["gateway.rs", "upstream.rs"] {
        let text = std::fs::read_to_string(root.join(file)).unwrap();
        let at = text.find("fn with_app_standin").unwrap();
        let before = text[..at]
            .trim_end()
            .trim_end_matches("pub(crate)")
            .trim_end_matches("pub")
            .trim_end();
        assert!(
            before.ends_with("#[cfg(feature = \"test-support\")]"),
            "{file}"
        );
    }
}
