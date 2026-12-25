//! Only an owner write or an approved edit changes the live schedule. Review
//! and application read the same rows under IMMEDIATE, including who may ask.
use super::{
    ApprovalRequest, CompanyDb, NewRoutine, NewTrigger, RoutinePatch, TriggerPatch,
    get_working_agent_in, routines, teams, triggers,
};
use crate::{Result, StoreError};
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use zerohead_core::*;

#[derive(Clone, Serialize, Deserialize)]
pub enum AutomationEdit {
    Routine(RoutinesCreateParams),
    ChangeRoutine(RoutinesUpdateParams),
    Resume(RoutineId),
    Trigger(TriggersCreateParams),
    ChangeTrigger(TriggersUpdateParams),
    Heartbeat(AgentId, i64),
}

/// Only returned after a durable claim. No store lock crosses the network.
pub enum Provision {
    Create(TriggersCreateParams, String),
    Toggle(String, bool),
}
pub enum Provisioned {
    Created { name: String, instance: String },
    Toggled,
    Interrupted,
}

pub(super) fn needs_owner() -> StoreError {
    StoreError::Conflict("This change needs the owner's approval.".into())
}
fn stale() -> StoreError {
    StoreError::Conflict(
        "The agent, app or schedule changed. Ask again with the current settings.".into(),
    )
}
fn private_setting(v: &serde_json::Value) -> bool {
    match v {
        serde_json::Value::Array(a) => a.iter().any(private_setting),
        serde_json::Value::Object(map) => map.iter().any(|(k, v)| {
            let key = k.to_ascii_lowercase().replace(['_', '-', ' '], "");
            [
                "password",
                "secret",
                "token",
                "apikey",
                "credential",
                "authorization",
                "privatekey",
                "headers",
                "cookie",
            ]
            .iter()
            .any(|part| key.contains(part))
                || private_setting(v)
        }),
        _ => false,
    }
}
pub(super) fn authorized(tx: &rusqlite::Connection, id: &str, trigger: bool) -> Result<bool> {
    let sql = if trigger {
        "SELECT authorized FROM triggers WHERE id=?"
    } else {
        "SELECT authorized FROM routines WHERE id=?"
    };
    Ok(tx.query_row(sql, [id], |r| r.get(0))?)
}

pub(super) fn check_target(
    tx: &Transaction<'_>,
    caller: &AgentId,
    target: &AgentId,
) -> Result<Agent> {
    get_working_agent_in(tx, caller)?;
    if caller != target && !teams::reach(tx, caller)?.has_agent(target) {
        return Err(stale());
    }
    get_working_agent_in(tx, target)
}

