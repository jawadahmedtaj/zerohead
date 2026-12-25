//! Drive Chats through AppState so that global keys and overlays take part too.
use super::*;
use zerohead_core::{
    AdapterKind, BotChatsLiveResult, CHAT_PARITY_API_LEVEL, CHAT_WORK_API_LEVEL, ThreadsReturn,
};

const MAIN: &str = "main-ada";

fn current(more: Value, entries: Vec<Value>) -> AppState {
    let mut app = talking(main_chat(entries.len() as i64, more), entries, false);
    app.api_level = CHAT_PARITY_API_LEVEL;
    app
}

fn row(state: &str, more: Value) -> Value {
    let mut work = json!({
        "id": "try-1", "state": state, "archived": false, "held": false,
        "can_retry": false, "cost_e7": 210_000, "unpriced": false,
        "task": {"id":"job", "number":43, "title":"Write it", "kind":"work", "status":"todo"}
    });
    merge(&mut work, more);
    work
}

fn source() -> Value {
    json!({"task_id":"side","number":4,"title":"Letter","is_main":false})
}

fn card(rows: Vec<Value>) -> AppState {
    let mut app = current(
        json!({}),
        vec![entry(MAIN, 1, "work", "", json!({"work":rows}))],
    );
    app.api_level = CHAT_WORK_API_LEVEL;
    key(&mut app, 'g');
    app
}

fn tab(app: &mut AppState, n: usize) {
    for _ in 0..n {
        assert!(press(app, KeyCode::Tab).is_empty());
    }
}

fn enter(app: &mut AppState) -> Vec<Ask> {
    press(app, KeyCode::Enter)
}

fn visibility(app: &mut AppState, focused: bool) -> Vec<Ask> {
    app.chat_visibility(focused);
    asks_of(std::mem::take(&mut app.chat_calls))
}

#[test]
fn features_wait_for_their_level() {
    let mut app = card(vec![row("working", json!({"step":"searching"}))]);
    app.api_level = CHAT_WORK_API_LEVEL - 1;
    assert!(!see(&app).contains("Searching"));
    assert_eq!(visibility(&mut app, true), []);
    key(&mut app, '.');
    assert!(!see(&app).contains("Always do this"));
    press(&mut app, KeyCode::Esc);
    app.api_level = CHAT_WORK_API_LEVEL;
    assert!(see(&app).contains("Searching"));
    let calls = visibility(&mut app, true);
    assert!(matches!(
        calls.as_slice(),
        [Ask::Looking { live: false, .. }]
    ));
    assert_eq!(answer(&mut app, calls[0].clone(), Ok(Got::Done)), []);
    key(&mut app, 'a');
    let seen = see(&app);
    for missing in ["Answer only", "Delete the messages", "old chat"] {
        assert!(!seen.contains(missing));
    }
    press(&mut app, KeyCode::Esc);
    key(&mut app, '2');
    assert!(matches!(
        visibility(&mut app, true).as_slice(),
        [Ask::Looking {
            task: None,
            live: false,
            ..
        }]
    ));
}

#[test]
fn work_state_step_wait_and_cost_fit_in_words() {
    for (state, word) in [
        ("needs", "Needs you"),
        ("waiting", "Waiting"),
        ("working", "Working"),
        ("done", "Done"),
        ("failed", "Failed"),
        ("stopped", "Stopped"),
        ("not_sent", "Not sent"),
    ] {
        let app = card(vec![row(state, json!({"thread":source()}))]);
        let seen = see(&app);
        assert!(seen.contains(word) && seen.contains("$0.03"), "{seen}");
    }
    for (step, word) in [
        ("reading", "Reading"),
        ("writing", "Writing"),
        ("searching", "Searching"),
        ("running", "Using the computer"),
        ("browsing", "Browsing"),
        ("looking_up", "Looking something up"),
        ("using_app", "Using a connected app"),
        ("remembering", "Checking memory"),
        ("planning", "Planning"),
        ("thinking", "Thinking"),
    ] {
        let app = card(vec![row(
            "working",
            json!({"step":step,"unpriced":true,"cost_e7":0}),
        )]);
        let seen = said(&app);
        assert!(
            seen.contains(word) && seen.contains("Price not known") && !seen.contains("$0."),
            "{seen}"
        );
    }
    for (answer, word) in [
        ("ready", "Ready to bring over"),
        ("too_long", "Shorten the answer"),
        ("brought", "Brought over."),
        ("dismissed", "Dismissed."),
    ] {
        let app = card(vec![row(
            "done",
            json!({"thread":source(),"answer":answer}),
        )]);
        assert!(see(&app).contains(word));
    }
    let mut app = card(vec![row(
        "needs",
        json!({"wait":{"why":"run_limit","root":{
            "id":"limit","kind":"owner_message","bounded":true,"held":true,"used":12,"allowed":12,"revision":2
        }}}),
    )]);
    assert!(said(&app).contains("Continue allows 12 more"));
    enter(&mut app);
    assert!(matches!(
        &key(&mut app, 'c')[..],
        [Ask::Continue { revision: 2, .. }]
    ));
}

