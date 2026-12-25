//! Chats from the keys to the picture, without a computer: the test answers what is asked.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use serde_json::{Value, json};
use zerohead_core::{
    BotEntriesPage, Company, CompanyId, ErrorCode, Event, EventFrame, StartChange, TaskId,
    ThreadFrom,
};

use super::calls::{Ask, Got, Place, Trouble};
use super::{Answer, Chats, OutState, RowId};
use crate::browse::Call;
use crate::state::{ActionPostEffect, ActionResult, AppState, ConnectionStatus, KeyAction, Screen};
use crate::theme::ColorMode;

/// Monday, 15 June 2026, 12:00 UTC.
const NOW: i64 = 1_781_524_800_000;
const MINUTE: i64 = 60_000;

fn bot(id: &str, name: &str, more: Value) -> Value {
    let mut row = json!({
        "agent_id": id, "name": name, "title": "", "adapter": "claude_code", "state": "idle",
        "task_id": format!("main-{id}"), "unread": 0, "generation": 1, "last_seq": 0,
        "last_read_seq": 0, "last_at": NOW - 5 * MINUTE, "pinned": false, "muted": false,
        "lead": false, "threads_return": "ask", "owner_per_hour": 30, "threads": [],
        "archived_threads": 0,
    });
    merge(&mut row, more);
    row
}

fn merge(to: &mut Value, from: Value) {
    if let (Value::Object(to), Value::Object(from)) = (to, from) {
        to.extend(from);
    }
}

fn thread(id: &str, title: &str, state: &str, last_at: i64) -> Value {
    json!({
        "task_id": id, "number": 7, "title": title, "title_source": "auto", "state": state,
        "by_bot": false, "last_at": last_at, "unread": 0, "generation": 1, "last_seq": 4,
        "last_read_seq": 4, "cost_e7": 0, "unpriced": false, "brought": false,
    })
}

fn chat(task: &str, main: bool, last: i64, more: Value) -> Value {
    let mut chat = json!({
        "task_id": task, "agent_id": "ada", "number": 3, "title": "Launch plan",
        "title_source": "auto", "is_main": main, "by_bot": false, "generation": 1,
        "last_seq": last, "last_read_seq": 0, "unread": 0, "state": "done",
        "model": {"model_from": "bot", "effort_from": "bot"}, "asks": [],
    });
    merge(&mut chat, more);
    chat
}

fn entry(task: &str, seq: i64, kind: &str, text: &str, more: Value) -> Value {
    let mut entry = json!({
        "task_id": task, "seq": seq, "generation": 1, "kind": kind, "at": NOW - 60 * MINUTE + seq,
        "starred": false, "text": text,
    });
    merge(&mut entry, more);
    entry
}

fn page(chat: Value, entries: Vec<Value>, before: bool, after: bool) -> Got {
    let page: BotEntriesPage = serde_json::from_value(json!({
        "chat": chat, "entries": entries, "has_before": before, "has_after": after, "revision": 5,
    }))
    .unwrap();
    Got::Page(Box::new(page))
}

fn app() -> AppState {
    let company = CompanyId::from("c1");
    AppState {
        connection: ConnectionStatus::Connected,
        api_level: super::BOT_CHATS_API_LEVEL,
        companies: vec![Company {
            id: company.clone(),
            name: "Acme".into(),
            created_at: 1,
            updated_at: 1,
        }],
        active_company_id: Some(company),
        ..AppState::default()
    }
}

fn asks_of(calls: Vec<Call>) -> Vec<Ask> {
    calls
        .into_iter()
        .filter_map(|call| match call {
            Call::Chats(request) => Some(request.ask),
            _ => None,
        })
        .collect()
}

fn press_with(app: &mut AppState, code: KeyCode, modifiers: KeyModifiers) -> Vec<Ask> {
    // The keys go by what is on the screen.
    draw(app, 100, 30, ColorMode::Plain);
    let mut calls = match app.handle_key(KeyEvent::new(code, modifiers)) {
        KeyAction::Calls(calls) => calls,
        _ => Vec::new(),
    };
    calls.append(&mut app.chat_calls);
    asks_of(calls)
}

fn press(app: &mut AppState, code: KeyCode) -> Vec<Ask> {
    press_with(app, code, KeyModifiers::NONE)
}

fn key(app: &mut AppState, ch: char) -> Vec<Ask> {
    press(app, KeyCode::Char(ch))
}

fn write(app: &mut AppState, text: &str) {
    for ch in text.chars() {
        assert_eq!(key(app, ch), []);
    }
}

fn answer(app: &mut AppState, ask: Ask, result: Result<Got, Trouble>) -> Vec<Ask> {
    let screen = app.chats.screen;
    answer_to(app, screen, ask, result)
}

fn answer_to(app: &mut AppState, screen: u64, ask: Ask, result: Result<Got, Trouble>) -> Vec<Ask> {
    let answer = Answer {
        screen,
        ask,
        result,
    };
    match app.apply_action_result(ActionResult::Chats(Box::new(answer))) {
        ActionPostEffect::Calls(calls) => asks_of(calls),
        _ => Vec::new(),
    }
}

fn list(bots: Vec<Value>) -> Got {
    Got::List(serde_json::from_value(json!({"ready": true, "bots": bots, "revision": 5})).unwrap())
}

fn draw(app: &AppState, width: u16, height: u16, mode: ColorMode) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal
        .draw(|frame| crate::ui::render(frame, app, NOW, mode))
        .unwrap();
    let buffer = terminal.backend().buffer().clone();
    (0..height)
        .map(|y| {
            let row: String = (0..width).map(|x| buffer[(x, y)].symbol()).collect();
            format!("{}\n", row.trim_end())
        })
        .collect()
}

