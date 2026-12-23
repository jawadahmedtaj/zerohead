import type {
  ActionProposalExecutionResult,
  Agent,
  CompanyPolicyField,
  Connector,
  DecisionAnswer,
  DecisionAnswers,
  DecisionField,
  EntityRef,
  Project,
  ProposedAction,
  Routine,
  RoutineSchedule,
  Task,
  Team,
} from "../../api/types";
import { ADAPTER_LABELS } from "../../lib/format";

export interface ProposalEntityLookup {
  agentsById?: ReadonlyMap<string, Agent>;
  teamsById?: ReadonlyMap<string, Team>;
  tasksById?: ReadonlyMap<string, Task>;
  routinesById?: ReadonlyMap<string, Routine>;
  connectorsById?: ReadonlyMap<string, Connector>;
  projectsById?: ReadonlyMap<string, Project>;
}

const WEEKDAY_LABELS: Record<string, string> = {
  mon: "Mon",
  tue: "Tue",
  wed: "Wed",
  thu: "Thu",
  fri: "Fri",
  sat: "Sat",
  sun: "Sun",
};

const POLICY_FIELD_LABELS: Record<CompanyPolicyField, string> = {
  agents_edit_own_instructions: "agents editing their own instructions",
  granular_connector_access: "granular connector access",
};

const TASK_STATUS_LABELS: Record<string, string> = {
  backlog: "Backlog",
  todo: "To do",
  in_progress: "In progress",
  in_review: "In review",
  blocked: "Blocked",
  done: "Done",
  cancelled: "Cancelled",
};

export function formatTaskStatusLabel(status: string): string {
  return TASK_STATUS_LABELS[status] ?? status.replace(/_/g, " ");
}

export function formatCentsMonthly(cents: number): string {
  const neg = cents < 0;
  const abs = Math.abs(Math.trunc(cents));
  const dollars = Math.floor(abs / 100);
  const rem = abs % 100;
  const formatted = rem === 0 ? `$${dollars.toLocaleString()}` : `$${dollars.toLocaleString()}.${String(rem).padStart(2, "0")}`;
  return `${neg ? "-" : ""}${formatted}/mo`;
}

export function formatRoutineSchedule(schedule: RoutineSchedule, timeZone = "UTC"): string {
  const tz = timeZone.trim() || "UTC";
  switch (schedule.kind) {
    case "daily":
      return `daily at ${schedule.at} ${tz}`;
    case "weekdays": {
      const days = schedule.days.map((d) => WEEKDAY_LABELS[d] ?? d).join(", ");
      return `${days || "weekdays"} at ${schedule.at} ${tz}`;
    }
    case "every_hours":
      return schedule.hours === 1 ? "every hour" : `every ${schedule.hours}h`;
  }
}

export function entityRefHref(ref: EntityRef): string {
  switch (ref.kind) {
    case "task":
      return `/tasks/${ref.id}`;
    case "agent":
      return `/agents/${ref.id}`;
    case "team":
      return "/agents";
    case "routine":
      return `/routines/${ref.id}`;
    case "connector":
      return `/connectors/${ref.id}`;
    case "budget":
      return "/budgets";
  }
}

export function entityRefLabel(ref: EntityRef, lookup: ProposalEntityLookup = {}): string {
  switch (ref.kind) {
    case "task": {
      const task = lookup.tasksById?.get(ref.id);
      return task ? `Task #${task.number}: ${task.title}` : "Task";
    }
    case "agent": {
      const agent = lookup.agentsById?.get(ref.id);
      return agent ? agent.name : "Agent";
    }
    case "team": {
      const team = lookup.teamsById?.get(ref.id);
      return team ? `Team ${team.name}` : "Team";
    }
    case "routine": {
      const routine = lookup.routinesById?.get(ref.id);
      return routine ? routine.title : "Routine";
    }
    case "connector": {
      const connector = lookup.connectorsById?.get(ref.id);
      return connector ? connector.name : "Connector";
    }
    case "budget":
      return "Budget";
  }
}

export interface ProposedActionTextField {
  label: string;
  value: string;
  clearsWhenEmpty?: boolean;
}

export interface ProposedActionDescription {
  summary: string;
  detail?: string;
  textFields?: ProposedActionTextField[];
}

export function unicodeCharCount(text: string): number {
  return Array.from(text).length;
}

const ROUTINE_NOTIFY_LABELS: Record<string, string> = {
  each_time: "notify each time",
  only_when_needed: "notify only when needed",
  never: "no routine notifications",
};

function describeStringChange(fieldName: string, value: string): string {
  return value.length === 0 ? `${fieldName} (empty)` : `${fieldName} ${value}`;
}