#[test]
fn a_card_targets_one_try_and_a_held_enter_cannot_stop_it() {
    let mut app = card(vec![
        row("failed", json!({"can_retry":true})),
        row(
            "working",
            json!({"id":"try-2","task":{"id":"other","number":44,"title":"Check","kind":"work","status":"in_progress"}}),
        ),
    ]);
    assert_eq!(enter(&mut app), []);
    assert_eq!(enter(&mut app), []);
    assert!(see(&app).contains("Threads and work"));
    key(&mut app, '2');
    key(&mut app, 'x');
    assert!(see(&app).contains("▸ [ Go back ]"));
    tab(&mut app, 1);
    assert_eq!(enter(&mut app), [Ask::StopWork("try-2".into())]);
    assert_eq!(enter(&mut app), []);
    let mut app = card(vec![row("stopped", json!({"can_retry":true}))]);
    enter(&mut app);
    assert!(
        matches!(&key(&mut app,'y')[..], [Ask::RetryWork{work,key}] if work=="try-1" && !key.is_empty())
    );
    assert_eq!(enter(&mut app), []);
    let mut app = card(vec![row("working", json!({"thread":source()}))]);
    enter(&mut app);
    let asks = other(key(&mut app, 'o'));
    assert!(matches!(&asks[..], [Ask::Page{task,..}] if task.as_str()=="side"));
}

#[test]
fn waiting_for_an_answer_can_end_with_or_without_a_reply() {
    let work = row(
        "done",
        json!({"thread":source(),"held":true,"answer":"ready"}),
    );
    let mut app = card(vec![work.clone()]);
    enter(&mut app);
    assert_eq!(key(&mut app, 'd'), [Ask::Dismiss("try-1".into())]);
    let mut app = card(vec![work.clone()]);
    enter(&mut app);
    let ask = Ask::LastReply {
        task: "side".into(),
    };
    assert_eq!(key(&mut app, 'b'), std::slice::from_ref(&ask));
    let got = Got::Preview {
        text: "Approved words".into(),
        chat: Box::new(
            serde_json::from_value(chat("side", false, 8, json!({"by_bot":true,"work":work})))
                .unwrap(),
        ),
    };
    answer(&mut app, ask, Ok(got));
    assert!(see(&app).contains("will answer once"));
    app.paste(" only");
    tab(&mut app, 3);
    assert!(
        matches!(&enter(&mut app)[..], [Ask::Bring(p)] if p.task_id.as_str()=="side" && p.text=="Approved words only" && p.result_id.as_deref()==Some("try-1") && p.expected_last_seq==Some(8) && p.to_memory.is_none())
    );
    assert_eq!(enter(&mut app), []);
}

#[test]
fn thread_starts_with_the_brief_and_offers_the_return_switch() {
    let mut app = talking(
        chat(
            "side",
            false,
            1,
            json!({"by_bot":true, "returns_by_itself":true,
        "start":{"source":"brief","text":"Find the printer","can_return":false},
        "work":row("working",json!({}))}),
        ),
        vec![entry("side", 1, "note", "Starting", json!({}))],
        false,
    );
    app.api_level = CHAT_WORK_API_LEVEL;
    key(&mut app, 's');
    key(&mut app, 'e');
    let seen = see(&app);
    for text in [
        "Task 43",
        "Ada started this thread",
        "Find the printer",
        "final answer goes",
    ] {
        assert!(seen.contains(text), "{seen}");
    }
    key(&mut app, 'a');
    assert!(
        matches!(&key(&mut app,'i')[..], [Ask::Settings(p)] if p.threads_return==Some(ThreadsReturn::Ask))
    );
    let mut app = current(json!({}), vec![]);
    key(&mut app, '.');
    key(&mut app, 'i');
    assert!(see(&app).contains("▸ [ Go back ]"));
    tab(&mut app, 1);
    assert!(
        matches!(&enter(&mut app)[..], [Ask::Settings(p)] if p.threads_return==Some(ThreadsReturn::Always))
    );
    assert_eq!(enter(&mut app), []);
}

