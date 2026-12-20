//! Server RPC & MCP integration tests for recency-weighted FTS5 recall (API level 56).

mod common;

use common::{HoldingAdapter, TestServer, next_run, post};
use serde_json::{Value, json};
use zerohead_core::{API_LEVEL, ErrorCode, NOTE_RECALL_API_LEVEL, now_ms};

async fn mcp_call(url: &str, token: &str, name: &str, arguments: Value) -> Result<String, String> {
    let (status, body) = post(
        url,
        Some(token),
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": name, "arguments": arguments }
        }),
    )
    .await;
    assert_eq!(status, 200, "MCP HTTP status {status}: {body}");
    let text = body["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or("")
        .to_owned();
    if body["result"]["isError"] == true {
        Err(text)
    } else {
        Ok(text)
    }
}

#[tokio::test]
async fn memory_search_rpc_supports_folder_recency_person_boost_validation_and_isolation() {
    const { assert!(API_LEVEL >= NOTE_RECALL_API_LEVEL) };

    let server = TestServer::start().await;
    let mut client = server.client().await;

    let info = client.ok("connect.status", json!({})).await;
    assert_eq!(info["server"]["api_level"], API_LEVEL);
    assert!(info["server"]["api_level"].as_u64().unwrap() >= u64::from(NOTE_RECALL_API_LEVEL));

    let company_id = client
        .ok("companies.create", json!({"name": "Recall Co"}))
        .await["company"]["id"]
        .as_str()
        .unwrap()
        .to_owned();

    // Seed filler pages so FTS5 IDF is well-conditioned.
    for i in 0..8 {
        client
            .ok(
                "memory.write",
                json!({
                    "company_id": company_id,
                    "path": format!("knowledge/pad-{i}.md"),
                    "content": format!("# Pad {i}\n\nUnrelated filler page.\n"),
                    "message": "seed filler"
                }),
            )
            .await;
    }

    let now = now_ms();
    let day = 86_400_000i64;
    let old_iso = zerohead_memory::format_utc_iso(now - 60 * day);
    let recent_iso = zerohead_memory::format_utc_iso(now - day);

    // Older and newer notes with identical body text.
    client
        .ok(
            "memory.write",
            json!({
                "company_id": company_id,
                "path": "notes/2025-10-15-old-roadmap.md",
                "content": format!(
                    "---\ncaptured_at: {old_iso}\nsource: manual\npeople:\n  - people/alex.md\ntags: []\ndisambiguation_pending: false\n---\n\n# Roadmap review\n\nDiscussed roadmap pricing milestones.\n"
                ),
                "message": "old note"
            }),
        )
        .await;
    client
        .ok(
            "memory.write",
            json!({
                "company_id": company_id,
                "path": "notes/2025-12-18-new-roadmap.md",
                "content": format!(
                    "---\ncaptured_at: {recent_iso}\nsource: manual\npeople:\n  - people/sarah-chen.md\ntags: []\ndisambiguation_pending: false\n---\n\n# Roadmap review\n\nDiscussed roadmap pricing milestones.\n"
                ),
                "message": "new note"
            }),
        )
        .await;
    client
        .ok(
            "memory.write",
            json!({
                "company_id": company_id,
                "path": "knowledge/roadmap.md",
                "content": "# Roadmap\n\nDiscussed roadmap pricing milestones.\n",
                "message": "knowledge page"
            }),
        )
        .await;
    client
        .ok(
            "memory.write",
            json!({
                "company_id": company_id,
                "path": "people/sarah-chen.md",
                "content": "---\nname: Sarah Chen\naliases: []\nemail: sarah@example.com\nphone: \"\"\nrole: PM\nhandles: {}\n---\n\n# Sarah Chen\n\nOwns roadmap pricing milestones.\n",
                "message": "add person"
            }),
        )
        .await;

    // 1. Folder filter + recency_weighted returns only notes, newest first, with metadata.
    let res = client
        .ok(
            "memory.search",
            json!({
                "company_id": company_id,
                "query": "roadmap pricing",
                "folder": "notes",
                "recency_weighted": true,
                "limit": 10
            }),
        )
        .await;
    let hits = res["hits"].as_array().unwrap();
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0]["path"], "notes/2025-12-18-new-roadmap.md");
    assert_eq!(hits[1]["path"], "notes/2025-10-15-old-roadmap.md");
    assert!(hits[0]["score"].as_f64().unwrap() > hits[1]["score"].as_f64().unwrap());
    assert!(hits[0]["captured_at"].as_i64().is_some());
    assert_eq!(hits[0]["people"], json!(["people/sarah-chen.md"]));

    // 2. Folder = "people" returns only people/, with captured_at and people omitted.
    let people_res = client
        .ok(
            "memory.search",
            json!({
                "company_id": company_id,
                "query": "roadmap pricing",
                "folder": "people",
                "recency_weighted": true
            }),
        )
        .await;
    let people_hits = people_res["hits"].as_array().unwrap();
    assert_eq!(people_hits.len(), 1);
    assert_eq!(people_hits[0]["path"], "people/sarah-chen.md");
    assert!(people_hits[0].get("captured_at").is_none());
    assert!(people_hits[0].get("people").is_none());

    // 3. person_slug boosts matching notes.
    let boosted = client
        .ok(
            "memory.search",
            json!({
                "company_id": company_id,
                "query": "roadmap pricing",
                "folder": "notes",
                "recency_weighted": true,
                "person_slug": "alex"
            }),
        )
        .await;
    let boosted_old = boosted["hits"]
        .as_array()
        .unwrap()
        .iter()
        .find(|h| h["path"] == "notes/2025-10-15-old-roadmap.md")
        .unwrap()["score"]
        .as_f64()
        .unwrap();
    assert!(boosted_old > hits[1]["score"].as_f64().unwrap());

    // 4. Invalid folder and person_slug return InvalidParams errors.
    for bad in [
        json!({"company_id": company_id, "query": "roadmap", "folder": "../etc"}),
        json!({"company_id": company_id, "query": "roadmap", "folder": "notes%"}),
        json!({"company_id": company_id, "query": "roadmap", "folder": "nonexistent"}),
        json!({"company_id": company_id, "query": "roadmap", "person_slug": "../sarah"}),
        json!({"company_id": company_id, "query": "roadmap", "person_slug": "people/sarah.md"}),
        json!({"company_id": company_id, "query": "roadmap", "person_slug": ""}),
    ] {
        let err = client.call("memory.search", bad).await.unwrap_err();
        assert_eq!(err.code, ErrorCode::Invalid);
    }

    // 5. Independent agent memory stays isolated from company notes/people.
    let solo_id = client
        .ok(
            "agents.create",
            json!({
                "company_id": company_id,
                "name": "Solo",
                "title": "Assistant",
                "adapter": "claude_code",
                "independent": true,
                "paused": true
            }),
        )
        .await["agent"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let solo_hits = client
        .ok(
            "memory.search",
            json!({
                "company_id": company_id,
                "agent_id": solo_id,
                "query": "roadmap pricing",
                "folder": "notes",
                "recency_weighted": true
            }),
        )
        .await["hits"]
        .as_array()
        .unwrap()
        .clone();
    assert!(
        solo_hits.is_empty(),
        "independent agent search must not read company notes: {solo_hits:?}"
    );

    server.stop().await;
}