fn see(app: &AppState) -> String {
    draw(app, 100, 40, ColorMode::Plain)
}

/// Without the marks of what was read, which go with any key that leaves a chat.
fn other(mut asks: Vec<Ask>) -> Vec<Ask> {
    asks.retain(|ask| !matches!(ask, Ask::Read { .. }));
    asks
}

/// The words of the screen without the sidebar, where the lines break and the mark of the chosen
/// entry. The top of a dialog covers the line beside the sidebar, and its title is read too.
fn said(app: &AppState) -> String {
    see(app)
        .lines()
        .map(|line| line.split_once(['│', '┃']).map_or(line, |(_, words)| words))
        .flat_map(str::split_whitespace)
        .filter(|word| *word != "▌")
        .collect::<Vec<_>>()
        .join(" ")
}

/// Chats with these bots, as after `A`.
fn opened(bots: Vec<Value>) -> AppState {
    let mut app = app();
    assert_eq!(key(&mut app, 'A'), [Ask::List(None)]);
    assert_eq!(app.screen, Screen::Chats);
    assert_eq!(answer(&mut app, Ask::List(None), Ok(list(bots))), []);
    app
}

fn ada() -> Vec<Value> {
    vec![bot("ada", "Ada", json!({}))]
}

/// The first bot's main chat with this page.
fn talking(chat: Value, entries: Vec<Value>, before: bool) -> AppState {
    let task = chat["task_id"].as_str().unwrap().to_owned();
    let main = chat["is_main"].as_bool().unwrap();
    let bots = if main {
        ada()
    } else {
        vec![bot(
            "ada",
            "Ada",
            json!({"threads": [thread(&task, "Launch plan", "done", NOW)]}),
        )]
    };
    let mut app = opened(bots);
    if !main {
        press(&mut app, KeyCode::Down);
    }
    let asks = press(&mut app, KeyCode::Enter);
    assert_eq!(asks.len(), 1);
    answer(
        &mut app,
        asks[0].clone(),
        Ok(page(chat, entries, before, false)),
    );
    app
}

fn main_chat(last: i64, more: Value) -> Value {
    chat("main-ada", true, last, more)
}

fn trouble(code: Option<ErrorCode>, words: &str) -> Trouble {
    Trouble {
        code,
        words: words.into(),
    }
}

fn event(app: &mut AppState, event: Event) -> Vec<Ask> {
    let frame = EventFrame {
        seq: 1,
        company_id: CompanyId::from("c1"),
        event,
    };
    app.apply_event(&frame);
    asks_of(std::mem::take(&mut app.chat_calls))
}

fn changed(agent: &str, task: &str, revision: i64) -> Event {
    Event::BotChatChanged {
        agent_id: agent.into(),
        task_id: Some(task.into()),
        generation: 1,
        last_seq: 9,
        last_read_seq: 0,
        revision,
    }
}

#[test]
fn it_opens_from_its_level_on_and_nothing_changes_below() {
    let mut old = app();
    old.api_level = super::BOT_CHATS_API_LEVEL - 1;
    assert!(!old.visible_more_screens().contains(&Screen::Chats));
    assert_eq!(key(&mut old, 'A'), []);
    assert_eq!(old.screen, Screen::Home);
    assert!(app().visible_more_screens().contains(&Screen::Chats));
    // From More too.
    let mut app = app();
    key(&mut app, 'm');
    assert_eq!(key(&mut app, 'A'), [Ask::List(None)]);
}

#[test]
fn its_key_leads_back_to_the_list_and_other_screens_keep_the_place() {
    let entries = vec![entry("main-ada", 1, "reply", "Hi", json!({}))];
    let mut app = talking(main_chat(1, json!({"last_read_seq": 1})), entries, false);
    key(&mut app, '2');
    assert_eq!(app.screen, Screen::Tasks);
    // Nothing changed meanwhile, so nothing is asked.
    assert_eq!(key(&mut app, 'A'), []);
    assert!(app.chats.open.is_some());
    assert_eq!(key(&mut app, 'A'), []);
    assert!(app.chats.open.is_none());
}

#[test]
fn the_list_says_what_each_bot_does_and_keeps_threads_behind_a_toggle() {
    let mut app = opened(vec![
        bot(
            "ada",
            "Ada",
            json!({
                "lead": true, "unread": 2, "preview": {"kind": "reply", "text": "The plan is ready"},
                "threads": [
                    thread("t1", "Old one", "done", NOW - 9000),
                    thread("t2", "Broken", "failed", NOW - 8000),
                    thread("t3", "Going", "working", NOW - 7000),
                    thread("t4", "Older one", "done", NOW - 9500),
                    thread("t5", "Empty", "not_sent", NOW),
                ],
            }),
        ),
        bot(
            "bo",
            "Bo",
            json!({"state": "held", "doing": {"is": "waits", "wait": {"why": "budget_reached", "budget_id": "b", "scope": "agent"}}}),
        ),
        bot("cy", "Cy", json!({"state": "paused"})),
    ]);
    let seen = see(&app);
    for words in [
        "Ada  lead",
        "2 new",
        "11:55",
        "The plan is ready",
        "▲ Broken",
        "Failed",
        "● Going",
        "Working",
        "✓ Old one",
        "1 more",
        "▲ Held, budget used up",
        "Paused",
    ] {
        assert!(seen.contains(words), "{words} in\n{seen}");
    }
    assert!(!seen.contains("Older one") && !seen.contains("Empty"));
    // Needs you, working, done; then the toggle.
    let order: Vec<_> = ["Broken", "Going", "Old one", "1 more"]
        .iter()
        .map(|words| seen.find(words).unwrap())
        .collect();
    assert!(order.is_sorted());
    for _ in 0..4 {
        press(&mut app, KeyCode::Down);
    }
    assert_eq!(app.chats.chosen_row(), Some(RowId::More("ada".into())));
    assert_eq!(press(&mut app, KeyCode::Enter), []);
    assert!(see(&app).contains("Older one"));
}