#[test]
fn timed_out_reply_can_continue_as_work_once() {
    let mut app = current(
        json!({}),
        vec![entry(
            MAIN,
            1,
            "failure",
            "Partial",
            json!({"as_work":true}),
        )],
    );
    assert!(see(&app).contains("continue as work"));
    key(&mut app, 'a');
    assert_eq!(
        key(&mut app, 'C'),
        [Ask::AsWork {
            task: MAIN.into(),
            seq: 1
        }]
    );
    assert_eq!(enter(&mut app), []);
}

fn replying() -> AppState {
    current(
        json!({"reply":{"id":"r","status":"running","created_at":1,"estimated":false,"unpriced":false,"retried":false}}),
        vec![],
    )
}

fn delta(app: &mut AppState, seq: u64, text: &str) -> Vec<Ask> {
    event(
        app,
        Event::BotChatDelta {
            task_id: MAIN.into(),
            run_id: "r".into(),
            seq,
            text: text.into(),
        },
    )
}

fn part(text: &str, seq: u64, more: bool) -> Got {
    Got::Live(BotChatsLiveResult {
        text: text.into(),
        seq,
        more,
    })
}

fn subscribe(app: &mut AppState) -> Ask {
    let looking = visibility(app, true);
    assert!(
        matches!(&looking[..], [Ask::Looking {task:Some(task),live:true,..}] if task.as_str()==MAIN)
    );
    let asks = answer(app, looking[0].clone(), Ok(Got::Done));
    assert!(matches!(&asks[..], [Ask::Live { offset: 0, .. }]));
    asks[0].clone()
}

#[test]
fn missing_pieces_use_utf8_offsets_and_never_replace_the_draft() {
    let mut app = replying();
    let first = subscribe(&mut app);
    key(&mut app, 'c');
    app.paste("Keep this");
    assert_eq!(delta(&mut app, 3, "漢"), []);
    assert_eq!(answer(&mut app, first, Ok(part("漢", 3, false))), []);
    assert_eq!(delta(&mut app, 3, "漢"), []);
    let gap = delta(&mut app, 6, "!");
    assert!(matches!(&gap[..], [Ask::Live { offset: 3, .. }]));
    assert_eq!(delta(&mut app, 7, "?"), []);
    let next = answer(&mut app, gap[0].clone(), Ok(part("é", 5, true)));
    assert!(matches!(&next[..], [Ask::Live { offset: 5, .. }]));
    assert_eq!(
        answer(&mut app, next[0].clone(), Ok(part("!?", 7, false))),
        []
    );
    assert_eq!(delta(&mut app, 8, "?."), []);
    assert_eq!(app.chats.open.as_ref().unwrap().live.text, "漢é!?.");
    assert_eq!(app.chats.composer().unwrap().1, "Keep this");
    assert_eq!(visibility(&mut app, true), []);
    assert_eq!(
        event(
            &mut app,
            Event::BotChatDelta {
                task_id: "other".into(),
                run_id: "r".into(),
                seq: 4,
                text: "leak".into()
            }
        ),
        []
    );
    assert!(!see(&app).contains("leak"));
}

#[test]
fn reconnect_focus_and_company_change_discard_old_text_and_answers() {
    let mut app = replying();
    let old = subscribe(&mut app);
    app.reload_chats();
    app.chat_calls.clear();
    let new = subscribe(&mut app);
    assert_eq!(answer(&mut app, old, Ok(part("old", 3, false))), []);
    assert_eq!(answer(&mut app, new, Ok(part("new", 3, false))), []);
    assert_eq!(app.chats.open.as_ref().unwrap().live.text, "new");
    let end = visibility(&mut app, false);
    assert!(matches!(
        &end[..],
        [Ask::Looking {
            task: None,
            live: false,
            ..
        }]
    ));
    answer(&mut app, end[0].clone(), Ok(Got::Done));
    let pending = subscribe(&mut app);
    let before = app.chats.screen;
    app.apply_action_result(ActionResult::CreateCompany(Ok(Company {
        id: "other".into(),
        name: "Other".into(),
        created_at: 0,
        updated_at: 0,
    })));
    assert_eq!(
        answer_to(&mut app, before, pending, Ok(part("old", 3, false))),
        []
    );
    assert!(app.chats.open.is_none() && app.chat_calls.is_empty());
}

