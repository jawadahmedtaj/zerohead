//! What the owner does in chats once they are switched on (API level 73).

use zerohead_core::{
    AdapterKind, AgentTrust, AttachmentKind, BotDoing, BotState, InboxItemKind, RunStatus,
    SummaryKind, SummaryState,
};

use super::tests::{answer, ask, finish, kinds, start};
use super::*;
use crate::company::tasks::tests::new_task;
use crate::company::tests::{company_db, new_agent};

struct Company {
    _dir: tempfile::TempDir,
    db: CompanyDb,
    ada: AgentId,
    main: TaskId,
}

fn company() -> Company {
    let (dir, db) = company_db();
    db.reconcile_bot_chats(true).unwrap();
    let ada = db.create_agent(new_agent("Ada", None)).unwrap().id;
    let main = db.open_main_chat(&ada).unwrap().task_id;
    Company {
        _dir: dir,
        db,
        ada,
        main,
    }
}

impl Company {
    fn try_send(&self, chat: &TaskId, body: &str, key: &str) -> Result<SentToChat> {
        self.db.send_to_chat(&ChatSend {
            chat,
            generation: self.db.bot_chat(chat).unwrap().generation,
            key,
            body,
            reply_to_seq: None,
            invocation: None,
            upload_ids: &[],
            uploads: &[],
        })
    }

    fn say(&self, chat: &TaskId, body: &str) -> i64 {
        self.try_send(chat, body, CommentId::new().as_str())
            .unwrap()
            .seq
    }

    fn thread(&self) -> TaskId {
        self.db
            .make_thread(&NewThread {
                agent_id: &self.ada,
                title: None,
                start: ThreadStart::Summary { through_seq: None },
                key: None,
            })
            .unwrap()
            .task_id
    }

    fn runs(&self) -> i64 {
        let conn = self.db.conn();
        conn.query_row("SELECT count(*) FROM runs", [], |row| row.get(0))
            .unwrap()
    }

    fn fail(&self, chat: &TaskId) -> RunId {
        let run = start(&self.db, chat);
        self.db
            .finish_run(&run, finish(RunStatus::Failed, ""))
            .unwrap();
        run
    }
}

fn conflict<T: std::fmt::Debug>(result: Result<T>) {
    assert!(matches!(result, Err(StoreError::Conflict(_))), "{result:?}");
}

#[test]
fn every_agent_that_talks_has_chats_and_the_others_keep_theirs_readable() {
    let c = company();
    assert!(!c.db.get_agent(&c.ada).unwrap().independent);
    c.say(&c.main, "Hello");
    answer(&c.db, &c.main, "Hi");

    let mut script = new_agent("Script", None);
    script.adapter = AdapterKind::Process;
    let script = c.db.create_agent(script).unwrap().id;
    assert!(matches!(
        c.db.open_main_chat(&script),
        Err(StoreError::Invalid(_))
    ));
    let names = |db: &CompanyDb| -> Vec<String> {
        let views = db.bot_views(None).unwrap();
        views.into_iter().map(|view| view.agent.name).collect()
    };
    assert_eq!(names(&c.db), ["Ada"]);

    // It runs on a script now: what was said stays, and nothing can be written.
    let conn = c.db.conn();
    conn.execute("UPDATE agents SET adapter = 'process'", [])
        .unwrap();
    drop(conn);
    assert_eq!(names(&c.db), ["Ada"], "with something to read");
    let view = c.db.bot_views(None).unwrap().remove(0);
    assert_eq!(view.closed, Some(ChatClosed::Program));
    assert!(c.try_send(&c.main, "Still there?", "k").is_err());
    assert_eq!(kinds(&c.db, &c.main).len(), 2);
}

#[test]
fn a_low_trust_bot_is_refused_only_where_a_sandbox_is_required() {
    let c = company();
    let conn = c.db.conn();
    conn.execute("UPDATE agents SET trust = ?1", [enum_str(&AgentTrust::Low)])
        .unwrap();
    drop(conn);
    c.say(&c.main, "Hello");
    let conn = c.db.conn();
    conn.execute(
        "UPDATE company_settings SET low_trust_requires_sandbox = 1",
        [],
    )
    .unwrap();
    drop(conn);
    conflict(c.try_send(&c.main, "And now?", "k"));
    assert_eq!(c.db.chat_closed(&c.ada).unwrap(), Some(ChatClosed::Sandbox));
    assert_eq!(kinds(&c.db, &c.main), [BotEntryKind::Owner]);
}

