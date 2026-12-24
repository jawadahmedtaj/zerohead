//! Owner and agent paths over the actual WebSocket and bearer-scoped MCP endpoints.
mod common;
use common::{Client, HoldingAdapter, TestServer, next_run, post};
use serde_json::{Value, json};
use zerohead_core::{API_LEVEL, UI_BLOCK_BYTES, UI_BLOCKS_API_LEVEL};

async fn emit(server: &TestServer, token: &str, block: Value, wait: bool) -> Result<(), String> {
    let body = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": "present_ui", "arguments": {"block": block, "wait_for_owner": wait}}
    });
    let (status, resp) = post(&server.url("/mcp"), Some(token), body).await;
    assert_eq!(status, 200, "{resp}");
    if resp["result"]["isError"] == false {
        Ok(())
    } else {
        Err(resp.to_string())
    }
}

async fn setup(chat: bool) -> (TestServer, Client, Value, Value, Value, String) {
    const { assert!(API_LEVEL >= UI_BLOCKS_API_LEVEL && UI_BLOCKS_API_LEVEL == 64) }
    let mut specs = None;
    let server =
        TestServer::start_with(|config| specs = Some(HoldingAdapter::install(config))).await;
    let mut client = server.client().await;
    let company =
        client.ok("companies.create", json!({"name":"Cards"})).await["company"]["id"].clone();
    client
        .ok("events.subscribe", json!({"company_id":company}))
        .await;
    let agent = client
        .ok(
            "agents.create",
            json!({
                "company_id":company,"name":"Reviewer","title":"Review","adapter":"claude_code",
                "independent":chat
            }),
        )
        .await["agent"]["id"]
        .clone();
    let task = if chat {
        client
            .ok(
                "assistants.create_thread",
                json!({"company_id":company,"agent_id":agent,"message":"Review this"}),
            )
            .await["thread"]["id"]
            .clone()
    } else {
        client
            .ok(
                "tasks.create",
                json!({"company_id":company,"title":"Review","assignee_agent_id":agent}),
            )
            .await["task"]["id"]
            .clone()
    };
    let run = next_run(&mut specs.unwrap()).await;
    assert!(run.prompt.contains("present_ui"));
    (server, client, company, agent, task, run.mcp.unwrap().token)
}

fn decision() -> Value {
    json!({"kind":"decision_card","title":"Which plan?","fields":[
        {"input":"single_choice","key":"plan","label":"Plan","required":true,
         "options":[{"label":"Basic","value":"b"}]},
        {"input":"text","key":"note","label":"Note","max_len":4}
    ]})
}

fn checklist() -> Value {
    json!({"kind":"checklist_card","title":"Steps","interactive":true,
           "items":[{"label":"Read","checked":false}]})
}

fn full_checklist() -> Value {
    // Stay within character limits while filling the UTF-8 byte budget exactly.
    let item = json!({"label":"🟢".repeat(80),"checked":true,"note":"🟢".repeat(600)});
    let mut card = json!({"kind":"checklist_card","title":"Steps","interactive":true,
                          "items":vec![item;12]});
    card["items"][11]["note"] = json!("");
    let remaining = UI_BLOCK_BYTES - card.to_string().len();
    card["items"][11]["note"] = json!("🟢".repeat(remaining / 4) + &"x".repeat(remaining % 4));
    assert_eq!(card.to_string().len(), UI_BLOCK_BYTES);
    card
}

async fn event(client: &mut Client, name: &str) -> Value {
    tokio::time::timeout(std::time::Duration::from_secs(10), client.event_named(name))
        .await
        .unwrap()["data"]["block"]
        .clone()
}