fn connector(tx: &Transaction<'_>, caller: &AgentId, id: &ConnectorId) -> Result<(String, String)> {
    if !CompanyDb::effective_grants_in(tx, Some(caller))?
        .iter()
        .any(|g| &g.connector_id == id)
    {
        return Err(stale());
    }
    tx.query_row(
        "SELECT name,composio_account_id FROM connectors WHERE id=? AND enabled AND kind='composio'
         AND composio_account_status='active' AND composio_account_id IS NOT NULL",
        [id.as_str()],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()?
    .ok_or_else(stale)
}

pub(super) fn check_trigger(tx: &Transaction<'_>, caller: &AgentId, t: &Trigger) -> Result<()> {
    connector(tx, caller, &t.connector_id)?;
    if let Some(target) = &t.agent_id {
        check_target(tx, caller, target)?;
    }
    Ok(())
}

/// "hour", "2 hours", "90 minutes", for after "every".
fn interval_words(seconds: i64) -> String {
    let (count, unit) = match seconds {
        s if s % 86400 == 0 => (s / 86400, "day"),
        s if s % 3600 == 0 => (s / 3600, "hour"),
        s if s % 60 == 0 => (s / 60, "minute"),
        s => (s, "second"),
    };
    if count == 1 {
        unit.to_owned()
    } else {
        format!("{count} {unit}s")
    }
}

/// Whether an agent may switch the schedule back on by itself. Being on is always the owner's
/// permission; the owner's own pause takes it back; an agent's pause leaves it as it was.
pub(super) fn set_authorized(
    tx: &rusqlite::Connection,
    table: &'static str,
    id: &str,
    actor: &Actor,
    asked: Option<bool>,
    paused: bool,
) -> Result<()> {
    if !paused || (asked == Some(true) && !matches!(actor, Actor::Agent(_))) {
        tx.execute(
            &format!("UPDATE {table} SET authorized=?1 WHERE id=?2"),
            params![!paused, id],
        )?;
    }
    Ok(())
}

fn routine_words(r: &NewRoutine, name: &str) -> String {
    let when = match &r.schedule {
        RoutineSchedule::Daily { at } => format!("Every day at {at}"),
        RoutineSchedule::Weekdays { days, at } => format!(
            "{} at {at}",
            days.iter()
                .map(|d| format!("{d:?}"))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        RoutineSchedule::EveryHours { hours: 1 } => "Every hour".to_string(),
        RoutineSchedule::EveryHours { hours } => format!("Every {hours} hours"),
    };
    let notify = match r.notify {
        RoutineNotify::EachTime => "Tell me each time",
        RoutineNotify::Never => "No alerts",
        RoutineNotify::OnlyWhenNeeded => "Tell me only when needed",
    };
    format!(
        "{} · {name}\n{when} ({}) · {} · {notify}\n{}",
        r.title,
        r.time_zone,
        if r.paused { "Paused" } else { "On" },
        r.instructions
    )
}

fn trigger_words(t: &NewTrigger, app: &str, name: Option<String>, paused: bool) -> String {
    let action = match name {
        Some(name) => format!(
            "Create a task for {name}: {}",
            t.template.as_deref().unwrap_or("Use the event title")
        ),
        None => "Record only".into(),
    };
    let resume = if t.resume == TriggerResume::Auto {
        "Resume automatically"
    } else {
        "Wait for me at the limit"
    };
    let mut words = format!(
        "{app} · {} · {}\n{action}\nUp to {} tasks an hour and {} a day · {resume}",
        t.slug.replace('_', " "),
        if paused { "Paused" } else { "On" },
        t.per_hour,
        t.per_day
    );
    if let Some(settings) = t.config.as_object() {
        for (k, v) in settings {
            words.push_str(&format!(
                "\n{k}: {}",
                v.as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| v.to_string())
            ));
        }
    }
    words
}

#[derive(Serialize, Deserialize, PartialEq)]
struct Binding {
    agents: Vec<AgentId>,
    account: Option<String>,
}
#[derive(Serialize, Deserialize)]
struct Payload {
    edit: AutomationEdit,
    binding: Binding,
}
struct Review {
    kind: &'static str,
    destination: String,
    revision: i64,
    title: String,
    details: String,
    binding: Binding,
    provision: Option<Provision>,
    change: Change,
}
enum Change {
    Routine(Option<RoutineId>, NewRoutine),
    Trigger(Option<TriggerId>, NewTrigger, bool),
    Heartbeat(AgentId, i64),
}

fn review(
    tx: &Transaction<'_>,
    caller: &AgentId,
    edit: &AutomationEdit,
    now: i64,
) -> Result<Review> {
    let mut agents = Vec::new();
    let mut target = |id: &AgentId| -> Result<Agent> {
        let agent = check_target(tx, caller, id)?;
        agents.push(id.clone());
        Ok(agent)
    };
    target(caller)?;
    let mut before = "Off".to_owned();
    let mut account = None;
    let mut provision = None;
    let mut revision = 0;
    let (kind, destination, title, after, change) = match edit {
        AutomationEdit::Heartbeat(id, seconds) => {
            if id == caller || *seconds <= 0 || *seconds > i64::MAX / 1000 {
                return Err(stale());
            }
            let a = target(id)?;
            revision = tx.query_row(
                "SELECT heartbeat_set_at FROM agents WHERE id=?",
                [id.as_str()],
                |r| r.get(0),
            )?;
            if let Some(s) = a.heartbeat_interval_s {
                before = format!("Every {}", interval_words(s));
            }
            (
                "heartbeat",
                id.to_string(),
                format!("Change check-ins for {}", a.name),
                format!("{} checks in every {}.", a.name, interval_words(*seconds)),
                Change::Heartbeat(id.clone(), *seconds),
            )
        }
        AutomationEdit::Routine(_)
        | AutomationEdit::ChangeRoutine(_)
        | AutomationEdit::Resume(_) => {
            let (id, r) = if let AutomationEdit::Routine(p) = edit {
                (
                    None,
                    NewRoutine {
                        title: p.title.clone(),
                        instructions: p.instructions.clone(),
                        agent_id: p.agent_id.clone(),
                        schedule: p.schedule.clone(),
                        time_zone: p.time_zone.clone(),
                        paused: p.paused.unwrap_or(false),
                        notify: p.notify.unwrap_or_default(),
                        anchor_at: 0,
                    },
                )
            } else {
                let id = match edit {
                    AutomationEdit::ChangeRoutine(p) => &p.routine_id,
                    AutomationEdit::Resume(id) => id,
                    _ => unreachable!(),
                };
                let old = routines::view(tx, id)?;
                revision = tx.query_row(
                    "SELECT authority_revision FROM routines WHERE id=?",
                    [id.as_str()],
                    |r| r.get(0),
                )?;
                let mut r = NewRoutine {
                    title: old.title,
                    instructions: old.instructions,
                    agent_id: old.agent_id,
                    schedule: old.schedule,
                    time_zone: old.time_zone,
                    paused: old.paused,
                    notify: old.notify,
                    anchor_at: 0,
                };
                before = routine_words(&r, &target(&r.agent_id)?.name);
                if let AutomationEdit::ChangeRoutine(p) = edit {
                    if let Some(v) = &p.title {
                        r.title = v.clone()
                    }
                    if let Some(v) = &p.instructions {
                        r.instructions = v.clone()
                    }
                    if let Some(v) = &p.agent_id {
                        r.agent_id = v.clone()
                    }
                    if let Some(v) = &p.schedule {
                        r.schedule = v.clone()
                    }
                    if let Some(v) = &p.time_zone {
                        r.time_zone = v.clone()
                    }
                    if let Some(v) = p.notify {
                        r.notify = v
                    }
                } else {
                    r.paused = false;
                }
                (Some(id.clone()), r)
            };
            let name = target(&r.agent_id)?.name;
            let destination = id
                .as_ref()
                .map(ToString::to_string)
                .unwrap_or_else(|| format!("new:{}:{}", r.agent_id, r.title));
            (
                "routine",
                destination,
                format!(
                    "{} routine for {name}",
                    if id.is_some() { "Change" } else { "New" }
                ),
                routine_words(&r, &name),
                Change::Routine(id, r),
            )
        }
        AutomationEdit::Trigger(_) | AutomationEdit::ChangeTrigger(_) => {
            let (id, t, paused, app, acct) = match edit {
                AutomationEdit::Trigger(p) => {
                    let (app, acct) = connector(tx, caller, &p.connector_id)?;
                    provision = Some(Provision::Create(p.clone(), acct.clone()));
                    (
                        None,
                        NewTrigger {
                            connector_id: p.connector_id.clone(),
                            slug: p.slug.clone(),
                            name: String::new(),
                            composio_trigger_id: String::new(),
                            config: p.config.clone(),
                            rule: p.rule,
                            agent_id: p.agent_id.clone(),
                            template: p.template.clone(),
                            per_hour: p.per_hour.unwrap_or(TRIGGER_DEFAULT_PER_HOUR),
                            per_day: p.per_day.unwrap_or(TRIGGER_DEFAULT_PER_DAY),
                            resume: p.resume.unwrap_or_default(),
                        },
                        false,
                        app,
                        acct,
                    )
                }
                AutomationEdit::ChangeTrigger(p) => {
                    if p.release.is_some() {
                        return Err(needs_owner());
                    }
                    let old = triggers::view(tx, &p.trigger_id, now)?;
                    let (app, acct) = connector(tx, caller, &old.connector_id)?;
                    let (rev, instance) = tx.query_row(
                        "SELECT authority_revision,composio_trigger_id FROM triggers WHERE id=?",
                        [old.id.as_str()],
                        |r| Ok((r.get(0)?, r.get::<_, String>(1)?)),
                    )?;
                    revision = rev;
                    let mut t = NewTrigger {
                        connector_id: old.connector_id,
                        slug: old.slug,
                        name: old.name,
                        composio_trigger_id: instance,
                        config: old.config,
                        rule: old.rule,
                        agent_id: old.agent_id,
                        template: old.template,
                        per_hour: old.per_hour,
                        per_day: old.per_day,
                        resume: old.resume,
                    };
                    before = trigger_words(
                        &t,
                        &app,
                        t.agent_id
                            .as_ref()
                            .map(|id| target(id).map(|a| a.name))
                            .transpose()?,
                        old.paused,
                    );
                    let paused = p.paused.unwrap_or(old.paused);
                    if paused != old.paused {
                        provision = Some(Provision::Toggle(t.composio_trigger_id.clone(), !paused));
                    }
                    t.rule = p.rule.unwrap_or(t.rule);
                    t.agent_id = p.agent_id.clone().unwrap_or(t.agent_id);
                    t.template = p.template.clone().unwrap_or(t.template);
                    t.per_hour = p.per_hour.unwrap_or(t.per_hour);
                    t.per_day = p.per_day.unwrap_or(t.per_day);
                    t.resume = p.resume.unwrap_or(t.resume);
                    (Some(old.id), t, paused, app, acct)
                }
                _ => unreachable!(),
            };
            account = Some(acct);
            if private_setting(&t.config) {
                return Err(StoreError::Invalid(
                    "Leave private sign-in details out of trigger settings.".into(),
                ));
            }
            let name = t
                .agent_id
                .as_ref()
                .map(|id| target(id).map(|a| a.name))
                .transpose()?;
            if (t.rule == TriggerRule::CreateTask) != name.is_some() {
                return Err(stale());
            }
            triggers::check_caps(t.per_hour, t.per_day)?;
            let destination = id
                .as_ref()
                .map(ToString::to_string)
                .unwrap_or_else(|| format!("new:{}:{}", t.connector_id, t.slug));
            (
                "trigger",
                destination,
                format!(
                    "{} trigger for {app}",
                    if id.is_some() { "Change" } else { "New" }
                ),
                trigger_words(&t, &app, name, paused),
                Change::Trigger(id, t, paused),
            )
        }
    };
    let details = format!("Proposed\n{after}\n\nBefore\n{before}");
    // Two runs can propose the same new schedule before either decision.
    // There is no live row to version yet. Count prior applications of this
    // exact proposal, without tying two unrelated rules on one app together.
    if matches!(
        edit,
        AutomationEdit::Routine(_) | AutomationEdit::Trigger(_)
    ) {
        revision = tx.query_row(
            "SELECT count(*) FROM automation_requests q JOIN approvals a ON a.id=q.approval_id
             WHERE q.destination=? AND q.state='applied' AND a.details=?",
            params![destination, details],
            |r| r.get(0),
        )?;
    }
    Ok(Review {
        kind,
        destination,
        revision,
        title,
        details,
        binding: Binding { agents, account },
        provision,
        change,
    })
}

pub(super) fn request_in(
    tx: &Transaction<'_>,
    caller: &AgentId,
    run: &RunId,
    edit: AutomationEdit,
) -> Result<(Approval, bool)> {
    let now = now_ms();
    let root: String = tx
        .query_row(
            "SELECT root_id FROM runs WHERE id=? AND agent_id=?
         AND root_id IS NOT NULL AND final_answer=0",
            params![run.as_str(), caller.as_str()],
            |r| r.get(0),
        )
        .optional()?
        .ok_or_else(stale)?;
    let v = review(tx, caller, &edit, now)?;
    for agent in &v.binding.agents {
        let config = get_working_agent_in(tx, agent)?.adapter_config;
        for field in ["env", "headers"] {
            if config[field].as_object().is_some_and(|values| {
                values
                    .values()
                    .filter_map(|v| v.as_str())
                    .any(|s| !s.is_empty() && (v.title.contains(s) || v.details.contains(s)))
            }) {
                return Err(StoreError::Invalid(
                    "Leave private settings out of the request.".into(),
                ));
            }
        }
    }
    let payload = serde_json::json!(Payload {
        edit,
        binding: v.binding
    })
    .to_string();
    if payload.len() > 65536 || v.details.len() > 100000 {
        return Err(StoreError::Invalid(
            "This change is too long to review.".into(),
        ));
    }
    if let Some(existing) = tx
        .query_row(
            &format!(
                "SELECT a.* FROM approvals a JOIN automation_requests q ON a.id=q.approval_id
                 WHERE q.actor_id=?1 AND q.payload=?2 AND q.expected_revision=?3 AND a.details=?4
                   AND a.status='pending' AND {}",
                super::approvals::same_conversation("a", "?5")
            ),
            params![
                caller.as_str(),
                payload,
                v.revision,
                v.details,
                run.as_str()
            ],
            super::approvals::approval_from_row,
        )
        .optional()?
    {
        return Ok((existing, false));
    }
    let request = ApprovalRequest {
        kind: AUTOMATION_CHANGE_KIND.into(),
        title: v.title,
        details: v.details,
        agent_id: caller.clone(),
        run_id: run.clone(),
        task_id: None,
        actor: Actor::Agent(caller.clone()).to_string(),
    };
    let (a, _) = CompanyDb::insert_approval_in(tx, &request, None, None, None)?;
    tx.execute(
        "INSERT INTO automation_requests(approval_id,actor_id,run_id,root_id,kind,destination,
          expected_revision,payload,state,created_at) VALUES(?,?,?,?,?,?,?,?,'pending',?)",
        params![
            a.id.as_str(),
            caller.as_str(),
            run.as_str(),
            root,
            v.kind,
            v.destination,
            v.revision,
            payload,
            now
        ],
    )?;
    Ok((a, true))
}