#[test]
fn a_change_asks_for_that_bot_alone_and_only_once_at_a_time() {
    let mut app = opened(vec![
        bot("ada", "Ada", json!({})),
        bot("bo", "Bo", json!({})),
    ]);
    // Known already.
    assert_eq!(event(&mut app, changed("bo", "main-bo", 5)), []);
    let ask = Ask::List(Some(vec!["bo".into()]));
    assert_eq!(
        event(&mut app, changed("bo", "main-bo", 6)),
        std::slice::from_ref(&ask)
    );
    // While it is on its way the next ones wait, and are asked for together.
    assert_eq!(event(&mut app, changed("ada", "main-ada", 7)), []);
    assert_eq!(event(&mut app, changed("bo", "main-bo", 8)), []);
    let news = bot(
        "bo",
        "Bo",
        json!({"last_at": NOW, "preview": {"kind": "owner", "text": "Hi"}}),
    );
    let got = list(vec![news]);
    assert_eq!(
        answer(&mut app, ask, Ok(got)),
        [Ask::List(Some(vec!["ada".into(), "bo".into()]))]
    );
    let seen = see(&app);
    assert!(seen.contains("You: Hi"));
    assert!(seen.find("Bo").unwrap() < seen.find("Ada").unwrap());
    // On another screen nothing is asked, and opening Chats asks for what changed.
    app.screen = Screen::Home;
    assert_eq!(event(&mut app, changed("bo", "main-bo", 9)), []);
}

#[test]
fn not_ready_and_no_bots_are_said_in_words() {
    let mut app = opened(Vec::new());
    assert!(see(&app).contains("No bots yet."));
    app.chats.ready = false;
    assert!(see(&app).contains("Chats could not be prepared"));
}

#[test]
fn a_switch_drops_answers_that_were_on_their_way() {
    let mut app = opened(ada());
    let before = app.chats.screen;
    app.chats = Chats::default();
    let got = list(vec![bot("zed", "Zed", json!({}))]);
    assert_eq!(answer_to(&mut app, before, Ask::List(None), Ok(got)), []);
    assert!(app.chats.bots.is_empty() && !app.chats.loaded);
}

#[test]
fn every_kind_of_entry_has_words() {
    let run = |status: &str, more: Value| {
        let mut run = json!({"id": "r", "status": status, "created_at": 1, "estimated": false,
            "unpriced": false, "retried": false, "adapter": "claude_code"});
        merge(&mut run, more);
        run
    };
    let t = "main-ada";
    let task = json!({"id": "w", "number": 12, "title": "Write it", "kind": "work", "status": "in_progress"});
    let source = json!({"task_id": "t1", "number": 4, "title": "Side talk", "is_main": false});
    let cases = [
        (
            entry(t, 1, "owner", "Hello Ada", json!({"waiting": true})),
            vec!["You · ", "Hello Ada", "Not answered yet"],
        ),
        (
            entry(
                t,
                1,
                "owner",
                "And this",
                json!({"reply_to": {"seq": 1, "kind": "reply", "text": "Before"}}),
            ),
            vec!["│ Ada: Before", "And this"],
        ),
        (
            entry(t, 1, "reply", "**Good** day", json!({"starred": true})),
            vec!["Ada · ", "★", "Good day"],
        ),
        (
            entry(
                t,
                1,
                "reply",
                "",
                json!({"run": run("succeeded", json!({}))}),
            ),
            vec!["Finished without a message."],
        ),
        (
            entry(t, 1, "reply", "Start", json!({"more": true})),
            vec!["This is only the start. e shows all of it."],
        ),
        (
            entry(t, 1, "message", "From there", json!({"source": source})),
            vec!["From “Side talk”", "From there"],
        ),
        (
            entry(t, 1, "brought", "Decided", json!({"source": source})),
            vec!["You brought this over from “Side talk”", "Decided"],
        ),
        (
            entry(t, 1, "request", "", json!({"approval_id": "ap"})),
            vec!["Ada asks for something long. Enter reads it."],
        ),
        (
            entry(t, 1, "work", "", json!({"task": task})),
            vec!["Started work: 12 Write it", "● Working"],
        ),
        (
            entry(t, 1, "handoff", "", json!({"task": task})),
            vec!["Asked another bot: 12 Write it"],
        ),
        (
            entry(t, 1, "result", "It is done", json!({"task": task})),
            vec!["Got a result: 12", "It is done"],
        ),
        (
            entry(
                t,
                1,
                "summary",
                "Long ago",
                json!({"summary": {"id": 1, "kind": "older", "state": "done", "through_seq": 1, "at": 1}}),
            ),
            vec!["Older messages were summarised up to here. e reads it."],
        ),
        (
            entry(
                t,
                1,
                "summary",
                "",
                json!({"summary": {"id": 1, "kind": "older", "state": "failed", "problem": "too_long", "through_seq": 1, "at": 1}}),
            ),
            vec!["were not summarised: the messages are too long"],
        ),
        (
            entry(t, 1, "reset", "", json!({})),
            vec!["Fresh start. Ada does not know what is above."],
        ),
        (
            entry(t, 1, "notice", "It costs $0.02", json!({})),
            vec!["It costs $0.02"],
        ),
        (
            entry(t, 1, "note", "A thread was made", json!({})),
            vec!["A thread was made"],
        ),
        (
            entry(
                t,
                1,
                "failure",
                "",
                json!({"run": run("cancelled", json!({}))}),
            ),
            vec!["You stopped this answer."],
        ),
        (
            entry(
                t,
                1,
                "failure",
                "",
                json!({"run": run("failed", json!({"error": "exited with code 1: no credit"}))}),
            ),
            vec!["Ada could not answer: no credit."],
        ),
        (
            entry(
                t,
                1,
                "failure",
                "",
                json!({"run": run("timed_out", json!({"ended_by_time": 600_000}))}),
            ),
            vec!["it reached 10 minutes"],
        ),
    ];
    for (entry, wanted) in cases {
        let app = talking(main_chat(1, json!({})), vec![entry], false);
        let seen = see(&app);
        for words in wanted {
            assert!(seen.contains(words), "{words} in\n{seen}");
        }
        for word in [" run ", "lane", "generation", "token"] {
            assert!(!seen.contains(word), "{word} in\n{seen}");
        }
    }
    let app = talking(
        main_chat(2, json!({})),
        vec![
            entry(t, 1, "owner", "Kept", json!({})),
            entry(t, 2, "taken_back", "", json!({})),
        ],
        false,
    );
    assert!(see(&app).contains("Kept"));
}

