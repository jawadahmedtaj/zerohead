import { useMemo, useRef, useState } from "react";
import { Link } from "react-router";
import { ChevronRight } from "lucide-react";
import {
  useConnectors,
  useKnownAgents,
  useProjects,
  useResolveUiBlock,
  useRoutines,
  useTasks,
  useTeams,
} from "../../api/hooks";
import type {
  CompanyId,
  UiBlockDriftSummary,
  UiBlockId,
  UiBlockPayload,
  UiBlockRecord,
  UiBlocksResolveResult,
} from "../../api/types";
import { agoWords } from "../../lib/agentsState";
import { formatErrorMessage } from "../../lib/errors";
import {
  describeProposedAction,
  entityRefHref,
  entityRefLabel,
  summarizeProposalResult,
  type ProposalEntityLookup,
} from "./format";

type ActionProposalPayload = Extract<UiBlockPayload, { kind: "action_proposal" }>;

export interface ActionProposalDraftState {
  selectedIndices?: number[];
  drift?: UiBlockDriftSummary | null;
  pending?: boolean;
  error?: string | null;
  uncertainOutcome?: string | null;
}

export interface ActionProposalHandlers {
  apply: (params: {
    blockId: UiBlockId;
    selectedOpIndices: number[];
    forceOnDrift: boolean;
  }) => Promise<UiBlocksResolveResult>;
  dismiss?: (blockId: UiBlockId) => Promise<void> | void;
  /** Optional externally-managed per-plan draft state (used by ephemeral Operator drawer). */
  getPlanState?: (blockId: UiBlockId) => ActionProposalDraftState | undefined;
  setPlanSelection?: (blockId: UiBlockId, selectedOpIndices: number[]) => void;
}

export interface ActionProposalCardProps {
  block: UiBlockRecord;
  payload: ActionProposalPayload;
  companyId: CompanyId;
  now: number;
  proposalHandlers?: ActionProposalHandlers;
}

