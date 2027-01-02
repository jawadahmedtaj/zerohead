//! Drive actual tool mutations, controlling the point where a scheduler claims each input.
use std::sync::Arc;
use zerohead_core::{
    Actor, AdapterKind, Agent, AgentFlagKind, AgentTrust, ApprovalDecision, CompanyId, Run,
    RunStatus, TaskKind, TaskPriority, TaskStatus, now_ms,
};
use zerohead_engine::{ApprovalAsk, Engine, EngineConfig};
use zerohead_store::{
    AgentNoticeParams, CompanyDb, NewAgent, NewTask, ReportUpOutcome, RunFinish, RunTargetInfo,
    Store, TaskPatch,
};

fn open(dir: &std::path::Path, company: &CompanyId) -> (Engine, Arc<CompanyDb>) {
    let store = Arc::new(Store::open(dir).unwrap());
    let db = store.company(company).unwrap();
    let engine = Engine::new(
        store,
        EngineConfig {
            adapters: Arc::new(|_| panic!("a held root must never reach the adapter")),
            require_connected_harness: false,
            runs_per_hour: 100,
            ..Default::default()
        },
    );
    engine.recover().unwrap();
    (engine, db)
}

fn agent(db: &CompanyDb, name: &str, manager: Option<&Agent>) -> Agent {
    db.create_agent(NewAgent {
        name: name.into(),
        title: "Engineer".into(),
        reports_to: manager.map(|m| m.id.clone()),
        adapter: AdapterKind::ClaudeCode,
        adapter_config: serde_json::json!({}),
        trust: AgentTrust::Trusted,
        heartbeat_interval_s: None,
        instructions: String::new(),
        paused: false,
        independent: false,
        project_ids: vec![],
        default_project_id: None,
        fallback_chain: vec![],
        fallback_mode: None,
        workspace_mode: None,
        full_subagent_control: Some(true),
    })
    .unwrap()
}

fn task(agent: &Agent, actor: Actor) -> NewTask {
    NewTask {
        title: "Check the release".into(),
        description: String::new(),
        status: TaskStatus::Todo,
        kind: TaskKind::Work,
        priority: TaskPriority::Medium,
        project_id: None,
        inherit_default_project: false,
        assignee_agent_id: Some(agent.id.clone()),
        assignee_team_id: None,
        parent_task_id: None,
        created_by: actor,
        blocked_by: vec![],
        workspace_mode: None,
        model_override: None,
        effort_override: None,
        model_override_set_by: None,
        invoked_skill_path: None,
        invocation: None,
    }
}

fn finish(status: RunStatus) -> RunFinish {
    RunFinish {
        status,
        exit_code: None,
        error: None,
        result_text: None,
    }
}

fn claim(db: &CompanyDb, agent: &Agent) -> Run {
    let queue = db.pending_wakeups().unwrap();
    assert_eq!(queue.len(), 1);
    assert_eq!(queue[0].agent_id, agent.id);
    db.claim_wakeup(&queue[0]).unwrap().unwrap()
}

#[tokio::test]
async fn read_limit_and_dismissed_unknown_start_stay_quiet_for_three_ticks() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let company = store.create_company("Work").unwrap().id;
    let (engine, db) = open(dir.path(), &company);
    let ada = agent(&db, "Ada", None);
    let work = db
        .create_task_with_side_effects(task(&ada, Actor::User))
        .unwrap();
    let sql =
        rusqlite::Connection::open(store.company_dir(&company).join("company.sqlite")).unwrap();
    let root: String = sql
        .query_row(
            "SELECT root_id FROM task_causes WHERE task_id=?",
            [work.id.as_str()],
            |r| r.get(0),
        )
        .unwrap();
    sql.execute("UPDATE roots SET used=11 WHERE id=?", [&root])
        .unwrap();
    db.bound_run_root(&root).unwrap();
    let unverified = db.create_task(task(&ada, Actor::User)).unwrap();
    db.add_comment_with_tool_activity(
        &unverified.id,
        &Actor::Agent(zerohead_core::AgentId::new()),
        "Check",
        &zerohead_core::RunId::new(),
    )
    .unwrap();
    assert_eq!(db.pending_wakeups().unwrap().len(), 2);
    assert!(db.ready_wakeups().unwrap().is_empty());
    db.mark_all_inbox_read(now_ms()).unwrap();
    let dismissed = || {
        sql.query_row(
            "SELECT count(*) FROM inbox_items WHERE done_at IS NOT NULL AND read_at IS NOT NULL",
            [],
            |r| r.get::<_, i64>(0),
        )
        .unwrap()
    };
    assert_eq!(dismissed(), 1);
    assert!(
        db.list_inbox_items(false, now_ms())
            .unwrap()
            .items
            .iter()
            .any(|i| i.kind == zerohead_core::InboxItemKind::RunLimit
                && i.read_at.is_some()
                && i.done_at.is_none())
    );
    engine.tick().await.unwrap(); // publish the outstanding hold once
    let version = || {
        sql.query_row("PRAGMA data_version", [], |r| r.get::<_, i64>(0))
            .unwrap()
    };
    let before = version();
    for _ in 0..3 {
        engine.tick().await.unwrap();
    }
    assert_eq!(dismissed(), 1);
    assert_eq!(version(), before, "scheduler wrote to a quiet company");
    db.request_owner_run(&ada.id, None).unwrap();
    assert_eq!(db.ready_wakeups().unwrap().len(), 1);
}