export function describeProposedAction(
  op: ProposedAction,
  lookup: ProposalEntityLookup = {},
): ProposedActionDescription {
  const agentName = (id: string | null | undefined) =>
    id ? (lookup.agentsById?.get(id)?.name ?? id) : null;
  const teamName = (id: string | null | undefined) =>
    id ? (lookup.teamsById?.get(id)?.name ?? id) : null;
  const taskName = (id: string) => {
    const t = lookup.tasksById?.get(id);
    return t ? `#${t.number} ${t.title}` : `task ${id}`;
  };
  const routineName = (id: string) => lookup.routinesById?.get(id)?.title ?? `routine ${id}`;
  const connectorName = (id: string) => lookup.connectorsById?.get(id)?.name ?? `connector ${id}`;
  const projectName = (id: string | null | undefined) =>
    id ? (lookup.projectsById?.get(id)?.name ?? id) : null;

  switch (op.op) {
    case "create_team": {
      const bits: string[] = [];
      const parent = teamName(op.parent_team_id);
      const manager = agentName(op.manager_agent_id);
      if (parent) bits.push(`inside ${parent}`);
      if (manager) bits.push(`under ${manager}`);
      return {
        summary: `Create team ${op.name}`,
        detail: bits.length > 0 ? bits.join(" · ") : undefined,
      };
    }
    case "create_agent": {
      const adapterLabel = ADAPTER_LABELS[op.adapter] ?? op.adapter;
      const bits = [op.role, adapterLabel];
      if (op.model !== null && op.model !== undefined) {
        bits.push(op.model.length === 0 ? "model (empty)" : op.model);
      }
      if (op.effort) bits.push(`${op.effort} effort`);
      const team = teamName(op.team_id);
      if (team) bits.push(`team ${team}`);
      const manager = agentName(op.manager_agent_id);
      if (manager) bits.push(`reports to ${manager}`);
      if (op.paused) bits.push("starts paused");
      return {
        summary: `Hire agent ${op.name}`,
        detail: bits.filter(Boolean).join(" · "),
        textFields: [{ label: "Instructions", value: op.instructions }],
      };
    }
    case "update_agent": {
      const target = agentName(op.agent_id) ?? op.agent_id;
      const changes: string[] = [];
      const textFields: ProposedActionTextField[] = [];
      if (op.patch.name !== undefined) {
        changes.push(describeStringChange("rename to", op.patch.name));
      }
      if (op.patch.role !== undefined) {
        changes.push(describeStringChange("role", op.patch.role));
      }
      if (op.patch.model !== undefined) {
        changes.push(describeStringChange("model", op.patch.model));
      }
      if (op.patch.effort !== undefined) changes.push(`${op.patch.effort} effort`);
      if (op.patch.team_id !== undefined) {
        changes.push(`team ${teamName(op.patch.team_id) ?? op.patch.team_id}`);
      }
      if (op.patch.paused !== undefined) changes.push(op.patch.paused ? "pause" : "resume");
      if (op.patch.instructions !== undefined) {
        changes.push(
          op.patch.instructions.length === 0 ? "clear instructions" : "replace instructions",
        );
        textFields.push({
          label: "Instructions",
          value: op.patch.instructions,
          clearsWhenEmpty: true,
        });
      }
      return {
        summary: `Update agent ${target}`,
        detail: changes.length > 0 ? changes.join(" · ") : undefined,
        textFields: textFields.length > 0 ? textFields : undefined,
      };
    }
    case "create_task": {
      const bits: string[] = [];
      const assignee = agentName(op.assignee_agent_id);
      const team = teamName(op.assignee_team_id);
      const project = projectName(op.project_id);
      if (assignee) bits.push(`for ${assignee}`);
      else if (team) bits.push(`for team ${team}`);
      if (project) bits.push(`project ${project}`);
      if (op.priority) bits.push(`${op.priority} priority`);
      const textFields =
        op.description !== null && op.description !== undefined
          ? [{ label: "Description", value: op.description }]
          : undefined;
      return {
        summary: `Create task: ${op.title}`,
        detail: bits.length > 0 ? bits.join(" · ") : undefined,
        textFields,
      };
    }
    case "update_task": {
      const bits: string[] = [];
      if (op.status) bits.push(`status ${formatTaskStatusLabel(op.status)}`);
      const assignee = agentName(op.assignee_agent_id);
      const team = teamName(op.assignee_team_id);
      if (assignee) bits.push(`assign to ${assignee}`);
      else if (team) bits.push(`assign to team ${team}`);
      return {
        summary: `Update task ${taskName(op.task_id)}`,
        detail: bits.length > 0 ? bits.join(" · ") : undefined,
      };
    }
    case "create_routine": {
      const who = agentName(op.assignee_agent_id) ?? op.assignee_agent_id;
      const bits = [formatRoutineSchedule(op.schedule), who];
      if (op.notify) {
        bits.push(ROUTINE_NOTIFY_LABELS[op.notify] ?? op.notify);
      }
      return {
        summary: `Create routine ${op.name}`,
        detail: bits.join(" · "),
        textFields: [{ label: "Routine prompt", value: op.prompt }],
      };
    }
    case "toggle_routine":
      return {
        summary: `${op.paused ? "Pause" : "Resume"} routine ${routineName(op.routine_id)}`,
      };
    case "set_budget": {
      const scopeLabel =
        op.scope === "company"
          ? "company"
          : op.scope === "agent"
            ? (agentName(op.target_id) ?? "agent")
            : (teamName(op.target_id) ?? "team");
      return {
        summary: `Set ${scopeLabel} budget to ${formatCentsMonthly(op.monthly_limit_cents)}`,
      };
    }
    case "toggle_connector_tool":
      return {
        summary: `${op.disabled ? "Disable" : "Enable"} tool ${op.tool_name} on ${connectorName(op.connector_id)}`,
      };
    case "save_lens":
      return {
        summary: `Save view “${op.title}”`,
        detail: op.description ?? undefined,
        textFields: op.sections.map((s, index) => {
          const label = `Section ${index + 1}`;
          switch (s.kind) {
            case "filtered_tasks":
              return { label, value: `Up to ${s.limit} tasks · ${s.status.map(formatTaskStatusLabel).join(", ") || "All statuses"} · ${teamName(s.team_id) ?? "All teams"}` };
            case "team_budget_summary":
              return { label, value: `Team budgets · ${s.team_ids?.map(teamName).join(", ") ?? "All teams"}` };
            case "agent_roster": return { label, value: `Agent roster · ${s.filter}` };
            case "routine_schedule": return { label, value: s.include_paused ? "All routines" : "Active routines" };
            case "spend_comparison": return { label, value: `Compare agent spend over ${s.days}-day periods` };
          }
        }),
      };
    case "update_company_policy":
      return {
        summary: `${op.enabled ? "Enable" : "Disable"} ${POLICY_FIELD_LABELS[op.field]}`,
      };
  }
}