#[test]
fn a_visible_chat_renews_its_notice_and_leaving_it_clears_it() {
    let mut app = current(json!({}), vec![]);
    let first = app.chats.looking(true, true, NOW);
    answer(&mut app, first[0].clone(), Ok(Got::Done));
    assert!(app.chats.looking(true, true, NOW + 24_999).is_empty());
    let renew = app.chats.looking(true, true, NOW + 25_000);
    assert!(matches!(&renew[..], [Ask::Looking { task: Some(_), .. }]));
    press(&mut app, KeyCode::Esc);
    answer(&mut app, renew[0].clone(), Ok(Got::Done));
    assert!(matches!(
        &visibility(&mut app, true)[..],
        [Ask::Looking {
            task: None,
            live: false,
            ..
        }]
    ));
}

fn tool(id: &str, state: &str) -> zerohead_core::harness::HarnessInfo {
    serde_json::from_value(json!({
        "harness":id,"label":id,"program":id,"state":state,
        "install":{"supported":false,"command":"","vendor_url":""}
    }))
    .unwrap()
}

#[test]
fn a_tool_change_uses_its_own_models_and_keeps_answer_only_separate() {
    let mut app = current(json!({}), vec![]);
    app.harnesses = Some(vec![
        tool("claude_code", "connected"),
        tool("codex", "connected"),
        tool("pi", "not_connected"),
        tool("process", "connected"),
    ]);
    app.company_data.agents.push(serde_json::from_value(json!({
        "id":"ada","name":"Ada","title":"","adapter":"claude_code","adapter_config":{"model":"opus"},
        "status":"active","trust":"trusted","budget_blocked":false,"independent":false,
        "instructions":"","created_at":1,"updated_at":1,"project_ids":[]
    })).unwrap());
    key(&mut app, 'a');
    key(&mut app, 'l');
    let seen = see(&app);
    assert!(
        seen.contains("Codex") && !seen.contains("Process") && !seen.contains("3  Pi"),
        "{seen}"
    );
    let change = key(&mut app, '2');
    assert!(
        matches!(&change[..], [Ask::Options(p)] if p.adapter_override==Some(Some(AdapterKind::Codex)) && p.answer_only.is_none())
    );
    let updated = |only: bool| {
        Got::Options(Box::new(
            serde_json::from_value(json!({
                "chat":main_chat(0,json!({"adapter_override":"codex","answer_only":only})),
                "model_cleared":!only
            }))
            .unwrap(),
        ))
    };
    answer(&mut app, change[0].clone(), Ok(updated(false)));
    assert!(said(&app).contains("does not have the previous model"));
    assert_eq!(app.chat_picker().adapter, Some(AdapterKind::Codex));
    key(&mut app, 'a');
    let switch = key(&mut app, 'A');
    assert!(
        matches!(&switch[..], [Ask::Options(p)] if p.adapter_override.is_none() && p.answer_only==Some(true))
    );
    key(&mut app, 'c');
    app.paste("Read without changing anything");
    assert_eq!(enter(&mut app), []);
    assert_eq!(
        app.chats.composer().unwrap().1,
        "Read without changing anything"
    );
    answer(&mut app, switch[0].clone(), Ok(updated(true)));
    assert_eq!(enter(&mut app), []);
    press(&mut app, KeyCode::Esc);
    assert!(draw(&app, 80, 24, ColorMode::Plain).contains("Answer only"));
    key(&mut app, 'M');
    press(&mut app, KeyCode::Right);
    tab(&mut app, 1);
    press(&mut app, KeyCode::Right);
    tab(&mut app, 2);
    let save = enter(&mut app);
    assert!(
        matches!(&save[..], [Ask::SetModel {model:Some(id),effort:Some(_),..}] if id.starts_with("gpt-"))
    );
    answer(
        &mut app,
        save[0].clone(),
        Ok(Got::Chat(Box::new(
            serde_json::from_value(main_chat(
                0,
                json!({"adapter_override":"codex","answer_only":true}),
            ))
            .unwrap(),
        ))),
    );
    key(&mut app, 'a');
    key(&mut app, 'l');
    assert!(matches!(&key(&mut app,'1')[..], [Ask::Options(p)] if p.adapter_override==Some(None)));
}

