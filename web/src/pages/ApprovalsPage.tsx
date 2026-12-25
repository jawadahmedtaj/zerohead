import { useMemo, useState } from "react";
import { Link } from "react-router";
import { CheckCircle2, ClipboardCheck, FileText, XCircle } from "lucide-react";
import { useKnownAgents, useApprovals, useMemoryPages, useTasks } from "../api/hooks";
import { useApi } from "../api/provider";
import { hasRunLimits } from "../api/serverInfo";
import { hasTrackers } from "../api/serverInfo";
import type { Actor, Agent, AgentId, Approval, Task, TaskId } from "../api/types";
import { askedLine } from "../components/handoffs/AskedOutside";
import { AskQuestion } from "../components/handoffs/AskQuestion";
import { TrackerWriteCard, TrackerWriteSummary } from "../components/TrackerWriteCard";
import {
  EmptyState,
  ErrorState,
  LoadingState,
  OfflineState,
  PageHeader,
} from "../components/ui";
import { formatErrorMessage } from "../lib/errors";
import { formatActor, formatRelativeTime, formatTimestamp } from "../lib/format";
import { findApprovalDecisionPath } from "../lib/approvals";
import { capOutsideText, externalLine, isThreadWords } from "../lib/connectors";
import { deleteSummary, hireSummary } from "../lib/hiring";
import { memoryPageHref } from "../lib/memory";
import { NOTIFICATIONS_SETTINGS_PATH } from "../lib/settings";
import {
  TRACKER_WRITE_KIND,
  approvalKindLabel,
  trackerWriteActorName,
  trackerWriteFromApproval,
} from "../lib/trackers";

function approvalActor(agents: Map<AgentId, Agent>, approval: Approval): string {
  if (approval.agent_id) {
    return agents.get(approval.agent_id)?.name ?? `Agent ${approval.agent_id.slice(0, 8)}`;
  }
  const tracker = trackerWriteFromApproval(approval);
  return tracker ? trackerWriteActorName(tracker, agents) : "You";
}

function TaskLink({ approval, tasks }: { approval: Approval; tasks: Map<TaskId, Task> }) {
  if (!approval.task_id) return null;
  const task = tasks.get(approval.task_id);
  return (
    <Link
      to={`/tasks/${approval.task_id}`}
      className="inline-flex min-h-11 items-center break-words text-[var(--accent-text)] underline underline-offset-2 sm:min-h-0"
    >
      {task ? `Task #${task.number} ${task.title}` : `Task ${approval.task_id.slice(0, 8)}`}
    </Link>
  );
}

