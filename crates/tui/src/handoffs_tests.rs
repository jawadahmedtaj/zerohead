//! Bots that ask each other, outside of Chats, without a computer: the test answers what is asked.

use crossterm::event::KeyModifiers;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use serde_json::{Value, json};
use zerohead_core::{Company, Event, EventFrame, InboxItem};

use super::*;
use crate::actions::Dialog;
use crate::browse::Call;
use crate::settings::Section;
use crate::state::{ActionPostEffect, ActionResult, ConnectionStatus, KeyAction, Screen};
use crate::theme::ColorMode;

/// Monday, 15 June 2026, 12:00 UTC.
const NOW: i64 = 1_781_524_800_000;

fn merge(to: &mut Value, from: Value) {
    if let (Value::Object(to), Value::Object(from)) = (to, from) {
        to.extend(from);
    }
}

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

fn approval(id: &str, more: Value) -> Approval {
    let mut approval = json!({
        "id": id, "kind": "external_action", "title": "Add a file to Google Drive",
        "details": "", "agent_id": "bo", "run_id": "run-bo", "task_id": "t1",
        "blocked_task": false, "status": "pending", "decided_by": null, "decided_at": null,
        "reason": null, "created_at": NOW - 60_000, "updated_at": NOW - 60_000,
    });
    merge(&mut approval, more);
    serde_json::from_value(approval).unwrap()
}

fn question(more: Value) -> Approval {
    let mut ask = json!({
        "handoff_id": "h1:1", "bot_id": "bo", "bot_name": "Bo",
        "brief": "Check the prices.\nDon’t change the site.", "done_when": "A list is there.",
        "reply": "result", "files": [{"kind": "image", "title": "prices.png",
            "caption": "As of Monday"}, {"kind": "link", "title": "The shop",
            "url": "https://example.com/list?for=ada"}], "because": "other_team", "can_always": true,
    });
    merge(&mut ask, more);
    approval(
        "ap-ask",
        json!({"kind": "ask_bot", "title": "Ask Bo", "agent_id": "ada", "ask": ask}),
    )
}

fn answered(mut asked: Approval, answer: Option<AskDecision>) -> Approval {
    asked.status = if answer.is_some_and(|answer| answer != AskDecision::No) {
        ApprovalStatus::Approved
    } else {
        ApprovalStatus::Rejected
    };
    asked.decided_by = Some("user".into());
    if let Some(ask) = asked.ask.as_mut() {
        ask.answer = answer;
    }
    asked
}

fn outside() -> Approval {
    approval(
        "ap-out",
        json!({
            "handoff": {
                "handoff_id": "h1", "generation": 1,
                "asked_by": [{"agent_id": "ada", "name": "Ada"}, {"agent_id": "cy", "name": "Cy"}],
                "task_id": "t1", "task_number": 41, "task_title": "Check the prices",
                "destination": "Google Drive",
            },
            "external": {
                "connector_id": "k1", "connector_name": "Google Drive", "tool": "upload",
                "exposed_name": "x_drive_upload", "arguments_summary": "CUT SHORT",
                "arguments_digest": "d1",
            },
        }),
    )
}