#[test]
fn what_the_owner_writes_starts_at_most_twelve_runs() {
    let c = company();
    let seq = c.say(&c.main, "Hello");
    let run = start(&c.db, &c.main);
    let root = c.db.run_cause(&run).unwrap().root_id;
    let view = c.db.run_root(&root).unwrap();
    assert_eq!((view.bounded, view.used, view.allowed), (true, 1, 12));
    assert_eq!(seq, 1);
    c.db.finish_run(&run, finish(RunStatus::Succeeded, "Hi"))
        .unwrap();
    // The next message is a start of its own.
    c.say(&c.main, "Again");
    let next = start(&c.db, &c.main);
    assert_ne!(c.db.run_cause(&next).unwrap().root_id, root);
    c.db.finish_run(&next, finish(RunStatus::Succeeded, "Hi"))
        .unwrap();

    // Work outside chats has no such limit.
    let task = c.db.create_task(new_task("Work", Some(&c.ada))).unwrap().id;
    c.db.request_owner_run(&c.ada, Some(&task)).unwrap();
    let work = start(&c.db, &task);
    let root = c.db.run_cause(&work).unwrap().root_id;
    assert!(!c.db.run_root(&root).unwrap().bounded);
}

#[test]
fn an_answer_to_a_question_whose_start_is_used_up_is_a_start_of_its_own() {
    for in_the_inbox in [false, true] {
        let c = company();
        let (_, first) =
            c.db.send_captured_note(&c.ada, None, "Call", "Captured", "notes/call.md")
                .unwrap();
        assert_eq!(first.task_id, c.main);
        let run = start(&c.db, &c.main);
        let old = c.db.run_cause(&run).unwrap().root_id;
        let question =
            c.db.flag_for_owner(
                crate::AgentNoticeParams {
                    agent_id: c.ada.clone(),
                    run_id: Some(run.clone()),
                    task_id: Some(c.main.clone()),
                    kind: zerohead_core::AgentFlagKind::Question,
                    title: "Which one?".into(),
                    body: String::new(),
                    options: Vec::new(),
                    wait: false,
                },
                now_ms(),
            )
            .unwrap()
            .item;
        c.db.finish_run(&run, finish(RunStatus::Succeeded, "Which one?"))
            .unwrap();
        let conn = c.db.conn();
        conn.execute("UPDATE roots SET used = 11, held = 1 WHERE id = ?1", [&old])
            .unwrap();
        drop(conn);
        if in_the_inbox {
            c.db.answer_inbox_item(&question.id, None, Some("The first"), now_ms())
                .unwrap();
        } else {
            c.say(&c.main, "The first");
        }
        let run = start(&c.db, &c.main);
        assert_ne!(c.db.run_cause(&run).unwrap().root_id, old);
        // It still comes from the note, so an outside write is still checked against it.
        let note = c.db.capture_of_run(&run).unwrap();
        assert_eq!(note.as_deref(), Some("notes/call.md"));
        c.db.finish_run(&run, finish(RunStatus::Succeeded, "Done"))
            .unwrap();
        // What he writes next is about something else.
        c.say(&c.main, "Now to dinner");
        let run = start(&c.db, &c.main);
        assert_eq!(c.db.capture_of_run(&run).unwrap(), None);
    }
}

#[test]
fn a_failed_reply_is_tried_again_only_by_the_owner_and_with_the_same_messages() {
    let c = company();
    c.say(&c.main, "One");
    c.say(&c.main, "Two");
    assert_eq!(c.db.retry_seq(&c.main).unwrap(), None, "it still waits");
    let failed = c.fail(&c.main);
    let seq = c.db.retry_seq(&c.main).unwrap().unwrap();
    assert_eq!(seq, 3);
    assert!(c.db.pending_wakeups().unwrap().is_empty());
    conflict(c.db.retry_reply(&c.main, 1, "x"));

    assert!(c.db.retry_reply(&c.main, seq, "press").unwrap());
    assert!(!c.db.retry_reply(&c.main, seq, "press").unwrap());
    assert_eq!(c.db.retry_seq(&c.main).unwrap(), None);
    conflict(c.db.retry_reply(&c.main, seq, "second press"));
    let wakeup = c.db.pending_wakeup_of(&c.main).unwrap().unwrap();
    assert!(
        c.db.waiting_input(&wakeup.id)
            .unwrap()
            .unwrap()
            .owner_message,
        "it may use his place"
    );
    let again = start(&c.db, &c.main);
    assert!(c.db.pending_wakeups().unwrap().is_empty());
    let words: Vec<String> =
        c.db.chat_for_run(&again)
            .unwrap()
            .inputs
            .into_iter()
            .map(|line| line.text)
            .collect();
    assert_eq!(words, ["One", "Two"]);
    assert_eq!(c.db.run_chat_inputs(&again).unwrap().len(), 2);
    let cause = c.db.run_cause(&again).unwrap();
    assert_eq!(cause.parent_run_id.as_ref(), Some(&failed));
    assert_eq!(cause.rate_class, "owner_message");
    let root = c.db.run_root(&cause.root_id).unwrap();
    assert_eq!((root.bounded, root.used), (true, 1));

    // It can fail again, and then this one is the last.
    c.db.finish_run(&again, finish(RunStatus::Failed, ""))
        .unwrap();
    let next = c.db.retry_seq(&c.main).unwrap().unwrap();
    assert!(next > seq);
    conflict(c.db.retry_reply(&c.main, seq, "old one"));
    c.db.retry_reply(&c.main, next, "third").unwrap();
    answer(&c.db, &c.main, "Done");
    assert_eq!(c.db.retry_seq(&c.main).unwrap(), None);
    assert_eq!(c.runs(), 3);

    // What the bot was told to forget is not tried again.
    c.say(&c.main, "More");
    c.fail(&c.main);
    c.db.start_chat_fresh(&c.main, 1, "f").unwrap();
    assert_eq!(c.db.retry_seq(&c.main).unwrap(), None);
}