#[tokio::test]
async fn memory_search_mcp_enforces_recall_validation_team_scope_and_independent_isolation() {
    let mut started = None;
    let server = TestServer::start_with(|config| {
        started = Some(HoldingAdapter::install(config));
        config.engine.max_runs = 8;
    })
    .await;
    let mut started = started.unwrap();
    let mut client = server.client().await;

    let company_id = client
        .ok("companies.create", json!({"name": "Scoped Recall Co"}))
        .await["company"]["id"]
        .as_str()
        .unwrap()
        .to_owned();

    // Create a team with one member, an outsider, and an independent agent.
    let team_id = client
        .ok(
            "teams.create",
            json!({"company_id": company_id, "name": "Secret", "place": {"at": "top"}}),
        )
        .await["team"]["id"]
        .as_str()
        .unwrap()
        .to_owned();

    let insider = client
        .ok(
            "agents.create",
            json!({
                "company_id": company_id,
                "name": "Insider",
                "title": "Engineer",
                "adapter": "claude_code"
            }),
        )
        .await["agent"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    client
        .ok(
            "agents.update",
            json!({
                "company_id": company_id,
                "agent_id": insider,
                "team_id": team_id
            }),
        )
        .await;
    let outsider = client
        .ok(
            "agents.create",
            json!({
                "company_id": company_id,
                "name": "Outsider",
                "title": "Engineer",
                "adapter": "claude_code"
            }),
        )
        .await["agent"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let independent = client
        .ok(
            "agents.create",
            json!({
                "company_id": company_id,
                "name": "Solo",
                "title": "Assistant",
                "adapter": "claude_code",
                "independent": true
            }),
        )
        .await["agent"]["id"]
        .as_str()
        .unwrap()
        .to_owned();

    let now = now_ms();
    let recent_iso = zerohead_memory::format_utc_iso(now - 3_600_000);
    client
        .ok(
            "memory.write",
            json!({
                "company_id": company_id,
                "path": format!("teams/{team_id}/secret.md"),
                "content": "# Secret\n\nZephyr confidential launch plan.\n",
                "message": "team page"
            }),
        )
        .await;
    client
        .ok(
            "memory.write",
            json!({
                "company_id": company_id,
                "path": "notes/2025-12-19-zephyr.md",
                "content": format!(
                    "---\ncaptured_at: {recent_iso}\nsource: manual\npeople:\n  - people/maya.md\ntags: []\ndisambiguation_pending: false\n---\n\n# Zephyr note\n\nZephyr launch check-in with Maya.\n"
                ),
                "message": "note page"
            }),
        )
        .await;
    client
        .ok(
            "memory.write",
            json!({
                "company_id": company_id,
                "path": "people/maya.md",
                "content": "---\nname: Maya\naliases: []\nemail: maya@example.com\nphone: \"\"\nrole: Lead\nhandles: {}\n---\n\n# Maya\n\nLeads Zephyr.\n",
                "message": "person page"
            }),
        )
        .await;

    // Wake each agent so we obtain live MCP tokens.
    let mut tokens = std::collections::HashMap::new();
    let mut mcp_url = String::new();
    for (label, agent_id) in [
        ("insider", &insider),
        ("outsider", &outsider),
        ("independent", &independent),
    ] {
        client
            .ok(
                "agents.run_now",
                json!({
                    "company_id": company_id,
                    "agent_id": agent_id
                }),
            )
            .await;
        let run = next_run(&mut started).await;
        let mcp = run.mcp.expect("run has mcp credentials");
        mcp_url = mcp.url;
        tokens.insert(label, mcp.token);
    }

    // Outsider querying folder = "teams" with recency_weighted = true must NOT see secret team page.
    let outsider_teams: Value = serde_json::from_str(
        &mcp_call(
            &mcp_url,
            &tokens["outsider"],
            "memory_search",
            json!({"query": "zephyr", "folder": "teams", "recency_weighted": true}),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert_eq!(outsider_teams["hits"], json!([]));

    // Insider querying folder = "teams" DOES see its own team page.
    let insider_teams: Value = serde_json::from_str(
        &mcp_call(
            &mcp_url,
            &tokens["insider"],
            "memory_search",
            json!({"query": "zephyr", "folder": "teams", "recency_weighted": true}),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert_eq!(insider_teams["hits"].as_array().unwrap().len(), 1);
    assert_eq!(
        insider_teams["hits"][0]["path"],
        format!("teams/{team_id}/secret.md")
    );

    // Company agent querying folder = "notes" with person_slug gets enriched hit.
    let insider_notes: Value = serde_json::from_str(
        &mcp_call(
            &mcp_url,
            &tokens["insider"],
            "memory_search",
            json!({"query": "zephyr", "folder": "notes", "recency_weighted": true, "person_slug": "maya"}),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert_eq!(insider_notes["hits"].as_array().unwrap().len(), 1);
    assert_eq!(
        insider_notes["hits"][0]["path"],
        "notes/2025-12-19-zephyr.md"
    );
    assert!(insider_notes["hits"][0]["captured_at"].as_i64().is_some());
    assert_eq!(
        insider_notes["hits"][0]["people"],
        json!(["people/maya.md"])
    );

    // Independent agent must NOT see company notes/ or people/.
    let solo_notes: Value = serde_json::from_str(
        &mcp_call(
            &mcp_url,
            &tokens["independent"],
            "memory_search",
            json!({"query": "zephyr", "folder": "notes", "recency_weighted": true, "person_slug": "maya"}),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert_eq!(solo_notes["hits"], json!([]));

    // Invalid folder or person_slug rejected cleanly via MCP.
    assert!(
        mcp_call(
            &mcp_url,
            &tokens["insider"],
            "memory_search",
            json!({"query": "zephyr", "folder": "../etc"}),
        )
        .await
        .is_err()
    );
    assert!(
        mcp_call(
            &mcp_url,
            &tokens["insider"],
            "memory_search",
            json!({"query": "zephyr", "person_slug": "../maya"}),
        )
        .await
        .is_err()
    );

    server.stop().await;
}