fn app(approvals: Vec<Approval>) -> AppState {
    let company = CompanyId::from("c1");
    let mut app = AppState {
        connection: ConnectionStatus::Connected,
        api_level: HANDOFFS_API_LEVEL,
        companies: vec![Company {
            id: company.clone(),
            name: "Acme".into(),
            created_at: 1,
            updated_at: 1,
        }],
        active_company_id: Some(company),
        ..AppState::default()
    };
    app.company_data.loaded = true;
    app.company_data.agents = vec![agent("ada", "Ada"), agent("bo", "Bo"), agent("cy", "Cy")];
    app.company_data.approvals = approvals;
    app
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

/// The calls of a press, with those a dialog made as it opened.
fn press(app: &mut AppState, code: KeyCode) -> Vec<Call> {
    // The keys go by what is on the screen.
    see(app);
    let mut calls = match app.handle_key(KeyEvent::new(code, KeyModifiers::NONE)) {
        KeyAction::Calls(calls) => calls,
        KeyAction::DecideApproval(params) => {
            panic!("today’s Approve was sent: {params:?}");
        }
        _ => Vec::new(),
    };
    calls.append(&mut app.chat_calls);
    calls
}

fn ours(calls: Vec<Call>) -> Vec<HandoffsCall> {
    calls
        .into_iter()
        .filter_map(|call| match call {
            Call::Handoffs(call) => Some(call),
            _ => None,
        })
        .collect()
}

fn key(app: &mut AppState, ch: char) -> Vec<HandoffsCall> {
    ours(press(app, KeyCode::Char(ch)))
}

fn hand(app: &mut AppState, code: KeyCode) -> Vec<HandoffsCall> {
    ours(press(app, code))
}

fn answer(app: &mut AppState, result: HandoffsResult) -> Vec<HandoffsCall> {
    match app.apply_action_result(ActionResult::Handoffs {
        company_id: CompanyId::from("c1"),
        result,
    }) {
        ActionPostEffect::Calls(calls) => ours(calls),
        _ => Vec::new(),
    }
}

fn decide(decision: AskDecision) -> HandoffsCall {
    HandoffsCall::Decide(HandoffsDecideParams {
        company_id: CompanyId::from("c1"),
        approval_id: "ap-ask".into(),
        decision,
    })
}

fn payload(whole: Option<bool>) -> HandoffsCall {
    HandoffsCall::Payload(ApprovalsPayloadParams {
        company_id: CompanyId::from("c1"),
        approval_id: "ap-out".into(),
        whole,
    })
}

fn words(parts: Value, more: bool, chars: i64) -> HandoffsResult {
    HandoffsResult::Payload {
        approval_id: "ap-out".into(),
        result: Ok(serde_json::from_value(
            json!({"parts": parts, "more": more, "hidden": false, "chars": chars}),
        )
        .unwrap()),
    }
}

fn open_dialog(app: &mut AppState) -> Vec<HandoffsCall> {
    app.screen = Screen::Approvals;
    app.company_data.decided_loaded = true;
    key(app, 'a')
}

#[test]
fn a_sign_that_draws_nothing_is_written_out_and_every_other_one_stays() {
    assert_eq!(exact_rows("a  b\n\nc", 20), ["a  b", "", "c"]);
    assert_eq!(
        exact_rows("ab\u{202e}cd\u{200b}", 40),
        ["ab<U+202E>cd<U+200B>"]
    );
    // Cut into rows and not shortened, whatever the width of its signs.
    let long = "漢字".repeat(20);
    let rows = exact_rows(&long, 11);
    assert_eq!(rows.concat(), long);
    assert!(rows.iter().all(|row| Span::raw(row.as_str()).width() <= 11));
}

#[test]
fn a_question_has_three_answers_and_each_is_sent_once() {
    for (tabs, decision) in [
        (1, AskDecision::Once),
        (2, AskDecision::Always),
        (3, AskDecision::No),
    ] {
        let mut app = app(vec![question(json!({}))]);
        assert_eq!(open_dialog(&mut app), []);
        assert!(matches!(&app.dialog, Some(Dialog::Ask(_))));
        let seen = see(&app);
        for words in [
            "Ada wants to ask Bo",
            "Check the prices.",
            "Don’t change the site.",
            "A list is there.",
            "prices.png",
            "As of Monday",
            "https://example.com/list?for=ada",
            "not in the team of Ada",
        ] {
            assert!(seen.contains(words), "{words}\n{seen}");
        }
        // The press that opened it answers nothing and closes nothing.
        assert_eq!(hand(&mut app, KeyCode::Enter), []);
        assert!(app.dialog.is_some());
        for _ in 0..tabs {
            assert_eq!(hand(&mut app, KeyCode::Tab), []);
        }
        assert_eq!(hand(&mut app, KeyCode::Enter), [decide(decision)]);
        assert_eq!(hand(&mut app, KeyCode::Enter), []);
        let saved = answered(question(json!({})), Some(decision));
        let ask = json!({
            "id": "h1:1", "asked_by": "ada", "bot": "bo", "what": "Check", "reply": "result",
            "state": "waiting", "result_held": false, "sent_at": NOW, "cost_e7": 0,
            "unpriced": false, "estimated": false, "late": false, "reopened": false,
        });
        answer(
            &mut app,
            HandoffsResult::Decided {
                approval_id: "ap-ask".into(),
                result: Box::new(Ok(HandoffsDecideResult {
                    approval: saved,
                    handoff: serde_json::from_value(ask).unwrap(),
                })),
            },
        );
        assert!(app.dialog.is_none() && app.company_data.approvals.is_empty());
        let notice = app.status_notice.clone().unwrap();
        assert!(notice.contains("Ada") && notice.contains("Bo"), "{notice}");
    }
}

#[test]
fn there_is_no_always_where_he_is_asked_every_time() {
    let mut app = app(vec![question(
        json!({"because": "program", "can_always": false}),
    )]);
    open_dialog(&mut app);
    let seen = see(&app);
    assert!(!seen.contains("Always"), "{seen}");
    assert!(seen.contains("your own script"), "{seen}");
    hand(&mut app, KeyCode::Tab);
    hand(&mut app, KeyCode::Tab);
    assert_eq!(hand(&mut app, KeyCode::Enter), [decide(AskDecision::No)]);
}

#[test]
fn a_bot_with_low_trust_is_read_whole_and_never_always_allowed() {
    let mut app = app(vec![question(
        json!({"because": "low_trust", "can_always": false}),
    )]);
    open_dialog(&mut app);
    let seen = see(&app);
    for words in [
        "Ada has low trust, so you are asked every time.",
        "Check the prices.",
        "Don’t change the site.",
        "A list is there.",
        "prices.png",
        "Allow once",
    ] {
        assert!(seen.contains(words), "{words}\n{seen}");
    }
    assert!(!seen.contains("Always"), "{seen}");
    hand(&mut app, KeyCode::Tab);
    assert_eq!(hand(&mut app, KeyCode::Enter), [decide(AskDecision::Once)]);
}

#[test]
fn an_answer_in_another_place_settles_the_dialog() {
    let mut app = app(vec![question(json!({}))]);
    open_dialog(&mut app);
    app.apply_event(&EventFrame {
        seq: 1,
        company_id: CompanyId::from("c1"),
        event: Event::ApprovalDecided {
            approval: answered(question(json!({})), Some(AskDecision::Always)),
        },
    });
    let seen = see(&app);
    assert!(seen.contains("You let Ada always ask Bo."), "{seen}");
    assert!(!seen.contains("Allow once"), "{seen}");
    assert_eq!(hand(&mut app, KeyCode::Enter), []);
    assert!(app.dialog.is_none());

    // Without the event, a refused answer asks how it stands now.
    let mut app = self::app(vec![question(json!({}))]);
    open_dialog(&mut app);
    hand(&mut app, KeyCode::Tab);
    assert_eq!(hand(&mut app, KeyCode::Enter).len(), 1);
    let next = answer(
        &mut app,
        HandoffsResult::Decided {
            approval_id: "ap-ask".into(),
            result: Box::new(Err((Some(ErrorCode::Conflict), "Already answered.".into()))),
        },
    );
    assert!(matches!(
        &next[..],
        [HandoffsCall::Find { open: false, .. }]
    ));
    answer(
        &mut app,
        HandoffsResult::Found {
            open: false,
            result: Box::new(Ok(answered(question(json!({})), Some(AskDecision::No)))),
        },
    );
    assert!(see(&app).contains("You said no, so Ada did not ask Bo."));
}

#[test]
fn no_on_the_approvals_page_starts_on_no() {
    let mut app = app(vec![question(json!({}))]);
    app.screen = Screen::Approvals;
    app.company_data.decided_loaded = true;
    let seen = see(&app);
    assert!(seen.contains("Ada wants to ask Bo"), "{seen}");
    key(&mut app, 'd');
    hand(&mut app, KeyCode::Tab);
    hand(&mut app, KeyCode::BackTab);
    assert_eq!(hand(&mut app, KeyCode::Enter), [decide(AskDecision::No)]);
}

#[test]
fn approve_waits_for_the_exact_words() {
    let mut app = app(vec![outside()]);
    assert_eq!(open_dialog(&mut app), [payload(None)]);
    let seen = see(&app);
    assert!(seen.contains("Loading what would be sent"), "{seen}");
    assert!(!seen.contains("CUT SHORT"), "{seen}");
    for words in [
        "Bo, for Ada, who works for Cy",
        "Task 41, Check the prices",
        "Google Drive",
    ] {
        assert!(seen.contains(words), "{words}\n{seen}");
    }
    // Reason, Decision, Confirm.
    hand(&mut app, KeyCode::Tab);
    hand(&mut app, KeyCode::Tab);
    assert_eq!(hand(&mut app, KeyCode::Enter), []);
    assert!(see(&app).contains("not here yet"));

    answer(
        &mut app,
        HandoffsResult::Payload {
            approval_id: "ap-out".into(),
            result: Err("gone".into()),
        },
    );
    let seen = see(&app);
    assert!(
        seen.contains("could not be loaded, so you can’t approve it"),
        "{seen}"
    );
    assert_eq!(hand(&mut app, KeyCode::Enter), []);
    // Cancel, then Try again.
    hand(&mut app, KeyCode::Tab);
    hand(&mut app, KeyCode::Tab);
    assert_eq!(hand(&mut app, KeyCode::Enter), [payload(None)]);

    answer(
        &mut app,
        words(
            json!([{"label": "file_name", "text": "prices.csv"}, {"text": "a,b"}]),
            true,
            64_000,
        ),
    );
    let seen = see(&app);
    for words in [
        "File name:",
        "prices.csv",
        "the beginning",
        "64,000 characters",
    ] {
        assert!(seen.contains(words), "{words}\n{seen}");
    }
    assert_eq!(hand(&mut app, KeyCode::Enter), [payload(Some(true))]);
    // What is here stays while the rest is on its way, and the beginning is enough to approve.
    assert!(see(&app).contains("prices.csv"));
    answer(&mut app, words(json!([{"text": "all of it"}]), false, 9));
    assert!(see(&app).contains("This is exactly what is sent."));
    for _ in 0..3 {
        hand(&mut app, KeyCode::Tab);
    }
    see(&app);
    let sent = app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(matches!(sent, KeyAction::DecideApproval(_)), "{sent:?}");
}

#[test]
fn a_long_text_is_read_to_its_end_and_the_answer_stays_in_sight() {
    let text: String = (0..300).map(|line| format!("line {line}\n")).collect();
    for (width, height) in [(80, 24), (100, 30), (160, 50)] {
        let mut app = app(vec![outside()]);
        open_dialog(&mut app);
        answer(
            &mut app,
            words(json!([{"text": text.clone()}]), false, text.len() as i64),
        );
        let first = draw(&app, width, height, ColorMode::Plain);
        assert!(first.contains("There is more"), "{first}");
        assert!(first.contains("Confirm approval"), "{first}");
        for _ in 0..80 {
            draw(&app, width, height, ColorMode::Plain);
            app.handle_key(KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE));
        }
        let last = draw(&app, width, height, ColorMode::Plain);
        assert!(last.contains("line 299"), "{last}");
        assert!(last.contains("exactly what is sent"), "{last}");
        assert!(last.contains("Confirm approval"), "{last}");
    }
}

