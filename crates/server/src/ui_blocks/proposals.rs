//! Only these operations can reach owner services. No method name or RPC parameter
//! object comes from the model. Hires retain the proposing agent's identity and gates.
use super::*;
use ProposedAction::*;
use sha2::{Digest, Sha256};
use zerohead_engine::{HireAsk, Hired, agent_config};
use zerohead_store::StoreError;

pub(super) type Hashes = BTreeMap<String, String>;
pub(super) fn hash(value: &impl serde::Serialize) -> String {
    crate::attachments::hex_lower(&Sha256::digest(json!(value).to_string().as_bytes()))
}

fn budget(db: &CompanyDb, scope: BudgetScope, target: Option<&str>) -> Outcome<Option<Budget>> {
    Ok(db.list_budgets()?.into_iter().find(|b| {
        b.scope == scope
            && match scope {
                BudgetScope::Company => true,
                BudgetScope::Agent => b.agent_id.as_ref().map(AgentId::as_str) == target,
                BudgetScope::Team => b.team_id.as_ref().map(TeamId::as_str) == target,
            }
    }))
}

/// Chosen by the server entry point. Never infer authority from a card ID.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Origin {
    Agent,
    Operator,
}

fn visible_task(db: &CompanyDb, id: &TaskId, origin: Origin) -> Result<Task, StoreError> {
    let task = db.get_task(id)?;
    let visible = match origin {
        Origin::Agent => task.kind != TaskKind::Personal,
        Origin::Operator => crate::operator::visible(&task),
    };
    if !visible {
        return Err(StoreError::NotFound("Task".into()));
    }
    Ok(task)
}

fn check_hiring_manager(b: &UiBlockRecord, manager: Option<&AgentId>) -> Outcome<()> {
    if manager.is_some_and(|id| id != &b.agent_id) {
        return Err(RpcError::invalid("Only the proposing agent can request this hire.").into());
    }
    Ok(())
}

struct Snapshot<'a> {
    origin: Origin,
    db: &'a CompanyDb,
    hashes: Hashes,
}