#[tokio::test]
async fn waiting_decision_blocks_once_replies_once_and_enforces_run_limit() {
    let (server, mut client, c, _, t, token) = setup(false).await;
    let filter = json!({"company_id":c,"task_id":t});
    assert!(emit(&server, &token, checklist(), true).await.is_err());
    emit(&server, &token, decision(), true).await.unwrap();
    let card = event(&mut client, "ui_block.created").await;
    assert_eq!(card["task_id"], t);
    assert!(card["run_id"].is_string());
    assert!(emit(&server, &token, decision(), true).await.is_err());
    let items = client.ok("inbox.list", json!({"company_id":c})).await;
    assert_eq!(items["items"].as_array().unwrap().len(), 1);
    assert_eq!(items["items"][0]["id"], card["inbox_item_id"]);
    assert_eq!(
        client.ok("tasks.get", filter.clone()).await["task"]["status"],
        "blocked"
    );
    let submit = |answers: Value| json!({"company_id":c,"block_id":card["id"],"action":"submit","answers":answers});
    for bad in [
        json!({}),
        json!({"plan":"x"}),
        json!({"plan":"b","note":"12345"}),
        json!({"plan":"b","other":true}),
    ] {
        client.fails("ui_blocks.resolve", submit(bad)).await;
    }
    let args = submit(json!({"plan":"b","note":"a\u{202e}b"}));
    let result = client.ok("ui_blocks.resolve", args.clone()).await;
    assert_eq!(
        event(&mut client, "ui_block.updated").await["status"],
        "resolved"
    );
    assert_eq!(client.ok("ui_blocks.resolve", args).await, result);
    assert_eq!(
        client.ok("tasks.get", filter.clone()).await["task"]["status"],
        "todo"
    );
    let replies = client.ok("tasks.comments", filter.clone()).await;
    assert_eq!(replies["comments"].as_array().unwrap().len(), 1);
    assert!(
        replies["comments"][0]["body"]
            .as_str()
            .unwrap()
            .contains("Plan: Basic\n- Note: ab")
    );
    let inbox = client.ok("inbox.list", json!({"company_id":c})).await;
    assert_eq!(inbox["needs_count"], 0);
    assert!(inbox["items"][0]["done_at"].is_i64());
    for _ in 0..3 {
        emit(&server, &token, checklist(), false).await.unwrap();
    }
    assert!(emit(&server, &token, checklist(), false).await.is_err());
    let blocks = client.ok("ui_blocks.list", filter.clone()).await;
    assert_eq!(blocks.as_array().unwrap().len(), 4);
    assert_eq!(blocks[0], result["block"]);
    let toggled = client
        .ok(
            "ui_blocks.toggle_check",
            json!({"company_id":c,"block_id":blocks[1]["id"],"item_index":0,"checked":true}),
        )
        .await;
    assert_eq!(toggled["payload"]["items"][0]["checked"], true);
    assert_eq!(client.ok("ui_blocks.list", filter).await[1], toggled);
    server.stop().await;
}

#[tokio::test]
async fn assistant_card_is_thread_scoped_and_cannot_block() {
    let (server, mut client, c, agent, t, token) = setup(true).await;
    assert!(emit(&server, &token, decision(), true).await.is_err());
    emit(&server, &token, decision(), false).await.unwrap();
    let cards = client
        .ok(
            "ui_blocks.list",
            json!({"company_id":c,"assistant_thread_id":t}),
        )
        .await;
    assert_eq!(cards[0]["agent_id"], agent);
    assert_eq!(cards[0]["assistant_thread_id"], t);
    assert!(cards[0]["run_id"].is_string());
    // A company assistant may still refer to its own chat thread.
    emit(
        &server,
        &token,
        json!({"kind":"entity_snapshot","refs":[{"kind":"task","id":t}]}),
        false,
    )
    .await
    .unwrap();
    client.ok("ui_blocks.resolve",json!({"company_id":c,"block_id":cards[0]["id"],"action":"submit","answers":{"plan":"b"}})).await;
    let comments = client
        .ok("tasks.comments", json!({"company_id":c,"task_id":t}))
        .await;
    assert!(
        comments["comments"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["body"].as_str().unwrap().contains("Basic"))
    );
    server.stop().await;
}