#[tokio::test]
async fn a_comment_delivers_an_unshown_decision_once_after_launch_failure() {
    use zerohead_core::{RunEvent, RunOutcome};
    use zerohead_runner::{AgentAdapter, CancelHandle, RunHandle, RunSpec, RunnerError};
    struct Capture(std::sync::Mutex<Vec<String>>);
    #[async_trait::async_trait]
    impl AgentAdapter for Capture {
        fn kind(&self) -> AdapterKind {
            AdapterKind::ClaudeCode
        }
        async fn start(&self, spec: RunSpec) -> Result<RunHandle, RunnerError> {
            let mut prompts = self.0.lock().unwrap();
            prompts.push(spec.prompt);
            if prompts.len() == 1 {
                return Err(RunnerError::InvalidConfig("Launch failed".into()));
            }
            let (send, events) = tokio::sync::mpsc::channel(2);
            send.try_send(RunEvent::Started { pid: 1_000_000_001 })
                .unwrap();
            send.try_send(RunEvent::Finished {
                outcome: RunOutcome::Succeeded,
                exit_code: Some(0),
                result_text: None,
                error: None,
            })
            .unwrap();
            Ok(RunHandle {
                events,
                cancel: CancelHandle::new(),
            })
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path()).unwrap());
    let company = store.create_company("Work").unwrap().id;
    let db = store.company(&company).unwrap();
    let capture = Arc::new(Capture(Default::default()));
    let adapter = capture.clone();
    let engine = Engine::new(
        store,
        EngineConfig {
            adapters: Arc::new(move |_| Ok(adapter.clone() as Arc<dyn AgentAdapter>)),
            require_connected_harness: false,
            ..Default::default()
        },
    );
    let ada = agent(&db, "Ada", None);
    let work = engine
        .create_task(&company, task(&ada, Actor::User))
        .unwrap();
    let run = claim(&db, &ada);
    let approval = engine
        .request_approval(
            &company,
            ApprovalAsk {
                agent_id: ada.id.clone(),
                run_id: run.id.clone(),
                task_id: Some(work.id.clone()),
                kind: Some("plan".into()),
                title: "Ship?".into(),
                details: "Check the build".into(),
            },
        )
        .unwrap();
    db.finish_run(&run.id, finish(RunStatus::Succeeded))
        .unwrap();
    engine
        .decide_approval(&company, &approval.id, ApprovalDecision::Approved, None)
        .unwrap();
    engine.tick().await.unwrap();
    engine.idle().await;
    assert_eq!(db.approval_notes(&ada.id, Some(&work.id)).unwrap().len(), 1);
    for body in ["Please continue", "Anything else?"] {
        // His answer ends the review, and the run it starts finishes the task.
        db.update_task(
            &work.id,
            TaskPatch {
                status: Some(TaskStatus::InReview),
                ..Default::default()
            },
        )
        .unwrap();
        engine
            .add_comment(&company, &Actor::User, &work.id, body)
            .unwrap();
        engine.tick().await.unwrap();
        engine.idle().await;
    }
    let prompts = capture.0.lock().unwrap();
    assert_eq!(prompts.len(), 3);
    assert!(prompts[1].contains("The owner approved a request you made."));
    assert!(!prompts[2].contains("## Approval decisions"));
}