impl Snapshot<'_> {
    fn add(
        &mut self,
        key: String,
        value: Result<impl serde::Serialize, StoreError>,
    ) -> Outcome<()> {
        match value {
            Ok(v) => {
                self.hashes.insert(key, hash(&v));
            }
            // A deletion is drift too. Never disclose the database or a foreign entity.
            Err(StoreError::NotFound(_)) => {
                self.hashes.insert(key, String::new());
            }
            Err(e) => return Err(e.into()),
        }
        Ok(())
    }

    fn agent(&mut self, id: &AgentId) -> Outcome<()> {
        self.add(
            format!("agent:{id}"),
            self.db.get_agent(id).map(agent_config::mask_agent),
        )
    }

    fn team(&mut self, id: &TeamId) -> Outcome<()> {
        self.add(format!("team:{id}"), self.db.get_team(id))
    }

    fn assignment(&mut self, a: &Option<AgentId>, t: &Option<TeamId>) -> Outcome<()> {
        if let Some(id) = a {
            self.agent(id)?;
        }
        if let Some(id) = t {
            self.team(id)?;
        }
        Ok(())
    }

    fn entity(&mut self, r: &EntityRef) -> Outcome<()> {
        match r {
            EntityRef::Task { id } => {
                self.add(format!("task:{id}"), visible_task(self.db, id, self.origin))
            }
            EntityRef::Agent { id } => self.agent(id),
            EntityRef::Team { id } => self.team(id),
            EntityRef::Routine { id } => self.add(format!("routine:{id}"), self.db.get_routine(id)),
            EntityRef::Connector { id } => {
                self.add(format!("connector:{id}"), self.db.get_connector(id))
            }
            EntityRef::Budget { id } => self.add(format!("budget:{id}"), self.db.get_budget(id)),
        }
    }

    fn operation(&mut self, b: &UiBlockRecord, op: &ProposedAction) -> Outcome<String> {
        let db = self.db;
        let toggle = |paused: bool| if paused { "Pauses" } else { "Resumes" };
        Ok(match op {
            SaveLens {
                title, sections, ..
            } => {
                for id in sections.iter().flat_map(LensSection::teams) {
                    self.team(id)?;
                }
                format!(
                    "Pins “{title}” with {} sections under Views and Home.",
                    sections.len()
                )
            }
            CreateTeam {
                name,
                parent_team_id,
                manager_agent_id,
            } => {
                self.assignment(manager_agent_id, parent_team_id)?;
                format!("Creates team {name}.")
            }
            CreateAgent {
                name,
                manager_agent_id,
                team_id,
                paused,
                ..
            } => {
                if self.origin == Origin::Operator {
                    return Err(RpcError::invalid("Hiring requires a proposing agent.").into());
                }
                check_hiring_manager(b, manager_agent_id.as_ref())?;
                self.agent(&b.agent_id)?;
                if let Some(id) = team_id {
                    self.team(id)?;
                }
                self.add("company:settings".into(), db.company_settings())?;
                format!(
                    "Requests a {}hire for {name} under the company hiring policy.",
                    if *paused { "paused " } else { "" }
                )
            }
            UpdateAgent { agent_id, patch } => {
                self.agent(agent_id)?;
                if let Some(t) = &patch.team_id {
                    self.team(t)?;
                }
                format!(
                    "{} agent {agent_id}.",
                    patch.paused.map_or("Updates", toggle)
                )
            }
            CreateTask {
                title,
                assignee_agent_id,
                assignee_team_id,
                project_id,
                ..
            } => {
                if title.trim_start().starts_with('/') {
                    return Err(
                        RpcError::invalid("Task proposals cannot run slash commands.").into(),
                    );
                }
                self.assignment(assignee_agent_id, assignee_team_id)?;
                if let Some(id) = project_id {
                    self.add(format!("project:{id}"), db.get_project(id))?;
                }
                format!("Creates task “{title}”.")
            }
            UpdateTask {
                task_id,
                assignee_agent_id,
                assignee_team_id,
                ..
            } => {
                self.entity(&EntityRef::Task {
                    id: task_id.clone(),
                })?;
                self.assignment(assignee_agent_id, assignee_team_id)?;
                format!("Updates task {task_id}.")
            }
            CreateRoutine {
                name,
                assignee_agent_id,
                ..
            } => {
                self.agent(assignee_agent_id)?;
                format!("Schedules {name} in UTC.")
            }
            ToggleRoutine { routine_id, paused } => {
                self.entity(&EntityRef::Routine {
                    id: routine_id.clone(),
                })?;
                format!("{} routine {routine_id}.", toggle(*paused))
            }
            SetBudget {
                scope,
                target_id,
                monthly_limit_cents,
            } => {
                match (scope, target_id.as_deref()) {
                    (BudgetScope::Agent, Some(id)) => self.agent(&id.into())?,
                    (BudgetScope::Team, Some(id)) => self.team(&id.into())?,
                    (BudgetScope::Company, None) => {}
                    (BudgetScope::Company, Some(id)) if id == b.company_id.as_str() => {}
                    _ => return Err(RpcError::invalid("Invalid budget target.").into()),
                }
                let current = budget(db, *scope, target_id.as_deref())?;
                self.add(
                    format!(
                        "budget:{}:{}",
                        enum_str(scope),
                        target_id.as_deref().unwrap_or_default()
                    ),
                    Ok(current),
                )?;
                format!(
                    "Sets monthly {} budget to ${}.{:02}.",
                    enum_str(scope),
                    monthly_limit_cents / 100,
                    monthly_limit_cents % 100
                )
            }
            ToggleConnectorTool {
                connector_id,
                tool_name,
                disabled,
            } => {
                self.entity(&EntityRef::Connector {
                    id: connector_id.clone(),
                })?;
                format!(
                    "{} connector tool {tool_name}.",
                    if *disabled { "Disables" } else { "Enables" }
                )
            }
            UpdateCompanyPolicy { field, enabled } => {
                self.add("company:settings".into(), db.company_settings())?;
                format!(
                    "{} {}.",
                    if *enabled { "Enables" } else { "Disables" },
                    enum_str(field).replace('_', " ")
                )
            }
        })
    }
}