export function formatDecisionAnswerValue(field: DecisionField, value: DecisionAnswer | undefined): string {
  if (value === undefined) return "—";
  switch (field.input) {
    case "single_choice": {
      if (typeof value !== "string") return String(value);
      const match = field.options.find((opt) => opt.value === value);
      return match ? match.label : value;
    }
    case "multi_choice": {
      if (!Array.isArray(value)) return String(value);
      if (value.length === 0) return "None";
      return value
        .map((v) => field.options.find((opt) => opt.value === v)?.label ?? v)
        .join(", ");
    }
    case "text":
      return typeof value === "string" && value.trim() ? value : "—";
    case "toggle":
      return value === true ? "Yes" : "No";
  }
}

export function summarizeDecisionAnswers(
  fields: ReadonlyArray<DecisionField>,
  answers: DecisionAnswers | undefined,
): string {
  if (!answers) return "Answered";
  const parts: string[] = [];
  for (const field of fields) {
    if (!Object.prototype.hasOwnProperty.call(answers, field.key)) continue;
    const val = answers[field.key];
    if (val === undefined) continue;
    const formatted = formatDecisionAnswerValue(field, val);
    if (!formatted || formatted === "—") continue;
    const chars = Array.from(formatted);
    const clipped = chars.length > 48 ? `${chars.slice(0, 47).join("")}…` : formatted;
    parts.push(fields.length === 1 ? clipped : `${field.label}: ${clipped}`);
    if (parts.length >= 2) break;
  }
  return parts.length > 0 ? `Answered: ${parts.join(" · ")}` : "Answered";
}

export function summarizeProposalResult(result: ActionProposalExecutionResult): string {
  let applied = 0;
  let approvalPending = 0;
  let failed = 0;
  for (const step of result.steps) {
    if (step.status === "succeeded") {
      if (step.approval_id) approvalPending += 1;
      else applied += 1;
    } else if (step.status === "failed") {
      failed += 1;
    }
  }
  const bits: string[] = [];
  if (applied > 0) bits.push(`Applied ${applied} ${applied === 1 ? "change" : "changes"}`);
  if (approvalPending > 0) {
    bits.push(
      `${approvalPending} ${approvalPending === 1 ? "approval" : "approvals"} requested`,
    );
  }
  if (failed > 0) bits.push(`${failed} failed`);
  return bits.length > 0 ? bits.join(" · ") : "No changes applied";
}