#[tokio::test]
async fn personal_tasks_are_indistinguishable_from_missing_references() {
    let (server, mut client, c, _, _, token) = setup(false).await;
    let personal = client
        .ok(
            "tasks.create",
            json!({
                "company_id":c,"title":"Owner reminder","kind":"personal"
            }),
        )
        .await["task"]
        .clone();
    assert_eq!(personal["kind"], "personal");
    let snapshot = |id: &Value| json!({"kind":"entity_snapshot","refs":[{"kind":"task","id":id}]});
    let update = |id: &Value| {
        json!({"kind":"action_proposal","title":"Finish task",
        "operations":[{"op":"update_task","task_id":id,"status":"done"}]})
    };
    let missing = json!(zerohead_core::TaskId::new());
    for block in [snapshot, update] {
        let error = emit(&server, &token, block(&personal["id"]), false)
            .await
            .unwrap_err();
        assert!(error.contains("Unknown company reference."), "{error}");
        assert_eq!(
            error,
            emit(&server, &token, block(&missing), false)
                .await
                .unwrap_err()
        );
    }
    assert_eq!(
        client.ok("ui_blocks.list", json!({"company_id":c})).await,
        json!([])
    );

    let work = client
        .ok("tasks.create", json!({"company_id":c,"title":"Draft"}))
        .await["task"]["id"]
        .clone();
    emit(&server, &token, update(&work), false).await.unwrap();
    let card = event(&mut client, "ui_block.created").await;
    client
        .ok(
            "tasks.update",
            json!({"company_id":c,"task_id":work,"kind":"personal"}),
        )
        .await;
    let mut apply = json!({"company_id":c,"block_id":card["id"],"action":"apply"});
    let drift = client.ok("ui_blocks.resolve", apply.clone()).await;
    assert_eq!(drift["drift"]["entries"][0]["missing"], true);
    apply["force_on_drift"] = json!(true);
    let error = client.call("ui_blocks.resolve", apply).await.unwrap_err();
    assert_eq!(error.message, "Referenced entity no longer exists.");
    let task = client
        .ok("tasks.get", json!({"company_id":c,"task_id":work}))
        .await;
    assert_eq!(task["task"]["kind"], "personal");
    assert_eq!(task["task"]["status"], "todo");
    server.stop().await;
}

#[tokio::test]
async fn hire_proposals_require_the_proposing_manager_before_persistence() {
    let (server, mut client, c, agent, _, token) = setup(false).await;
    let other = client
        .ok(
            "agents.create",
            json!({
                "company_id":c,"name":"Other","title":"Manager","adapter":"claude_code"
            }),
        )
        .await["agent"]["id"]
        .clone();
    let hire = |manager: Value| {
        json!({"kind":"action_proposal","title":"Hire writer",
        "operations":[{"op":"create_agent","name":"Writer","role":"Writer",
            "instructions":"Write reviews","adapter":"claude_code","manager_agent_id":manager}]})
    };
    let error = emit(&server, &token, hire(other), false).await.unwrap_err();
    assert!(
        error.contains("Only the proposing agent can request this hire."),
        "{error}"
    );
    emit(&server, &token, hire(agent), false).await.unwrap();
    let blocks = client.ok("ui_blocks.list", json!({"company_id":c})).await;
    assert_eq!(blocks.as_array().unwrap().len(), 1);
    server.stop().await;
}

#[tokio::test]
async fn unchecking_a_full_card_returns_a_validation_error_and_preserves_the_card() {
    let (server, mut client, c, _, _, token) = setup(false).await;
    emit(&server, &token, full_checklist(), false)
        .await
        .unwrap();
    let card = event(&mut client, "ui_block.created").await;
    let mut toggle = json!({"company_id":c,"block_id":card["id"],"item_index":0,"checked":false});
    let error = client
        .call("ui_blocks.toggle_check", toggle.clone())
        .await
        .unwrap_err();
    assert_eq!(error.message, "Card exceeds 32 KiB.");
    assert_eq!(
        client.ok("ui_blocks.list", json!({"company_id":c})).await[0],
        card
    );
    toggle["checked"] = json!(true);
    assert_eq!(client.ok("ui_blocks.toggle_check", toggle).await, card);
    server.stop().await;
}