#[test]
fn long_refused_text_is_kept_and_held_enter_does_not_resend() {
    let mut app = current(json!({}), vec![]);
    key(&mut app, 'c');
    let text = "界".repeat(64_000);
    app.paste(&text);
    let ask = enter(&mut app);
    assert!(matches!(&ask[..], [Ask::Send(p)] if p.body==text));
    answer(
        &mut app,
        ask[0].clone(),
        Err(trouble(Some(ErrorCode::Invalid), "Shorten this for Pi.")),
    );
    assert_eq!(app.chats.composer().unwrap().1, text);
    assert!(see(&app).contains("Shorten this for Pi."));
    assert_eq!(enter(&mut app), []);
    app.paste("x");
    assert_eq!(enter(&mut app), []);
    assert_eq!(app.chats.composer().unwrap().1.chars().count(), 64_001);
}

#[test]
fn commands_are_ordered_messages_except_for_confirmed_deletion() {
    let mut empty = current(json!({}), vec![]);
    key(&mut empty, 'c');
    empty.paste("/clear");
    assert_eq!(enter(&mut empty), []);
    assert!(see(&empty).contains("There are no messages to delete."));
    for command in ["/compact", "/new", "/cost"] {
        let mut app = current(json!({}), vec![]);
        key(&mut app, 'c');
        app.paste(command);
        assert!(matches!(&enter(&mut app)[..], [Ask::Send(p)] if p.body==command));
        assert_eq!(enter(&mut app), []);
    }
    let mut app = current(
        json!({"generation":7}),
        vec![entry(MAIN, 1, "owner", "Erase me", json!({}))],
    );
    key(&mut app, 'c');
    app.paste("/clear");
    assert_eq!(enter(&mut app), []);
    assert!(see(&app).contains("▸ [ Go back ]"));
    assert_eq!(enter(&mut app), []);
    assert!(see(&app).contains("Erase me"));
    key(&mut app, 'a');
    key(&mut app, 'X');
    tab(&mut app, 1);
    let clear = Ask::Clear {
        task: MAIN.into(),
        generation: 7,
    };
    assert_eq!(enter(&mut app), std::slice::from_ref(&clear));
    assert_eq!(enter(&mut app), []);
    answer(
        &mut app,
        clear,
        Ok(Got::Chat(Box::new(
            serde_json::from_value(main_chat(0, json!({"generation":8}))).unwrap(),
        ))),
    );
    let old = page(
        main_chat(1, json!({"generation":7})),
        vec![entry(MAIN, 1, "owner", "Erase me", json!({}))],
        false,
        false,
    );
    answer(
        &mut app,
        Ask::Page {
            task: MAIN.into(),
            place: Place::End,
        },
        Ok(old),
    );
    assert!(!see(&app).contains("Erase me"));
    assert!(app.chats.open.as_ref().unwrap().entries.is_empty());
}

#[test]
fn a_star_toggles_and_a_task_uses_the_whole_entry_once() {
    let mut app = current(
        json!({}),
        vec![entry(MAIN, 1, "owner", "A quote", json!({"more":true}))],
    );
    let ask = Ask::Star {
        task: MAIN.into(),
        seq: 1,
        starred: true,
    };
    assert_eq!(key(&mut app, '*'), std::slice::from_ref(&ask));
    answer(&mut app, ask, Ok(Got::Starred(true)));
    assert!(see(&app).contains('★'));
    key(&mut app, 'a');
    key(&mut app, 'w');
    tab(&mut app, 1);
    let make = enter(&mut app);
    assert!(
        matches!(&make[..], [Ask::FromMessage{task,seq:1,key}] if task.as_str()==MAIN && !key.is_empty())
    );
    assert_eq!(enter(&mut app), []);
    answer(&mut app, make[0].clone(), Err(trouble(None, "Lost.")));
    assert_eq!(enter(&mut app), []);
    press(&mut app, KeyCode::Left);
    press(&mut app, KeyCode::Right);
    assert_eq!(enter(&mut app), make);
}