#[test]
fn a_question_fits_every_size() {
    let brief: String = (0..120).map(|line| format!("step {line}\n")).collect();
    let mut app = app(vec![question(json!({"brief": brief}))]);
    open_dialog(&mut app);
    for mode in [ColorMode::Plain, ColorMode::Ansi256, ColorMode::TrueColor] {
        for (width, height) in [(80, 24), (100, 30), (160, 50), (40, 14)] {
            let seen = draw(&app, width, height, mode);
            for words in ["Allow once", "Always allow", "Go back"] {
                assert!(seen.contains(words), "{width}x{height}\n{seen}");
            }
        }
    }
}

#[test]
fn other_approvals_and_older_computers_stay_as_they_are() {
    let mut app = app(vec![outside()]);
    app.api_level = HANDOFFS_API_LEVEL - 1;
    assert_eq!(open_dialog(&mut app), []);
    assert!(matches!(&app.dialog, Some(Dialog::Approve(dialog)) if dialog.exact.is_none()));
    let seen = see(&app);
    assert!(
        seen.contains("CUT SHORT") && !seen.contains("for Ada"),
        "{seen}"
    );

    let mut app = self::app(vec![approval("plain", json!({"details": "Ship it"}))]);
    assert_eq!(open_dialog(&mut app), []);
    let seen = see(&app);
    assert!(
        seen.contains("Ship it") && !seen.contains("Asked by"),
        "{seen}"
    );
}