#[test]
fn each_hold_says_what_to_press_and_the_key_does_it() {
    let root = json!({"id": "root", "kind": "owner_message", "used": 12, "allowed": 12, "bounded": true, "held": true, "revision": 3});
    let waits = |wait: Value| main_chat(1, json!({"wait": wait, "state": "waiting"}));
    let words = vec![entry(
        "main-ada",
        1,
        "owner",
        "Go",
        json!({"waiting": true}),
    )];
    let mut app = talking(
        waits(json!({"why": "run_limit", "root": root})),
        words.clone(),
        false,
    );
    assert!(said(&app).contains("which is the limit. Continue allows 12 more. o: Continue."));
    assert_eq!(
        key(&mut app, 'o'),
        [Ask::Continue {
            task: "main-ada".into(),
            root: "root".into(),
            revision: 3
        }]
    );
    // One press, one call.
    assert_eq!(key(&mut app, 'o'), []);

    let mut app = talking(waits(json!({"why": "paused"})), words.clone(), false);
    assert!(said(&app).contains("o: Resume."));
    assert_eq!(key(&mut app, 'o'), [Ask::Resume("ada".into())]);

    let mut app = talking(
        waits(json!({"why": "owner_limit", "per_hour": 0})),
        words.clone(),
        false,
    );
    key(&mut app, 'o');
    assert!(see(&app).contains("Messages an hour"));

    let mut app = talking(
        waits(json!({"why": "not_connected", "adapter": "claude_code"})),
        words.clone(),
        false,
    );
    key(&mut app, 'o');
    assert_eq!(app.screen, Screen::Settings);

    // It ends by itself: said, and nothing to press.
    let mut app = talking(
        waits(json!({"why": "threads_busy", "threads": []})),
        words,
        false,
    );
    assert!(said(&app).contains("three threads are working already"));
    assert_eq!(key(&mut app, 'o'), []);
}

#[test]
fn a_message_keeps_its_key_so_a_lost_answer_never_writes_twice() {
    let mut app = talking(
        main_chat(1, json!({})),
        vec![entry("main-ada", 1, "reply", "Hi", json!({}))],
        false,
    );
    // Without c nothing is written.
    assert_eq!(press(&mut app, KeyCode::Enter), []);
    key(&mut app, 'c');
    write(&mut app, "One");
    press_with(&mut app, KeyCode::Char('j'), KeyModifiers::CONTROL);
    write(&mut app, "two q");
    let asks = press(&mut app, KeyCode::Enter);
    let [Ask::Send(first)] = asks.as_slice() else {
        panic!("{asks:?}")
    };
    assert_eq!(first.body, "One\ntwo q");
    // Held, Enter sends nothing more. A second message waits for the first.
    assert_eq!(press(&mut app, KeyCode::Enter), []);
    write(&mut app, "Next");
    assert_eq!(press(&mut app, KeyCode::Enter), []);
    assert!(see(&app).contains("Waiting to be sent"));

    let lost = trouble(None, "closed");
    assert_eq!(answer(&mut app, Ask::Send(first.clone()), Err(lost)), []);
    assert!(
        app.chats
            .out
            .iter()
            .all(|out| matches!(out.state, OutState::Failed(_)))
    );
    assert!(see(&app).contains("does not write it twice"));
    press(&mut app, KeyCode::Esc);
    let again = key(&mut app, 'y');
    let [Ask::Send(second)] = again.as_slice() else {
        panic!("{again:?}")
    };
    assert_eq!((&second.key, &second.body), (&first.key, &first.body));

    let sent = serde_json::from_value(json!({
        "entry": entry("main-ada", 2, "owner", "One\ntwo q", json!({"waiting": true})),
        "duplicate": true, "chat": main_chat(2, json!({})),
    }))
    .unwrap();
    answer(&mut app, again[0].clone(), Ok(Got::Sent(Box::new(sent))));
    assert_eq!(app.chats.out.len(), 1);
    assert_eq!(app.chats.open.as_ref().unwrap().entries.len(), 2);
}