#[test]
fn an_old_chat_requires_a_choice_and_never_offers_another_company() {
    let mut app = current(json!({}), vec![]);
    key(&mut app, 'a');
    let ask = Ask::OldChats("ada".into());
    assert_eq!(key(&mut app, 'L'), std::slice::from_ref(&ask));
    let old = |id: &str, company: Option<&str>| {
        serde_json::from_value(json!({
            "id":id,"title":id,"company_id":company,"adapter":"codex","created_at":1,"updated_at":2,
            "last_message_at":NOW,"is_running":false
        }))
        .unwrap()
    };
    answer(
        &mut app,
        ask,
        Ok(Got::OldChats(vec![
            old("secret", Some("c2")),
            old("personal", None),
            old("ideas", Some("c1")),
        ])),
    );
    tab(&mut app, 2);
    assert_eq!(enter(&mut app), []);
    assert!(see(&app).contains("Choose a chat first"));
    tab(&mut app, 1);
    press(&mut app, KeyCode::Right);
    let seen = see(&app);
    assert!(
        seen.contains("Independent") && seen.contains("personal") && !seen.contains("secret"),
        "{seen}"
    );
    press(&mut app, KeyCode::Right);
    assert!(see(&app).contains("ideas"));
    press(&mut app, KeyCode::Left);
    tab(&mut app, 2);
    assert!(
        matches!(&enter(&mut app)[..], [Ask::NewThread{from:ThreadFrom::OldChat {chat_id},..}] if chat_id.as_str()=="personal")
    );
    assert_eq!(enter(&mut app), []);
}

#[test]
fn a_late_list_of_old_chats_leaves_a_new_draft_alone() {
    let mut app = current(json!({}), vec![]);
    key(&mut app, 'a');
    let ask = key(&mut app, 'L');
    key(&mut app, 'c');
    app.paste("Keep writing");
    let old = serde_json::from_value(json!({
        "id":"old","title":"Personal plans","adapter":"codex","created_at":1,"updated_at":2,
        "last_message_at":NOW,"is_running":false
    }))
    .unwrap();
    answer(&mut app, ask[0].clone(), Ok(Got::OldChats(vec![old])));
    assert!(app.chats.over.is_none());
    assert!(!see(&app).contains("Personal plans"));
    assert_eq!(app.chats.composer().unwrap().1, "Keep writing");
}

#[test]
fn fixed_words_wide_text_and_reply_costs_at_all_terminal_sizes() {
    let mut app = current(
        json!({"answer_only":true}),
        vec![
            entry(
                MAIN,
                1,
                "work",
                "",
                json!({"work":[row("working",json!({"thread":source(),"step":"writing"}))]}),
            ),
            entry(
                MAIN,
                2,
                "failure",
                "界 partial",
                json!({"run":{"id":"r","adapter":"codex","model":"gpt-6-luna",
            "status":"cancelled","created_at":1,"estimated":false,"unpriced":true,"retried":false}}),
            ),
        ],
    );
    key(&mut app, 'G');
    for mode in [ColorMode::Plain, ColorMode::Ansi256, ColorMode::TrueColor] {
        for (width, height) in [(80, 24), (100, 30), (160, 50)] {
            let seen = draw(&app, width, height, mode);
            for word in [
                "Answer only",
                "界",
                "partial",
                "Codex",
                "Price not known",
                "stopped this answer",
            ] {
                assert!(seen.contains(word), "{word} at {width}\n{seen}");
            }
            assert!(!seen.contains("$0.00"));
            let app = card(vec![row(
                "working",
                json!({"thread":source(),"step":"writing"}),
            )]);
            let seen = draw(&app, width, height, mode);
            assert!(
                seen.contains("Letter") && seen.contains("Writing"),
                "{seen}"
            );
        }
    }
}

