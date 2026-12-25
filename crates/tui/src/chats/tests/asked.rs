//! What one bot asked another, in the chat and on its own page.
use super::*;
use zerohead_core::{ApprovalId, HandoffView, InboxItem};

const MAIN: &str = "main-ada";

fn agent(id: &str, name: &str) -> zerohead_core::Agent {
    serde_json::from_value(json!({
        "id": id, "name": name, "title": "", "reports_to": null, "adapter": "claude_code",
        "adapter_config": {}, "status": "active", "trust": "trusted", "heartbeat_interval_s": null,
        "limited_until": null, "budget_blocked": false, "usage_limited_until": null,
        "hold_reason": null, "holds": [], "instructions": "", "instructions_author": null,
        "instructions_updated_at": null, "independent": false, "can_edit_own_instructions": null,
        "use_all_connectors": null, "team_id": null, "archived_at": null, "deleted_at": null,
        "browser_enabled": false, "created_at": 1, "updated_at": 1,
    }))
    .unwrap()
}

fn asked(id: &str, more: Value) -> Value {
    let mut ask = json!({
        "id": id, "asked_by": "ada", "bot": "bo", "what": "Check the prices", "reply": "result",
        "state": "working", "result_held": false, "sent_at": NOW - 4 * MINUTE, "cost_e7": 0,
        "unpriced": false, "estimated": false, "late": false, "reopened": false,
        "task": {"id": "t41", "number": 41, "title": "Check the prices", "kind": "work",
            "status": "in_progress"},
    });
    merge(&mut ask, more);
    ask
}

fn with(asks: Vec<Value>) -> AppState {
    let entries: Vec<Value> = asks
        .into_iter()
        .zip(1..)
        .map(|(ask, seq)| {
            entry(
                MAIN,
                seq,
                "handoff",
                "Check the prices",
                json!({"handoff": ask}),
            )
        })
        .collect();
    let mut app = talking(main_chat(entries.len() as i64, json!({})), entries, false);
    app.api_level = crate::handoffs::HANDOFFS_API_LEVEL;
    app.company_data.agents = vec![agent("ada", "Ada"), agent("bo", "Bo"), agent("cy", "Cy")];
    key(&mut app, 'G');
    app
}

fn get(id: &str, stop: bool) -> Ask {
    Ask::Handoff {
        id: id.into(),
        stop,
    }
}

fn view(ask: Value, more: Value) -> Got {
    let mut view = json!({
        "handoff": ask, "brief": "Check every price.\nDon’t change the site.", "files": [],
        "above": [{"by": {"is": "owner"}, "bot": "ada", "task": {"id": MAIN, "number": 1,
            "title": "Chat", "kind": "chat", "status": "in_progress"}}],
        "runs": [], "asked": [],
    });
    merge(&mut view, more);
    let view: HandoffView = serde_json::from_value(view).unwrap();
    Got::Handoff(Box::new(view))
}

/// The page of the first line, with this on it.
fn page_of(ask: Value, more: Value) -> AppState {
    let id = ask["id"].as_str().unwrap().to_owned();
    let mut app = with(vec![ask.clone()]);
    let mut asks = press(&mut app, KeyCode::Enter);
    if asks.is_empty() {
        asks = key(&mut app, 'o');
    }
    assert_eq!(asks, [get(&id, false)]);
    answer(&mut app, asks[0].clone(), Ok(view(ask, more)));
    app
}