#[test]
fn a_draft_stays_with_its_chat_and_a_reply_is_quoted() {
    let entries = vec![entry("main-ada", 1, "reply", "What colour?", json!({}))];
    let mut app = talking(main_chat(1, json!({})), entries, false);
    key(&mut app, 'R');
    assert!(see(&app).contains("Replying to Ada: What colour?"));
    write(&mut app, "Blue");
    press(&mut app, KeyCode::Esc);
    assert!(see(&app).contains("Not sent: Blue"));
    press(&mut app, KeyCode::Esc);
    assert!(app.chats.open.is_none());
    press(&mut app, KeyCode::Char('j'));
    press(&mut app, KeyCode::Enter);
    let got = page(
        main_chat(1, json!({})),
        vec![entry("main-ada", 1, "reply", "What colour?", json!({}))],
        false,
        false,
    );
    let ask = Ask::Page {
        task: "main-ada".into(),
        place: Place::Newest { known_to: None },
    };
    answer(&mut app, ask, Ok(got));
    key(&mut app, 'c');
    let asks = press(&mut app, KeyCode::Enter);
    assert!(
        matches!(&asks[..], [Ask::Send(params)] if params.body == "Blue" && params.reply_to_seq == Some(1))
    );
}

#[test]
fn a_paste_is_text_and_never_sends() {
    let mut app = talking(main_chat(0, json!({})), Vec::new(), false);
    app.paste("not\nhere");
    assert!(!app.takes_paste());
    key(&mut app, 'c');
    assert!(app.takes_paste());
    app.paste("first\r\nsecond\n");
    assert!(app.chat_calls.is_empty() && app.chats.out.is_empty());
    assert_eq!(app.chats.composer().unwrap().1, "first\nsecond\n");
}

#[test]
fn too_long_and_offline_keep_what_was_written() {
    let mut app = talking(main_chat(0, json!({})), Vec::new(), false);
    key(&mut app, 'c');
    app.paste(&"x".repeat(64_002));
    assert_eq!(press(&mut app, KeyCode::Enter), []);
    assert!(see(&app).contains("2 characters too long"));
    app.chats.set_composer("Short".into());
    app.connection = ConnectionStatus::Reconnecting;
    assert_eq!(press(&mut app, KeyCode::Enter), []);
    assert_eq!(app.chats.composer().unwrap().1, "Short");
}

fn long_chat(count: i64, from: i64) -> Vec<Value> {
    (from..from + count)
        .map(|seq| {
            entry(
                "main-ada",
                seq,
                "reply",
                &format!("Message {seq}"),
                json!({}),
            )
        })
        .collect()
}

#[test]
fn older_messages_do_not_move_the_line_being_read() {
    let chat = main_chat(60, json!({"last_read_seq": 60}));
    let mut app = talking(chat.clone(), long_chat(20, 41), true);
    assert!(see(&app).contains("Message 60"));
    for _ in 0..19 {
        press(&mut app, KeyCode::Up);
    }
    let before = draw(&app, 100, 30, ColorMode::Plain);
    assert!(before.contains("Message 41"));
    let row = |seen: &str, words: &str| seen.lines().position(|line| line.contains(words));
    let ask = Ask::Page {
        task: "main-ada".into(),
        place: Place::Before(41),
    };
    assert_eq!(key(&mut app, 'p'), std::slice::from_ref(&ask));
    assert_eq!(key(&mut app, 'p'), []);
    answer(
        &mut app,
        ask,
        Ok(page(chat, long_chat(20, 21), true, false)),
    );
    let after = draw(&app, 100, 30, ColorMode::Plain);
    assert_eq!(
        row(&before, "Message 43"),
        row(&after, "Message 43"),
        "{before}\n{after}"
    );
    press(&mut app, KeyCode::PageUp);
    assert!(draw(&app, 100, 30, ColorMode::Plain).contains("Message 38"));
    key(&mut app, 'G');
    assert!(see(&app).contains("Message 60"));
}

#[test]
fn what_comes_while_he_reads_back_is_counted_and_moves_nothing() {
    let mut app = talking(
        main_chat(30, json!({"last_read_seq": 30})),
        long_chat(30, 1),
        false,
    );
    key(&mut app, 'g');
    let before = draw(&app, 100, 30, ColorMode::Plain);
    assert!(before.contains("Message 1") && !before.contains("below"));
    let asks = event(&mut app, changed("ada", "main-ada", 6));
    let ask = asks.into_iter().find(|ask| matches!(ask, Ask::Page { .. }));
    let entries = long_chat(32, 1);
    let news = page(
        main_chat(32, json!({"last_read_seq": 30})),
        entries,
        false,
        false,
    );
    answer(&mut app, ask.unwrap(), Ok(news));
    let after = draw(&app, 100, 30, ColorMode::Plain);
    assert!(
        after.contains("2 new messages below. G shows them."),
        "{after}"
    );
    assert_eq!(before.find("Message 1"), after.find("Message 1"));
    key(&mut app, 'G');
    assert!(!see(&app).contains("below. G"));
}

#[test]
fn only_what_was_on_the_screen_is_read_and_it_is_told_once() {
    let mut app = talking(
        main_chat(30, json!({"unread": 30})),
        long_chat(30, 1),
        false,
    );
    draw(&app, 100, 30, ColorMode::Plain);
    app.poll_chats();
    let asks = asks_of(std::mem::take(&mut app.chat_calls));
    let [Ask::Read { through, .. }] = asks.as_slice() else {
        panic!("{asks:?}")
    };
    assert!(*through > 1 && *through < 30, "{through}");
    app.poll_chats();
    assert!(app.chat_calls.is_empty());
    // Behind a dialog nothing is read.
    key(&mut app, 'G');
    app.chats.poll();
    app.chats.open.as_mut().unwrap().told = 0;
    app.help_open = true;
    draw(&app, 100, 30, ColorMode::Plain);
    app.poll_chats();
    assert!(app.chat_calls.is_empty());
}