#[test]
fn a_stopped_reply_leaves_one_line_and_can_be_asked_for_again() {
    let c = company();
    c.say(&c.main, "Hello");
    let run = start(&c.db, &c.main);
    c.say(&c.main, "Wait, more");
    let ended = c.db.end_chat_work(&c.main).unwrap();
    assert_eq!(ended.runs, std::slice::from_ref(&run));
    assert!(c.db.pending_wakeups().unwrap().is_empty());
    assert_eq!(c.db.retry_seq(&c.main).unwrap(), None, "still stopping");
    c.db.finish_run(&run, finish(RunStatus::Cancelled, "Half"))
        .unwrap();
    assert_eq!(
        kinds(&c.db, &c.main),
        [
            BotEntryKind::Owner,
            BotEntryKind::Owner,
            BotEntryKind::Failure
        ]
    );
    let view = c.db.chat_view(&c.main).unwrap();
    assert_eq!(view.last, Some(RunStatus::Cancelled));
    assert_eq!(view.unread, 0, "he stopped it himself");
    c.db.retry_reply(&c.main, 3, "again").unwrap();
    let again = answer(&c.db, &c.main, "Whole");
    assert_eq!(c.db.run_chat_inputs(&again).unwrap().len(), 1);
    assert_eq!(kinds(&c.db, &c.main)[3], BotEntryKind::Reply);
    // Stopping when nothing goes leaves nothing.
    c.db.end_chat_work(&c.main).unwrap();
    assert_eq!(kinds(&c.db, &c.main).len(), 4);
}

#[test]
fn a_message_is_taken_back_only_while_no_run_has_it() {
    let c = company();
    let upload = crate::OwnerUpload {
        id: zerohead_core::AttachmentId::new(),
        kind: AttachmentKind::Image,
        title: "shot.png".into(),
        caption: None,
        mime_type: "image/png".into(),
        file_name: "images/shot.png".into(),
        bytes: 4,
        sha256: "aa".into(),
    };
    let ids = ["up".to_owned()];
    let send = |key: &str, uploads: &[crate::OwnerUpload]| {
        c.db.send_to_chat(&ChatSend {
            chat: &c.main,
            generation: 1,
            key,
            body: "",
            reply_to_seq: None,
            invocation: None,
            upload_ids: &ids,
            uploads,
        })
    };
    let sent = send("k", std::slice::from_ref(&upload)).unwrap();
    assert_eq!(sent.attachments.len(), 1);
    assert!(send("k", &[]).unwrap().duplicate);
    let kept = c.say(&c.main, "Second");

    let (body, files) = c.db.take_back(&c.main, sent.seq).unwrap();
    assert_eq!((body.as_str(), files.len()), ("", 1));
    assert!(c.db.list_attachments(&c.main, None).unwrap().is_empty());
    assert_eq!(
        kinds(&c.db, &c.main),
        [BotEntryKind::TakenBack, BotEntryKind::Owner]
    );
    conflict(send("k", &[]));
    assert!(c.db.take_back(&c.main, sent.seq).is_err());
    assert_eq!(c.db.pending_wakeups().unwrap().len(), 1);

    let run = start(&c.db, &c.main);
    assert_eq!(c.db.run_chat_inputs(&run).unwrap().len(), 1);
    conflict(c.db.take_back(&c.main, kept));
    c.db.finish_run(&run, finish(RunStatus::Succeeded, "Hi"))
        .unwrap();

    // The only one: nothing waits any more, and no run comes of it.
    let only = c.say(&c.main, "Third");
    c.db.take_back(&c.main, only).unwrap();
    assert!(c.db.pending_wakeups().unwrap().is_empty());
    assert_eq!(c.runs(), 1);
}

#[test]
fn a_message_with_only_a_file_reaches_the_bot() {
    let c = company();
    let ids = ["up".to_owned()];
    c.db.send_to_chat(&ChatSend {
        chat: &c.main,
        generation: 1,
        key: "k",
        body: " ",
        reply_to_seq: None,
        invocation: None,
        upload_ids: &ids,
        uploads: &[],
    })
    .unwrap();
    let run = start(&c.db, &c.main);
    assert_eq!(c.db.chat_for_run(&run).unwrap().inputs.len(), 1);
    assert!(c.try_send(&c.main, " ", "empty").is_err());
}