pub(super) fn snapshot(
    db: &CompanyDb,
    b: &UiBlockRecord,
    origin: Origin,
) -> Outcome<(Hashes, Vec<String>)> {
    let mut s = Snapshot {
        origin,
        db,
        hashes: Hashes::new(),
    };
    let mut notes = Vec::new();
    match &b.payload {
        UiBlockPayload::EntitySnapshot { refs, .. } => {
            for r in refs {
                s.entity(r)?;
            }
        }
        UiBlockPayload::ActionProposal { operations, .. } => {
            for op in operations {
                notes.push(s.operation(b, op)?);
            }
        }
        _ => {}
    }
    Ok((s.hashes, notes))
}

pub(super) fn apply(
    state: &AppState,
    db: &CompanyDb,
    b: &UiBlockRecord,
    original: Hashes,
    p: &UiBlocksResolveParams,
    remote: bool,
    origin: Origin,
) -> Outcome<Result<ActionProposalExecutionResult, UiBlockDriftSummary>> {
    let UiBlockPayload::ActionProposal { operations, .. } = &b.payload else {
        return Err(RpcError::invalid("Expected an action proposal.").into());
    };
    if let Some(indices) = &p.selected_op_indices
        && (indices.is_empty()
            || indices.len() > operations.len()
            || indices
                .iter()
                .enumerate()
                .any(|(i, n)| *n as usize >= operations.len() || indices[..i].contains(n)))
    {
        return Err(RpcError::invalid("Select distinct operation indices in range.").into());
    }
    let (current, _) = snapshot(db, b, origin)?;
    if b.state_hash.as_ref() != Some(&hash(&current)) && !p.force_on_drift.unwrap_or(false) {
        let entries = current
            .iter()
            .filter(|(k, v)| original.get(*k) != Some(*v))
            .map(|(k, v)| UiBlockDriftEntry {
                entity: k.clone(),
                missing: v.is_empty(),
            })
            .collect();
        return Ok(Err(UiBlockDriftSummary { entries }));
    }
    if current.values().any(String::is_empty) {
        return Err(RpcError::invalid("Referenced entity no longer exists.").into());
    }
    match origin {
        Origin::Agent => db.claim_ui_proposal(&b.id)?,
        Origin::Operator => state.store.claim_operator_plan(b)?,
    }
    let mut steps = Vec::new();
    for (i, op) in operations.iter().enumerate() {
        let index = i as u32;
        let mut step = ProposedActionStepResult {
            index,
            status: ProposedActionStepStatus::Skipped,
            entity: None,
            approval_id: None,
            message: None,
        };
        if p.selected_op_indices
            .as_ref()
            .is_none_or(|v| v.contains(&index))
        {
            match execute(state, db, b, op, remote, origin) {
                Ok((entity, approval_id)) => {
                    step.status = ProposedActionStepStatus::Succeeded;
                    step.entity = entity;
                    step.approval_id = approval_id;
                    if let SaveLens { title, .. } = op {
                        step.message = Some(format!("Saved “{title}” in Views."));
                    }
                    if step.approval_id.is_some() {
                        step.message = Some(
                            if matches!(op, CreateAgent { .. }) {
                                "Hire requested. Separate approval required."
                            } else {
                                "Review the routine in Approvals."
                            }
                            .into(),
                        );
                    }
                    let details = json!({
                        "index": index, "op": json!(op)["op"],
                        "entity": step.entity, "approval_id": step.approval_id
                    });
                    if let Err(error) = db.add_activity(
                        &Actor::User,
                        "ui_block.applied",
                        "ui_block",
                        b.id.as_str(),
                        details,
                    ) {
                        tracing::error!(%error, "could not record UI block activity");
                        step.message = Some(
                            "Change succeeded but its activity entry could not be saved.".into(),
                        );
                    }
                }
                Err(e) => {
                    step.status = ProposedActionStepStatus::Failed;
                    step.message = Some(e.0.message);
                }
            }
        }
        steps.push(step);
    }
    Ok(Ok(ActionProposalExecutionResult { steps }))
}