fn recheck(tx: &Transaction<'_>, a: &Approval) -> Result<Review> {
    let (payload, rev, dest): (String, i64, String) = tx
        .query_row(
            "SELECT payload,expected_revision,destination FROM automation_requests q
         JOIN runs r ON r.id=q.run_id AND r.root_id=q.root_id AND r.agent_id=q.actor_id
         WHERE q.approval_id=? AND q.actor_id=? AND q.run_id=? AND r.final_answer=0",
            params![a.id.as_str(), a.agent_id.as_str(), a.run_id.as_str()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?
        .ok_or_else(stale)?;
    let payload: Payload = serde_json::from_str(&payload).map_err(|_| stale())?;
    let v = review(tx, &a.agent_id, &payload.edit, now_ms())?;
    if v.binding != payload.binding
        || v.revision != rev
        || v.destination != dest
        || v.details != a.details
        || v.title != a.title
    {
        return Err(stale());
    }
    Ok(v)
}

impl CompanyDb {
    pub fn automation_inbox(&self, id: &ApprovalId) -> Result<InboxItem> {
        Ok(self.conn().query_row(
            "SELECT * FROM inbox_items WHERE cause_key=?",
            [format!("approval:{id}")],
            super::inbox::inbox_item_from_row,
        )?)
    }
    pub fn authorized_schedule(&self, id: &str, trigger: bool) -> Result<bool> {
        authorized(&self.conn(), id, trigger)
    }
    /// With `false`, the same change by this agent already waits and nothing was added.
    pub fn request_automation(
        &self,
        caller: &AgentId,
        run: &RunId,
        edit: AutomationEdit,
    ) -> Result<(Approval, bool)> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let a = request_in(&tx, caller, run, edit)?;
        tx.commit()?;
        Ok(a)
    }
    pub fn heartbeat_request(&self, run: &RunId, target: &AgentId) -> Result<Option<Approval>> {
        Ok(self.conn().query_row(
            "SELECT a.* FROM automation_requests q JOIN approvals a ON a.id=q.approval_id
             WHERE q.run_id=? AND q.kind='heartbeat' AND q.destination=? AND a.status='pending' ORDER BY q.id DESC LIMIT 1",
            params![run.as_str(),target.as_str()],super::approvals::approval_from_row,
        ).optional()?)
    }
    pub fn claim_provision(&self, id: &ApprovalId) -> Result<Option<Provision>> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(a) = tx
            .query_row(
                "SELECT a.* FROM approvals a JOIN automation_requests q ON q.approval_id=a.id
             WHERE a.id=? AND a.status='pending' AND q.kind='trigger' AND q.state='pending'",
                [id.as_str()],
                super::approvals::approval_from_row,
            )
            .optional()?
        else {
            return Ok(None);
        };
        let v = match recheck(&tx, &a) {
            Ok(v) => v,
            Err(StoreError::Sqlite(e)) => return Err(e.into()),
            Err(_) => return Ok(None),
        };
        if super::guard::refusal(&tx, id, None)?.is_some() {
            return Ok(None);
        }
        if v.provision.is_some() {
            let changed = tx.execute(
                "UPDATE OR IGNORE automation_requests SET state='claimed',claimed_at=?
                 WHERE approval_id=? AND state='pending'",
                params![now_ms(), id.as_str()],
            )?;
            if changed != 1 {
                return Err(StoreError::Conflict(
                    "This change is already being made.".into(),
                ));
            }
            tx.commit()?;
        }
        Ok(v.provision)
    }
    pub fn interrupted_automations(&self) -> Result<Vec<ApprovalId>> {
        Ok(self
            .conn()
            .prepare("SELECT approval_id FROM automation_requests WHERE state='claimed'")?
            .query_map([], |r| crate::db::get_id(r, "approval_id"))?
            .collect::<rusqlite::Result<_>>()?)
    }
}