#[test]
fn a_message_can_be_long_and_is_never_cut() {
    let c = company();
    let longest = "ä".repeat(CHAT_MESSAGE_CHARS);
    let seq = c.try_send(&c.main, &longest, "a").unwrap().seq;
    assert_eq!(c.db.entry_words(&c.main, seq).unwrap(), longest);
    assert!(matches!(
        c.try_send(&c.main, &format!("{longest}x"), "b"),
        Err(StoreError::Invalid(_))
    ));
    let chat = c.db.bot_chat(&c.main).unwrap();
    let page = c.db.chat_entries(&c.main, ChatCursor::Newest, 9).unwrap();
    let views = c.db.entry_views(&chat, page.entries).unwrap();
    assert_eq!(views.len(), 1);
    assert!(views[0].entry.more);
    let text = views[0].entry.text.as_ref().unwrap();
    assert!(text.len() <= zerohead_core::ENTRY_TEXT_BYTES && longest.starts_with(text));
}

#[test]
fn a_thread_is_named_after_its_first_message_and_writing_restores_it() {
    let c = company();
    let thread = c.thread();
    let title = |id: &TaskId| c.db.get_task(id).unwrap().title;
    assert_eq!(title(&thread), "New thread");
    let seq = c.say(&thread, "Compare the two offers");
    assert_eq!(title(&thread), "Compare the two offers");
    c.db.take_back(&thread, seq).unwrap();
    assert_eq!(title(&thread), "New thread");
    c.say(&thread, "Other words");
    c.say(&thread, "And more");
    assert_eq!(title(&thread), "Other words");
    c.db.rename_thread(&thread, "Offers", TitleSource::Owner)
        .unwrap();

    let open =
        c.db.archive_thread_unless_open(&thread, false)
            .unwrap()
            .unwrap_err();
    assert_eq!((open.running, open.waiting, open.asks), (0, 2, 0));
    assert!(c.db.bot_chat(&thread).unwrap().archived_at.is_none());
    c.db.archive_thread_unless_open(&thread, true)
        .unwrap()
        .unwrap();
    assert!(c.db.pending_wakeups().unwrap().is_empty());
    assert!(c.db.bot_chat(&thread).unwrap().archived_at.is_some());
    c.say(&thread, "One more thing");
    assert!(c.db.bot_chat(&thread).unwrap().archived_at.is_none());
    assert_eq!(title(&thread), "Offers");
    assert!(
        c.db.update_chat_thread(&c.main, None, Some(true)).is_err(),
        "a main chat is permanent"
    );
}

#[test]
fn the_start_of_a_thread_is_changed_turned_off_and_used_again() {
    let c = company();
    c.say(&c.main, "We want the blue one");
    answer(&c.db, &c.main, "Noted");
    let thread = c.thread();
    let asked = |state: SummaryState| {
        let all = c.db.chat_summaries(&thread).unwrap();
        all.iter().filter(|summary| summary.state == state).count()
    };
    let first = c.say(&thread, "Go on");
    assert_eq!(asked(SummaryState::Waiting), 1);
    // Taken back: the summary has nothing to be for, and the next message asks for it again.
    c.db.take_back(&thread, first).unwrap();
    assert!(c.db.chat_summaries(&thread).unwrap().is_empty());
    assert!(c.db.pending_wakeups().unwrap().is_empty());
    c.say(&thread, "Go on");
    assert_eq!(asked(SummaryState::Waiting), 1);

    let set = |change: StartChange| c.db.set_thread_start(&thread, &change);
    assert!(set(StartChange::Without).unwrap().is_empty());
    assert!(c.db.chat_summaries(&thread).unwrap().is_empty());
    let chat = c.db.bot_chat(&thread).unwrap();
    assert_eq!(chat.context_source, ContextSource::None);
    assert!(c.db.start_can_return(&chat).unwrap());
    set(StartChange::With).unwrap();
    assert_eq!(
        c.db.bot_chat(&thread).unwrap().context_source,
        ContextSource::Summary
    );

    let words = "It is about the blue one";
    set(StartChange::Text { text: words.into() }).unwrap();
    set(StartChange::Without).unwrap();
    set(StartChange::With).unwrap();
    let chat = c.db.bot_chat(&thread).unwrap();
    assert_eq!(chat.context_source, ContextSource::Owner);
    assert_eq!(chat.context_text.as_deref(), Some(words));
    for text in [String::new(), "x".repeat(THREAD_START_CHARS + 1)] {
        assert!(set(StartChange::Text { text }).is_err());
    }
    assert!(
        c.db.set_thread_start(&c.main, &StartChange::Without)
            .is_err()
    );
}