#[test]
fn every_state_has_its_words() {
    for (more, verb, words) in [
        (
            json!({"step": "searching"}),
            "Ada asked Bo",
            "Working, 4 min: Searching",
        ),
        (
            json!({"state": "waiting"}),
            "Ada asked Bo",
            "starts by itself",
        ),
        (
            json!({"state": "waiting", "wait": {"why": "lane_busy", "run_id": "r"}}),
            "Ada asked Bo",
            "Bo does other work first",
        ),
        (
            json!({"state": "asking", "approval_id": "ap", "task": null}),
            "Ada wants to ask Bo",
            "Waiting for your yes",
        ),
        (
            json!({"state": "needs", "needs": {"kind": "question", "item_id": "i",
                "title": "Which list?"}}),
            "Ada asked Bo",
            "Bo asks you: Which list?",
        ),
        (
            json!({"state": "held", "wait": {"why": "budget_reached", "scope": "company",
                "budget_id": "b"}}),
            "Ada asked Bo",
            "The company’s monthly budget is used up",
        ),
        (json!({"state": "review"}), "Ada asked Bo", "In review"),
        (
            json!({"state": "done", "ended_at": NOW - 2 * MINUTE, "cost_e7": 200_000}),
            "Ada asked Bo",
            "Finished in 2 min · $0.02",
        ),
        (
            json!({"state": "done", "ended_at": NOW, "unpriced": true}),
            "Ada asked Bo",
            "Price not known",
        ),
        (
            json!({"state": "done", "reply": "none"}),
            "Ada asked Bo",
            "Ada wanted no answer",
        ),
        (
            json!({"state": "done", "result_held": true}),
            "Ada asked Bo",
            "You paused bots that ask each other",
        ),
        (
            json!({"state": "failed", "ended_at": NOW}),
            "Ada asked Bo",
            "Failed after 4 min",
        ),
        (
            json!({"state": "stopped"}),
            "Ada asked Bo",
            "You stopped this",
        ),
        (
            json!({"state": "stopped", "stopped_by": "cy"}),
            "Ada asked Bo",
            "Cy stopped this",
        ),
        (
            json!({"state": "refused", "task": null}),
            "Ada wanted to ask Bo",
            "You said no, so Bo was not asked",
        ),
        (
            json!({"state": "archived"}),
            "Ada asked Bo",
            "Bo was archived",
        ),
        (
            json!({"state": "deleted"}),
            "Ada asked Bo",
            "Bo was deleted",
        ),
        (json!({"late": true}), "Ada asked Bo", "more than 24 hours"),
    ] {
        let seen = said(&with(vec![asked("h1:1", more)]));
        assert!(seen.contains(verb), "{verb}\n{seen}");
        assert!(seen.contains(words), "{words}\n{seen}");
        assert!(!seen.contains("$0.00"), "{seen}");
    }
}

#[test]
fn an_older_computer_shows_and_asks_nothing_new() {
    let mut app = with(vec![asked("h1:1", json!({}))]);
    app.api_level = crate::handoffs::HANDOFFS_API_LEVEL - 1;
    let seen = said(&app);
    assert!(!seen.contains("Working, 4 min"), "{seen}");
    let asks = press(&mut app, KeyCode::Enter);
    assert!(!asks.iter().any(|ask| matches!(ask, Ask::Handoff { .. })));
}

#[test]
fn what_was_asked_in_one_reply_stands_together() {
    let app = with(vec![
        asked("h1:1", json!({})),
        asked("h2:1", json!({"bot": "cy", "state": "done"})),
    ]);
    let seen = said(&app);
    assert!(
        seen.contains("Ada asked 2 bots · 1 working · 1 finished"),
        "{seen}"
    );
    assert!(
        seen.contains("Ada gets the results together and answers once."),
        "{seen}"
    );
    assert!(!said(&with(vec![asked("h1:1", json!({}))])).contains("Ada asked 1 bots"));
}

#[test]
fn the_question_before_a_line_is_said_once_and_keeps_no_group_apart() {
    let request = |seq: i64, id: &str| {
        entry(
            MAIN,
            seq,
            "request",
            "",
            json!({"approval_id": format!("ap-{id}"), "approval": {
                "id": format!("ap-{id}"), "kind": "ask_bot", "title": "Ada wants to ask Bo",
                "details": "", "agent_id": "ada", "run_id": "r", "task_id": MAIN,
                "blocked_task": false, "status": "pending", "decided_by": null, "decided_at": null,
                "reason": null, "created_at": NOW, "updated_at": NOW,
                "ask": {"handoff_id": format!("{id}:1"), "bot_id": "bo", "bot_name": "Bo",
                    "brief": "Check the prices", "reply": "result", "because": "low_trust",
                    "can_always": false},
            }}),
        )
    };
    let line = |seq: i64, id: &str| {
        let ask = asked(
            &format!("{id}:1"),
            json!({"state": "asking", "approval_id": format!("ap-{id}"), "task": null}),
        );
        entry(MAIN, seq, "handoff", "", json!({"handoff": ask}))
    };
    let mut app = talking(
        main_chat(4, json!({})),
        vec![
            request(1, "h1"),
            line(2, "h1"),
            request(3, "h2"),
            line(4, "h2"),
        ],
        false,
    );
    app.api_level = crate::handoffs::HANDOFFS_API_LEVEL;
    app.company_data.agents = vec![agent("ada", "Ada"), agent("bo", "Bo")];
    let seen = said(&app);
    assert!(seen.contains("Ada asked 2 bots · 2 wait on you"), "{seen}");
    assert_eq!(seen.matches("wants to ask Bo").count(), 2, "{seen}");
    // The first unread entry is a question that is not drawn, so the mark is on its line.
    assert!(seen.contains("── New"), "{seen}");
}