#[test]
fn home_says_who_wants_to_ask_whom() {
    let mut app = app(vec![question(json!({}))]);
    app.screen = Screen::Home;
    let seen = see(&app);
    assert!(
        seen.contains("wants to ask Bo: Check the prices."),
        "{seen}"
    );
    assert_eq!(key(&mut app, 'a'), []);
    assert!(matches!(&app.dialog, Some(Dialog::Ask(_))));
}

fn inbox_item(id: &str) -> InboxItem {
    serde_json::from_value(json!({
        "id": "i1", "kind": "approval", "source": "system", "title": "Ask Bo", "body": "",
        "agent_id": "ada", "approval_id": id, "created_at": NOW, "updated_at": NOW,
    }))
    .unwrap()
}

#[test]
fn the_inbox_opens_the_same_question_and_looks_for_one_it_does_not_know() {
    let mut app = app(vec![question(json!({}))]);
    app.screen = Screen::Inbox;
    app.inbox.loaded = true;
    app.inbox.items = vec![inbox_item("ap-ask")];
    assert!(see(&app).contains("wants to ask Bo"));
    assert_eq!(hand(&mut app, KeyCode::Enter), []);
    assert!(matches!(&app.dialog, Some(Dialog::Ask(_))));

    let mut app = self::app(Vec::new());
    app.screen = Screen::Inbox;
    app.inbox.loaded = true;
    app.inbox.items = vec![inbox_item("ap-ask")];
    let asked = hand(&mut app, KeyCode::Enter);
    assert!(matches!(
        &asked[..],
        [HandoffsCall::Find { open: true, .. }]
    ));
    answer(
        &mut app,
        HandoffsResult::Found {
            open: true,
            result: Box::new(Ok(question(json!({})))),
        },
    );
    assert!(matches!(&app.dialog, Some(Dialog::Ask(_))));

    // An older computer is asked nothing new.
    let mut app = self::app(Vec::new());
    app.api_level = HANDOFFS_API_LEVEL - 1;
    app.screen = Screen::Inbox;
    app.inbox.loaded = true;
    app.inbox.items = vec![inbox_item("ap-ask")];
    assert_eq!(hand(&mut app, KeyCode::Enter), []);
}