#[tokio::test]
async fn one_limit_across_reports_approvals_fallback_closure_and_comments_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    let company = Store::open(dir.path())
        .unwrap()
        .create_company("Work")
        .unwrap()
        .id;
    let (engine, db) = open(dir.path(), &company);
    let ada = agent(&db, "Ada", None);
    let bo = agent(&db, "Bo", Some(&ada));
    let manager = Actor::Agent(ada.id.clone());
    let worker = Actor::Agent(bo.id.clone());
    let parent = engine
        .create_task(&company, task(&ada, Actor::User))
        .unwrap();
    let first = claim(&db, &ada);
    let root = db.run_cause(&first.id).unwrap().root_id;
    let mut new = task(&bo, manager.clone());
    new.parent_task_id = Some(parent.id.clone());
    let child = engine
        .create_task_for_tool(&company, new, &first.id)
        .unwrap();
    db.finish_run(&first.id, finish(RunStatus::Succeeded))
        .unwrap();
    let second = claim(&db, &bo);
    assert_eq!(db.bound_run_root(&root).unwrap().used, 2);
    let ReportUpOutcome::ToManager { manager_task, .. } = db
        .report_up(
            AgentNoticeParams {
                agent_id: bo.id.clone(),
                task_id: Some(child.id.clone()),
                run_id: Some(second.id.clone()),
                wait: true,
                kind: AgentFlagKind::Question,
                title: "Which version?".into(),
                body: String::new(),
                options: vec![],
            },
            now_ms(),
        )
        .unwrap()
    else {
        panic!("expected manager")
    };
    db.finish_run(&second.id, finish(RunStatus::Succeeded))
        .unwrap();
    let third = claim(&db, &ada);
    engine
        .add_comment_for_tool(&company, &manager, &manager_task.id, "Latest", &third.id)
        .unwrap();
    db.finish_run(&third.id, finish(RunStatus::Succeeded))
        .unwrap();
    let fourth = claim(&db, &bo);
    assert_eq!(db.run_cause(&fourth.id).unwrap().origin, "report");
    let approval = engine
        .request_approval(
            &company,
            ApprovalAsk {
                agent_id: bo.id.clone(),
                run_id: fourth.id.clone(),
                task_id: Some(child.id.clone()),
                kind: Some("plan".into()),
                title: "Ship?".into(),
                details: "Check the build".into(),
            },
        )
        .unwrap();
    db.finish_run(&fourth.id, finish(RunStatus::Succeeded))
        .unwrap();
    engine
        .decide_approval(&company, &approval.id, ApprovalDecision::Approved, None)
        .unwrap();
    let fifth = db
        .claim_wakeup_with_target(
            &db.pending_wakeups().unwrap()[0],
            Some(&RunTargetInfo {
                target_key: "primary".into(),
                effective_adapter: None,
                effective_model: None,
                effective_effort: None,
                fallback_reason: None,
                fallback_index: None,
                model_source: None,
            }),
        )
        .unwrap()
        .unwrap();
    assert_eq!(
        db.claimed_approval_notes(&fifth.id).unwrap()[0].id,
        approval.id
    );
    db.finish_run_with_requeue(&fifth.id, finish(RunStatus::Failed), true)
        .unwrap();
    drop((engine, db));
    let (engine, db) = open(dir.path(), &company);
    assert_eq!(
        db.pending_wakeups().unwrap()[0].attempted_fallbacks,
        ["primary"]
    );
    let sixth = claim(&db, &bo);
    assert_eq!(db.run_cause(&sixth.id).unwrap().origin, "fallback");
    assert_eq!(
        db.claimed_approval_notes(&sixth.id).unwrap()[0].id,
        approval.id
    );
    engine
        .update_task_for_tool(
            &company,
            &worker,
            &child.id,
            TaskPatch {
                status: Some(TaskStatus::Done),
                ..Default::default()
            },
            &sixth.id,
        )
        .unwrap();
    db.finish_run(&sixth.id, finish(RunStatus::Succeeded))
        .unwrap();
    let seventh = claim(&db, &ada);
    assert_eq!(db.run_cause(&seventh.id).unwrap().origin, "children_done");
    let other = db.create_task(task(&bo, Actor::User)).unwrap();
    engine
        .run_now_by(&company, &ada.id, &seventh.id, &bo.id, Some(&other.id))
        .unwrap();
    db.finish_run(&seventh.id, finish(RunStatus::Succeeded))
        .unwrap();
    for (from, actor, to) in [(&bo, &worker, &parent), (&ada, &manager, &other)]
        .into_iter()
        .cycle()
        .take(4)
    {
        let run = claim(&db, from);
        assert_eq!(db.run_cause(&run.id).unwrap().root_id, root);
        engine
            .add_comment_for_tool(&company, actor, &to.id, "Please check again", &run.id)
            .unwrap();
        db.finish_run(&run.id, finish(RunStatus::Succeeded))
            .unwrap();
    }
    engine.tick().await.unwrap();
    let hold = db.run_root(&root).unwrap();
    assert_eq!((hold.used, hold.allowed, hold.held), (11, 12, true));
    drop((engine, db));
    let (engine, db) = open(dir.path(), &company);
    engine.tick().await.unwrap();
    assert_eq!(db.run_root(&root).unwrap(), hold);
    let wake = &db.pending_wakeups().unwrap()[0];
    let answer = db.claim_final_answer(wake).unwrap().unwrap();
    assert!(db.run_cause(&answer.id).unwrap().final_answer);
    assert!(
        engine
            .add_comment_for_tool(&company, &worker, &parent.id, "Again", &answer.id)
            .is_err()
    );
    db.finish_and_settle(&answer.id, finish(RunStatus::Succeeded), false)
        .unwrap();
    assert!(db.pending_wakeups().unwrap().is_empty());
    let hold = db.run_root(&root).unwrap();
    let extended = db.extend_run_root(&root, hold.revision, "yes").unwrap();
    assert_eq!(
        (extended.used, extended.allowed, extended.held),
        (12, 24, false)
    );
    assert_eq!(
        extended,
        db.extend_run_root(&root, hold.revision, "yes").unwrap()
    );
    assert!(db.extend_run_root(&root, hold.revision, "other").is_err());
}