#[tokio::test]
async fn proposals_check_company_drift_and_claim_before_concurrent_apply() {
    let (server, mut client, c, a, _, token) = setup(false).await;
    let other =
        client.ok("companies.create", json!({"name":"Other"})).await["company"]["id"].clone();
    let foreign = client
        .ok("teams.create", json!({"company_id":other,"name":"Private"}))
        .await["team"]["id"]
        .clone();
    let proposal = |ops: Value| json!({"kind":"action_proposal","title":"Prepare review","operations":ops,"impact_notes":["No changes"]});
    assert!(
        emit(
            &server,
            &token,
            json!({"kind":"entity_snapshot","refs":[{"kind":"team","id":foreign}]}),
            false
        )
        .await
        .is_err()
    );
    for bad in [
        json!({"op":"create_team","name":"Child","parent_team_id":foreign}),
        json!({"op":"create_task","title":"/mode auto"}),
        json!({"op":"update_company_policy","field":"agents_hire_without_approval","enabled":true}),
        json!({"op":"update_agent","agent_id":a,"patch":{"adapter_config":{"command":"no"}}}),
    ] {
        assert!(
            emit(&server, &token, proposal(json!([bad])), false)
                .await
                .is_err()
        );
    }
    let ops = json!([
    {"op":"create_team","name":"Review"},
    {"op":"create_task","title":"Prepare report"},
    {"op":"create_routine","name":"Daily","prompt":"Prepare briefing","schedule":{"kind":"daily","at":"08:00"},"assignee_agent_id":a},
    {"op":"set_budget","scope":"company","monthly_limit_cents":3000},
    {"op":"update_agent","agent_id":a,"patch":{"role":"Lead"}},
    {"op":"create_agent","name":"Writer","role":"Writer","instructions":"Write reviews","adapter":"claude_code"},
    {"op":"create_team","name":"Skip"},
    {"op":"create_agent","name":"Restricted","role":"Writer","instructions":"Write reviews","adapter":"claude_code","paused":true}
    ]);
    emit(&server, &token, proposal(ops), false).await.unwrap();
    let card = event(&mut client, "ui_block.created").await;
    assert!(
        card["payload"]["impact_notes"][3]
            .as_str()
            .unwrap()
            .contains("$30.00")
    );
    assert_eq!(card["state_hash"].as_str().unwrap().len(), 64);
    let mut apply = json!({"company_id":c,"block_id":card["id"],"action":"apply"});
    for invalid in [json!([]), json!([8]), json!([1, 1])] {
        apply["selected_op_indices"] = invalid;
        client.fails("ui_blocks.resolve", apply.clone()).await;
    }
    apply["selected_op_indices"] = json!([0, 1, 2, 3, 4, 5, 7]);
    client
        .ok(
            "agents.update",
            json!({"company_id":c,"agent_id":a,"name":"Changed"}),
        )
        .await;
    let drift = client.ok("ui_blocks.resolve", apply.clone()).await;
    assert_eq!(drift["drifted"], true);
    assert_eq!(drift["block"]["status"], "active");
    assert_eq!(
        drift["drift"]["entries"][0]["entity"],
        format!("agent:{}", a.as_str().unwrap())
    );
    let company = json!({"company_id":c});
    assert_eq!(
        client.ok("teams.list", company.clone()).await["teams"],
        json!([])
    );
    apply["force_on_drift"] = json!(true);
    let mut second = server.client().await;
    let (x, y) = tokio::join!(
        client.call("ui_blocks.resolve", apply.clone()),
        second.call("ui_blocks.resolve", apply.clone())
    );
    let receipt = x.or(y).unwrap();
    assert_eq!(client.ok("ui_blocks.resolve", apply).await, receipt);
    let steps = &receipt["block"]["resolution"]["result"]["steps"];
    for i in 0..6 {
        assert_eq!(steps[i]["status"], "succeeded", "{steps}");
    }
    assert!(steps[5]["approval_id"].is_string(), "{steps}");
    assert!(steps[2]["approval_id"].is_string(), "{steps}");
    // The later role edit in the same proposal makes this request stale.
    let result = client
        .ok(
            "approvals.decide",
            json!({"company_id":c,"approval_id":steps[2]["approval_id"],"decision":"approved"}),
        )
        .await;
    assert_eq!(result["approval"]["status"], "rejected");
    assert!(
        result["approval"]["reason"]
            .as_str()
            .unwrap()
            .contains("changed")
    );
    assert_eq!(steps[6]["status"], "skipped");
    assert_eq!(steps[7]["status"], "failed");
    for (method, field, n) in [
        ("teams.list", "teams", 1),
        ("agents.list", "agents", 1),
        ("tasks.list", "tasks", 2),
        ("routines.list", "routines", 0),
    ] {
        let list = client.ok(method, company.clone()).await;
        assert_eq!(list[field].as_array().unwrap().len(), n, "{list}");
    }
    let log = client.ok("activity.list", company).await;
    assert_eq!(
        log["activity"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["action"] == "ui_block.applied")
            .count(),
        6
    );
    server.stop().await;
}