// ---- Settings ----

fn rules(more: Value) -> HandoffSettings {
    let mut rules = json!({
        "mode": "team", "paused": false, "pairs": [], "revision": 3, "held": 0,
    });
    merge(&mut rules, more);
    serde_json::from_value(rules).unwrap()
}

fn rule_calls(calls: Vec<Call>) -> Vec<RulesCall> {
    calls
        .into_iter()
        .filter_map(|call| match call {
            Call::Settings(SettingsCall::Handoffs(call)) => Some(call),
            _ => None,
        })
        .collect()
}

fn rule(app: &mut AppState, ch: char) -> Vec<RulesCall> {
    rule_calls(press(app, KeyCode::Char(ch)))
}

fn rules_answer(
    app: &mut AppState,
    changed: bool,
    result: Result<HandoffSettings, Refused>,
) -> Vec<RulesCall> {
    let answer = RulesResult {
        company_id: CompanyId::from("c1"),
        changed,
        result,
    };
    match app.apply_action_result(ActionResult::Settings(Box::new(
        crate::settings::SettingsResult::Handoffs(Box::new(answer)),
    ))) {
        ActionPostEffect::Calls(calls) => rule_calls(calls),
        _ => Vec::new(),
    }
}

fn settings_open(now: HandoffSettings) -> AppState {
    let mut app = app(Vec::new());
    app.sync_export_company();
    app.screen = Screen::Settings;
    let asked = rule(&mut app, 'h');
    assert_eq!(asked, [RulesCall::Load("c1".into())]);
    assert_eq!(app.settings.section, Section::Handoffs);
    assert_eq!(rules_answer(&mut app, false, Ok(now)), []);
    app
}

fn configure(mode: Option<HandoffMode>, paused: Option<bool>) -> RulesCall {
    RulesCall::Change(HandoffsConfigureParams {
        company_id: "c1".into(),
        mode,
        paused,
        expected_revision: 3,
    })
}