fn execute(
    state: &AppState,
    db: &CompanyDb,
    b: &UiBlockRecord,
    op: &ProposedAction,
    remote: bool,
    origin: Origin,
) -> Outcome<(Option<EntityRef>, Option<ApprovalId>)> {
    let c = &b.company_id;
    let proposal = matches!(origin, Origin::Agent).then_some(&b.run_id);
    let entity = match op {
        SaveLens {
            title,
            description,
            sections,
        } => {
            db.save_lens(None, title, description.as_deref(), sections)?;
            return Ok((None, None));
        }
        CreateTeam {
            name,
            parent_team_id,
            manager_agent_id,
        } => {
            let result = rpc::teams_create(
                state,
                TeamsCreateParams {
                    company_id: c.clone(),
                    name: name.clone(),
                    place: Some(TeamPlace {
                        team_id: parent_team_id.clone(),
                        agent_id: manager_agent_id.clone(),
                    }),
                },
            )?;
            EntityRef::Team { id: result.team.id }
        }
        CreateAgent {
            name,
            role,
            adapter,
            model,
            effort,
            manager_agent_id,
            team_id,
            instructions,
            paused,
        } => {
            check_hiring_manager(b, manager_agent_id.as_ref())?;
            let request = HireAsk {
                agent_id: b.agent_id.clone(),
                run_id: b.run_id.clone(),
                name: name.clone(),
                title: role.clone(),
                adapter: *adapter,
                model: model.clone(),
                adapter_config: effort.map(|v| json!({"effort":v})),
                heartbeat_interval_s: None,
                trust: None,
                can_edit_own_instructions: None,
                use_all_connectors: None,
                team_id: team_id.clone(),
                project_ids: vec![],
                default_project_id: None,
                fallback_mode: None,
                fallback_chain: vec![],
                workspace_mode: None,
                paused: paused.then_some(true),
                instructions: instructions.clone(),
                reason: "Requested through an owner-reviewed action proposal.".into(),
            };
            match state.engine.request_hire(c, request)? {
                Hired::Asked(a) => return Ok((None, Some(a.id))),
                Hired::Now(a) => EntityRef::Agent { id: a.id },
            }
        }
        UpdateAgent { agent_id, patch } => {
            let mut params: zerohead_core::rpc::AgentsUpdateParams =
                rpc::params(json!({"company_id":c,"agent_id":agent_id}))?;
            params.name = patch.name.clone();
            params.title = patch.role.clone();
            params.instructions = patch.instructions.clone();
            params.team_id = patch.team_id.clone().map(Some);
            params.status = patch.paused.map(|v| {
                if v {
                    AgentStatus::Paused
                } else {
                    AgentStatus::Active
                }
            });
            if patch.model.is_some() || patch.effort.is_some() {
                let a = agent_config::mask_agent(db.get_agent(agent_id)?);
                if matches!(a.adapter, AdapterKind::Http | AdapterKind::Process) {
                    return Err(RpcError::invalid("This adapter has no model settings.").into());
                }
                let mut config = a.adapter_config;
                if let Some(model) = &patch.model {
                    config["model"] = json!(model);
                }
                if let Some(effort) = patch.effort {
                    config["effort"] = json!(effort);
                }
                params.adapter_config = Some(config);
            }
            EntityRef::Agent {
                id: rpc::agents_update(state, params)?.agent.id,
            }
        }
        CreateTask {
            title,
            description,
            assignee_agent_id,
            assignee_team_id,
            project_id,
            priority,
        } => {
            let mut params: zerohead_core::rpc::TasksCreateParams = rpc::params(
                json!({"company_id":c,"title":title,"description":description,"priority":priority,"assignee_agent_id":assignee_agent_id,"assignee_team_id":assignee_team_id}),
            )?;
            params.project_id = project_id.clone().map(Some);
            EntityRef::Task {
                id: rpc::tasks_create(state, params, remote, proposal)?.task.id,
            }
        }
        UpdateTask {
            task_id,
            status,
            assignee_agent_id,
            assignee_team_id,
        } => {
            visible_task(db, task_id, origin)?;
            let mut params: zerohead_core::rpc::TasksUpdateParams =
                rpc::params(json!({"company_id":c,"task_id":task_id,"status":status}))?;
            params.assignee_agent_id = assignee_agent_id.clone().map(Some);
            params.assignee_team_id = assignee_team_id.clone().map(Some);
            EntityRef::Task {
                id: rpc::tasks_update(state, params, true, proposal)?.task.id,
            }
        }
        CreateRoutine {
            name,
            schedule,
            prompt,
            assignee_agent_id,
            notify,
        } => {
            let params = RoutinesCreateParams {
                company_id: c.clone(),
                title: name.clone(),
                instructions: prompt.clone(),
                agent_id: assignee_agent_id.clone(),
                schedule: schedule.clone(),
                time_zone: "UTC".into(),
                paused: None,
                notify: *notify,
            };
            if let Some(run) = proposal {
                let a = state.engine.request_automation(
                    c,
                    &b.agent_id,
                    run,
                    zerohead_store::AutomationEdit::Routine(params),
                )?;
                return Ok((None, Some(a.id)));
            }
            EntityRef::Routine {
                id: rpc::routines_create(state, params)?.routine.id,
            }
        }
        ToggleRoutine { routine_id, paused } => {
            if let Some(run) = proposal {
                let actor = Actor::Agent(b.agent_id.clone());
                if *paused {
                    state
                        .engine
                        .pause_routine_by(&actor, c, routine_id, now_ms())?;
                } else if db.authorized_schedule(routine_id.as_str(), false)? {
                    state
                        .engine
                        .resume_routine_by(&actor, c, routine_id, now_ms())?;
                } else {
                    let a = state.engine.request_automation(
                        c,
                        &b.agent_id,
                        run,
                        zerohead_store::AutomationEdit::Resume(routine_id.clone()),
                    )?;
                    return Ok((None, Some(a.id)));
                }
                return Ok((
                    Some(EntityRef::Routine {
                        id: routine_id.clone(),
                    }),
                    None,
                ));
            }
            let params = RoutineParams {
                company_id: c.clone(),
                routine_id: routine_id.clone(),
            };
            let result = if *paused {
                rpc::routines_pause(state, params)
            } else {
                rpc::routines_resume(state, params)
            }?;
            EntityRef::Routine {
                id: result.routine.id,
            }
        }
        SetBudget {
            scope,
            target_id,
            monthly_limit_cents,
        } => {
            let old = budget(db, *scope, target_id.as_deref())?;
            let params = BudgetsSetParams {
                company_id: c.clone(),
                scope: *scope,
                agent_id: target_id
                    .as_deref()
                    .filter(|_| *scope == BudgetScope::Agent)
                    .map(Into::into),
                team_id: target_id
                    .as_deref()
                    .filter(|_| *scope == BudgetScope::Team)
                    .map(Into::into),
                limit_e7: monthly_limit_cents * 100_000,
                warn_percent: old.as_ref().map(|b| b.warn_percent),
                hard_stop: old.as_ref().map(|b| b.hard_stop),
                reservation_e7: old.map(|b| b.reservation_e7),
            };
            EntityRef::Budget {
                id: crate::governance::budgets_set(state, params)?.budget.id,
            }
        }
        ToggleConnectorTool {
            connector_id,
            tool_name,
            disabled,
        } => {
            let mut tools = db.get_connector(connector_id)?.disabled_tools;
            if *disabled {
                tools.insert(tool_name.clone());
            } else {
                tools.remove(tool_name);
            }
            let params = rpc::params(
                json!({"company_id":c,"connector_id":connector_id,"disabled_tools":tools}),
            )?;
            EntityRef::Connector {
                id: crate::connectors::update(state, params, None)?.connector.id,
            }
        }
        UpdateCompanyPolicy { field, enabled } => {
            let mut params: zerohead_core::rpc::CompanySettingsUpdateParams =
                rpc::params(json!({"company_id":c}))?;
            match field {
                CompanyPolicyField::AgentsEditOwnInstructions => {
                    params.agents_edit_own_instructions = Some(*enabled)
                }
                CompanyPolicyField::GranularConnectorAccess => {
                    params.granular_connector_access = Some(*enabled)
                }
            }
            rpc::companies_update_settings(state, params)?;
            return Ok((None, None));
        }
    };
    Ok((Some(entity), None))
}