#[test]
fn what_came_back_says_from_whom_and_what_it_cost() {
    let ask = asked("h1:1", json!({"state": "done", "cost_e7": 200_000}));
    let mut app = talking(
        main_chat(1, json!({})),
        vec![entry(
            MAIN,
            1,
            "result",
            "All **12** prices are right.",
            json!({"handoff": ask, "from_agent_id": "bo"}),
        )],
        false,
    );
    app.api_level = crate::handoffs::HANDOFFS_API_LEVEL;
    app.company_data.agents = vec![agent("ada", "Ada"), agent("bo", "Bo")];
    let seen = said(&app);
    assert!(seen.contains("Bo finished"), "{seen}");
    assert!(
        seen.contains("$0.02") && seen.contains("All 12 prices are right."),
        "{seen}"
    );
    key(&mut app, 'G');
    assert_eq!(press(&mut app, KeyCode::Enter), [get("h1:1", false)]);
}

#[test]
fn the_page_has_the_exact_words_the_result_and_the_way_there() {
    let mut app = page_of(
        asked("h1:1", json!({"state": "done", "ended_at": NOW})),
        json!({"result": "**Done.** All right.", "done_when": "A list is there."}),
    );
    let seen = said(&app);
    for words in [
        "Check every price.",
        "Don’t change the site.",
        "A list is there.",
        "What Ada sent",
        "Done. All right.",
        "You asked Ada",
        "nothing else from Ada",
    ] {
        assert!(seen.contains(words), "{words}\n{seen}");
    }
    // Keys of the chat under it do nothing.
    assert_eq!(key(&mut app, 'c'), []);
    assert!(!app.chats.writing);
    press(&mut app, KeyCode::Esc);
    assert!(app.chats.asked.is_empty() && app.chats.open.is_some());
}

#[test]
fn the_page_asks_again_when_something_about_it_changed_and_only_once_at_a_time() {
    let mut app = page_of(asked("h1:1", json!({})), json!({}));
    let about = event(&mut app, changed("bo", "t41", 9));
    assert!(about.contains(&get("h1:1", false)), "{about:?}");
    // It is on its way, so another change waits for the answer.
    let more = event(&mut app, changed("bo", "t41", 10));
    assert!(!more.contains(&get("h1:1", false)), "{more:?}");
    let next = answer(
        &mut app,
        get("h1:1", false),
        Ok(view(asked("h1:1", json!({"state": "done"})), json!({}))),
    );
    assert!(next.contains(&get("h1:1", false)), "{next:?}");
    answer(
        &mut app,
        get("h1:1", false),
        Ok(view(asked("h1:1", json!({"state": "done"})), json!({}))),
    );
    let other = event(&mut app, changed("dee", "x", 11));
    assert!(!other.contains(&get("h1:1", false)), "{other:?}");
}

#[test]
fn a_page_that_cannot_be_loaded_says_so_and_r_tries_again() {
    let mut app = with(vec![asked("h1:1", json!({"state": "done"}))]);
    press(&mut app, KeyCode::Enter);
    answer(
        &mut app,
        get("h1:1", false),
        Err(trouble(None, "No answer.")),
    );
    assert!(said(&app).contains("could not be loaded"));
    assert!(key(&mut app, 'r').contains(&get("h1:1", false)));
}

#[test]
fn stop_says_what_ends_with_it_and_sends_once() {
    let mut app = with(vec![asked("h1:1", json!({}))]);
    press(&mut app, KeyCode::Enter);
    assert_eq!(key(&mut app, 'x'), [get("h1:1", true)]);
    let below = asked("h2:1", json!({"asked_by": "bo", "bot": "cy"}));
    answer(
        &mut app,
        get("h1:1", true),
        Ok(view(asked("h1:1", json!({})), json!({"asked": [below]}))),
    );
    let seen = said(&app);
    assert!(seen.contains("Stop Bo’s work?"), "{seen}");
    assert!(seen.contains("Bo asked Cy for help"), "{seen}");
    press(&mut app, KeyCode::Tab);
    let sent = press(&mut app, KeyCode::Enter);
    assert_eq!(sent, [Ask::StopAsk("h1:1".into())]);
    assert_eq!(press(&mut app, KeyCode::Enter), []);
    let stopped = serde_json::from_value(asked("h1:1", json!({"state": "stopped"}))).unwrap();
    answer(&mut app, sent[0].clone(), Ok(Got::Asked(Box::new(stopped))));
    assert!(app.chats.over.is_none());
    assert!(said(&app).contains("You stopped this"));
}

#[test]
fn continue_allows_more_for_the_start_of_that_work() {
    let wait = json!({"why": "run_limit", "root": {"id": "root", "kind": "owner_message",
        "used": 12, "allowed": 12, "bounded": true, "held": true, "revision": 5}});
    let mut app = with(vec![asked("h1:1", json!({"state": "held", "wait": wait}))]);
    assert!(said(&app).contains("worked 12 times on your message"));
    press(&mut app, KeyCode::Enter);
    let sent = key(&mut app, 'c');
    assert!(
        matches!(&sent[..], [Ask::Continue { root, revision: 5, .. }] if root.as_str() == "root"),
        "{sent:?}"
    );
    assert_eq!(key(&mut app, 'c'), []);
}