#[test]
fn a_mode_and_pause_are_one_change_each_with_the_revision_he_saw() {
    let mut app = settings_open(rules(json!({})));
    let seen = see(&app);
    for words in [
        "[x] Its team",
        "[ ] Off",
        "Anyone in the company",
        "Nobody yet",
    ] {
        assert!(seen.contains(words), "{words}\n{seen}");
    }
    // What is chosen already sends nothing.
    assert_eq!(rule(&mut app, 't'), []);
    assert_eq!(
        rule(&mut app, 'n'),
        [configure(Some(HandoffMode::Company), None)]
    );
    // One at a time.
    assert_eq!(rule(&mut app, 'o'), []);
    rules_answer(
        &mut app,
        true,
        Ok(rules(json!({"mode": "company", "revision": 4}))),
    );
    assert!(see(&app).contains("[x] Anyone"));

    let mut app = settings_open(rules(json!({"held": 2, "paused": true})));
    assert!(see(&app).contains("2 results wait for you"));
    assert_eq!(rule(&mut app, 'p'), [configure(None, Some(false))]);
}

#[test]
fn a_conflict_shows_the_new_state_and_needs_a_new_press() {
    let mut app = settings_open(rules(json!({})));
    rule(&mut app, 'o');
    let again = rules_answer(
        &mut app,
        true,
        Err((Some(ErrorCode::Conflict), "changed".into())),
    );
    assert_eq!(again, [RulesCall::Load("c1".into())]);
    // Until it is here, nothing can be pressed.
    assert_eq!(rule(&mut app, 'p'), []);
    rules_answer(
        &mut app,
        false,
        Ok(rules(json!({"mode": "company", "revision": 7}))),
    );
    let seen = see(&app);
    assert!(seen.contains("changed on another device"), "{seen}");
    assert!(seen.contains("[x] Anyone"), "{seen}");
    let sent = rule(&mut app, 'o');
    assert!(
        matches!(&sent[..], [RulesCall::Change(params)] if params.expected_revision == 7),
        "{sent:?}"
    );
}

#[test]
fn a_pair_is_removed_after_a_question() {
    let pairs = json!([{"from_id": "ada", "to_id": "bo"}, {"from_id": "bo", "to_id": "cy"}]);
    let mut app = settings_open(rules(json!({"pairs": pairs})));
    // Nothing is chosen at the top of the page.
    assert_eq!(rule(&mut app, 'x'), []);
    assert!(app.settings.overlay.is_none());
    rule(&mut app, 'j');
    rule(&mut app, 'j');
    rule(&mut app, 'x');
    let seen = see(&app);
    assert!(seen.contains("before Bo asks Cy"), "{seen}");
    assert_eq!(rule_calls(press(&mut app, KeyCode::Tab)), []);
    assert_eq!(
        rule_calls(press(&mut app, KeyCode::Enter)),
        [RulesCall::Remove(HandoffsRevokeParams {
            company_id: "c1".into(),
            from_id: "bo".into(),
            to_id: "cy".into(),
            expected_revision: 3,
        })]
    );
    rules_answer(
        &mut app,
        true,
        Ok(rules(
            json!({"pairs": [{"from_id": "ada", "to_id": "bo"}], "revision": 4}),
        )),
    );
    assert!(app.settings.overlay.is_none());
    let seen = see(&app);
    assert!(
        seen.contains("Ada may ask Bo") && !seen.contains("Bo may ask Cy"),
        "{seen}"
    );
}

#[test]
fn the_setting_is_there_from_its_level_on() {
    let mut old = app(Vec::new());
    old.api_level = HANDOFFS_API_LEVEL - 1;
    old.sync_export_company();
    old.screen = Screen::Settings;
    assert!(!see(&old).contains("Agents that ask each other"));
    assert_eq!(rule(&mut old, 'h'), []);
    assert_eq!(old.settings.section, Section::Overview);
}

#[test]
fn a_change_on_another_device_is_asked_for_only_where_it_is_shown() {
    let event = |app: &mut AppState| {
        let frame = EventFrame {
            seq: 1,
            company_id: CompanyId::from("c1"),
            event: Event::HandoffsSettingsChanged { revision: 4 },
        };
        match app.apply_event(&frame) {
            crate::state::EventSideEffect::Calls(calls) => rule_calls(calls),
            _ => Vec::new(),
        }
    };
    let mut open = settings_open(rules(json!({})));
    assert_eq!(event(&mut open), [RulesCall::Load("c1".into())]);
    let mut other = settings_open(rules(json!({})));
    press(&mut other, KeyCode::Esc);
    assert_eq!(event(&mut other), []);
    assert_eq!(rule(&mut other, 'h'), [RulesCall::Load("c1".into())]);
}