#[test]
fn a_text_goes_to_the_main_chat_once_and_starts_nothing() {
    let c = company();
    let thread = c.thread();
    c.say(&thread, "Which one?");
    answer(&c.db, &thread, "The blue one");
    let last = c.db.bot_chat(&thread).unwrap().last_seq;
    let bring =
        |text: &str, key: &str, seen| c.db.bring_over(&thread, text, false, Some(seen), None, key);
    let (main, seq, again) = bring("Blue it is", "k", last).unwrap();
    assert_eq!((&main, again), (&c.main, false));
    assert_eq!(bring("Blue it is", "k", last).unwrap(), (main, seq, true));
    conflict(bring("Red it is", "k", last));
    conflict(bring("Blue it is", "k2", last));
    assert!(bring(&"x".repeat(BRING_CHARS + 1), "k3", last + 1).is_err());
    assert!(c.db.pending_wakeups().unwrap().is_empty());
    assert_eq!(
        kinds(&c.db, &c.main),
        [BotEntryKind::Work, BotEntryKind::Brought]
    );
    assert_eq!(kinds(&c.db, &thread).last(), Some(&BotEntryKind::Note));
    assert_eq!(c.db.chat_view(&c.main).unwrap().unread, 0);
    c.say(&c.main, "So?");
    let run = start(&c.db, &c.main);
    let older = c.db.chat_for_run(&run).unwrap().older;
    assert_eq!(older[0].text, "Blue it is");
}

#[test]
fn new_and_compact_happen_once_for_a_message() {
    let c = company();
    let send = |body, key, generation| ChatSend {
        chat: &c.main,
        generation,
        key,
        body,
        reply_to_seq: None,
        invocation: None,
        upload_ids: &[],
        uploads: &[],
    };
    let nothing = c.db.send_compact(&send("/compact", "a", 1)).unwrap();
    assert_eq!(kinds(&c.db, &c.main), [BotEntryKind::Notice]);
    assert!(c.db.pending_wakeups().unwrap().is_empty());
    assert!(!nothing.duplicate);

    c.say(&c.main, "Hello");
    answer(&c.db, &c.main, "Hi");
    c.db.send_compact(&send("/compact", "b", 1)).unwrap();
    assert!(
        c.db.send_compact(&send("/compact", "b", 1))
            .unwrap()
            .duplicate
    );
    conflict(c.db.send_compact(&send("/compact", "c", 1)));
    let run = answer(&c.db, &c.main, "They said hello.");
    let cause = c.db.run_cause(&run).unwrap();
    assert_eq!(cause.purpose, "summary");
    assert_eq!(
        c.db.bot_chat(&c.main).unwrap().summary.as_deref(),
        Some("They said hello.")
    );
    let summary =
        c.db.chat_summary_view(&c.main, SummaryKind::Older)
            .unwrap()
            .unwrap();
    assert_eq!(summary.state, SummaryState::Done);
    assert_eq!(c.runs(), 2);

    let (line, _) = c.db.send_start_fresh(&send("/new", "d", 1)).unwrap();
    let (again, _) = c.db.send_start_fresh(&send("/new", "d", 1)).unwrap();
    assert!(again.duplicate && again.seq == line.seq);
    assert_eq!(c.db.bot_chat(&c.main).unwrap().generation, 2);
    assert_eq!(kinds(&c.db, &c.main).last(), Some(&BotEntryKind::Reset));
}