#[test]
fn approval_and_budget_use_the_existing_dialogs() {
    use crate::actions::Dialog;
    let mut app = current(
        json!({}),
        vec![entry(MAIN, 1, "request", "", json!({"approval_id":"p"}))],
    );
    key(&mut app, 'g');
    let ask = Ask::Approval("p".into());
    assert_eq!(enter(&mut app), std::slice::from_ref(&ask));
    let approval = serde_json::from_value(json!({
        "id":"p","kind":"question","title":"Share draft?","details":"Only the letter",
        "agent_id":"ada","task_id":MAIN,"run_id":"r","blocked_task":false,"status":"pending","created_at":1,"updated_at":1
    })).unwrap();
    answer(&mut app, ask, Ok(Got::Approval(Box::new(approval))));
    assert!(matches!(&app.dialog,Some(Dialog::Approve(a)) if a.approval.id.as_str()=="p"));
    assert!(see(&app).contains("Share draft?"));
    assert_eq!(
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
        KeyAction::None
    );
    assert!(matches!(&app.dialog,Some(Dialog::Approve(a)) if !a.submitting));
    let mut app = current(
        json!({"wait":{"why":"budget_reached","scope":"company","budget_id":"b"}}),
        vec![],
    );
    key(&mut app, 'o');
    assert!(
        matches!(&app.dialog,Some(Dialog::Budget(b)) if b.scope==zerohead_core::BudgetScope::Company)
    );
    assert!(see(&app).contains("Monthly limit"));
    press(&mut app, KeyCode::Esc);
    assert!(app.dialog.is_none());
}

#[test]
fn the_chosen_card_and_files_open_without_acting_on_a_held_key() {
    let mut app = current(
        json!({}),
        vec![entry(
            MAIN,
            1,
            "card",
            "",
            json!({"card":{
                "id":"b","company_id":"c1","task_id":MAIN,"run_id":"r","agent_id":"ada","status":"active",
                "created_at":1,"kind":"checklist_card","payload":{"kind":"checklist_card","interactive":true,"title":"Plan","items":[{"label":"Review"}]}
            }}),
        )],
    );
    key(&mut app, 'g');
    enter(&mut app);
    assert!(app.ui_blocks_overlay.open && see(&app).contains("Review"));
    assert_eq!(
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
        KeyAction::None
    );
    press(&mut app, KeyCode::Esc);
    assert!(!app.ui_blocks_overlay.open);
    let mut app = current(
        json!({}),
        vec![entry(
            MAIN,
            1,
            "reply",
            "",
            json!({"attachments":[
                {"id":"f","task_id":MAIN,"kind":"image","title":"A photo","created_at":1}
            ]}),
        )],
    );
    key(&mut app, 'g');
    enter(&mut app);
    assert!(app.attachments_overlay.open && see(&app).contains("Attachments ("));
    enter(&mut app);
    assert!(app.attachments_overlay.notice.is_none());
    press(&mut app, KeyCode::Esc);
    assert!(!app.attachments_overlay.open);
}

fn history() -> AppState {
    let mut app = app();
    app.api_level = CHAT_PARITY_API_LEVEL;
    assert!(!app.visible_more_screens().contains(&Screen::StandaloneChat));
    key(&mut app, 'H');
    assert_eq!(app.screen, Screen::Home);
    assert_eq!(
        app.standalone_chat.ensure_loaded(app.api_level),
        vec![crate::standalone_chat::StandaloneChatCall::List {
            include_archived: true
        }]
    );
    let list = serde_json::from_value(json!({"chats":[
        {"id":"first","title":"Books","adapter":"pi","created_at":1,"updated_at":1,"last_message_at":1,"is_running":false},
        {"id":"old","title":"Trip","last_preview":"North","adapter":"codex","model":"hidden-model","archived_at":2,"created_at":1,"updated_at":2,"last_message_at":1,"is_running":false}
    ]})).unwrap();
    app.apply_action_result(ActionResult::StandaloneChat(Box::new(
        crate::standalone_chat::StandaloneChatResult::Listed(Ok(list)),
    )));
    key(&mut app, 'm');
    assert!(see(&app).contains("H Old chats"));
    key(&mut app, 'H');
    assert!(see(&app).contains("Books"));
    key(&mut app, '/');
    write(&mut app, "north");
    enter(&mut app);
    assert!(!see(&app).contains("Books"));
    assert!(see(&app).contains("Archived · Trip"));
    app
}