#[test]
fn stop_asks_which_way_and_opens_on_go_back() {
    let reply = json!({"id": "r9", "status": "running", "created_at": 1, "estimated": false, "unpriced": false, "retried": false});
    let going = main_chat(1, json!({"reply": reply, "state": "working"}));
    let words = vec![entry("main-ada", 1, "owner", "Go", json!({}))];
    let mut app = talking(going, words, false);
    assert!(see(&app).contains("Ada is answering"));
    key(&mut app, 'x');
    let seen = see(&app);
    assert!(
        seen.contains("▸ [ Go back ]")
            && seen.contains("Stop the reply")
            && seen.contains("Stop everything")
    );
    assert_eq!(press(&mut app, KeyCode::Enter), []);
    assert!(app.chats.over.is_none());
    // The same press, held, does nothing more.
    assert_eq!(press(&mut app, KeyCode::Enter), []);
    key(&mut app, 'x');
    press(&mut app, KeyCode::Tab);
    let ask = Ask::StopReply {
        task: "main-ada".into(),
        run: "r9".into(),
    };
    assert_eq!(press(&mut app, KeyCode::Enter), std::slice::from_ref(&ask));
    assert_eq!(press(&mut app, KeyCode::Enter), []);
    answer(
        &mut app,
        ask,
        Err(trouble(Some(ErrorCode::Conflict), "It ended already.")),
    );
    assert!(see(&app).contains("It ended already."));
    press(&mut app, KeyCode::Tab);
    assert_eq!(
        press(&mut app, KeyCode::Enter),
        [Ask::Stop("main-ada".into())]
    );
}

#[test]
fn threads_start_from_here_from_a_message_or_from_nothing() {
    let entries = vec![
        entry("main-ada", 1, "reply", "One", json!({})),
        entry("main-ada", 2, "reply", "Two", json!({})),
    ];
    let mut app = talking(main_chat(2, json!({})), entries, false);
    press(&mut app, KeyCode::Up);
    let asks = key(&mut app, 'T');
    assert!(
        matches!(
            &asks[..],
            [Ask::NewThread {
                from: ThreadFrom::Entry { seq: 1 },
                ..
            }]
        ),
        "{asks:?}"
    );
    let made = serde_json::from_value(chat(
        "t9",
        false,
        0,
        json!({"title": "New thread", "state": "not_sent"}),
    ))
    .unwrap();
    let asks = answer(&mut app, asks[0].clone(), Ok(Got::Chat(Box::new(made))));
    assert_eq!(other(asks), []);
    assert_eq!(app.chats.active_task(), Some(&TaskId::from("t9")));
    assert!(app.chats.writing);
    // Back to the message it came from.
    press(&mut app, KeyCode::Esc);
    let asks = press(&mut app, KeyCode::Esc);
    assert!(matches!(&asks[..], [Ask::Page { task, .. }] if task.as_str() == "main-ada"));

    let mut app = opened(ada());
    key(&mut app, '.');
    let asks = key(&mut app, 'e');
    assert!(matches!(
        &asks[..],
        [Ask::NewThread {
            from: ThreadFrom::Nothing,
            ..
        }]
    ));
}

#[test]
fn bring_over_shows_the_exact_text_and_asks_about_memory() {
    let mut app = talking(
        chat("t1", false, 4, json!({})),
        vec![entry("t1", 4, "reply", "We chose blue", json!({}))],
        false,
    );
    let ask = Ask::LastReply { task: "t1".into() };
    assert_eq!(key(&mut app, 'b'), std::slice::from_ref(&ask));
    answer(
        &mut app,
        ask,
        Ok(Got::Preview {
            text: "We chose blue".into(),
            chat: Box::new(serde_json::from_value(chat("t1", false, 4, json!({}))).unwrap()),
        }),
    );
    let seen = see(&app);
    assert!(
        seen.contains("Exactly this text goes to the main chat")
            && seen.contains("[ ] Also remember it, in memory.md")
    );
    // Enter in the text is a new line.
    assert_eq!(press(&mut app, KeyCode::Enter), []);
    press(&mut app, KeyCode::Tab);
    key(&mut app, ' ');
    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::Tab);
    let asks = press(&mut app, KeyCode::Enter);
    let [Ask::Bring(params)] = asks.as_slice() else {
        panic!("{asks:?}")
    };
    assert_eq!(params.text, "We chose blue");
    assert_eq!(
        (params.to_memory, params.expected_last_seq),
        (Some(true), Some(4))
    );
    assert_eq!(press(&mut app, KeyCode::Enter), []);
}