#[tokio::test]
async fn dismiss_waiting_card_answers_inbox_and_normal_answers_expire_it() {
    let (server, mut client, c, _, t, token) = setup(false).await;
    emit(&server, &token, decision(), true).await.unwrap();
    let card = event(&mut client, "ui_block.created").await;
    let args = json!({"company_id":c,"block_id":card["id"],"action":"dismiss"});
    let b = client.ok("ui_blocks.resolve", args.clone()).await;
    assert_eq!(b["block"]["status"], "dismissed");
    assert_eq!(client.ok("ui_blocks.resolve", args).await, b);
    let query = json!({"company_id":c,"task_id":t});
    assert_eq!(
        client.ok("tasks.get", query.clone()).await["task"]["status"],
        "todo"
    );
    assert_eq!(
        client.ok("tasks.comments", query.clone()).await["comments"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    emit(&server, &token, decision(), true).await.unwrap();
    let next = event(&mut client, "ui_block.created").await;
    client
        .ok(
            "inbox.answer",
            json!({"company_id":c,"item_id":next["inbox_item_id"],"body":"Use basic"}),
        )
        .await;
    assert_eq!(
        client.ok("ui_blocks.list", query).await[1]["status"],
        "expired"
    );
    server.stop().await;
}

#[cfg(unix)]
#[tokio::test]
async fn standalone_chat_is_non_mutating_and_commits_answers_with_turns() {
    use std::os::unix::fs::PermissionsExt;
    let server = TestServer::start_unconnected().await;
    let mut client = server.client().await;
    let company = client
        .ok("companies.create", json!({"name":"Context"}))
        .await["company"]["id"]
        .clone();
    let fence = |block: Value| format!("```zerohead-ui\n{block}\n```\n");
    let forbidden = format!(
        "{}{}```zerohead-ui\ninvalid\n```\n",
        fence(
            json!({"kind":"action_proposal","title":"Change","operations":[{"op":"create_team","name":"Forbidden"}]})
        ),
        fence(json!({"kind":"entity_snapshot","refs":[{"kind":"agent","id":"abc"}]}))
    );
    let table =
        fence(json!({"kind":"metric_table","title":"Scores","columns":["Test"],"rows":[["Pass"]]}));
    let link = json!({"kind":"link","url":"https://example.com/report","title":"Report"});
    let reply = format!(
        "Summary\n{forbidden}{}{}{}{table}{table}```zerohead-attach\n{link}\n```",
        fence(decision()),
        fence(checklist()),
        fence(full_checklist())
    );
    let result = json!({"type":"result","subtype":"success","is_error":false,"result":reply,"session_id":"test"});
    let script = server.dir.path().join("card-chat.sh");
    std::fs::write(
        &script,
        format!(
            r#"#!/bin/sh
if [ "$1" = "--version" ]; then echo "claude 1.0.0"; exit 0; fi
if [ "$1" = "auth" ]; then echo '{{"loggedIn":true}}'; exit 0; fi
test -n "$ZEROHEAD_AGENT_SESSION" || exit 1
case "$*" in
  *zerohead-ui*zerohead-attach*) ;;
  *) exit 1 ;;
esac
cat >/dev/null
printf '%s\n' '{result}'
"#
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    server
        .server
        .harnesses()
        .connect(zerohead_core::AdapterKind::ClaudeCode, script.to_str())
        .await
        .unwrap();
    let chat = client
        .ok(
            "standalone_chat.create",
            json!({"company_id":company,"adapter":"claude_code","initial_message":"Review"}),
        )
        .await["chat"]["id"]
        .clone();
    let query = json!({"chat_id":chat});
    let first = event(&mut client, "standalone_chat.ui_block_created").await;
    let cards = client.ok("standalone_chat.ui_blocks", query.clone()).await;
    assert_eq!(cards.as_array().unwrap().len(), 4);
    assert_eq!(cards[0], first);
    let attached = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        client.event_named("standalone_chat.attachment_created"),
    )
    .await
    .unwrap();
    assert_eq!(attached["data"]["attachment"]["url"], link["url"]);
    let transcript = client.ok("standalone_chat.get", query.clone()).await;
    assert_eq!(
        transcript["messages"][1]["content"]
            .as_str()
            .unwrap()
            .trim(),
        format!("Summary\n{forbidden}{table}").trim()
    );
    assert_eq!(
        client.ok("teams.list", json!({"company_id":company})).await["teams"],
        json!([])
    );
    let method = "standalone_chat.resolve_ui_block";
    let error = client.call(method, json!({
        "chat_id":chat,"block_id":cards[2]["id"],"action":"toggle_check","item_index":0,"checked":false
    })).await.unwrap_err();
    assert_eq!(error.message, "Card exceeds 32 KiB.");
    assert_eq!(
        client.ok("standalone_chat.ui_blocks", query.clone()).await[2],
        cards[2]
    );
    let toggled=client.ok(method,json!({"chat_id":chat,"block_id":cards[1]["id"],"action":"toggle_check","item_index":0,"checked":true})).await;
    assert_eq!(toggled["payload"]["items"][0]["checked"], true);
    assert_eq!(
        event(&mut client, "standalone_chat.ui_block_updated").await,
        toggled
    );
    let dismissed = client
        .ok(
            method,
            json!({"chat_id":chat,"block_id":cards[2]["id"],"action":"dismiss"}),
        )
        .await;
    assert_eq!(dismissed["status"], "dismissed");
    let submit =
        json!({"chat_id":chat,"block_id":first["id"],"action":"submit","answers":{"plan":"b"}});
    let resolved = client.ok(method, submit.clone()).await;
    assert_eq!(resolved["status"], "resolved");
    assert_eq!(client.ok(method, submit).await, resolved);
    let transcript = client.ok("standalone_chat.get", query.clone()).await;
    assert_eq!(transcript["messages"].as_array().unwrap().len(), 4);
    assert!(
        transcript["messages"][2]["content"]
            .as_str()
            .unwrap()
            .contains("Plan: Basic")
    );
    // Answering a decision quotes the old title and field labels in a new user turn.
    // Keep the card visible after disconnect without sending that text to the new context.
    let next = event(&mut client, "standalone_chat.ui_block_created").await;
    assert_eq!(next["kind"], "decision_card");
    client
        .ok(
            "standalone_chat.update",
            json!({"chat_id":chat,"company_id":null}),
        )
        .await;
    let stale =
        json!({"chat_id":chat,"block_id":next["id"],"action":"submit","answers":{"plan":"b"}});
    let error = client.call(method, stale).await.unwrap_err();
    assert_eq!(error.code, zerohead_core::ErrorCode::Conflict);
    assert_eq!(
        client.ok("standalone_chat.ui_blocks", query.clone()).await[4],
        next
    );
    assert_eq!(
        client.ok("standalone_chat.get", query.clone()).await["messages"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
    client.ok("standalone_chat.delete", query).await;
    assert!(
        server
            .server
            .store()
            .standalone_ui_blocks(&chat.as_str().unwrap().into())
            .unwrap()
            .is_empty()
    );
    server.stop().await;
}

#[tokio::test]
async fn apply_all_preserves_existing_connector_and_budget_rules() {
    let (server, mut client, c, a, _, token) = setup(false).await;
    let company = json!({"company_id":c});
    let task = client
        .ok("tasks.create", json!({"company_id":c,"title":"Draft"}))
        .await["task"]["id"]
        .clone();
    let connector=client.ok("connectors.create",json!({
        "company_id":c,"slug":"test","name":"Test","url":"https://example.com/mcp","auth":{"type":"none"}
    })).await["connector"].clone();
    client
        .ok(
            "connectors.update",
            json!({
                "company_id":c,"connector_id":connector["id"],"disabled_tools":["existing"]
            }),
        )
        .await;
    client
        .ok(
            "budgets.set",
            json!({
                "company_id":c,"scope":"agent","agent_id":a,"limit_e7":10000000,
                "warn_percent":55,"reservation_e7":12345,"hard_stop":true
            }),
        )
        .await;
    let routine = client
        .ok(
            "routines.create",
            json!({
                "company_id":c,"title":"Review","agent_id":a,"time_zone":"UTC",
                "schedule":{"kind":"daily","at":"09:00"}
            }),
        )
        .await["routine"]["id"]
        .clone();
    let proposal = json!({"kind":"action_proposal","title":"Monthly settings","operations":[
        {"op":"update_task","task_id":task,"status":"done"},
        {"op":"toggle_routine","routine_id":routine,"paused":true},
        {"op":"toggle_connector_tool","connector_id":connector["id"],"tool_name":"write","disabled":true},
        {"op":"set_budget","scope":"agent","target_id":a,"monthly_limit_cents":2500},
        {"op":"update_company_policy","field":"granular_connector_access","enabled":true}
    ]});
    emit(&server, &token, proposal, false).await.unwrap();
    let card = event(&mut client, "ui_block.created").await;
    let result = client
        .ok(
            "ui_blocks.resolve",
            json!({"company_id":c,"block_id":card["id"],"action":"apply"}),
        )
        .await;
    let steps = &result["block"]["resolution"]["result"]["steps"];
    assert!(
        steps
            .as_array()
            .unwrap()
            .iter()
            .all(|s| s["status"] == "succeeded"),
        "{steps}"
    );
    let updated = client.ok("connectors.list", company.clone()).await["connectors"][0].clone();
    assert_eq!(updated["disabled_tools"], json!(["existing", "write"]));
    assert_eq!(updated["approval"], connector["approval"]);
    let budget = client.ok("budgets.list", company.clone()).await["budgets"][0].clone();
    assert_eq!(budget["limit_e7"], 250_000_000);
    assert_eq!(budget["warn_percent"], 55);
    assert_eq!(budget["reservation_e7"], 12345);
    assert_eq!(budget["hard_stop"], true);
    assert_eq!(
        client.ok("companies.settings", company).await["settings"]["granular_connector_access"],
        true
    );
    server.stop().await;
}

#[tokio::test]
async fn saved_views_are_scoped_bounded_and_transient() {
    const {
        assert!(API_LEVEL == 71 && zerohead_core::LENSES_API_LEVEL == 66);
    }
    let server = TestServer::start().await;
    let mut client = server.client().await;
    let c = client.ok("companies.create", json!({"name":"Views"})).await["company"]["id"].clone();
    let other = client
        .ok("companies.create", json!({"name":"Elsewhere"}))
        .await["company"]["id"]
        .clone();
    let company = json!({"company_id":c});
    let team = client
        .ok("teams.create", json!({"company_id":c,"name":"Design"}))
        .await["team"]["id"]
        .clone();
    let task = client
        .ok("tasks.create", json!({"company_id":c,"title":"Visible"}))
        .await["task"]["id"]
        .clone();
    client
        .ok(
            "tasks.create",
            json!({"company_id":c,"title":"Private","kind":"personal"}),
        )
        .await;
    let tasks = json!({"kind":"filtered_tasks","status":[],"team_id":null,"limit":8});
    let budgets = json!({"kind":"team_budget_summary","team_ids":[team]});
    let spend = json!({"kind":"spend_comparison","days":7});
    for section in [
        budgets.clone(),
        json!({"kind":"filtered_tasks","status":[],"team_id":team,"limit":1}),
    ] {
        client
            .fails(
                "lenses.create",
                json!({"company_id":other,"title":"Wrong company","sections":[section]}),
            )
            .await;
    }
    for bad in [
        json!([]),
        json!(vec![tasks.clone(); 5]),
        json!([{"kind":"spend_comparison","days":0}]),
        json!([{"kind":"agent_roster","filter":"all","sql":""}]),
        json!([{"kind":"filtered_tasks","status":[],"limit":9}]),
    ] {
        client
            .fails(
                "lenses.create",
                json!({"company_id":c,"title":"Bad","sections":bad}),
            )
            .await;
    }
    for title in ["  ", "x\n", "x\u{202e}", &"界".repeat(141)] {
        client
            .fails(
                "lenses.create",
                json!({"company_id":c,"title":title,"sections":[tasks]}),
            )
            .await;
    }
    let saved=client.ok("lenses.create",json!({"company_id":c,"title":"朝","sections":[tasks,budgets,{"kind":"agent_roster","filter":"held"},{"kind":"routine_schedule","include_paused":true}]})).await;
    let key = json!({"company_id":c,"lens_id":saved["id"]});
    client
        .fails(
            "lenses.evaluate",
            json!({"company_id":other,"lens_id":saved["id"]}),
        )
        .await;
    let activity = client.ok("activity.list", company.clone()).await;
    let results = client.ok("lenses.evaluate", key.clone()).await;
    assert_eq!(results.as_array().unwrap().len(), 4);
    assert_eq!(results[0]["refs"], json!([{"kind":"task","id":task}]));
    assert_eq!(results[1]["rows"][0][0], "Design");
    for i in [2, 3] {
        assert_eq!(results[i]["rows"], json!([]));
    }
    assert_eq!(client.ok("activity.list", company.clone()).await, activity);
    assert_eq!(
        client.ok("ui_blocks.list", company.clone()).await,
        json!([])
    );
    assert_eq!(
        client.ok("runs.list", company.clone()).await["runs"],
        json!([])
    );
    client
        .ok("teams.delete", json!({"company_id":c,"team_id":team}))
        .await;
    assert_eq!(
        client.ok("lenses.evaluate", key.clone()).await[1]["rows"],
        json!([])
    );
    let mut update =
        json!({"company_id":c,"lens_id":saved["id"],"title":"Costs","sections":[budgets]});
    client.fails("lenses.update", update.clone()).await;
    let agent = client.ok("agents.create",json!({"company_id":c,"name":"Reader","title":"Reviewer","adapter":"claude_code","paused":true})).await["agent"]["id"].clone();
    client
        .ok(
            "routines.create",
            json!({
                "company_id":c,"title":"Morning","agent_id":agent,"instructions":"Check work",
                "schedule":{"kind":"daily","at":"09:00"},"time_zone":"UTC","paused":true
            }),
        )
        .await;
    update["sections"] = json!([spend,{"kind":"agent_roster","filter":"paused"},
        {"kind":"routine_schedule","include_paused":true},{"kind":"routine_schedule","include_paused":false}]);
    client.ok("lenses.update", update).await;
    let rows = client.ok("lenses.evaluate", key.clone()).await;
    assert_eq!(rows[0]["rows"][0][3], "No reports");
    assert_eq!(rows[1]["refs"], json!([{"kind":"agent","id":agent}]));
    assert_eq!(
        rows[2]["rows"][0],
        json!(["Morning", "Daily at 09:00", "UTC", "Paused"])
    );
    assert_eq!(rows[3]["rows"], json!([]));
    client.ok("lenses.delete", key.clone()).await;
    client.fails("lenses.evaluate", key).await;
    assert_eq!(client.ok("lenses.list", company).await, json!([]));
}

#[tokio::test]
async fn save_lens_requires_review_tracks_teams_and_rechecks_capacity() {
    let (server, mut client, c, _, _, token) = setup(false).await;
    let team = client
        .ok("teams.create", json!({"company_id":c,"name":"Design"}))
        .await["team"]["id"]
        .clone();
    let sections = json!([{"kind":"team_budget_summary","team_ids":[team]}]);
    let proposal = json!({"kind":"action_proposal","title":"Pin view","operations":[{"op":"save_lens","title":"Watch","sections":sections}]});
    let company = json!({"company_id":c});
    for full in [false, true] {
        emit(&server, &token, proposal.clone(), false)
            .await
            .unwrap();
        let card = event(&mut client, "ui_block.created").await;
        assert!(
            card["payload"]["impact_notes"][0]
                .as_str()
                .unwrap()
                .contains("Watch")
        );
        let mut apply = json!({"company_id":c,"block_id":card["id"],"action":"apply"});
        if !full {
            assert_eq!(client.ok("lenses.list", company.clone()).await, json!([]));
            client
                .ok(
                    "teams.update",
                    json!({"company_id":c,"team_id":team,"name":"Renamed"}),
                )
                .await;
            assert_eq!(
                client.ok("ui_blocks.resolve", apply.clone()).await["drifted"],
                true
            );
        } else {
            let create = json!({"company_id":c,"title":"Another","sections":sections});
            for _ in 0..8 {
                client.ok("lenses.create", create.clone()).await;
            }
            let mut second = server.client().await;
            let (a, b) = tokio::join!(
                client.call("lenses.create", create.clone()),
                second.call("lenses.create", create)
            );
            assert_ne!(a.is_ok(), b.is_ok());
        }
        apply["force_on_drift"] = json!(true);
        let receipt = client.ok("ui_blocks.resolve", apply.clone()).await;
        assert_eq!(
            receipt["block"]["resolution"]["result"]["steps"][0]["status"],
            if full { "failed" } else { "succeeded" }
        );
        assert_eq!(client.ok("ui_blocks.resolve", apply).await, receipt);
        assert_eq!(
            client
                .ok("lenses.list", company.clone())
                .await
                .as_array()
                .unwrap()
                .len(),
            if full { 10 } else { 1 }
        );
    }
}