pub(super) fn settle(
    tx: &Transaction<'_>,
    a: &Approval,
    status: ApprovalStatus,
    due: routines::NextDue<'_>,
    provision: Option<Provisioned>,
    now: i64,
) -> Result<std::result::Result<Option<Event>, String>> {
    let claimed: bool = tx.query_row(
        "SELECT state='claimed' FROM automation_requests WHERE approval_id=?",
        [a.id.as_str()],
        |r| r.get(0),
    )?;
    if claimed != provision.is_some() {
        return Err(StoreError::Conflict(
            "This change is already being made.".into(),
        ));
    }
    if status != ApprovalStatus::Approved {
        return Ok(Ok(None));
    }
    let checked = recheck(tx, a);
    if claimed && (matches!(provision, Some(Provisioned::Interrupted)) || checked.is_err()) {
        tx.execute(
            "UPDATE automation_requests SET state='interrupted' WHERE approval_id=?",
            [a.id.as_str()],
        )?;
        return Ok(Err(
            "Not finished. Check the trigger in the app before trying again.".into(),
        ));
    }
    let v = match checked {
        Ok(v) => v,
        Err(StoreError::Sqlite(e)) => return Err(e.into()),
        Err(_) => return Ok(Err(format!("Not changed. {}", stale()))),
    };
    if !matches!(
        (&v.provision, &provision),
        (None, None)
            | (Some(Provision::Toggle(..)), Some(Provisioned::Toggled))
            | (
                Some(Provision::Create(..)),
                Some(Provisioned::Created { .. })
            )
    ) {
        return Err(needs_owner());
    }
    let actor = Actor::Agent(a.agent_id.clone());
    let event = match v.change {
        Change::Heartbeat(id, seconds) => {
            tx.execute(
                "UPDATE agents SET heartbeat_interval_s=?,heartbeat_set_at=?2,updated_at=?2 WHERE id=?3",
                params![seconds,now,id.as_str()],
            )?;
            Event::AgentUpdated {
                agent: get_working_agent_in(tx, &id)?,
            }
        }
        Change::Routine(id, mut r) => {
            r.anchor_at = now - now.rem_euclid(60000);
            let routine = if let Some(id) = id {
                let patch = RoutinePatch {
                    title: Some(r.title),
                    instructions: Some(r.instructions),
                    agent_id: Some(r.agent_id),
                    schedule: Some(r.schedule),
                    time_zone: Some(r.time_zone),
                    paused: Some(r.paused),
                    notify: Some(r.notify),
                };
                CompanyDb::update_routine_in(tx, &actor, &id, patch, "routine.updated", now, due)?
            } else {
                CompanyDb::create_routine_in(tx, &actor, r, now, due)?
            };
            Event::RoutineUpdated {
                routine: Box::new(routine),
            }
        }
        Change::Trigger(id, mut t, paused) => {
            let trigger = if let Some(id) = id {
                let patch = TriggerPatch {
                    rule: Some(t.rule),
                    agent_id: Some(t.agent_id),
                    template: Some(t.template),
                    per_hour: Some(t.per_hour),
                    per_day: Some(t.per_day),
                    resume: Some(t.resume),
                    paused: Some(paused),
                    release: false,
                };
                CompanyDb::update_trigger_in(tx, &actor, &id, patch, now)?
            } else {
                let Some(Provisioned::Created { name, instance }) = provision else {
                    return Err(needs_owner());
                };
                t.name = name;
                t.composio_trigger_id = instance;
                CompanyDb::create_trigger_in(tx, &actor, t, now)?
            };
            Event::TriggerUpdated {
                trigger: Box::new(trigger),
            }
        }
    };
    tx.execute(
        "UPDATE automation_requests SET state='applied' WHERE approval_id=?",
        [a.id.as_str()],
    )?;
    Ok(Ok(Some(event)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::company::{MIGRATIONS, roots};

    #[test]
    fn upgrade_preserves_due_work_and_requires_permission_for_unverified_resumes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("company.sqlite");
        let old = crate::db::open(&path, &MIGRATIONS[..43]).unwrap();
        old.execute_batch("INSERT INTO agents(id,name,title,adapter,created_at,updated_at,heartbeat_interval_s) VALUES('ada','Ada','Lead','claude_code',1,1,300);
            INSERT INTO routines(id,title,agent_id,kind,at_minute,time_zone,anchor_at,paused,next_due_at,created_at,updated_at) VALUES
            ('live','Mail','ada','daily',540,'UTC',0,0,5000,1,1),('other','News','ada','daily',545,'UTC',0,1,NULL,1,1);
            INSERT INTO connectors(id,slug,name,url,auth,approval,kind,composio_toolkit,composio_account_id,composio_account_status,created_at,updated_at)
              VALUES('app','mail','Mail','','{}','{}','composio','mail','account','active',1,1);
            INSERT INTO triggers(id,connector_id,slug,name,composio_trigger_id,rule,agent_id,created_at,updated_at)
              VALUES('new_mail','app','MAIL','New mail','outside','create_task','ada',1,1);
            INSERT INTO roots(id,kind,source_key,used,created_at) VALUES('r','owner_task','one',11,1);").unwrap();
        drop(old);
        for _ in 0..2 {
            let db = CompanyDb::open(dir.path()).unwrap();
            assert_eq!(
                db.get_agent(&AgentId::from("ada"))
                    .unwrap()
                    .heartbeat_interval_s,
                Some(300)
            );
            let due = db.due_routines(5000).unwrap();
            assert_eq!(due.len(), 1);
            assert_eq!(due[0].0.title, "Mail");
            assert!(db.authorized_schedule("live", false).unwrap());
            assert!(db.authorized_schedule("new_mail", true).unwrap());
            let trigger = db.get_trigger(&TriggerId::from("new_mail"), 5000).unwrap();
            assert!(!trigger.paused);
            assert_eq!(trigger.rule, TriggerRule::CreateTask);
            assert!(
                db.update_routine_by(
                    &Actor::Agent(AgentId::from("ada")),
                    &RoutineId::from("other"),
                    RoutinePatch {
                        paused: Some(false),
                        ..Default::default()
                    },
                    "routine.resumed",
                    1,
                    &|_, _, _| Some(2)
                )
                .is_err()
            );
            let mut conn = db.conn();
            let tx = conn.transaction().unwrap();
            assert!(roots::bound_in(&tx, "r").unwrap().unwrap_err().held);
            tx.rollback().unwrap();
            drop(conn);
            assert!(!db.run_root("r").unwrap().bounded);
            assert!(db.take_root_updates().unwrap().is_empty());
        }
    }
}