#[test]
fn archive_says_what_is_open_before_it_stops_it() {
    let mut app = talking(
        chat("t1", false, 4, json!({})),
        vec![entry("t1", 4, "reply", "Hi", json!({}))],
        false,
    );
    key(&mut app, 'a');
    let ask = Ask::Archive {
        task: "t1".into(),
        confirm: false,
    };
    assert_eq!(key(&mut app, 'z'), std::slice::from_ref(&ask));
    let open = json!({"archived": false, "open": {"running": 1, "waiting": 0, "asks": 2}, "chat": chat("t1", false, 4, json!({}))});
    answer(
        &mut app,
        ask,
        Ok(Got::Archive(Box::new(
            serde_json::from_value(open).unwrap(),
        ))),
    );
    assert!(see(&app).contains("1 answer or piece of work going and 2"));
    press(&mut app, KeyCode::Tab);
    let ask = Ask::Archive {
        task: "t1".into(),
        confirm: true,
    };
    assert_eq!(press(&mut app, KeyCode::Enter), std::slice::from_ref(&ask));
    let done = json!({"archived": true, "chat": chat("t1", false, 4, json!({}))});
    let asks = answer(
        &mut app,
        ask,
        Ok(Got::Archive(Box::new(
            serde_json::from_value(done).unwrap(),
        ))),
    );
    // To the main chat, and the thread is out of the list.
    let asks = other(asks);
    assert!(matches!(&asks[..], [Ask::Page { task, .. }] if task.as_str() == "main-ada"));
    assert!(app.chats.bots[0].threads.is_empty());
    assert_eq!(app.chats.bots[0].archived_threads, 1);
}

#[test]
fn the_start_of_a_thread_can_be_read_changed_and_left_out() {
    let start =
        json!({"source": "summary", "text": "- We sell tea\n- In May", "can_return": false});
    let mut app = talking(
        chat("t1", false, 1, json!({"start": start})),
        vec![entry("t1", 1, "owner", "Hi", json!({}))],
        false,
    );
    assert!(see(&app).contains("Starts from what was said in the main chat. e reads it."));
    key(&mut app, 's');
    key(&mut app, 'e');
    assert!(see(&app).contains("• We sell tea"));
    key(&mut app, 's');
    assert_eq!(
        key(&mut app, 'w'),
        [Ask::SetStart {
            task: "t1".into(),
            start: StartChange::Without
        }]
    );
}

#[test]
fn a_question_is_answered_with_a_choice_that_he_makes() {
    let question = json!({"id": "i1", "kind": "decision", "source": "agent", "title": "Which one?", "body": "Pick", "options": ["Red", "Blue"], "agent_id": "ada", "created_at": NOW, "updated_at": NOW});
    let mut app = talking(
        main_chat(1, json!({"asks": [question], "state": "needs"})),
        vec![entry("main-ada", 1, "reply", "Hm", json!({}))],
        false,
    );
    let seen = see(&app);
    assert!(
        seen.contains("▲ Ada asks") && seen.contains("• Red"),
        "{seen}"
    );
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Enter);
    let to_send = |app: &mut AppState| {
        for _ in 0..4 {
            if see(app).contains("▸ [ Send ]") {
                return;
            }
            press(app, KeyCode::Tab);
        }
        panic!("no button:\n{}", see(app));
    };
    to_send(&mut app);
    assert_eq!(press(&mut app, KeyCode::Enter), []);
    assert!(see(&app).contains("Choose one, or write your answer."));
    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::Right);
    press(&mut app, KeyCode::Right);
    to_send(&mut app);
    let asks = press(&mut app, KeyCode::Enter);
    assert!(
        matches!(&asks[..], [Ask::Answer { choice: Some(choice), body: None, .. }] if choice == "Blue"),
        "{asks:?}"
    );
}

#[test]
fn finding_filters_names_at_once_and_opens_the_place_of_a_message() {
    let mut app = opened(vec![
        bot("ada", "Ada", json!({})),
        bot("bo", "Bo", json!({})),
    ]);
    key(&mut app, '/');
    write(&mut app, "bo");
    let seen = see(&app);
    assert!(!seen.contains("Ada") && seen.contains("Enter searches all messages."));
    let ask = Ask::Search {
        query: "bo".into(),
        cursor: None,
    };
    assert_eq!(press(&mut app, KeyCode::Enter), std::slice::from_ref(&ask));
    let found = json!({"hits": [{"agent_id": "ada", "bot": "Ada", "task_id": "t1", "thread": "Boats", "archived": false, "seq": 7, "kind": "reply", "at": NOW, "text": "a bo-at"}]});
    answer(
        &mut app,
        ask,
        Ok(Got::Search(serde_json::from_value(found).unwrap())),
    );
    assert!(see(&app).contains("Ada / Boats"));
    press(&mut app, KeyCode::Down);
    let place = Ask::Page {
        task: "t1".into(),
        place: Place::Around(7),
    };
    assert_eq!(
        press(&mut app, KeyCode::Enter),
        std::slice::from_ref(&place)
    );
    let entries = (1..30)
        .map(|seq| entry("t1", seq, "reply", &format!("Line {seq}"), json!({})))
        .collect();
    answer(
        &mut app,
        place,
        Ok(page(
            chat("t1", false, 60, json!({"last_read_seq": 60})),
            entries,
            false,
            true,
        )),
    );
    let seen = draw(&app, 100, 30, ColorMode::Plain);
    assert!(
        seen.contains("▌ Line 7") || seen.contains("Line 7"),
        "{seen}"
    );
    assert_eq!(
        key(&mut app, 'n'),
        [Ask::Page {
            task: "t1".into(),
            place: Place::After(29)
        }]
    );
}

#[test]
fn a_waiting_message_can_be_taken_back_into_the_box() {
    let mut app = talking(
        main_chat(1, json!({"state": "waiting"})),
        vec![entry(
            "main-ada",
            1,
            "owner",
            "Oops",
            json!({"waiting": true}),
        )],
        false,
    );
    key(&mut app, 'a');
    let ask = Ask::TakeBack {
        task: "main-ada".into(),
        seq: 1,
    };
    assert_eq!(key(&mut app, 'k'), std::slice::from_ref(&ask));
    let back = json!({"body": "Oops", "chat": main_chat(2, json!({}))});
    answer(
        &mut app,
        ask,
        Ok(Got::TakenBack(Box::new(
            serde_json::from_value(back).unwrap(),
        ))),
    );
    assert_eq!(app.chats.composer().unwrap().1, "Oops");
}