#[test]
fn ordinary_work_remains_unbounded_and_counts_every_admission() {
    let dir = tempfile::tempdir().unwrap();
    let company = Store::open(dir.path())
        .unwrap()
        .create_company("Work")
        .unwrap()
        .id;
    let (engine, db) = open(dir.path(), &company);
    let a = agent(&db, "Ada", None);
    let b = agent(&db, "Bo", Some(&a));
    let first = engine.create_task(&company, task(&a, Actor::User)).unwrap();
    let other = db.create_task(task(&b, Actor::User)).unwrap();
    let mut root = None;
    for (from, to) in [(&a, &other), (&b, &first)].into_iter().cycle().take(17) {
        let run = claim(&db, from);
        let id = db.run_cause(&run.id).unwrap().root_id;
        assert_eq!(&id, root.get_or_insert(id.clone()));
        engine
            .add_comment_for_tool(
                &company,
                &Actor::Agent(from.id.clone()),
                &to.id,
                "Check",
                &run.id,
            )
            .unwrap();
        db.finish_run(&run.id, finish(RunStatus::Succeeded))
            .unwrap();
    }
    let id = root.unwrap();
    let view = db.run_root(&id).unwrap();
    assert_eq!((view.used, view.bounded, view.held), (17, false, false));
    assert!(db.bound_run_root(&id).unwrap().held);
    let wake = &db.pending_wakeups().unwrap()[0];
    assert!(db.claim_wakeup(wake).unwrap().is_none());
    assert!(db.claim_final_answer(wake).unwrap().is_none());
}

