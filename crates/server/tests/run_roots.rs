mod common;
use common::TestServer;
use serde_json::json;
use zerohead_core::{AgentId, CompanyId, RunStatus};
use zerohead_store::RunFinish;

#[tokio::test]
async fn continue_is_once_per_hold_and_only_releases_pending_work() {
    let s = TestServer::start_unconnected().await;
    let mut c = s.client().await;
    let company = CompanyId::from(
        c.ok("companies.create", json!({"name":"Limit"})).await["company"]["id"]
            .as_str()
            .unwrap(),
    );
    c.ok("events.subscribe", json!({"company_id":company}))
        .await;
    let agent=AgentId::from(c.ok("agents.create",json!({"company_id":company,"name":"Ada","title":"Lead","adapter":"claude_code","adapter_config":{}})).await["agent"]["id"].as_str().unwrap());
    let db = s.server.store().company(&company).unwrap();
    let mut run = s.seed_run(&db, &agent, None, None).await;
    let root = run.root_id.clone().unwrap();
    db.bound_run_root(root.as_str()).unwrap();
    for _ in 1..11 {
        db.finish_run_with_requeue(
            &run.id,
            RunFinish {
                status: RunStatus::Failed,
                exit_code: None,
                error: None,
                result_text: None,
            },
            true,
        )
        .unwrap();
        run = s.seed_run(&db, &agent, None, None).await;
    }
    db.finish_run_with_requeue(
        &run.id,
        RunFinish {
            status: RunStatus::Failed,
            exit_code: None,
            error: None,
            result_text: None,
        },
        true,
    )
    .unwrap();
    assert!(db.ready_wakeups().unwrap().is_empty());
    let params = json!({"company_id":company,"root_id":root});
    let view = c.ok("roots.get", params.clone()).await;
    assert_eq!(view["used"], 11);
    assert_eq!(view["held"], true);
    while c.event_named("root.updated").await["data"]["root"]["held"] != true {}
    let list = json!({"company_id":company,"include_earlier":false});
    c.ok("inbox.mark_all_read", json!({"company_id":company}))
        .await;
    let items = c.ok("inbox.list", list.clone()).await;
    assert!(
        items["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["root_id"] == json!(root)
                && i["root_revision"] == view["revision"]
                && i["done_at"].is_null())
    );
    let mut other = s.client().await;
    let press = |key: &str| json!({"company_id":company,"root_id":root,"request_id":key,"expected_revision":view["revision"]});
    let (a, b) = tokio::join!(
        c.call("roots.continue", press("a")),
        other.call("roots.continue", press("b"))
    );
    assert_ne!(a.is_ok(), b.is_ok());
    let key = if a.is_ok() { "a" } else { "b" };
    let result = a.or(b).unwrap();
    assert_eq!(result["allowed"], 24);
    assert_eq!(c.ok("roots.continue", press(key)).await, result);
    assert_eq!(db.ready_wakeups().unwrap().len(), 1);
    assert!(
        c.ok("inbox.list", list).await["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|i| i["root_id"] != json!(root) || !i["done_at"].is_null())
    );
    s.stop().await;
}