export function ApprovalsPage() {
  const { activeCompanyId, connection, reconnectNow } = useApi();
  const [expandedTrackerIds, setExpandedTrackerIds] = useState<Record<string, boolean>>({});
  const canTrackers = hasTrackers(connection.server);
  const pendingQuery = useApprovals(activeCompanyId, "pending");
  const allQuery = useApprovals(activeCompanyId, "all");
  const agentsQuery = useKnownAgents(activeCompanyId);
  const tasksQuery = useTasks(activeCompanyId);
  const memoryQuery = useMemoryPages(activeCompanyId);

  const agentsById = useMemo(
    () => new Map((agentsQuery.data ?? []).map((a) => [a.id, a])),
    [agentsQuery.data],
  );
  const tasksById = useMemo(
    () => new Map((tasksQuery.data ?? []).map((t) => [t.id, t])),
    [tasksQuery.data],
  );
  const memoryPaths = useMemo(
    () => new Set((memoryQuery.data ?? []).map((p) => p.path)),
    [memoryQuery.data],
  );

  const pending = pendingQuery.data ?? [];
  const decided = (allQuery.data ?? []).filter((a) => a.status !== "pending");

  const isOfflineUnloaded =
    pendingQuery.data === undefined &&
    !pendingQuery.isError &&
    connection.state !== "connected";

  return (
    <div className="space-y-6">
      <PageHeader
        title="Approvals"
        subtitle="Agents ask here before doing something you want to decide yourself."
      />

      {pendingQuery.isLoading ? (
        <LoadingState label="Loading approvals…" />
      ) : isOfflineUnloaded ? (
        <OfflineState resource="approvals" onReconnect={reconnectNow} />
      ) : pendingQuery.isError ? (
        <ErrorState
          message={formatErrorMessage(pendingQuery.error, "Could not load approvals.")}
          onRetry={() => void pendingQuery.refetch()}
        />
      ) : (
        <section aria-labelledby="waiting-heading" className="space-y-2.5">
          <h2
            id="waiting-heading"
            className="flex items-center gap-2 text-sm font-semibold text-[var(--text)]"
          >
            Waiting for you
            <span
              data-testid="approvals-waiting-count"
              className="rounded-full bg-[var(--surface-subtle)] px-2 py-0.5 text-xs font-medium text-[var(--text-secondary)] tabular-nums"
            >
              {pending.length}
            </span>
          </h2>
          {pending.length === 0 ? (
            <EmptyState
              icon={<ClipboardCheck className="h-5 w-5" aria-hidden="true" />}
              title="Nothing is waiting for you"
              description="When an agent asks for a decision, it shows up here and on this device if notifications are on."
              action={
                <Link
                  to={NOTIFICATIONS_SETTINGS_PATH}
                  className="inline-flex min-h-11 items-center text-sm font-medium text-[var(--accent-text)] underline underline-offset-2"
                >
                  Notifications settings
                </Link>
              }
            />
          ) : (
            <ul className="space-y-2.5">
              {pending.map((approval, index) => {
                if (approval.ask && activeCompanyId) {
                  return (
                    <li key={approval.id} className="min-w-0">
                      <AskQuestion
                        companyId={activeCompanyId}
                        approval={approval}
                        asker={approvalActor(agentsById, approval)}
                        agentsById={agentsById}
                        main={index === 0}
                      />
                      <div className="text-xs">
                        <TaskLink approval={approval} tasks={tasksById} />
                      </div>
                    </li>
                  );
                }
                const trackerWrite =
                  canTrackers && approval.kind === TRACKER_WRITE_KIND
                    ? trackerWriteFromApproval(approval)
                    : null;
                const isExpanded = Boolean(expandedTrackerIds[approval.id]);
                return (
                <li
                  key={approval.id}
                  className="min-w-0 rounded-xl border border-[var(--border)] bg-[var(--surface)] p-3.5"
                >
                  <div className="flex flex-wrap items-center gap-2 text-xs text-[var(--text-muted)]">
                    <span className="rounded bg-[var(--surface-subtle)] px-1.5 py-0.5 font-medium text-[var(--text-secondary)] break-all">
                      {approvalKindLabel(approval.kind)}
                    </span>
                    <span>
                      <span className="font-medium text-[var(--text-secondary)]">
                        {approvalActor(agentsById, approval)}
                      </span>{" "}
                      asked{" "}
                      <time
                        dateTime={new Date(approval.created_at).toISOString()}
                        title={formatTimestamp(approval.created_at)}
                      >
                        {formatRelativeTime(approval.created_at)}
                      </time>
                    </span>
                  </div>
                  <Link
                    to={`/approvals/${approval.id}`}
                    className="mt-1.5 flex min-h-11 min-w-0 items-center text-sm font-semibold text-[var(--text)] hover:text-[var(--accent-text)]"
                  >
                    <span className="min-w-0 [overflow-wrap:anywhere]">{approval.title}</span>
                  </Link>
                  {trackerWrite ? (
                    <>
                      <TrackerWriteSummary
                        request={trackerWrite}
                        agentsById={agentsById}
                        taskTitle={tasksById.get(trackerWrite.task_id)?.title}
                      />
                      <div className="tracker-write-summary-actions text-xs">
                        <button
                          type="button"
                          className="btn btn-plain"
                          aria-expanded={isExpanded}
                          aria-controls={`approval-tracker-details-${approval.id}`}
                          onClick={() =>
                            setExpandedTrackerIds((prev) => ({
                              ...prev,
                              [approval.id]: !prev[approval.id],
                            }))
                          }
                        >
                          {isExpanded ? "Hide details" : "Details"}
                        </button>
                        <Link
                          to={`/approvals/${approval.id}`}
                          className="tracker-write-link text-xs font-medium"
                        >
                          Open approval
                        </Link>
                      </div>
                      {isExpanded ? (
                        <div
                          id={`approval-tracker-details-${approval.id}`}
                          className="tracker-write-expanded"
                        >
                          <TrackerWriteCard
                            request={trackerWrite}
                            status={approval.status}
                            agentsById={agentsById}
                          />
                        </div>
                      ) : null}
                    </>
                  ) : approval.handoff ? (
                    <p data-testid="asked-line" className="text-xs break-words text-[var(--text-secondary)]">
                      {askedLine(approval, approvalActor(agentsById, approval))}
                    </p>
                  ) : hasRunLimits(connection.server) && approval.kind === "automation_change" ? (
                    <p className="text-sm whitespace-pre-wrap [overflow-wrap:anywhere] text-[var(--text-secondary)]">{approval.details}</p>
                  ) : approval.external && isThreadWords(approval.external) ? (
                    <p
                      data-testid="external-line"
                      className="text-xs break-words text-[var(--text-secondary)]"
                    >
                      {externalLine(approval.external)}{" "}
                      {capOutsideText(approval.external.arguments_summary, 160)}
                    </p>
                  ) : approval.external ? (
                    <p
                      data-testid="external-line"
                      className="text-xs break-words text-[var(--text-secondary)]"
                    >
                      Calls <span className="font-mono">{approval.external.tool}</span> on{" "}
                      {approval.external.connector_name}:{" "}
                      {capOutsideText(approval.external.arguments_summary, 160)}
                    </p>
                  ) : approval.hire ? (
                    <p data-testid="hire-line" className="text-xs break-words text-[var(--text-secondary)]">
                      {hireSummary(approval.hire)}
                    </p>
                  ) : approval.delete ? (
                    <p data-testid="delete-line" className="text-xs break-words text-[var(--text-secondary)]">
                      {deleteSummary(approval.delete)}
                    </p>
                  ) : null}
                  {trackerWrite ? null : (
                    <div className="text-xs">
                      <TaskLink approval={approval} tasks={tasksById} />
                    </div>
                  )}
                </li>
                );
              })}
            </ul>
          )}
        </section>
      )}

      <section aria-labelledby="decided-heading" className="space-y-2.5">
        <h2 id="decided-heading" className="text-sm font-semibold text-[var(--text)]">
          Decided
        </h2>
        {allQuery.isLoading ? (
          <LoadingState label="Loading decisions…" />
        ) : allQuery.isError ? (
          <ErrorState
            message={formatErrorMessage(allQuery.error, "Could not load decided approvals.")}
            onRetry={() => void allQuery.refetch()}
          />
        ) : decided.length === 0 ? (
          <p className="rounded-xl border border-dashed border-[var(--border-strong)] bg-[var(--surface)] px-4 py-6 text-center text-sm text-[var(--text-muted)]">
            Nothing decided yet. Approvals you approve or reject are kept here.
          </p>
        ) : (
          <ul className="divide-y divide-[var(--border)] overflow-hidden rounded-xl border border-[var(--border)] bg-[var(--surface)]">
            {decided.map((approval) => {
              const approved = approval.status === "approved";
              const decisionPath = findApprovalDecisionPath(approval.id, memoryPaths);
              const trackerWrite =
                canTrackers && approval.kind === TRACKER_WRITE_KIND
                  ? trackerWriteFromApproval(approval)
                  : null;
              const isExpanded = Boolean(expandedTrackerIds[approval.id]);
              return (
                <li key={approval.id} className="min-w-0 space-y-1 px-3.5 py-3">
                  <div className="flex flex-wrap items-center gap-2 text-xs">
                    <span
                      className={`inline-flex items-center gap-1 font-semibold ${
                        approved ? "text-[var(--success)]" : "text-[var(--danger)]"
                      }`}
                    >
                      {approved ? (
                        <CheckCircle2 className="h-3.5 w-3.5" aria-hidden="true" />
                      ) : (
                        <XCircle className="h-3.5 w-3.5" aria-hidden="true" />
                      )}
                      {approved ? "Approved" : "Rejected"}
                    </span>
                    <span className="text-[var(--text-muted)]">
                      by {formatActor((approval.decided_by ?? "system") as Actor, agentsById)}
                      {approval.decided_at ? (
                        <>
                          {" "}
                          <time
                            dateTime={new Date(approval.decided_at).toISOString()}
                            title={formatTimestamp(approval.decided_at)}
                          >
                            {formatRelativeTime(approval.decided_at)}
                          </time>
                        </>
                      ) : null}
                    </span>
                  </div>
                  <Link
                    to={`/approvals/${approval.id}`}
                    className="flex min-h-11 min-w-0 items-center text-sm font-medium text-[var(--text)] hover:text-[var(--accent-text)] sm:min-h-0"
                  >
                    <span className="min-w-0 [overflow-wrap:anywhere]">{approval.title}</span>
                  </Link>
                  <p className="text-xs text-[var(--text-muted)] [overflow-wrap:anywhere]">
                    {approvalActor(agentsById, approval)} · {approvalKindLabel(approval.kind)}
                    {approval.reason ? ` · Reason: ${approval.reason}` : ""}
                  </p>
                  {trackerWrite ? (
                    <>
                      <TrackerWriteSummary
                        request={trackerWrite}
                        agentsById={agentsById}
                        taskTitle={tasksById.get(trackerWrite.task_id)?.title}
                      />
                      <div className="tracker-write-summary-actions text-xs">
                        <button
                          type="button"
                          className="btn btn-plain"
                          aria-expanded={isExpanded}
                          aria-controls={`approval-tracker-details-${approval.id}`}
                          onClick={() =>
                            setExpandedTrackerIds((prev) => ({
                              ...prev,
                              [approval.id]: !prev[approval.id],
                            }))
                          }
                        >
                          {isExpanded ? "Hide details" : "Details"}
                        </button>
                        <Link
                          to={`/approvals/${approval.id}`}
                          className="tracker-write-link text-xs font-medium"
                        >
                          Open approval
                        </Link>
                      </div>
                      {isExpanded ? (
                        <div
                          id={`approval-tracker-details-${approval.id}`}
                          className="tracker-write-expanded"
                        >
                          <TrackerWriteCard
                            request={trackerWrite}
                            status={approval.status}
                            agentsById={agentsById}
                          />
                        </div>
                      ) : null}
                    </>
                  ) : null}
                  {decisionPath ? (
                    <Link
                      to={memoryPageHref(decisionPath)}
                      className="inline-flex min-h-11 items-center gap-1 text-xs font-medium text-[var(--accent-text)] underline underline-offset-2 sm:min-h-0"
                    >
                      <FileText className="h-3.5 w-3.5" aria-hidden="true" />
                      Decision page in company memory
                    </Link>
                  ) : null}
                </li>
              );
            })}
          </ul>
        )}
      </section>
    </div>
  );
}