#[test]
fn history_reads_cards_and_files_then_opens_a_thread_without_sending() {
    use crate::standalone_chat::StandaloneChatCall;
    let mut app = history();
    let KeyAction::Calls(calls) = app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
    else {
        panic!("expected history calls")
    };
    assert!(matches!(&calls[..], [
        Call::StandaloneChat(StandaloneChatCall::Get {chat_id,..}),
        Call::StandaloneChat(StandaloneChatCall::LoadAttachments {..}),
        Call::StandaloneChat(StandaloneChatCall::LoadUiBlocks {..}),
    ] if chat_id.as_str() == "old"));
    app.standalone_chat.messages = serde_json::from_value(json!([{
        "id":"reply","chat_id":"old","role":"assistant","content":"Go north","status":"complete","created_at":1
    }])).unwrap();
    app.standalone_chat.ui_blocks = serde_json::from_value(json!([{
        "id":"card","chat_id":"old","turn_id":"reply","kind":"checklist_card","status":"active","created_at":1,
        "payload":{"kind":"checklist_card","title":"Packing","items":[{"label":"Hat","checked":false}],"interactive":true}
    }])).unwrap();
    app.standalone_chat.attachments = serde_json::from_value(json!([{
        "id":"map","chat_id":"old","message_id":"reply","kind":"image","title":"Route map","created_at":1
    }])).unwrap();
    let text = see(&app);
    for word in [
        "Go north",
        "Packing",
        "Hat",
        "Route map",
        "Continue with a bot",
    ] {
        assert!(text.contains(word), "{word}: {text}");
    }
    for word in ["hidden-model", "Press `u`", "m Msg"] {
        assert!(!text.contains(word));
    }
    key(&mut app, 'u');
    assert!(!app.ui_blocks_overlay.open);
    key(&mut app, 'v');
    assert!(app.attachments_overlay.open);
    press(&mut app, KeyCode::Esc);
    assert_eq!(key(&mut app, 'b'), [Ask::List(None)]);
    answer(&mut app, Ask::List(None), Ok(list(ada())));
    assert!(see(&app).contains("Ada"));
    key(&mut app, 'j');
    let asks = enter(&mut app);
    assert!(
        matches!(&asks[..], [Ask::NewThread {agent, from:ThreadFrom::OldChat{chat_id}, ..}] if agent.as_str()=="ada" && chat_id.as_str()=="old")
    );
    assert_eq!(app.screen, Screen::Chats);
    let made = serde_json::from_value(chat("new", false, 0, json!({}))).unwrap();
    assert_eq!(
        answer(&mut app, asks[0].clone(), Ok(Got::Chat(Box::new(made)))),
        []
    );
    assert_eq!(app.chats.active_task().unwrap().as_str(), "new");
    assert!(app.chats.writing);
}

#[test]
fn history_delete_defaults_to_go_back_and_stays_bound_to_the_filtered_chat() {
    let mut app = history();
    key(&mut app, 'd');
    assert!(see(&app).contains("▸ [ Go back ]"));
    assert_eq!(
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
        KeyAction::None
    );
    assert_eq!(app.standalone_chat.chats.len(), 2);
    key(&mut app, 'd');
    tab(&mut app, 1);
    assert_eq!(
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
        KeyAction::Calls(vec![Call::StandaloneChat(
            crate::standalone_chat::StandaloneChatCall::Delete {
                chat_id: "old".into()
            }
        )])
    );
}

#[test]
fn history_keeps_the_old_writer_only_below_parity() {
    let mut app = app();
    app.api_level = CHAT_PARITY_API_LEVEL - 1;
    key(&mut app, 'H');
    assert!(see(&app).contains("n New"));
    key(&mut app, 'n');
    assert!(app.standalone_chat.is_capturing_text());
}

#[test]
fn continuing_in_another_company_asks_before_switching() {
    let mut app = history();
    let mut other = app.companies[0].clone();
    other.id = "other".into();
    other.name = "North".into();
    app.standalone_chat.chats[1].company_id = Some(other.id.clone());
    app.companies.push(other.clone());
    enter(&mut app);
    key(&mut app, 'b');
    assert!(see(&app).contains("Switch to North"));
    let confirm = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(app.handle_key(confirm), KeyAction::None);
    key(&mut app, 'b');
    tab(&mut app, 1);
    assert_eq!(app.handle_key(confirm), KeyAction::SwitchCompany(other.id));
    assert!(app.chat_calls.is_empty());
}