#[test]
fn the_same_new_routine_waits_once_and_applies_once() {
    use zerohead_core::{ApprovalStatus, RoutineSchedule, RoutinesCreateParams};
    use zerohead_store::AutomationEdit;
    let dir = tempfile::tempdir().unwrap();
    let c = Store::open(dir.path())
        .unwrap()
        .create_company("Work")
        .unwrap()
        .id;
    let (engine, db) = open(dir.path(), &c);
    let ada = agent(&db, "Ada", None);
    let propose = || {
        db.request_owner_run(&ada.id, None).unwrap();
        let run = claim(&db, &ada);
        let edit = AutomationEdit::Routine(RoutinesCreateParams {
            company_id: c.clone(),
            title: "Check mail".into(),
            agent_id: ada.id.clone(),
            instructions: "Read mail".into(),
            schedule: RoutineSchedule::Daily {
                at: "09:00".into(),
                also: vec![],
            },
            time_zone: "UTC".into(),
            paused: None,
            notify: None,
            steps: None,
        });
        let a = engine
            .request_automation(&c, &ada.id, &run.id, edit.clone())
            .unwrap();
        assert_eq!(
            engine
                .request_automation(&c, &ada.id, &run.id, edit)
                .unwrap()
                .id,
            a.id
        );
        db.finish_run(&run.id, finish(RunStatus::Succeeded))
            .unwrap();
        a.id
    };
    let first = propose();
    assert_eq!(propose(), first, "another run asks for the same change");
    assert!(db.list_routines(None).unwrap().is_empty());
    assert_eq!(
        engine
            .decide_approval(&c, &first, ApprovalDecision::Approved, None)
            .unwrap()
            .status,
        ApprovalStatus::Approved
    );
    assert_eq!(db.list_routines(None).unwrap().len(), 1);
    let run = claim(&db, &ada);
    assert_eq!(db.claimed_approval_notes(&run.id).unwrap().len(), 1);
    assert!(db.pending_wakeups().unwrap().is_empty());
}

/// Only what the owner was shown decides: an unrelated edit of the agent changes nothing, a
/// change of the schedule itself does. The owner's own pause is not the agent's to undo.
#[test]
fn the_owners_pause_needs_the_owner_and_unrelated_edits_keep_a_request_good() {
    use zerohead_core::{AgentStatus, ApprovalStatus, RoutineSchedule, RoutinesCreateParams};
    use zerohead_store::AutomationEdit;
    let dir = tempfile::tempdir().unwrap();
    let c = Store::open(dir.path())
        .unwrap()
        .create_company("Work")
        .unwrap()
        .id;
    let (engine, db) = open(dir.path(), &c);
    let ada = agent(&db, "Ada", None);
    db.request_owner_run(&ada.id, None).unwrap();
    let run = claim(&db, &ada);
    let asked = engine
        .request_automation(
            &c,
            &ada.id,
            &run.id,
            AutomationEdit::Routine(RoutinesCreateParams {
                company_id: c.clone(),
                title: "Check mail".into(),
                agent_id: ada.id.clone(),
                instructions: "Read mail".into(),
                schedule: RoutineSchedule::Daily {
                    at: "09:00".into(),
                    also: vec![],
                },
                time_zone: "UTC".into(),
                paused: None,
                notify: None,
                steps: None,
            }),
        )
        .unwrap();
    let mut edited = db.get_agent(&ada.id).unwrap();
    edited.instructions = "Be brief.".into();
    edited.status = AgentStatus::Paused;
    db.save_agent(&edited).unwrap();
    edited.status = AgentStatus::Active;
    db.save_agent(&edited).unwrap();
    assert_eq!(
        engine
            .decide_approval(&c, &asked.id, ApprovalDecision::Approved, None)
            .unwrap()
            .status,
        ApprovalStatus::Approved
    );
    let id = db.list_routines(None).unwrap()[0].id.clone();
    let bot = Actor::Agent(ada.id.clone());
    engine.pause_routine_by(&bot, &c, &id, now_ms()).unwrap();
    engine.resume_routine_by(&bot, &c, &id, now_ms()).unwrap();
    engine
        .pause_routine_by(&Actor::User, &c, &id, now_ms())
        .unwrap();
    engine.pause_routine_by(&bot, &c, &id, now_ms()).unwrap();
    assert!(engine.resume_routine_by(&bot, &c, &id, now_ms()).is_err());
    let resume = engine
        .request_automation(&c, &ada.id, &run.id, AutomationEdit::Resume(id.clone()))
        .unwrap();
    engine
        .decide_approval(&c, &resume.id, ApprovalDecision::Approved, None)
        .unwrap();
    assert!(!db.list_routines(None).unwrap()[0].paused);
    engine.pause_routine_by(&bot, &c, &id, now_ms()).unwrap();
    engine.resume_routine_by(&bot, &c, &id, now_ms()).unwrap();
}