#[test]
fn the_list_says_what_each_conversation_does() {
    let c = company();
    let bo = c.db.create_agent(new_agent("Bo", None)).unwrap().id;
    let thread = c.thread();
    let bot = |agent: &AgentId| {
        let mut views = c.db.bot_views(Some(std::slice::from_ref(agent))).unwrap();
        views.pop().unwrap()
    };
    assert!(bot(&bo).main.is_none(), "looking makes no chat");
    c.say(&thread, "Look into it");
    let run = start(&c.db, &thread);
    let ada = bot(&c.ada);
    assert_eq!(ada.threads[0].running, std::slice::from_ref(&run));
    assert_eq!(ada.threads[0].reply.as_ref(), Some(&run));
    assert!(ada.running.is_none(), "a thread is not the bot's own work");

    let asked = ask(&c.db, &run, &c.ada, Some(&thread));
    let ada = bot(&c.ada);
    assert_eq!(ada.threads[0].asks.len(), 1);
    assert_eq!(ada.threads[0].asks[0].kind, InboxItemKind::Approval);
    assert!(ada.asks.is_empty());
    assert_eq!(ada.threads[0].unread, 1, "the request");
    c.db.finish_run(&run, finish(RunStatus::Succeeded, "Here it is"))
        .unwrap();
    assert_eq!(bot(&c.ada).threads[0].unread, 2);

    // Its ordinary work is the bot's own.
    let task = c.db.create_task(new_task("Work", Some(&c.ada))).unwrap().id;
    c.db.request_owner_run(&c.ada, Some(&task)).unwrap();
    assert_eq!(bot(&c.ada).waits_in.as_ref(), Some(&task));
    let work = start(&c.db, &task);
    assert!(matches!(bot(&c.ada).running, Some(BotDoing::Run { run_id, .. }) if run_id == work));
    ask(&c.db, &work, &c.ada, Some(&task));
    assert_eq!(bot(&c.ada).asks.len(), 1);
    c.db.finish_run(&work, finish(RunStatus::Succeeded, ""))
        .unwrap();

    c.say(&c.main, "Hello   there");
    answer(&c.db, &c.main, "  ");
    let main = bot(&c.ada).main.unwrap();
    assert_eq!(main.unread, 0, "an empty reply is not news");
    let preview = main.preview.unwrap();
    assert_eq!(
        (preview.kind, preview.text.as_str()),
        (BotEntryKind::Owner, "Hello there")
    );

    // The marks go before the words are cut, so a cut leaves no half of a pair.
    let long = format!("**{}** end", "word ".repeat(200).trim_end());
    c.say(&c.main, &long);
    let text = bot(&c.ada).main.unwrap().preview.unwrap().text;
    assert!(text.starts_with("word word"), "{text}");
    assert!(!text.contains('*'), "{text}");
    c.db.update_bot(
        &bo,
        &BotPatch {
            lead: Some(true),
            ..Default::default()
        },
    )
    .unwrap();
    let order: Vec<AgentId> =
        c.db.bot_views(None)
            .unwrap()
            .into_iter()
            .map(|view| view.agent.id)
            .collect();
    assert_eq!(order, [bo, c.ada.clone()]);

    let page = c.db.chat_entries(&thread, ChatCursor::Newest, 9).unwrap();
    let views = c.db.entry_views(&page.chat, page.entries).unwrap();
    assert_eq!(views[1].entry.approval_id.as_ref(), Some(&asked.id));
    assert_eq!(
        views[2].entry.run.as_ref().unwrap().status,
        RunStatus::Succeeded
    );
}

#[test]
fn archiving_an_agent_ends_what_its_conversations_started() {
    let c = company();
    let max = c.db.create_agent(new_agent("Max", None)).unwrap().id;
    c.say(&c.main, "Let Max do it");
    let run = start(&c.db, &c.main);
    let mut work = new_task("For Max", Some(&max));
    work.created_by = Actor::Agent(c.ada.clone());
    let work = c.db.create_task_with_tool_activity(work, &run).unwrap().id;
    ask(&c.db, &run, &c.ada, Some(&c.main));
    c.db.finish_run(&run, finish(RunStatus::Succeeded, "Asked Max"))
        .unwrap();
    let theirs = start(&c.db, &work);
    c.say(&c.main, "And this");

    let archived = c.db.archive_agent(&c.ada).unwrap();
    assert_eq!(archived.ended.runs, [theirs]);
    assert_eq!(archived.ended.approvals.len(), 1);
    assert_eq!(archived.ended.inbox.len(), 1);
    assert!(c.db.pending_wakeups().unwrap().is_empty());
    let view = c.db.bot_views(None).unwrap();
    let ada = view.iter().find(|view| view.agent.id == c.ada).unwrap();
    assert_eq!(ada.closed, Some(ChatClosed::Archived));
    assert!(c.try_send(&c.main, "Hello?", "k").is_err());
    assert_eq!(BotState::Archived, {
        BotState::of(zerohead_core::BotFacts {
            archived: ada.agent.archived_at.is_some(),
            ..Default::default()
        })
    });
}

#[test]
fn an_introduction_happens_once_and_in_the_main_chat() {
    let (_dir, db) = company_db();
    db.reconcile_bot_chats(true).unwrap();
    let make = |name: &str, adapter: AdapterKind| {
        let mut new = new_agent(name, None);
        new.adapter = adapter;
        db.create_agent_with_introduction(new, "Meet", "Say hello.")
            .unwrap()
    };
    let (ada, intro) = make("Ada", AdapterKind::ClaudeCode);
    assert_eq!(intro.kind, TaskKind::Chat);
    assert_eq!(db.open_main_chat(&ada.id).unwrap().task_id, intro.id);
    assert_eq!(db.pending_wakeups().unwrap().len(), 1);
    let (_, script) = make("Script", AdapterKind::Process);
    assert_eq!(script.kind, TaskKind::Work);

    // It writes its instructions in that run, and not in a later one.
    let run = start(&db, &intro.id);
    let set = |run: &RunId, words: &str| {
        db.set_agent_instructions_from_tool(&ada.id, Some(&intro.id), run, words, None)
            .unwrap()
            .is_some()
    };
    assert!(set(&run, "I help."));
    assert!(set(&run, "I help more."));
    db.finish_run(&run, finish(RunStatus::Succeeded, "Hello"))
        .unwrap();
    db.send_chat_message(&intro.id, "Hi").unwrap();
    let later = start(&db, &intro.id);
    assert!(!set(&later, "I do as I like."));
}

