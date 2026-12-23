import { useMemo } from "react";
import { Link } from "react-router";
import {
  useAgents,
  useBudgets,
  useConnectors,
  useCostsSummary,
  useKnownAgents,
  useRoutines,
  useRuns,
  useTasks,
  useTeams,
} from "../../api/hooks";
import type {
  CompanyId,
  EntityRef,
  UiBlockPayload,
  UiBlockRecord,
} from "../../api/types";
import { formatMoneyE7, sumE7 } from "../../lib/money";
import { teamPeople } from "../../lib/teams";
import { useThisMonth } from "../../lib/useNow";
import {
  entityRefHref,
  formatRoutineSchedule,
  formatTaskStatusLabel,
} from "./format";

type EntitySnapshotPayload = Extract<UiBlockPayload, { kind: "entity_snapshot" }>;

export interface EntitySnapshotCardProps {
  block: Pick<UiBlockRecord, "id" | "status">;
  payload: EntitySnapshotPayload;
  companyId: CompanyId;
}

export function EntitySnapshotCard({ block, payload, companyId }: EntitySnapshotCardProps) {
  const needs = useMemo(() => {
    const kinds = new Set(payload.refs.map((r) => r.kind));
    return {
      agents: kinds.has("agent") || kinds.has("team") || kinds.has("budget"),
      runs: kinds.has("agent"),
      tasks: kinds.has("task"),
      teams: kinds.has("team") || kinds.has("budget"),
      routines: kinds.has("routine"),
      connectors: kinds.has("connector"),
      budgets: kinds.has("budget"),
    };
  }, [payload.refs]);

  const monthRange = useThisMonth();
  const liveAgents = useAgents(needs.teams ? companyId : null);
  const knownAgents = useKnownAgents(needs.agents ? companyId : null);
  const runsQuery = useRuns(needs.runs ? companyId : null, { limit: 40 });
  const tasksQuery = useTasks(needs.tasks ? companyId : null);
  const teamsQuery = useTeams(needs.teams ? companyId : null);
  const routinesQuery = useRoutines(needs.routines ? companyId : null);
  const connectorsQuery = useConnectors(needs.connectors ? companyId : null);
  const budgetsQuery = useBudgets(needs.budgets ? companyId : null);
  const costsQuery = useCostsSummary(needs.budgets ? companyId : null, monthRange, "agent");

  const agentsById = useMemo(
    () => new Map((knownAgents.data ?? []).map((a) => [a.id, a])),
    [knownAgents.data],
  );
  const runningAgentIds = useMemo(() => {
    const set = new Set<string>();
    for (const r of runsQuery.data ?? []) {
      if (r.status === "running") {
        set.add(r.agent_id);
      }
    }
    return set;
  }, [runsQuery.data]);
  const queuedAgentIds = useMemo(() => {
    const set = new Set<string>();
    for (const r of runsQuery.data ?? []) {
      if (r.status === "queued") {
        set.add(r.agent_id);
      }
    }
    return set;
  }, [runsQuery.data]);
  const tasksById = useMemo(
    () => new Map((tasksQuery.data ?? []).filter((t) => t.kind !== "personal").map((t) => [t.id, t])),
    [tasksQuery.data],
  );
  const teamsById = useMemo(
    () => new Map((teamsQuery.data ?? []).map((t) => [t.id, t])),
    [teamsQuery.data],
  );
  const routinesById = useMemo(
    () => new Map((routinesQuery.data ?? []).map((r) => [r.id, r])),
    [routinesQuery.data],
  );
  const connectorsById = useMemo(
    () => new Map((connectorsQuery.data ?? []).map((c) => [c.id, c])),
    [connectorsQuery.data],
  );
  const budgetsById = useMemo(
    () => new Map((budgetsQuery.data?.budgets ?? []).map((b) => [b.id, b])),
    [budgetsQuery.data?.budgets],
  );
  const spendByAgent = useMemo(() => {
    const map = new Map<string, number>();
    for (const row of costsQuery.data ?? []) {
      if (row.agent_id) {
        map.set(row.agent_id, sumE7([row.cost_e7, row.estimated_cost_e7]));
      }
    }
    return map;
  }, [costsQuery.data]);

  function renderRow(ref: EntityRef, idx: number) {
    const href = entityRefHref(ref);

    switch (ref.kind) {
      case "agent": {
        const agent = agentsById.get(ref.id);
        const running = Boolean(agent && runningAgentIds.has(agent.id));
        const queued = Boolean(agent && !running && queuedAgentIds.has(agent.id));
        const statusText = !agent
          ? "Unavailable"
          : agent.deleted_at
            ? "Deleted"
            : agent.archived_at
              ? "Archived"
              : agent.hold_reason
                ? `Held · ${agent.hold_reason}`
                : running
                  ? "Running"
                  : queued
                    ? "Queued"
                    : agent.status === "paused"
                      ? "Paused"
                      : "Idle";
        return (
          <li key={`${ref.kind}-${ref.id}-${idx}`} className="ui-block-row">
            <span className="ui-block-row-main">
              {running ? (
                <span className="ui-block-dot" data-tone="water" aria-hidden="true" />
              ) : null}
              <Link to={href} className="ui-block-row-link">
                {agent ? agent.name : "Agent"}
              </Link>
              {agent?.title ? <span className="ui-block-row-note">{agent.title}</span> : null}
            </span>
            <span className="ui-block-row-meta">{statusText}</span>
          </li>
        );
      }

      case "task": {
        const task = tasksById.get(ref.id);
        return (
          <li key={`${ref.kind}-${ref.id}-${idx}`} className="ui-block-row">
            <span className="ui-block-row-main">
              <Link to={href} className="ui-block-row-link">
                {task ? `#${task.number} ${task.title}` : "Task"}
              </Link>
            </span>
            <span className="ui-block-row-meta">
              {task ? formatTaskStatusLabel(task.status) : "Unavailable"}
            </span>
          </li>
        );
      }

      case "team": {
        const team = teamsById.get(ref.id);
        const memberCount = (liveAgents.data ?? []).filter(
          (a) => !a.archived_at && !a.deleted_at && a.team_id === ref.id,
        ).length;
        return (
          <li key={`${ref.kind}-${ref.id}-${idx}`} className="ui-block-row">
            <span className="ui-block-row-main">
              <Link to={href} className="ui-block-row-link">
                {team ? team.name : "Team"}
              </Link>
            </span>
            <span className="ui-block-row-meta">
              {team ? `${memberCount} ${memberCount === 1 ? "agent" : "agents"}` : "Unavailable"}
            </span>
          </li>
        );
      }

      case "routine": {
        const routine = routinesById.get(ref.id);
        const meta = !routine
          ? "Unavailable"
          : `${routine.paused ? "Paused" : "Active"} · ${formatRoutineSchedule(routine.schedule, routine.time_zone)}`;
        return (
          <li key={`${ref.kind}-${ref.id}-${idx}`} className="ui-block-row">
            <span className="ui-block-row-main">
              <Link to={href} className="ui-block-row-link">
                {routine ? routine.title : "Routine"}
              </Link>
            </span>
            <span className="ui-block-row-meta">{meta}</span>
          </li>
        );
      }

      case "connector": {
        const connector = connectorsById.get(ref.id);
        const disabledCount = connector?.disabled_tools?.length ?? 0;
        const meta = !connector
          ? "Unavailable"
          : !connector.enabled
            ? "Disabled"
            : disabledCount > 0
              ? `Enabled · ${disabledCount} tool${disabledCount === 1 ? "" : "s"} off`
              : "Enabled";
        return (
          <li key={`${ref.kind}-${ref.id}-${idx}`} className="ui-block-row">
            <span className="ui-block-row-main">
              <Link to={href} className="ui-block-row-link">
                {connector ? connector.name : "Connector"}
              </Link>
            </span>
            <span className="ui-block-row-meta">{meta}</span>
          </li>
        );
      }

      case "budget": {
        const budget = budgetsById.get(ref.id);
        if (!budget) {
          return (
            <li key={`${ref.kind}-${ref.id}-${idx}`} className="ui-block-row">
              <span className="ui-block-row-main">
                <Link to={href} className="ui-block-row-link">
                  Budget
                </Link>
              </span>
              <span className="ui-block-row-meta">Unavailable</span>
            </li>
          );
        }
        const label =
          budget.scope === "company"
            ? "Company budget"
            : budget.scope === "agent"
              ? `${agentsById.get(budget.agent_id ?? "")?.name ?? "Agent"} budget`
              : `${teamsById.get(budget.team_id ?? "")?.name ?? "Team"} budget`;
        let spentE7 = 0;
        if (budget.scope === "company") {
          spentE7 = sumE7(
            (costsQuery.data ?? []).map((r) => sumE7([r.cost_e7, r.estimated_cost_e7])),
          );
        } else if (budget.scope === "agent" && budget.agent_id) {
          spentE7 = spendByAgent.get(budget.agent_id) ?? 0;
        } else if (budget.scope === "team" && budget.team_id) {
          const people = teamPeople(budget.team_id, liveAgents.data ?? [], teamsQuery.data ?? []);
          spentE7 = sumE7(people.map((a) => spendByAgent.get(a.id) ?? 0));
        }
        const limitText = formatMoneyE7(budget.limit_e7);
        const spentText = costsQuery.data ? `${formatMoneyE7(spentE7)} / ${limitText}` : limitText;
        const progressMax = budget.limit_e7 > 0 ? budget.limit_e7 : 1;
        const progressValue =
          budget.limit_e7 > 0
            ? Math.max(0, Math.min(spentE7, budget.limit_e7))
            : spentE7 > 0
              ? 1
              : 0;
        const overLimit = budget.limit_e7 <= 0 ? spentE7 > 0 : spentE7 >= budget.limit_e7;
        return (
          <li key={`${ref.kind}-${ref.id}-${idx}`} className="ui-block-row ui-block-row-col">
            <div className="ui-block-row-top">
              <span className="ui-block-row-main">
                <Link to={href} className="ui-block-row-link">
                  {label}
                </Link>
              </span>
              <span className="ui-block-row-meta">{spentText}</span>
            </div>
            {costsQuery.data ? (
              <progress
                className="ui-block-progress"
                value={progressValue}
                max={progressMax}
                data-over={overLimit ? "true" : undefined}
                aria-label={`${label}: ${spentText}`}
              />
            ) : null}
          </li>
        );
      }
    }
  }

  return (
    <article
      className="ui-block-card"
      data-kind="entity_snapshot"
      data-status={block.status}
      data-testid={`ui-block-${block.id}`}
    >
      {payload.title ? (
        <div className="ui-block-head">
          <h3 className="ui-block-title">{payload.title}</h3>
        </div>
      ) : null}

      <ul className="ui-block-rows">
        {payload.refs.map((ref, idx) => renderRow(ref, idx))}
      </ul>
    </article>
  );
}