export function ActionProposalCard({
  block,
  payload,
  companyId,
  now,
  proposalHandlers,
}: ActionProposalCardProps) {
  const resolve = useResolveUiBlock();
  const [localSelected, setLocalSelected] = useState<Set<number>>(
    () => new Set(payloadIndices(payload.operations.length)),
  );
  const [localDrift, setLocalDrift] = useState<UiBlockDriftSummary | null>(null);
  const [localError, setLocalError] = useState<string | null>(null);
  const [customPending, setCustomPending] = useState(false);
  const inFlightRef = useRef(false);

  const managedState = proposalHandlers?.getPlanState?.(block.id);
  const isManaged = Boolean(proposalHandlers?.getPlanState);
  const selected = useMemo(() => {
    if (isManaged && managedState?.selectedIndices !== undefined) {
      return new Set(managedState.selectedIndices);
    }
    if (isManaged) {
      return new Set(payloadIndices(payload.operations.length));
    }
    return localSelected;
  }, [isManaged, managedState?.selectedIndices, payload.operations.length, localSelected]);
  const drift = isManaged ? (managedState?.drift ?? null) : localDrift;
  const error = isManaged ? (managedState?.error ?? null) : localError;
  const uncertainOutcome = isManaged ? (managedState?.uncertainOutcome ?? null) : null;
  const isPending = resolve.isPending || customPending || Boolean(managedState?.pending);

  const needs = useMemo(() => {
    let agents = false;
    let teams = false;
    let tasks = false;
    let routines = false;
    let connectors = false;
    let projects = false;
    for (const op of payload.operations) {
      switch (op.op) {
        case "create_team":
          teams = true;
          agents = true;
          break;
        case "create_agent":
        case "update_agent":
          agents = true;
          teams = true;
          break;
        case "create_task":
          agents = true;
          teams = true;
          projects = true;
          break;
        case "update_task":
          tasks = true;
          agents = true;
          teams = true;
          break;
        case "create_routine":
          agents = true;
          break;
        case "toggle_routine":
          routines = true;
          break;
        case "save_lens":
          teams = true;
          break;
        case "set_budget":
          agents = true;
          teams = true;
          break;
        case "toggle_connector_tool":
          connectors = true;
          break;
        case "update_company_policy":
          break;
      }
    }
    if (block.resolution?.action === "apply") {
      for (const step of block.resolution.result.steps) {
        if (!step.entity) continue;
        if (step.entity.kind === "agent") agents = true;
        if (step.entity.kind === "team") teams = true;
        if (step.entity.kind === "task") tasks = true;
        if (step.entity.kind === "routine") routines = true;
        if (step.entity.kind === "connector") connectors = true;
      }
    }
    return { agents, teams, tasks, routines, connectors, projects };
  }, [payload.operations, block.resolution]);

  const knownAgents = useKnownAgents(needs.agents ? companyId : null);
  const teamsQuery = useTeams(needs.teams ? companyId : null);
  const tasksQuery = useTasks(needs.tasks ? companyId : null);
  const routinesQuery = useRoutines(needs.routines ? companyId : null);
  const connectorsQuery = useConnectors(needs.connectors ? companyId : null);
  const projectsQuery = useProjects(needs.projects ? companyId : null);

  const lookup = useMemo<ProposalEntityLookup>(
    () => ({
      agentsById: new Map((knownAgents.data ?? []).map((a) => [a.id, a])),
      teamsById: new Map((teamsQuery.data ?? []).map((t) => [t.id, t])),
      tasksById: new Map((tasksQuery.data ?? []).map((t) => [t.id, t])),
      routinesById: new Map((routinesQuery.data ?? []).map((r) => [r.id, r])),
      connectorsById: new Map((connectorsQuery.data ?? []).map((c) => [c.id, c])),
      projectsById: new Map((projectsQuery.data ?? []).map((p) => [p.id, p])),
    }),
    [
      knownAgents.data,
      teamsQuery.data,
      tasksQuery.data,
      routinesQuery.data,
      connectorsQuery.data,
      projectsQuery.data,
    ],
  );

  const isActive = block.status === "active";

  if (!isActive && !uncertainOutcome) {
    const stamp = block.resolved_at ? agoWords(block.resolved_at, now) : null;
    const appliedResult = block.resolution?.action === "apply" ? block.resolution.result : null;
    const summaryText =
      block.status === "resolved" && appliedResult
        ? summarizeProposalResult(appliedResult)
        : block.status === "dismissed"
          ? "Proposal dismissed"
          : "Proposal expired";
    const headline = stamp ? `${summaryText} · ${stamp}` : summaryText;

    const links: Array<{ key: string; to: string; label: string }> = [];
    if (appliedResult) {
      for (const step of appliedResult.steps) {
        if (step.approval_id) {
          links.push({
            key: `approval-${step.index}-${step.approval_id}`,
            to: `/approvals/${step.approval_id}`,
            label: "Review approval",
          });
        } else if (step.entity) {
          links.push({
            key: `entity-${step.index}-${step.entity.kind}-${step.entity.id}`,
            to: entityRefHref(step.entity),
            label: entityRefLabel(step.entity, lookup),
          });
        }
      }
    }

    return (
      <article
        className="ui-block-card"
        data-kind="action_proposal"
        data-status={block.status}
        data-collapsed="true"
        data-testid={`ui-block-${block.id}`}
      >
        <div className="ui-block-collapsed-row">
          <p className="ui-block-collapsed-text">{headline}</p>
        </div>

        {links.length > 0 ? (
          <div className="ui-block-receipt-links">
            {links.map((item) => (
              <Link key={item.key} to={item.to} className="ui-block-receipt-link">
                {item.label}
              </Link>
            ))}
          </div>
        ) : null}

        <details className="ui-block-details ui-block-details-inline">
          <summary>
            <ChevronRight className="h-3.5 w-3.5" aria-hidden="true" />
            <span>Details</span>
          </summary>
          <div className="ui-block-details-body">
            <strong>{payload.title}</strong>
            {payload.rationale ? <p className="ui-block-summary">{payload.rationale}</p> : null}
            <ul className="ui-block-rows">
              {payload.operations.map((op, idx) => {
                const desc = describeProposedAction(op, lookup);
                const step = appliedResult?.steps.find((s) => s.index === idx);
                const statusWord = !step
                  ? block.status
                  : step.status === "succeeded"
                    ? step.approval_id
                      ? "Approval requested"
                      : "Applied"
                    : step.status === "failed"
                      ? "Failed"
                      : "Skipped";
                return (
                  <li key={idx} className="ui-block-row ui-block-row-col">
                    <div className="ui-block-row-top">
                      <div className="ui-block-check-text">
                        <span className="ui-block-row-label">{desc.summary}</span>
                        {desc.detail ? <span className="ui-block-row-note">{desc.detail}</span> : null}
                        {step?.message ? <span className="ui-block-row-note">{step.message}</span> : null}
                      </div>
                      <span className="ui-block-row-meta">{statusWord}</span>
                    </div>
                    {desc.textFields && desc.textFields.length > 0 ? (
                      <div className="ui-block-op-fields">
                        {desc.textFields.map((tf, tfIdx) => (
                          <div key={tfIdx} className="ui-block-op-field">
                            <span className="ui-block-op-field-label">{tf.label}</span>
                            {tf.value.length === 0 ? (
                              <span className="ui-block-op-empty">
                                {tf.clearsWhenEmpty ? "(empty — clears existing)" : "(empty)"}
                              </span>
                            ) : (
                              <pre className="ui-block-literal-text">{tf.value}</pre>
                            )}
                          </div>
                        ))}
                      </div>
                    ) : null}
                  </li>
                );
              })}
            </ul>
          </div>
        </details>
      </article>
    );
  }

  function toggleOp(idx: number) {
    if (uncertainOutcome || isPending) return;
    const next = new Set(selected);
    if (next.has(idx)) next.delete(idx);
    else next.add(idx);
    const nextIndices = payload.operations
      .map((_, i) => i)
      .filter((i) => next.has(i));
    if (proposalHandlers?.setPlanSelection) {
      proposalHandlers.setPlanSelection(block.id, nextIndices);
    } else {
      setLocalSelected(next);
      if (localDrift) setLocalDrift(null);
      if (localError) setLocalError(null);
    }
  }

  const selectedIndices = payload.operations
    .map((_, idx) => idx)
    .filter((idx) => selected.has(idx));

  async function handleApply(forceOnDrift: boolean) {
    if (
      inFlightRef.current ||
      isPending ||
      uncertainOutcome ||
      selectedIndices.length === 0 ||
      block.status !== "active"
    ) {
      return;
    }
    inFlightRef.current = true;
    if (!isManaged) setLocalError(null);
    if (proposalHandlers && !isManaged) setCustomPending(true);
    try {
      const res = proposalHandlers
        ? await proposalHandlers.apply({
            blockId: block.id,
            selectedOpIndices: selectedIndices,
            forceOnDrift,
          })
        : await resolve.mutateAsync({
            company_id: companyId,
            block_id: block.id,
            action: "apply",
            selected_op_indices: selectedIndices,
            ...(forceOnDrift ? { force_on_drift: true } : {}),
          });
      if (!isManaged) {
        if (res.drifted) {
          setLocalDrift(res.drift ?? { entries: [] });
        } else {
          setLocalDrift(null);
        }
      }
    } catch (err) {
      if (!isManaged) {
        setLocalError(formatErrorMessage(err, "Could not apply the proposed changes."));
      }
    } finally {
      inFlightRef.current = false;
      if (proposalHandlers && !isManaged) setCustomPending(false);
    }
  }

  async function handleDismiss() {
    if (inFlightRef.current || isPending || uncertainOutcome || block.status !== "active") return;
    inFlightRef.current = true;
    if (!isManaged) setLocalError(null);
    if (proposalHandlers && !isManaged) setCustomPending(true);
    try {
      if (proposalHandlers) {
        await proposalHandlers.dismiss?.(block.id);
      } else {
        await resolve.mutateAsync({
          company_id: companyId,
          block_id: block.id,
          action: "dismiss",
        });
      }
      if (!isManaged) setLocalDrift(null);
    } catch (err) {
      if (!isManaged) {
        setLocalError(formatErrorMessage(err, "Could not dismiss this proposal."));
      }
    } finally {
      inFlightRef.current = false;
      if (proposalHandlers && !isManaged) setCustomPending(false);
    }
  }

  const count = selectedIndices.length;

  return (
    <article
      className="ui-block-card"
      data-kind="action_proposal"
      data-status={uncertainOutcome ? "uncertain" : block.status}
      data-waiting={uncertainOutcome ? undefined : "true"}
      data-testid={`ui-block-${block.id}`}
    >
      <div className="ui-block-head">
        <span className="ui-block-eyebrow">
          <span className="ui-block-dot" data-tone="waiting" aria-hidden="true" />
          Action proposal
        </span>
        <h3 className="ui-block-title">{payload.title}</h3>
        {payload.rationale ? <p className="ui-block-summary">{payload.rationale}</p> : null}
      </div>

      <ul className="ui-block-rows" aria-label="Proposed changes">
        {payload.operations.map((op, idx) => {
          const desc = describeProposedAction(op, lookup);
          const checked = selected.has(idx);
          return (
            <li key={idx} className="ui-block-check-item ui-block-check-item-col">
              <label className="ui-block-check-label">
                <input
                  type="checkbox"
                  checked={checked}
                  disabled={isPending || Boolean(uncertainOutcome)}
                  onChange={() => toggleOp(idx)}
                />
                <span className="ui-block-check-text">
                  <span className="ui-block-option-label">{desc.summary}</span>
                  {desc.detail ? <span className="ui-block-row-note">{desc.detail}</span> : null}
                </span>
              </label>
              {desc.textFields && desc.textFields.length > 0 ? (
                <div className="ui-block-op-fields">
                  {desc.textFields.map((tf, tfIdx) => (
                    <div key={tfIdx} className="ui-block-op-field">
                      <span className="ui-block-op-field-label">{tf.label}</span>
                      {tf.value.length === 0 ? (
                        <span className="ui-block-op-empty">
                          {tf.clearsWhenEmpty ? "(empty — clears existing)" : "(empty)"}
                        </span>
                      ) : (
                        <pre className="ui-block-literal-text">{tf.value}</pre>
                      )}
                    </div>
                  ))}
                </div>
              ) : null}
            </li>
          );
        })}
      </ul>

      {payload.impact_notes.length > 0 ? (
        <ul className="ui-block-impact" aria-label="Impact notes">
          {payload.impact_notes.map((note, idx) => (
            <li key={idx}>{note}</li>
          ))}
        </ul>
      ) : null}

      {uncertainOutcome ? (
        <div
          className="ui-block-drift"
          role="alert"
          data-testid="proposal-uncertain-outcome"
        >
          <p className="ui-block-drift-title">Outcome uncertain</p>
          <p className="ui-block-summary">{uncertainOutcome}</p>
        </div>
      ) : null}

      {!uncertainOutcome && drift ? (
        <div
          className="ui-block-drift"
          role="alert"
          data-testid="proposal-drift-banner"
        >
          <p className="ui-block-drift-title">
            Some referenced records changed since this proposal was prepared.
          </p>
          {drift.entries.length > 0 ? (
            <ul className="ui-block-drift-list">
              {drift.entries.map((entry, idx) => (
                <li key={idx}>
                  {entry.entity} {entry.missing ? "no longer exists" : "was updated"}
                </li>
              ))}
            </ul>
          ) : null}
          <div className="ui-block-actions">
            <button
              type="button"
              className="btn btn-main"
              disabled={isPending || count === 0}
              onClick={() => void handleApply(true)}
            >
              {isPending ? "Applying…" : `Apply ${count} ${count === 1 ? "change" : "changes"} anyway`}
            </button>
            <button
              type="button"
              className="btn btn-plain"
              disabled={isPending}
              onClick={() => void handleDismiss()}
            >
              Dismiss
            </button>
          </div>
        </div>
      ) : null}

      {!uncertainOutcome && error ? (
        <p className="ui-block-error" role="alert">
          {error}
        </p>
      ) : null}

      {!uncertainOutcome && !drift ? (
        <div className="ui-block-actions">
          <button
            type="button"
            className="btn btn-main"
            disabled={isPending || count === 0}
            onClick={() => void handleApply(false)}
          >
            {isPending
              ? "Applying…"
              : `Apply ${count} ${count === 1 ? "change" : "changes"}`}
          </button>
          <button
            type="button"
            className="btn btn-plain"
            disabled={isPending}
            onClick={() => void handleDismiss()}
          >
            Dismiss
          </button>
        </div>
      ) : null}
    </article>
  );
}

function payloadIndices(length: number): number[] {
  return Array.from({ length }, (_, idx) => idx);
}