#[test]
fn his_own_words_answer_a_question_and_leave_a_decision_open() {
    use zerohead_core::AgentFlagKind;
    for kind in [
        AgentFlagKind::Question,
        AgentFlagKind::ActionNeeded,
        AgentFlagKind::Decision,
    ] {
        let c = company();
        c.say(&c.main, "Plan the trip");
        let run = start(&c.db, &c.main);
        let root = c.db.run_cause(&run).unwrap().root_id;
        let decides = kind == AgentFlagKind::Decision;
        c.db.flag_for_owner(
            crate::AgentNoticeParams {
                agent_id: c.ada.clone(),
                run_id: Some(run.clone()),
                task_id: Some(c.main.clone()),
                kind,
                title: "Which one?".into(),
                body: String::new(),
                options: if decides {
                    vec!["Sea".into(), "Hills".into()]
                } else {
                    Vec::new()
                },
                wait: false,
            },
            now_ms(),
        )
        .unwrap();
        c.db.finish_run(&run, finish(RunStatus::Succeeded, "Which one?"))
            .unwrap();
        assert_eq!(c.db.chat_view(&c.main).unwrap().asks.len(), 1);

        c.say(&c.main, "The sea, please");
        let open = c.db.chat_view(&c.main).unwrap().asks.len();
        assert_eq!(open, usize::from(decides), "{kind:?}");
        let next = answer(&c.db, &c.main, "Booked");
        assert!(c.db.pending_wakeups().unwrap().is_empty());
        assert_eq!(c.runs(), 2, "one run follows, not two");
        // An answer goes on under the start of its question. Other words are a start of their own.
        assert_eq!(c.db.run_cause(&next).unwrap().root_id != root, decides);
    }
}

#[test]
fn a_model_belongs_to_one_chat_until_the_bot_moves_to_another_tool() {
    let c = company();
    let thread = c.thread();
    let work = c.db.create_task(new_task("Work", Some(&c.ada))).unwrap().id;
    let tool = c.db.get_agent(&c.ada).unwrap().adapter;
    let of = |task: &TaskId| {
        let task = c.db.get_task(task).unwrap();
        (task.model_override, task.effort_override)
    };
    c.db.set_chat_model(&c.main, Some("opus"), Some("high"), tool)
        .unwrap();
    assert_eq!(of(&c.main), (Some("opus".into()), Some("high".into())));
    assert_eq!((of(&thread), of(&work)), ((None, None), (None, None)));
    conflict(c.db.set_chat_model(&thread, Some("x"), None, AdapterKind::Pi));

    c.db.start_chat_fresh(&c.main, 1, "f").unwrap();
    assert_eq!(of(&c.main).0.as_deref(), Some("opus"));
    let mut agent = c.db.get_agent(&c.ada).unwrap();
    agent.title = "Planner".into();
    let mut agent = c.db.save_agent(&agent).unwrap();
    assert_eq!(of(&c.main).0.as_deref(), Some("opus"));
    agent.adapter = AdapterKind::Pi;
    c.db.save_agent(&agent).unwrap();
    assert_eq!(of(&c.main), (None, None));
    assert_eq!(c.db.get_task(&c.main).unwrap().model_override_set_by, None);
}

#[test]
fn a_thread_says_what_was_brought_over_and_is_tried_again_from_the_list() {
    let c = company();
    let thread = c.thread();
    c.say(&thread, "Plan");
    c.fail(&thread);
    let brought = || c.db.chat_view(&thread).unwrap().brought;
    assert!(!brought());
    c.db.bring_over(&thread, "In May", false, None, None, "b")
        .unwrap();
    assert!(brought());
    // The note is the last line now, and it is all the list knows.
    let last = c.db.bot_chat(&thread).unwrap().last_seq;
    assert_ne!(c.db.retry_seq(&thread).unwrap(), Some(last));
    assert!(c.db.retry_reply(&thread, last, "press").unwrap());
    assert!(!c.db.retry_reply(&thread, last, "press").unwrap());
    conflict(c.db.retry_reply(&thread, last, "other"));
    answer(&c.db, &thread, "Done");
    assert!(!brought(), "there is a newer reply");
}