#[test]
fn a_question_of_the_other_bot_is_answered_on_its_own_line() {
    let needs = json!({"state": "needs", "needs": {"kind": "decision", "item_id": "i1",
        "title": "Which list?"}});
    let mut app = with(vec![asked("h1:1", needs)]);
    press(&mut app, KeyCode::Enter);
    let sent = key(&mut app, 'q');
    let find = Ask::Need {
        item: "i1".into(),
        bot: "bo".into(),
    };
    assert_eq!(sent, std::slice::from_ref(&find));
    let item: InboxItem = serde_json::from_value(json!({
        "id": "i1", "kind": "decision", "source": "agent", "title": "Which list?", "body": "",
        "options": ["Old", "New"], "agent_id": "bo", "created_at": NOW, "updated_at": NOW,
    }))
    .unwrap();
    answer(&mut app, find.clone(), Ok(Got::Need(Some(Box::new(item)))));
    let seen = said(&app);
    assert!(
        seen.contains("Answer Bo") && seen.contains("Which list?"),
        "{seen}"
    );
    press(&mut app, KeyCode::Right);
    for _ in 0..3 {
        press(&mut app, KeyCode::Tab);
    }
    let sent = press(&mut app, KeyCode::Enter);
    assert!(
        matches!(&sent[..], [Ask::Answer { item, choice: Some(choice), .. }]
            if item.as_str() == "i1" && choice == "Old"),
        "{sent:?}"
    );

    // Answered in another place meanwhile.
    let mut app = with(vec![asked(
        "h1:1",
        json!({"state": "needs", "needs": {"kind": "question", "item_id": "i1", "title": "?"}}),
    )]);
    press(&mut app, KeyCode::Enter);
    key(&mut app, 'q');
    answer(&mut app, find, Ok(Got::Need(None)));
    assert!(said(&app).contains("This was answered already."));
}

#[test]
fn the_question_whether_to_ask_opens_its_own_dialog() {
    let mut app = with(vec![asked(
        "h1:1",
        json!({"state": "asking", "approval_id": "ap", "task": null}),
    )]);
    press(&mut app, KeyCode::Enter);
    let sent = key(&mut app, 'q');
    assert_eq!(sent, [Ask::Approval(ApprovalId::from("ap"))]);
    let approval = serde_json::from_value(json!({
        "id": "ap", "kind": "ask_bot", "title": "Ask Bo", "details": "", "agent_id": "ada",
        "run_id": "r", "task_id": MAIN, "blocked_task": false, "status": "pending",
        "decided_by": null, "decided_at": null, "reason": null, "created_at": NOW,
        "updated_at": NOW,
        "ask": {"handoff_id": "h1:1", "bot_id": "bo", "bot_name": "Bo", "brief": "Check it.",
            "reply": "result", "because": "other_team", "can_always": true},
    }))
    .unwrap();
    answer(
        &mut app,
        sent[0].clone(),
        Ok(Got::Approval(Box::new(approval))),
    );
    assert!(matches!(&app.dialog, Some(crate::actions::Dialog::Ask(_))));
    assert!(see(&app).contains("Allow once"));
}

#[test]
fn the_page_fits_every_size() {
    let steps: Vec<Value> = (0..4)
        .map(|at| {
            asked(
                &format!("s{at}:1"),
                json!({"asked_by": "bo", "bot": "cy", "what": "x".repeat(200)}),
            )
        })
        .collect();
    let result: String = (0..60).map(|at| format!("- point {at}\n")).collect();
    let mut app = page_of(
        asked("h1:1", json!({"state": "done", "ended_at": NOW})),
        json!({"asked": steps, "result": format!("{result}\nThe end")}),
    );
    for mode in [ColorMode::Plain, ColorMode::Ansi256, ColorMode::TrueColor] {
        for (width, height) in [(80, 24), (100, 30), (160, 50), (40, 12)] {
            let seen = draw(&app, width, height, mode);
            assert!(seen.contains("Ada asked Bo"), "{width}x{height}\n{seen}");
        }
    }
    draw(&app, 100, 30, ColorMode::Plain);
    key(&mut app, 'G');
    assert!(draw(&app, 100, 30, ColorMode::Plain).contains("Who asked whom"));
    key(&mut app, 'g');
    assert!(draw(&app, 100, 30, ColorMode::Plain).contains("What Ada sent"));
}