#[test]
fn interrupted_trigger_setup_is_reported_once_and_never_reclaimed() {
    use zerohead_core::{
        ApprovalStatus, ComposioAccountStatus, ConnectorApproval, ConnectorId, TriggersCreateParams,
    };
    use zerohead_store::{AutomationEdit, NewComposioConnector};
    let dir = tempfile::tempdir().unwrap();
    let c = Store::open(dir.path())
        .unwrap()
        .create_company("Work")
        .unwrap()
        .id;
    let (engine, db) = open(dir.path(), &c);
    let ada = agent(&db, "Ada", None);
    let app = db
        .create_composio_connector(NewComposioConnector {
            id: ConnectorId::new(),
            slug: "mail".into(),
            toolkit: "mail".into(),
            name: "Mail".into(),
            version: "1".into(),
            account_id: Some("account".into()),
            account_status: ComposioAccountStatus::Active,
            auth_config_id: None,
            user_id: None,
            imported: false,
            approval: ConnectorApproval::Never,
        })
        .unwrap();
    db.request_owner_run(&ada.id, None).unwrap();
    let run = claim(&db, &ada);
    let ask = |config| {
        engine.request_automation(
            &c,
            &ada.id,
            &run.id,
            AutomationEdit::Trigger(TriggersCreateParams {
                company_id: c.clone(),
                connector_id: app.id.clone(),
                config,
                slug: "NEW_MAIL".into(),
                rule: Default::default(),
                agent_id: None,
                template: None,
                per_hour: None,
                per_day: None,
                resume: None,
                steps: None,
            }),
        )
    };
    assert!(ask(serde_json::json!({"nested":{"api_key":"private"}})).is_err());
    let a = ask(serde_json::json!({})).unwrap();
    db.finish_run(&run.id, finish(RunStatus::Succeeded))
        .unwrap();
    drop((engine, db));
    let (engine, db) = open(dir.path(), &c);
    assert!(db.claim_provision(&a.id).unwrap().is_some());
    assert!(db.claim_provision(&a.id).unwrap().is_none());
    assert!(
        engine
            .decide_approval(&c, &a.id, ApprovalDecision::Approved, None)
            .is_err()
    );
    drop((engine, db));
    for _ in 0..2 {
        let (_, db) = open(dir.path(), &c);
        assert!(db.claim_provision(&a.id).unwrap().is_none());
        let decision = db.get_approval(&a.id).unwrap();
        assert_eq!(decision.status, ApprovalStatus::Rejected);
        assert!(decision.reason.unwrap().contains("Not finished"));
        assert!(db.list_triggers(None, now_ms()).unwrap().is_empty());
        assert_eq!(db.ready_wakeups().unwrap().len(), 1);
    }
}

#[test]
fn ordinary_work_that_asks_another_bot_gets_the_limit_of_its_start() {
    let dir = tempfile::tempdir().unwrap();
    let company = Store::open(dir.path())
        .unwrap()
        .create_company("Work")
        .unwrap()
        .id;
    let (engine, db) = open(dir.path(), &company);
    db.reconcile_bot_chats(true).unwrap();
    let a = agent(&db, "Ada", None);
    let b = agent(&db, "Bo", Some(&a));
    engine.create_task(&company, task(&a, Actor::User)).unwrap();
    let run = claim(&db, &a);
    let root = db.run_cause(&run.id).unwrap().root_id;
    assert!(!db.run_root(&root).unwrap().bounded);
    let ask = |brief| zerohead_store::NewAsk {
        bot: &b.id,
        brief,
        done_when: None,
        reply: zerohead_core::HandoffReply::Result,
        files: &[],
    };
    db.ask_bot(&run.id, &ask("Check it")).unwrap().unwrap();
    let view = db.run_root(&root).unwrap();
    assert!(view.bounded && !view.held);
    db.finish_run(&run.id, finish(RunStatus::Succeeded))
        .unwrap();
    // The other bot runs under the same start, so its runs count there.
    let bos = claim(&db, &b);
    assert_eq!(db.run_cause(&bos.id).unwrap().root_id, root);
    assert_eq!(db.run_root(&root).unwrap().used, 2);
}