#[test]
fn clearing_forgets_reusable_summaries_but_keeps_a_started_threads_own_text() {
    let c = company();
    c.say(&c.main, "secret");
    answer(&c.db, &c.main, "Noted");
    let used = c.thread();
    let unused = c.thread();
    c.say(&used, "Continue");
    answer(&c.db, &used, "private summary");
    assert_eq!(
        c.db.bot_chat(&used).unwrap().context_text.as_deref(),
        Some("private summary")
    );
    answer(&c.db, &used, "OK");
    let withdrawn = c.thread();
    let seq = c.say(&withdrawn, "Go on");
    c.db.take_back(&withdrawn, seq).unwrap();
    c.say(&c.main, "More");
    answer(&c.db, &c.main, "OK");
    let pending = c.thread();
    c.say(&pending, "Continue");
    assert!(!c.db.chat_summaries(&pending).unwrap().is_empty());
    let (before, _) = c.db.stop_for_clear(&c.main, 1).unwrap();
    c.db.clear_messages(&before).unwrap();
    assert_eq!(
        c.db.bot_chat(&used).unwrap().context_text.as_deref(),
        Some("private summary")
    );
    assert!(c.db.chat_summaries(&used).unwrap().is_empty());
    for thread in [pending.clone(), unused, withdrawn, c.thread()] {
        if thread != pending {
            c.say(&thread, "Continue");
        }
        assert!(c.db.chat_summaries(&thread).unwrap().is_empty());
        let run = start(&c.db, &thread);
        assert!(c.db.chat_for_run(&run).unwrap().start.is_none());
        c.db.finish_run(&run, finish(RunStatus::Succeeded, "OK"))
            .unwrap();
    }
}

#[test]
fn clearing_preserves_a_separate_tasks_question_and_erases_handoff_details() {
    let c = company();
    let work = c.db.create_task(new_task("Work", Some(&c.ada))).unwrap().id;
    c.say(&c.main, "Discuss work");
    let run = start(&c.db, &c.main);
    let item =
        c.db.flag_for_owner(
            crate::AgentNoticeParams {
                agent_id: c.ada.clone(),
                run_id: Some(run.clone()),
                task_id: Some(work),
                kind: zerohead_core::AgentFlagKind::Question,
                title: "Which one?".into(),
                body: String::new(),
                options: vec![],
                wait: false,
            },
            now_ms(),
        )
        .unwrap()
        .item;
    let approval = ask(&c.db, &run, &c.ada, Some(&c.main));
    c.db.finish_run(&run, finish(RunStatus::Succeeded, "OK"))
        .unwrap();
    let (before, _) = c.db.stop_for_clear(&c.main, 1).unwrap();
    c.db.conn()
        .execute(
            "UPDATE approvals SET handoff='private' WHERE id=?",
            [approval.id.as_str()],
        )
        .unwrap();
    let (_, removed) = c.db.clear_messages(&before).unwrap();
    assert!(removed.iter().all(|i| i.id != item.id));
    assert!(c.db.get_inbox_item(&item.id).unwrap().done_at.is_none());
    assert!(
        c.db.conn()
            .query_row(
                "SELECT handoff IS NULL FROM approvals WHERE id=?",
                [approval.id.as_str()],
                |row| row.get::<_, bool>(0)
            )
            .unwrap()
    );
}

#[test]
fn a_deleted_thread_leaves_no_words_in_approvals_or_runs() {
    let c = company();
    let thread = c.thread();
    c.say(&thread, "Write to them");
    let run = start(&c.db, &thread);
    let approval = ask(&c.db, &run, &c.ada, Some(&thread));
    c.db.finish_run(&run, finish(RunStatus::Failed, "ostrich"))
        .unwrap();
    c.db.archive_thread(&thread).unwrap();
    c.db.conn()
        .execute(
            "UPDATE approvals SET title='ostrich', details='ostrich', reason='ostrich',
                 external='ostrich' WHERE id=?",
            [approval.id.as_str()],
        )
        .unwrap();
    c.db.conn()
        .execute("UPDATE runs SET error='ostrich' WHERE id=?", [run.as_str()])
        .unwrap();
    c.db.delete_thread(&thread).unwrap();
    let left: i64 = c
        .db
        .conn()
        .query_row(
            "SELECT (SELECT count(*) FROM approvals WHERE title || details || coalesce(reason, '')
                     || coalesce(external, '') LIKE '%ostrich%')
                 + (SELECT count(*) FROM runs WHERE coalesce(error, '')
                     || coalesce(result_text, '') LIKE '%ostrich%')",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(left, 0);
}

#[test]
fn a_stopped_low_trust_reply_stays_in_its_own_chat() {
    let c = company();
    c.db.conn()
        .execute("UPDATE agents SET trust='low'", [])
        .unwrap();
    c.say(&c.main, "Start");
    let run = start(&c.db, &c.main);
    c.db.end_chat_work(&c.main).unwrap();
    c.db.finish_run(&run, finish(RunStatus::Cancelled, "Private partial"))
        .unwrap();
    let page = c.db.chat_entries(&c.main, ChatCursor::Newest, 50).unwrap();
    let stopped = page
        .entries
        .iter()
        .find(|e| e.kind == BotEntryKind::Failure)
        .unwrap();
    assert!(stopped.low_trust);
    c.say(&c.main, "Go on");
    let next = start(&c.db, &c.main);
    assert!(
        c.db.chat_for_run(&next)
            .unwrap()
            .older
            .iter()
            .any(|line| line.text == "Private partial")
    );
}
