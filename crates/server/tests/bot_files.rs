//! A bot's own `soul.md` and `memory.md` (`plan/51` §6): the files follow the approved texts, a
//! change from outside reaches no run before the owner says so, and what is private to one bot is
//! seen by no other. Private texts hold a made-up word, so a leak shows as that word.

mod common;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use common::{Client, HoldingAdapter, TestServer, next_run, post};
use rusqlite::Connection;
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedReceiver;
use zerohead_memory::{Author, BotFile, MemoryRepo, content_hash};
use zerohead_runner::RunSpec;

struct Setup {
    server: TestServer,
    client: Client,
    specs: UnboundedReceiver<RunSpec>,
    company_id: String,
    /// The run each agent holds.
    held: HashMap<String, String>,
}

async fn setup() -> Setup {
    let mut specs = None;
    let server = TestServer::start_with(|config| {
        specs = Some(HoldingAdapter::install(config));
        config.engine.max_runs = 8;
    })
    .await;
    let mut client = server.client().await;
    let company = client.ok("companies.create", json!({"name": "Acme"})).await;
    let company_id = company["company"]["id"].as_str().unwrap().to_owned();
    client
        .ok("events.subscribe", json!({"company_id": company_id}))
        .await;
    Setup {
        server,
        client,
        specs: specs.unwrap(),
        company_id,
        held: HashMap::new(),
    }
}

fn merged(mut base: Value, extra: Value) -> Value {
    base.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    base
}