#[test]
fn a_summary_that_failed_is_asked_for_again_on_its_line() {
    let summary = json!({"id": 4, "kind": "older", "state": "failed", "problem": "failed", "through_seq": 1, "at": 1});
    let entries = vec![
        entry("main-ada", 1, "reply", "Hi", json!({})),
        entry("main-ada", 2, "summary", "", json!({"summary": summary})),
    ];
    let mut app = talking(
        main_chat(2, json!({"summary": summary, "last_read_seq": 2})),
        entries,
        false,
    );
    assert!(see(&app).contains("y Try again"));
    let task: TaskId = "main-ada".into();
    assert_eq!(key(&mut app, 'y'), [Ask::AskSummary { task, summary: 4 }]);
}

#[test]
fn an_archived_thread_is_restored_or_deleted_after_a_question() {
    let mut app = opened(vec![bot("ada", "Ada", json!({"archived_threads": 1}))]);
    key(&mut app, '.');
    let ask = Ask::Archived("ada".into());
    assert_eq!(key(&mut app, 'a'), std::slice::from_ref(&ask));
    let threads = vec![serde_json::from_value(thread("t8", "Gone by", "done", NOW)).unwrap()];
    answer(&mut app, ask, Ok(Got::Archived(threads)));
    assert!(see(&app).contains("Gone by"));
    key(&mut app, 'D');
    assert!(see(&app).contains("Delete this thread?"));
    press(&mut app, KeyCode::Esc);
    assert_eq!(key(&mut app, 'u'), [Ask::Restore("t8".into())]);
}

#[test]
fn the_same_picture_at_every_size_and_without_colour() {
    let wide = "漢字の長い文章です。".repeat(12);
    let word = "x".repeat(300);
    let entries = vec![
        entry("t1", 1, "owner", &wide, json!({})),
        entry(
            "t1",
            2,
            "reply",
            &format!("- {word}\n\n> {wide}\n\nEnd of it"),
            json!({}),
        ),
    ];
    let mut app = talking(
        chat("t1", false, 2, json!({"title": wide, "last_read_seq": 2})),
        entries,
        false,
    );
    for mode in [ColorMode::Plain, ColorMode::Ansi256, ColorMode::TrueColor] {
        for (width, height) in [(80, 24), (100, 30), (160, 50), (40, 12)] {
            let seen = draw(&app, width, height, mode);
            assert!(seen.contains("End of it"), "{width}x{height}\n{seen}");
            assert!(seen.contains("Ada"), "{width}x{height}\n{seen}");
        }
    }
    // Beside each other where there is room.
    assert!(draw(&app, 160, 50, ColorMode::Plain).contains("Chats"));
    key(&mut app, 'c');
    app.paste(&format!("{wide}\n{word}"));
    for (width, height) in [(80, 24), (100, 30), (160, 50), (40, 12)] {
        assert!(draw(&app, width, height, ColorMode::Plain).contains("Enter Send"));
    }
}

#[test]
fn a_reply_is_followed_word_by_word() {
    let reply = json!({"id": "r9", "status": "running", "created_at": 1, "estimated": false, "unpriced": false, "retried": false, "adapter": "claude_code"});
    let mut app = talking(
        main_chat(1, json!({"reply": reply, "state": "working"})),
        vec![entry("main-ada", 1, "owner", "Go", json!({}))],
        false,
    );
    let log = |seq: u64, event: Value| Event::RunEvent {
        run_id: "r9".into(),
        entry: serde_json::from_value(json!({"seq": seq, "at": NOW, "event": event})).unwrap(),
    };
    event(
        &mut app,
        log(1, json!({"type": "text", "text": "Let me look."})),
    );
    let seen = see(&app);
    assert!(
        seen.contains("Let me look.") && seen.contains("Writing…"),
        "{seen}"
    );
    event(
        &mut app,
        log(
            2,
            json!({"type": "tool_call", "name": "Read", "summary": "notes.md"}),
        ),
    );
    let seen = see(&app);
    assert!(
        seen.contains("Let me look.") && seen.contains("notes.md"),
        "{seen}"
    );
}

#[test]
fn a_model_command_opens_the_form_and_changes_only_this_chat() {
    let mut app = talking(main_chat(0, json!({})), Vec::new(), false);
    app.company_data.agents.push(
        serde_json::from_value(json!({
            "id": "ada", "name": "Ada", "title": "", "adapter": "claude_code", "adapter_config": {},
            "status": "active", "trust": "trusted", "budget_blocked": false, "independent": false,
            "instructions": "", "created_at": 1, "updated_at": 1, "project_ids": [],
        }))
        .unwrap(),
    );
    key(&mut app, 'c');
    app.chats.set_composer("/model".into());
    app.slash.invalidate_catalog();
    assert_eq!(press(&mut app, KeyCode::Enter), []);
    let seen = see(&app);
    assert!(
        seen.contains("Model of this chat") && seen.contains("Ada’s own"),
        "{seen}"
    );
    press(&mut app, KeyCode::Right);
    for _ in 0..3 {
        press(&mut app, KeyCode::Tab);
    }
    let asks = press(&mut app, KeyCode::Enter);
    assert!(
        matches!(
            &asks[..],
            [Ask::SetModel {
                model: Some(_),
                effort: None,
                ..
            }]
        ),
        "{asks:?}"
    );
}

mod asked;
mod parity;