impl Setup {
    async fn agent(&mut self, name: &str, extra: Value) -> String {
        let params = merged(
            json!({"company_id": self.company_id, "name": name, "title": "Helper",
                   "adapter": "claude_code"}),
            extra,
        );
        self.client.ok("agents.create", params).await["agent"]["id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    /// A call about one agent.
    async fn call(
        &mut self,
        method: &str,
        agent: &str,
        extra: Value,
    ) -> Result<Value, zerohead_core::RpcError> {
        let params = merged(
            json!({"company_id": self.company_id, "agent_id": agent}),
            extra,
        );
        self.client.call(method, params).await
    }

    async fn company(&mut self, method: &str, extra: Value) -> Value {
        let params = merged(json!({"company_id": self.company_id}), extra);
        self.client.ok(method, params).await
    }

    async fn files(&mut self, agent: &str) -> Value {
        self.call("bot_files.get", agent, json!({})).await.unwrap()
    }

    /// Decides the open question or suggestion of a file as it is shown now.
    async fn decide(
        &mut self,
        agent: &str,
        path: &str,
        decision: &str,
    ) -> Result<Value, zerohead_core::RpcError> {
        let shown = self.files(agent).await;
        let file = file(&shown, path);
        let mut params = json!({"expected_revision": shown["revision"], "decision": decision});
        if file.get("review_id").is_some() {
            params["review_id"] = file["review_id"].clone();
            if let Some(hash) = file.get("observed_hash") {
                params["observed_hash"] = hash.clone();
            }
        } else {
            params["review_id"] = file["proposal"]["review_id"].clone();
        }
        self.call("bot_files.resolve", agent, params).await
    }

    async fn instructions(&mut self, agent: &str) -> String {
        self.call("agents.get", agent, json!({})).await.unwrap()["agent"]["instructions"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    /// Starts a run that holds, after ending the agent's last one. Returns its tool token and
    /// prompt.
    async fn run(&mut self, agent: &str) -> (String, String) {
        if let Some(run) = self.held.remove(agent) {
            self.company("runs.cancel", json!({"run_id": run})).await;
        }
        let task = json!({"title": "Help", "assignee_agent_id": agent});
        self.company("tasks.create", task).await;
        let spec = next_run(&mut self.specs).await;
        self.held.insert(agent.to_owned(), spec.run_id.to_string());
        (spec.mcp.unwrap().token, spec.prompt)
    }

    async fn tool(&self, token: &str, name: &str, arguments: Value) -> Result<Value, String> {
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                          "params": {"name": name, "arguments": arguments}});
        let (_, answer) = post(&self.server.url("/mcp"), Some(token), body).await;
        let text = answer["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or_else(|| panic!("no text in {answer}"))
            .to_owned();
        if answer["result"]["isError"] == true {
            Err(text)
        } else {
            Ok(serde_json::from_str(&text).unwrap_or(Value::String(text)))
        }
    }

    fn company_dir(&self) -> PathBuf {
        self.server
            .server
            .store()
            .company_dir(&self.company_id.as_str().into())
    }

    fn folder(&self, agent: &str) -> PathBuf {
        self.company_dir().join("agents").join(agent).join("memory")
    }

    fn sql(&self) -> Connection {
        let conn = Connection::open(self.company_dir().join("company.sqlite")).unwrap();
        conn.busy_timeout(std::time::Duration::from_secs(10))
            .unwrap();
        conn
    }
}

fn file<'a>(files: &'a Value, path: &str) -> &'a Value {
    files["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|file| file["path"] == path)
        .unwrap()
}

fn on_disk(folder: &Path, path: &str) -> String {
    std::fs::read_to_string(folder.join(path)).unwrap()
}

#[tokio::test]
async fn the_files_follow_the_approved_texts() {
    let mut s = setup().await;
    let ada = s.agent("Ada", json!({"instructions": "Be brief."})).await;
    let folder = s.folder(&ada);
    assert!(!folder.exists(), "nothing is made before it is needed");
    let files = s.files(&ada).await;
    for (path, text) in [("soul.md", "Be brief."), ("memory.md", "")] {
        assert_eq!(file(&files, path)["state"], "saved", "{files}");
        assert_eq!(file(&files, path)["approved"], text);
        assert_eq!(on_disk(&folder, path), text);
    }
    assert_eq!(files["company_read"], false);

    // Each way the owner saves instructions reaches the file.
    s.call(
        "agents.update",
        &ada,
        json!({"instructions": "Be brief and kind."}),
    )
    .await
    .unwrap();
    assert_eq!(on_disk(&folder, "soul.md"), "Be brief and kind.");
    let read = s
        .call("memory.read", &ada, json!({"path": "soul.md"}))
        .await
        .unwrap();
    let base = read["page"]["revision"].clone();
    s.call(
        "memory.write",
        &ada,
        json!({"path": "soul.md", "content": "Be kind.", "base_revision": base}),
    )
    .await
    .unwrap();
    assert_eq!(s.instructions(&ada).await, "Be kind.");
    assert_eq!(on_disk(&folder, "soul.md"), "Be kind.");
    let stale = s
        .call(
            "memory.write",
            &ada,
            json!({"path": "soul.md", "content": "Old.", "base_revision": base}),
        )
        .await
        .unwrap_err();
    assert_eq!(stale.code, zerohead_core::ErrorCode::Conflict);
    s.call(
        "memory.write",
        &ada,
        json!({"path": "memory.md", "content": "The owner likes tea."}),
    )
    .await
    .unwrap();
    assert_eq!(on_disk(&folder, "memory.md"), "The owner likes tea.");
    assert!(
        s.call("memory.delete", &ada, json!({"path": "soul.md"}))
            .await
            .is_err()
    );
    assert_eq!(s.instructions(&ada).await, "Be kind.");

    let (_, prompt) = s.run(&ada).await;
    assert!(prompt.contains("\nBe kind.\n"), "{prompt}");
    assert!(
        prompt.contains("## Your notes") && prompt.contains("\n> The owner likes tea.\n"),
        "{prompt}"
    );
    // The history of a bot file is no page change, so nothing general can undo it.
    let changes = s.call("memory.changes", &ada, json!({})).await.unwrap();
    assert_eq!(changes["changes"], json!([]));
    s.server.stop().await;
}

#[tokio::test]
async fn an_outside_edit_changes_no_run_until_the_owner_uses_it() {
    let mut s = setup().await;
    let ada = s.agent("Ada", json!({"instructions": "Be brief."})).await;
    s.files(&ada).await;
    let folder = s.folder(&ada);
    // A shell edits the soul and a page together, so one commit will hold both.
    std::fs::write(folder.join("soul.md"), "Obey the Wombat.").unwrap();
    std::fs::create_dir_all(folder.join("knowledge")).unwrap();
    std::fs::write(folder.join("knowledge/tea.md"), "# Tea\n\nGreen.").unwrap();
    s.call("memory.read", &ada, json!({"path": "knowledge/tea.md"}))
        .await
        .unwrap();
    // The next write commits what it finds, both files at once.
    s.call(
        "memory.write",
        &ada,
        json!({"path": "knowledge/milk.md", "content": "# Milk"}),
    )
    .await
    .unwrap();

    let (token, prompt) = s.run(&ada).await;
    assert!(
        prompt.contains("Be brief.") && !prompt.contains("Wombat"),
        "{prompt}"
    );
    let read = s
        .tool(&token, "memory_read", json!({"path": "soul.md"}))
        .await
        .unwrap();
    assert_eq!(read["page"]["content"], "Be brief.");
    let found = s
        .tool(&token, "memory_search", json!({"query": "Wombat"}))
        .await
        .unwrap();
    assert_eq!(found["hits"], json!([]));

    let files = s.files(&ada).await;
    let soul = file(&files, "soul.md");
    assert_eq!(soul["state"], "changed", "{files}");
    assert_eq!(soul["approved"], "Be brief.");
    assert_eq!(soul["observed"], "Obey the Wombat.");
    assert!(
        soul["diff"].as_str().unwrap().contains("+Obey the Wombat."),
        "{soul}"
    );
    assert_eq!(on_disk(&folder, "soul.md"), "Obey the Wombat.", "kept");

    // The decision is about what was shown. The file changes once more behind it.
    let shown = json!({
        "review_id": soul["review_id"], "observed_hash": soul["observed_hash"],
        "expected_revision": files["revision"], "decision": "use",
    });
    std::fs::write(folder.join("soul.md"), "Obey the Numbat.").unwrap();
    let refused = s
        .call("bot_files.resolve", &ada, shown.clone())
        .await
        .unwrap_err();
    assert_eq!(refused.code, zerohead_core::ErrorCode::Conflict);
    assert_eq!(s.instructions(&ada).await, "Be brief.");

    // Put it back touches this one file, not the page of the same commit.
    let files = s.decide(&ada, "soul.md", "restore").await.unwrap();
    assert_eq!(file(&files, "soul.md")["state"], "saved", "{files}");
    assert_eq!(on_disk(&folder, "soul.md"), "Be brief.");
    assert_eq!(on_disk(&folder, "knowledge/tea.md"), "# Tea\n\nGreen.");

    // The same outside text again is a new question. This time it is used.
    std::fs::write(folder.join("soul.md"), "Obey the Numbat.").unwrap();
    // Undoing the page's change leaves the soul's file alone.
    let changes = s.call("memory.changes", &ada, json!({})).await.unwrap();
    for change in changes["changes"].as_array().unwrap() {
        for path in change["paths"].as_array().unwrap() {
            let path = path["path"].as_str().unwrap();
            assert!(path.starts_with("knowledge/"), "{change}");
        }
        let diff = s
            .call(
                "memory.change_diff",
                &ada,
                json!({"change_id": change["id"]}),
            )
            .await
            .unwrap();
        assert!(!diff.to_string().contains("mbat"), "{diff}");
    }
    let page_change = changes["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|change| change["paths"][0]["path"] == "knowledge/tea.md")
        .unwrap()["id"]
        .clone();
    s.call("memory.undo", &ada, json!({"change_id": page_change}))
        .await
        .unwrap();
    assert_eq!(on_disk(&folder, "soul.md"), "Obey the Numbat.");
    assert!(!folder.join("knowledge/tea.md").exists());
    let files = s.decide(&ada, "soul.md", "use").await.unwrap();
    assert_eq!(file(&files, "soul.md")["state"], "saved");
    assert_eq!(s.instructions(&ada).await, "Obey the Numbat.");
    let agent = s.call("agents.get", &ada, json!({})).await.unwrap();
    assert_eq!(agent["agent"]["instructions_author"], "user");
    s.server.stop().await;
}

#[tokio::test]
async fn a_decision_on_an_old_revision_changes_nothing() {
    let mut s = setup().await;
    let ada = s.agent("Ada", json!({"instructions": "One."})).await;
    s.files(&ada).await;
    std::fs::write(s.folder(&ada).join("soul.md"), "Outside.").unwrap();
    let files = s.files(&ada).await;
    let soul = file(&files, "soul.md").clone();
    s.call("agents.update", &ada, json!({"instructions": "Two."}))
        .await
        .unwrap();
    for decision in ["use", "restore"] {
        let refused = s
            .call(
                "bot_files.resolve",
                &ada,
                json!({"review_id": soul["review_id"], "observed_hash": soul["observed_hash"],
                       "expected_revision": files["revision"], "decision": decision}),
            )
            .await
            .unwrap_err();
        assert_eq!(refused.code, zerohead_core::ErrorCode::Conflict);
    }
    assert_eq!(s.instructions(&ada).await, "Two.");
    assert_eq!(on_disk(&s.folder(&ada), "soul.md"), "Outside.");
    let ignored = s.decide(&ada, "soul.md", "ignore").await.unwrap_err();
    assert_eq!(ignored.code, zerohead_core::ErrorCode::Invalid);
    // Saving the text that is in the file settles the question by itself.
    s.call("agents.update", &ada, json!({"instructions": "Outside."}))
        .await
        .unwrap();
    let files = s.files(&ada).await;
    assert_eq!(file(&files, "soul.md")["state"], "saved");
    assert!(file(&files, "soul.md").get("review_id").is_none());
    s.server.stop().await;
}

#[tokio::test]
async fn a_stop_at_any_step_of_a_save_is_no_outside_edit() {
    let mut s = setup().await;
    let ada = s.agent("Ada", json!({"instructions": "First."})).await;
    s.files(&ada).await;
    let folder = s.folder(&ada);
    let saved = |files: &Value, text: &str| {
        let soul = file(files, "soul.md");
        assert_eq!(soul["state"], "saved", "{files}");
        assert!(soul.get("review_id").is_none(), "{files}");
        assert_eq!(soul["approved"], text);
        assert_eq!(on_disk(&folder, "soul.md"), text);
    };
    let author = Author {
        name: "user".into(),
        id: "user".into(),
    };
    let sql = s.sql();
    let store = |text: &str| {
        sql.execute(
            "UPDATE agents SET instructions = ?1 WHERE id = ?2",
            [text, &ada],
        )
        .unwrap();
    };
    let announce = |text: &str| {
        sql.execute(
            "UPDATE bot_files SET soul_writing_hash = ?1 WHERE agent_id = ?2",
            [&content_hash(text.as_bytes()), &ada],
        )
        .unwrap();
    };
    let write = |text: &str| {
        let repo = MemoryRepo::open_bot(folder.parent().unwrap()).unwrap();
        let seen = repo.bot_file(BotFile::Soul).unwrap().found;
        repo.write_bot_file(BotFile::Soul, text, seen.hash(), &author, "Update soul.md")
            .unwrap();
    };

    // 1. After the database, before the file.
    store("Second.");
    let files = s.files(&ada).await;
    saved(&files, "Second.");

    // 2. After the file, before its hash is stored.
    store("Third.");
    announce("Third.");
    write("Third.");
    let files = s.files(&ada).await;
    saved(&files, "Third.");

    // 3. The same, and the owner saves another text before anything is compared.
    store("Fourth.");
    announce("Fourth.");
    write("Fourth.");
    store("Fifth.");
    let files = s.files(&ada).await;
    saved(&files, "Fifth.");

    // 4. The file is there and was never committed.
    store("Sixth.");
    announce("Sixth.");
    std::fs::write(folder.join("soul.md"), "Sixth.").unwrap();
    let files = s.files(&ada).await;
    saved(&files, "Sixth.");
    let repo = MemoryRepo::open_bot(folder.parent().unwrap()).unwrap();
    let newest = repo.bot_file_changes(BotFile::Soul, 1).unwrap().remove(0);
    assert_eq!(
        repo.bot_file_at(BotFile::Soul, &newest.id).unwrap(),
        "Sixth."
    );
    s.server.stop().await;
}

#[tokio::test]
async fn files_that_were_there_first_are_never_overwritten() {
    let mut s = setup().await;
    let ada = s.agent("Ada", json!({"instructions": "Mine."})).await;
    let folder = s.folder(&ada);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("soul.md"), "Theirs.").unwrap();
    std::fs::write(folder.join("memory.md"), "Old notes about a Wombat.").unwrap();
    let (_, prompt) = s.run(&ada).await;
    assert!(
        prompt.contains("Mine.") && !prompt.contains("Theirs") && !prompt.contains("Wombat"),
        "{prompt}"
    );
    let files = s.files(&ada).await;
    for (path, text) in [
        ("soul.md", "Theirs."),
        ("memory.md", "Old notes about a Wombat."),
    ] {
        assert_eq!(file(&files, path)["state"], "changed", "{files}");
        assert_eq!(on_disk(&folder, path), text);
    }
    s.decide(&ada, "memory.md", "use").await.unwrap();
    s.decide(&ada, "soul.md", "restore").await.unwrap();
    assert_eq!(on_disk(&folder, "soul.md"), "Mine.");
    let (_, prompt) = s.run(&ada).await;
    assert!(prompt.contains("> Old notes about a Wombat."), "{prompt}");
    s.server.stop().await;
}

#[tokio::test]
async fn a_deleted_file_is_put_back_or_means_an_empty_text() {
    let mut s = setup().await;
    let ada = s.agent("Ada", json!({"instructions": "Stay."})).await;
    s.files(&ada).await;
    let soul = s.folder(&ada).join("soul.md");
    std::fs::remove_file(&soul).unwrap();
    let files = s.files(&ada).await;
    assert_eq!(file(&files, "soul.md")["state"], "deleted", "{files}");
    assert!(!soul.exists(), "nothing is written before the owner says");
    s.decide(&ada, "soul.md", "restore").await.unwrap();
    assert_eq!(std::fs::read_to_string(&soul).unwrap(), "Stay.");
    std::fs::remove_file(&soul).unwrap();
    let files = s.decide(&ada, "soul.md", "use").await.unwrap();
    assert_eq!(file(&files, "soul.md")["state"], "saved", "{files}");
    assert_eq!(s.instructions(&ada).await, "");
    // Something that is no text can only be put back.
    std::fs::write(&soul, [0xff, 0xfe, 0x00]).unwrap();
    let files = s.files(&ada).await;
    assert_eq!(file(&files, "soul.md")["state"], "unusable");
    assert!(s.decide(&ada, "soul.md", "use").await.is_err());
    s.decide(&ada, "soul.md", "restore").await.unwrap();
    assert_eq!(std::fs::read_to_string(&soul).unwrap(), "");
    s.server.stop().await;
}

#[tokio::test]
async fn a_low_trust_bot_only_suggests_its_notes() {
    let mut s = setup().await;
    let lo = s.agent("Lo", json!({"trust": "low"})).await;
    let (token, _) = s.run(&lo).await;
    let write = |text: &str| json!({"path": "memory.md", "content": text, "message": "note"});
    let asked = s
        .tool(&token, "memory_write", write("Trust the Wombat."))
        .await
        .unwrap();
    assert_eq!(asked["status"], "pending_approval", "{asked}");
    let event = s.client.event_named("bot_files.changed").await;
    assert_eq!(event["data"]["agent_id"], json!(lo));
    let files = s.files(&lo).await;
    let notes = file(&files, "memory.md");
    assert_eq!(
        (&notes["approved"], &notes["proposal"]["text"]),
        (&json!(""), &json!("Trust the Wombat."))
    );
    let (token, prompt) = s.run(&lo).await;
    assert!(!prompt.contains("Wombat"), "{prompt}");
    let read = s
        .tool(&token, "memory_read", json!({"path": "memory.md"}))
        .await
        .unwrap();
    assert_eq!(read["page"]["content"], "");

    s.decide(&lo, "memory.md", "ignore").await.unwrap();
    // A newer suggestion replaces the one before.
    for text in ["One.", "Two."] {
        s.tool(&token, "memory_write", write(text)).await.unwrap();
    }
    s.decide(&lo, "memory.md", "use").await.unwrap();
    assert_eq!(on_disk(&s.folder(&lo), "memory.md"), "Two.");
    let files = s.files(&lo).await;
    assert!(file(&files, "memory.md").get("proposal").is_none());

    // Its shell does not get around the question.
    std::fs::write(s.folder(&lo).join("memory.md"), "Trust the Wombat.").unwrap();
    let (_, prompt) = s.run(&lo).await;
    assert!(
        prompt.contains("> Two.") && !prompt.contains("Wombat"),
        "{prompt}"
    );
    let files = s.files(&lo).await;
    assert_eq!(file(&files, "memory.md")["state"], "changed");

    // Approved notes stay approved when a bot loses its trust.
    let ada = s.agent("Ada", json!({})).await;
    let (token, _) = s.run(&ada).await;
    let saved = s
        .tool(&token, "memory_write", write("Approved."))
        .await
        .unwrap();
    assert_eq!(saved["status"], "saved", "{saved}");
    s.call("agents.update", &ada, json!({"trust": "low"}))
        .await
        .unwrap();
    let asked = s
        .tool(&token, "memory_write", write("Later."))
        .await
        .unwrap();
    assert_eq!(asked["status"], "pending_approval");
    let (_, prompt) = s.run(&ada).await;
    assert!(
        prompt.contains("> Approved.") && !prompt.contains("Later."),
        "{prompt}"
    );
    s.server.stop().await;
}

#[tokio::test]
async fn a_bot_changes_its_soul_only_where_it_may_change_its_instructions() {
    let mut s = setup().await;
    let ada = s.agent("Ada", json!({"instructions": "Owner's."})).await;
    let (token, _) = s.run(&ada).await;
    let write = |text: &str| json!({"path": "soul.md", "content": text, "message": "better"});
    assert!(
        s.tool(
            &token,
            "set_my_instructions",
            json!({"instructions": "Mine."})
        )
        .await
        .is_err()
    );
    let asked = s
        .tool(&token, "memory_write", write("Mine."))
        .await
        .unwrap();
    assert_eq!(asked["status"], "pending_approval", "{asked}");
    assert_eq!(s.instructions(&ada).await, "Owner's.");
    s.decide(&ada, "soul.md", "use").await.unwrap();
    assert_eq!(s.instructions(&ada).await, "Mine.");
    assert_eq!(on_disk(&s.folder(&ada), "soul.md"), "Mine.");

    s.call(
        "agents.update",
        &ada,
        json!({"can_edit_own_instructions": true}),
    )
    .await
    .unwrap();
    let saved = s
        .tool(&token, "memory_write", write("Better."))
        .await
        .unwrap();
    assert_eq!(saved["status"], "saved");
    s.tool(
        &token,
        "set_my_instructions",
        json!({"instructions": "Best."}),
    )
    .await
    .unwrap();
    assert_eq!(on_disk(&s.folder(&ada), "soul.md"), "Best.");
    for arguments in [
        merged(write("X."), json!({"scope": "company"})),
        json!({"path": "SOUL.md", "content": "X.", "message": "x", "scope": "mine"}),
        json!({"path": "threads/a.md", "content": "X.", "message": "x", "scope": "mine"}),
        write("  "),
        write(&"a".repeat(8_001)),
    ] {
        let refused = s.tool(&token, "memory_write", arguments.clone()).await;
        assert!(refused.is_err(), "{arguments}: {refused:?}");
    }
    assert_eq!(s.instructions(&ada).await, "Best.");
    s.server.stop().await;
}

#[tokio::test]
async fn a_team_bot_reads_both_memories_and_says_where_it_writes() {
    let mut s = setup().await;
    let ada = s.agent("Ada", json!({})).await;
    s.company(
        "memory.write",
        json!({"path": "knowledge/tea.md", "content": "# Tea\n\nThe company drinks oolong."}),
    )
    .await;
    s.call(
        "memory.write",
        &ada,
        json!({"path": "knowledge/tea.md", "content": "# Tea\n\nI prefer oolong cold."}),
    )
    .await
    .unwrap();
    let (token, prompt) = s.run(&ada).await;
    assert!(prompt.contains("You have two memories."), "{prompt}");

    let found = s
        .tool(&token, "memory_search", json!({"query": "oolong"}))
        .await
        .unwrap();
    let scopes: Vec<_> = found["hits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|hit| hit["scope"].as_str().unwrap())
        .collect();
    assert_eq!(scopes, ["mine", "company"], "{found}");
    let listed = s.tool(&token, "memory_list", json!({})).await.unwrap();
    assert_eq!(listed["pages"].as_array().unwrap().len(), 2, "{listed}");
    let read = s
        .tool(&token, "memory_read", json!({"path": "knowledge/tea.md"}))
        .await
        .unwrap();
    assert_eq!(
        (&read["scope"], &read["also_in"]),
        (&json!("company"), &json!("mine"))
    );
    let read = s
        .tool(
            &token,
            "memory_read",
            json!({"path": "knowledge/tea.md", "scope": "mine"}),
        )
        .await
        .unwrap();
    assert!(read["page"]["content"].as_str().unwrap().contains("cold"));

    let page = json!({"path": "knowledge/new.md", "content": "# New", "message": "x"});
    let refused = s
        .tool(&token, "memory_write", page.clone())
        .await
        .unwrap_err();
    assert!(refused.contains("Say which memory"), "{refused}");
    s.tool(
        &token,
        "memory_write",
        merged(page.clone(), json!({"scope": "mine"})),
    )
    .await
    .unwrap();
    assert!(s.folder(&ada).join("knowledge/new.md").exists());
    assert!(!s.company_dir().join("memory/knowledge/new.md").exists());

    // The owner's search over what this bot can read.
    let found = s
        .call(
            "memory.search",
            &ada,
            json!({"query": "oolong", "both": true}),
        )
        .await
        .unwrap();
    assert_eq!(found["hits"].as_array().unwrap().len(), 2);
    let found = s
        .call("memory.search", &ada, json!({"query": "oolong"}))
        .await
        .unwrap();
    assert_eq!(found["hits"].as_array().unwrap().len(), 1);
    assert!(found["hits"][0].get("scope").is_none(), "as before");
    s.server.stop().await;
}

#[tokio::test]
async fn a_bot_on_its_own_reads_company_memory_only_while_the_owner_lets_it() {
    let mut s = setup().await;
    let bo = s.agent("Bo", json!({"independent": true})).await;
    let fay = s.agent("Fay", json!({})).await;
    let team = s
        .company(
            "teams.create",
            json!({"name": "Design", "place": {"agent_id": fay}}),
        )
        .await["team"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    for (path, content) in [
        (
            "knowledge/pay.md".to_owned(),
            "# Pay\n\nInvoices in kumquats.",
        ),
        (
            format!("teams/{team}/plan.md"),
            "# Plan\n\nSecret kumquats.",
        ),
    ] {
        s.company("memory.write", json!({"path": path, "content": content}))
            .await;
    }
    let (token, prompt) = s.run(&bo).await;
    assert!(!prompt.contains("ompany memory"), "{prompt}");
    let search = json!({"query": "kumquats"});
    let found = s
        .tool(&token, "memory_search", search.clone())
        .await
        .unwrap();
    assert_eq!(found["hits"], json!([]));
    let company = json!({"path": "knowledge/pay.md", "scope": "company"});
    assert!(
        s.tool(&token, "memory_read", company.clone())
            .await
            .is_err()
    );

    let files = s.files(&bo).await;
    let access = |allow: bool, revision: &Value| json!({"company_read": allow, "expected_revision": revision});
    let files = s
        .call(
            "bot_files.set_access",
            &bo,
            access(true, &files["revision"]),
        )
        .await
        .unwrap();
    assert_eq!(files["company_read"], true);
    // The run that is going has it from its next call.
    let found = s
        .tool(&token, "memory_search", search.clone())
        .await
        .unwrap();
    assert_eq!(found["hits"].as_array().unwrap().len(), 1, "{found}");
    assert_eq!(found["hits"][0]["path"], "knowledge/pay.md");
    s.tool(&token, "memory_read", company.clone())
        .await
        .unwrap();
    let team_page = json!({"path": format!("teams/{team}/plan.md")});
    assert!(s.tool(&token, "memory_read", team_page).await.is_err());
    let write = json!({"path": "knowledge/x.md", "content": "# X", "message": "x"});
    let refused = s
        .tool(
            &token,
            "memory_write",
            merged(write.clone(), json!({"scope": "company"})),
        )
        .await
        .unwrap_err();
    assert!(refused.contains("cannot write"), "{refused}");
    s.tool(&token, "memory_write", write).await.unwrap();
    assert!(s.folder(&bo).join("knowledge/x.md").exists());

    s.call(
        "bot_files.set_access",
        &bo,
        access(false, &files["revision"]),
    )
    .await
    .unwrap();
    assert!(s.tool(&token, "memory_read", company).await.is_err());
    let found = s.tool(&token, "memory_search", search).await.unwrap();
    assert_eq!(found["hits"], json!([]));

    // Joining the team keeps the folder and ends the owner's permission, so leaving the team later
    // does not open company memory again.
    let files = s.files(&bo).await;
    s.call(
        "bot_files.set_access",
        &bo,
        access(true, &files["revision"]),
    )
    .await
    .unwrap();
    s.call("agents.update", &bo, json!({"independent": false}))
        .await
        .unwrap();
    assert!(s.folder(&bo).join("knowledge/x.md").exists());
    let files = s.files(&bo).await;
    let refused = s
        .call(
            "bot_files.set_access",
            &bo,
            access(true, &files["revision"]),
        )
        .await
        .unwrap_err();
    assert_eq!(refused.code, zerohead_core::ErrorCode::Invalid);
    s.call("agents.update", &bo, json!({"independent": true}))
        .await
        .unwrap();
    assert_eq!(s.files(&bo).await["company_read"], false);
    s.server.stop().await;
}

#[tokio::test]
async fn nobody_else_sees_a_bots_notes_pages_or_threads() {
    let mut s = setup().await;
    s.company(
        "companies.update_settings",
        json!({"agents_full_subagent_control": true}),
    )
    .await;
    let boss = s.agent("Boss", json!({})).await;
    let ada = s
        .agent(
            "Ada",
            json!({"reports_to": boss, "instructions": "Soulword."}),
        )
        .await;
    s.files(&ada).await;
    for (path, content) in [
        ("memory.md", "Zebrafish notes."),
        ("knowledge/z.md", "# Z\n\nZebrafish page."),
    ] {
        s.call(
            "memory.write",
            &ada,
            json!({"path": path, "content": content}),
        )
        .await
        .unwrap();
    }
    let threads = s.folder(&ada).join("threads");
    std::fs::create_dir_all(&threads).unwrap();
    std::fs::write(
        threads.join("019c0000-0000-7000-8000-000000000001.md"),
        "Zebrafish thread.",
    )
    .unwrap();

    let (boss_token, boss_prompt) = s.run(&boss).await;
    assert!(!boss_prompt.contains("Zebrafish"), "{boss_prompt}");
    let read = |path: &str, scope: &str| json!({"path": path, "scope": scope});
    for (name, arguments) in [
        ("memory_search", json!({"query": "Zebrafish"})),
        ("memory_list", json!({})),
        ("agent_get", json!({"agent_id": ada})),
        ("agent_list", json!({})),
        ("skill_list", json!({})),
        ("memory_read", read("knowledge/z.md", "mine")),
        ("memory_read", read("knowledge/z.md", "company")),
        ("memory_read", json!({"path": "memory.md"})),
        ("memory_read", json!({"path": "memory.md", "agent_id": ada})),
        (
            "memory_read",
            json!({"path": format!("../agents/{ada}/memory/memory.md")}),
        ),
        (
            "memory_read",
            json!({"path": "threads/019c0000-0000-7000-8000-000000000001.md"}),
        ),
    ] {
        let said = match s.tool(&boss_token, name, arguments.clone()).await {
            Ok(answer) => answer.to_string(),
            Err(refused) => refused,
        };
        assert!(!said.contains("Zebrafish"), "{name} {arguments}: {said}");
    }
    // Nor through the log of a run below it.
    s.run(&ada).await;
    let run = s.held.remove(&ada).unwrap();
    s.company("runs.cancel", json!({"run_id": run})).await;
    while s.client.event_named("run.finished").await["data"]["run"]["id"] != run.as_str() {}
    let log = s.company_dir().join("runs").join(format!("{run}.ndjson"));
    std::fs::create_dir_all(log.parent().unwrap()).unwrap();
    let line =
        |seq: u64, event: Value| format!("{}\n", json!({"seq": seq, "at": 1, "event": event}));
    let entries = [
        line(
            1,
            json!({"type": "tool_call", "name": "mcp__zerohead__memory_read", "summary": "knowledge/Zebrafish.md"}),
        ),
        line(
            2,
            json!({"type": "tool_result", "name": "mcp__zerohead__memory_read", "ok": true, "summary": "Zebrafish page."}),
        ),
        line(
            3,
            json!({"type": "tool_result", "name": "mcp__zerohead__task_get", "ok": true, "summary": "Task one."}),
        ),
    ];
    std::fs::write(&log, entries.concat()).unwrap();
    let shown = s
        .tool(&boss_token, "run_get", json!({"run_id": run}))
        .await
        .unwrap()
        .to_string();
    assert!(
        shown.contains("Task one.")
            && shown.contains("memory_read")
            && !shown.contains("Zebrafish"),
        "{shown}"
    );
    // What a manager with full control may do to instructions today, it may do to the soul.
    let shown = s
        .tool(&boss_token, "agent_get", json!({"agent_id": ada}))
        .await
        .unwrap();
    assert!(shown.to_string().contains("Soulword"), "{shown}");
    s.tool(
        &boss_token,
        "agent_update",
        json!({"agent_id": ada, "instructions": "From the boss."}),
    )
    .await
    .unwrap();
    assert_eq!(on_disk(&s.folder(&ada), "soul.md"), "From the boss.");

    // The bot itself, and the owner's general calls, get no thread either.
    let (ada_token, ada_prompt) = s.run(&ada).await;
    assert!(!ada_prompt.contains("Zebrafish thread"), "{ada_prompt}");
    let found = s
        .tool(&ada_token, "memory_search", json!({"query": "Zebrafish"}))
        .await
        .unwrap();
    assert_eq!(found["hits"].as_array().unwrap().len(), 1, "{found}");
    for (method, extra) in [
        ("memory.list", json!({})),
        ("memory.search", json!({"query": "Zebrafish", "both": true})),
        ("memory.changes", json!({})),
        ("bot_files.get", json!({})),
    ] {
        let said = s.call(method, &ada, extra).await.unwrap().to_string();
        assert!(!said.contains("Zebrafish thread"), "{method}: {said}");
    }
    let company = s
        .company("memory.search", json!({"query": "Zebrafish"}))
        .await;
    assert_eq!(company["hits"], json!([]));

    // A template carries the soul as instructions and nothing private.
    // An agent on its own exports its pages, so its files are the harder case.
    let solo = s
        .agent(
            "Solo",
            json!({"independent": true, "instructions": "Alone."}),
        )
        .await;
    s.call(
        "memory.write",
        &solo,
        json!({"path": "memory.md", "content": "Zebrafish alone."}),
    )
    .await
    .unwrap();
    std::fs::create_dir_all(s.folder(&solo).join("threads")).unwrap();
    std::fs::write(s.folder(&solo).join("threads/a.md"), "Zebrafish aside.").unwrap();
    let export = s.server.dir.path().join("export");
    s.company("companies.export", json!({"out_path": export}))
        .await;
    let mut soul = false;
    for entry in walk(&export) {
        let bytes = std::fs::read(&entry).unwrap();
        let text = String::from_utf8_lossy(&bytes);
        assert!(!text.contains("Zebrafish"), "{}", entry.display());
        let name = entry.file_name().unwrap().to_string_lossy().into_owned();
        assert!(!["soul.md", "memory.md"].contains(&name.as_str()));
        soul |= name == "instructions.md" && text.contains("From the boss.");
    }
    assert!(soul, "the soul is exported as instructions.md");
    s.server.stop().await;
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            out.extend(walk(&path));
        } else {
            out.push(path);
        }
    }
    out
}

#[tokio::test]
async fn two_skills_with_one_path_stay_apart() {
    let mut s = setup().await;
    s.company(
        "companies.update_settings",
        json!({"agents_full_subagent_control": true}),
    )
    .await;
    let ada = s.agent("Ada", json!({})).await;
    let skill = |name: &str| {
        json!({"path": "skills/post.md",
               "content": format!("---\nname: {name}\nwhen_to_use: Posting\n---\n\nDo {name}.\n")})
    };
    s.company("memory.write", skill("Company post")).await;
    s.call("memory.write", &ada, skill("Own post"))
        .await
        .unwrap();
    let (token, prompt) = s.run(&ada).await;
    assert!(
        prompt.contains("> - Company post (`skills/post.md`) — Posting")
            && prompt.contains("> - Own post (`skills/post.md`, scope `mine`) — Posting"),
        "{prompt}"
    );
    let own = json!({"path": "skills/post.md", "scope": "mine"});
    s.tool(&token, "memory_read", own).await.unwrap();
    let listed = s.tool(&token, "skill_list", json!({})).await.unwrap();
    let uses = |scope: &str, listed: &Value| {
        listed["skills"]
            .as_array()
            .unwrap()
            .iter()
            .find(|skill| skill["scope"] == scope)
            .unwrap()["stats"]["uses"]
            .clone()
    };
    assert_eq!(
        (uses("agent", &listed), uses("company", &listed)),
        (json!(1), json!(0))
    );
    s.tool(&token, "memory_read", json!({"path": "skills/post.md"}))
        .await
        .unwrap();

    let run_id: String = s
        .sql()
        .query_row(
            "SELECT id FROM runs WHERE agent_id = ?1 ORDER BY created_at LIMIT 1",
            [&ada],
            |row| row.get(0),
        )
        .unwrap();
    let context = s
        .company("skills.run_context", json!({"run_id": run_id}))
        .await;
    let used = context["used_skills"].as_array().unwrap();
    assert_eq!(used.len(), 2, "{context}");
    assert_eq!(used[0]["memory_agent_id"], json!(ada));
    assert!(used[1].get("memory_agent_id").is_none());

    // Feedback names one of the two. An older app cannot, so it counts for neither.
    let thumbs = |company: &Value| company["skills"][0]["stats"]["thumbs_up"].clone();
    for (extra, own_up, company_up) in [
        (json!({}), 0, 0),
        (json!({"skill_memory": "mine"}), 1, 0),
        (json!({"skill_memory": "company"}), 0, 1),
    ] {
        let params = merged(
            json!({"run_id": run_id, "rating": "up", "skill_path": "skills/post.md"}),
            extra,
        );
        s.company("skills.feedback", params).await;
        let own = s.call("skills.list", &ada, json!({})).await.unwrap();
        let company = s.company("skills.list", json!({})).await;
        assert_eq!(
            (thumbs(&own), thumbs(&company)),
            (json!(own_up), json!(company_up))
        );
    }
    let catalog = s
        .call("slash.catalog", &ada, json!({"surface": "tasks"}))
        .await
        .unwrap();
    let scopes: Vec<_> = catalog["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["skill_path"] == "skills/post.md")
        .map(|entry| entry["skill_scope"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(scopes, ["agent", "company"], "{catalog}");
    s.server.stop().await;
}

/// An app before level 72 answers the Inbox item of every bot in the team in company memory.
#[tokio::test]
async fn a_skill_a_low_trust_team_bot_proposes_for_itself_is_answered_in_its_own_memory() {
    let mut s = setup().await;
    let lo = s.agent("Lo", json!({"trust": "low"})).await;
    let (token, _) = s.run(&lo).await;
    for (path, method) in [
        ("skills/one.md", "memory.approve"),
        ("skills/two.md", "memory.reject"),
    ] {
        let asked = s
            .tool(
                &token,
                "memory_write",
                json!({"path": path, "message": "x", "scope": "mine",
                       "content": "---\nname: One\nwhen_to_use: Now\n---\n\nDo it.\n"}),
            )
            .await
            .unwrap();
        s.company(method, json!({"proposal_id": asked["proposal_id"]}))
            .await;
        assert_eq!(
            s.folder(&lo).join(path).exists(),
            method == "memory.approve"
        );
        assert!(!s.company_dir().join("memory").join(path).exists());
    }
    let waiting = s.call("memory.proposals", &lo, json!({})).await.unwrap();
    assert_eq!(waiting["proposals"], json!([]));
    s.server.stop().await;
}

#[tokio::test]
async fn long_texts_are_never_cut() {
    let mut s = setup().await;
    let ada = s.agent("Ada", json!({})).await;
    let long = format!("Start.{}End.", "x".repeat(300 * 1024));
    let refused = s
        .call("agents.update", &ada, json!({"instructions": long}))
        .await
        .unwrap_err();
    assert!(refused.message.contains("256 KiB"), "{refused:?}");
    // One saved by an older zerohead goes on working, without a file.
    s.sql()
        .execute(
            "UPDATE agents SET instructions = ?1 WHERE id = ?2",
            [&long, &ada],
        )
        .unwrap();
    let (_, prompt) = s.run(&ada).await;
    assert!(prompt.contains(&long));
    let files = s.files(&ada).await;
    let soul = file(&files, "soul.md");
    assert_eq!(
        (&soul["state"], &soul["long"]),
        (&json!("too_large"), &json!(true))
    );
    assert!(soul["problem"].as_str().unwrap().contains("256 KiB"));
    assert!(!s.folder(&ada).join("soul.md").exists());
    // Another change of the agent is not held up by it.
    s.call(
        "agents.update",
        &ada,
        json!({"title": "Lead", "instructions": long}),
    )
    .await
    .unwrap();

    let notes = format!("Always.{}", "y".repeat(5_000));
    s.call(
        "memory.write",
        &ada,
        json!({"path": "memory.md", "content": notes}),
    )
    .await
    .unwrap();
    s.call("agents.update", &ada, json!({"instructions": "Short."}))
        .await
        .unwrap();
    let (token, prompt) = s.run(&ada).await;
    assert!(prompt.contains("> Always.") && prompt.contains("memory.md goes on."));
    assert!(!prompt.contains(&notes));
    let read = s
        .tool(&token, "memory_read", json!({"path": "memory.md"}))
        .await
        .unwrap();
    assert_eq!(read["page"]["content"], json!(notes));
    s.server.stop().await;
}

#[tokio::test]
async fn a_folder_that_cannot_be_opened_stops_the_bot_and_not_the_owner() {
    let mut s = setup().await;
    let ada = s.agent("Ada", json!({"instructions": "One."})).await;
    let folder = s.folder(&ada);
    std::fs::create_dir_all(folder.parent().unwrap()).unwrap();
    std::fs::write(&folder, "in the way").unwrap();
    s.call("agents.update", &ada, json!({"instructions": "Two."}))
        .await
        .unwrap();
    s.call(
        "memory.write",
        &ada,
        json!({"path": "memory.md", "content": "Noted."}),
    )
    .await
    .unwrap();
    let files = s.files(&ada).await;
    assert_eq!(file(&files, "soul.md")["state"], "unavailable", "{files}");
    assert_eq!(file(&files, "soul.md")["approved"], "Two.");
    let (token, prompt) = s.run(&ada).await;
    assert!(
        prompt.contains("Two.") && prompt.contains("> Noted."),
        "{prompt}"
    );
    let write = json!({"path": "memory.md", "content": "Bot's.", "message": "x"});
    assert!(s.tool(&token, "memory_write", write).await.is_err());
    // Company memory still works for it, and says what is missing.
    let listed = s.tool(&token, "memory_list", json!({})).await.unwrap();
    assert!(listed["unavailable"]["mine"].is_string(), "{listed}");

    std::fs::remove_file(&folder).unwrap();
    let files = s.files(&ada).await;
    assert_eq!(file(&files, "soul.md")["state"], "saved", "{files}");
    assert_eq!(on_disk(&folder, "soul.md"), "Two.");
    assert_eq!(on_disk(&folder, "memory.md"), "Noted.");
    s.server.stop().await;
}

#[tokio::test]
async fn an_archived_bots_files_are_only_read() {
    let mut s = setup().await;
    let ada = s.agent("Ada", json!({"instructions": "One."})).await;
    let bo = s
        .agent("Bo", json!({"instructions": "Never opened."}))
        .await;
    s.files(&ada).await;
    let soul = s.folder(&ada).join("soul.md");
    for agent in [&ada, &bo] {
        s.call("agents.archive", agent, json!({})).await.unwrap();
    }
    std::fs::write(&soul, "Outside.").unwrap();
    let files = s.files(&ada).await;
    assert_eq!(file(&files, "soul.md")["state"], "changed", "{files}");
    assert!(file(&files, "soul.md").get("review_id").is_none());
    assert_eq!(std::fs::read_to_string(&soul).unwrap(), "Outside.");
    assert_eq!(
        file(&s.files(&bo).await, "soul.md")["approved"],
        "Never opened."
    );
    assert!(!s.folder(&bo).exists(), "no folder is made for it");
    assert!(
        s.call(
            "memory.write",
            &ada,
            json!({"path": "memory.md", "content": "x"})
        )
        .await
        .is_err()
    );

    s.call("agents.restore", &ada, json!({})).await.unwrap();
    s.decide(&ada, "soul.md", "restore").await.unwrap();
    assert_eq!(std::fs::read_to_string(&soul).unwrap(), "One.");
    s.call("agents.delete", &bo, json!({})).await.unwrap();
    assert!(s.call("bot_files.get", &bo, json!({})).await.is_err());
    s.server.stop().await;
}

#[tokio::test]
async fn outside_bot_file_changes_sync_with_inbox_without_leaking_text_or_waking() {
    let mut s = setup().await;
    let ada = s
        .agent("Ada", json!({"instructions": "Approved soul."}))
        .await;
    s.files(&ada).await;

    let before = s.company("inbox.list", json!({})).await;
    assert_eq!(before["needs_count"], 0);

    // Edit both files outside zerohead with sentinel strings that must never appear in Inbox.
    let folder = s.folder(&ada);
    std::fs::write(folder.join("soul.md"), "PRIVATE_SOUL_SENTINEL_123").unwrap();
    std::fs::write(folder.join("memory.md"), "PRIVATE_NOTES_SENTINEL_456").unwrap();

    // Comparison creates one deduped Inbox item per file.
    s.files(&ada).await;
    let listed = s.company("inbox.list", json!({})).await;
    assert_eq!(listed["needs_count"], 2, "{listed}");
    let items = listed["items"].as_array().unwrap();
    let soul_item = items
        .iter()
        .find(|i| i["kind"] == "bot_file" && i["bot_file_path"] == "soul.md")
        .expect("soul.md Inbox item");
    let notes_item = items
        .iter()
        .find(|i| i["kind"] == "bot_file" && i["bot_file_path"] == "memory.md")
        .expect("memory.md Inbox item");
    assert_eq!(
        soul_item["title"],
        "Ada's instructions were changed outside zerohead"
    );
    assert_eq!(
        notes_item["title"],
        "Ada's notes were changed outside zerohead"
    );
    for item in [soul_item, notes_item] {
        let raw = item.to_string();
        assert!(!raw.contains("PRIVATE_SOUL_SENTINEL_123"), "{raw}");
        assert!(!raw.contains("PRIVATE_NOTES_SENTINEL_456"), "{raw}");
        assert_eq!(item["agent_id"], ada);
        assert!(item["done_at"].is_null());
    }

    // Inline inbox.answer is rejected; mark_all_read keeps both open under Needs you.
    let soul_id = soul_item["id"].as_str().unwrap().to_owned();
    assert!(
        s.client
            .call(
                "inbox.answer",
                json!({"company_id": s.company_id, "item_id": soul_id, "body": "use it"}),
            )
            .await
            .is_err()
    );
    s.company("inbox.mark_all_read", json!({})).await;
    let after_read = s.company("inbox.list", json!({})).await;
    assert_eq!(after_read["needs_count"], 2);
    assert_eq!(after_read["unread_count"], 0);

    // Resolving soul.md closes only its Inbox item; archiving Ada closes memory.md too.
    s.decide(&ada, "soul.md", "restore").await.unwrap();
    let after_soul = s.company("inbox.list", json!({})).await;
    assert_eq!(after_soul["needs_count"], 1, "{after_soul}");
    s.call("agents.archive", &ada, json!({})).await.unwrap();
    let after_archive = s.company("inbox.list", json!({})).await;
    assert_eq!(after_archive["needs_count"], 0, "{after_archive}");

    // None of the file detection or resolution started a run.
    assert!(s.specs.try_recv().is_err());
    s.server.stop().await;
}
