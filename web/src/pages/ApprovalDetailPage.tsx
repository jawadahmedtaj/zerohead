import { useState, type ComponentProps, type ReactNode } from "react";
import { Link, useParams } from "react-router";
import {
  ArrowLeft,
  Bot,
  CheckCircle2,
  CheckSquare,
  FileText,
  MessagesSquare,
  Play,
  XCircle,
} from "lucide-react";
import {
  useAgent,
  useApproval,
  useKnownAgents,
  useMemoryPages,
  useProjects,
  useTask,
} from "../api/hooks";
import { agentDisplayName } from "../lib/team";
import { useApi } from "../api/provider";
import { hasRunLimits } from "../api/serverInfo";
import type { Actor, Approval, CompanyId } from "../api/types";
import { ApprovalDecision } from "../components/ApprovalDecision";
import { AskQuestion } from "../components/handoffs/AskQuestion";
import { askedLine, useOutsideAction } from "../components/handoffs/AskedOutside";
import { canBeRead } from "../components/bots/handoffs/handoffTypes";
import { OutsideDetails } from "../components/bots/handoffs/OutsideActionCard";
import { ExternalActionCard } from "../components/connectors/ExternalActionCard";
import { DeleteCard } from "../components/DeleteCard";
import { HireCard } from "../components/HireCard";
import { TrackerWriteCard } from "../components/TrackerWriteCard";
import { SafeMarkdown } from "../components/memory/SafeMarkdown";
import {
  Card,
  ErrorState,
  InlineAlert,
  LoadingState,
  OfflineState,
} from "../components/ui";
import { hasAgentProjects } from "../api/serverInfo";
import { findApprovalDecisionPath } from "../lib/approvals";
import { useChatOfTask } from "../lib/botChats/links";
import { EXTERNAL_STATE_TEXT, externalState } from "../lib/connectors";
import { formatErrorMessage } from "../lib/errors";
import { formatActor, formatTimestamp } from "../lib/format";
import { memoryPageHref } from "../lib/memory";
import { useNow } from "../lib/useNow";
import {
  approvalKindLabel,
  trackerWriteActorName,
  trackerWriteFromApproval,
} from "../lib/trackers";

export function ApprovalDetailPage() {
  const { approvalId } = useParams<{ approvalId: string }>();
  const { activeCompanyId } = useApi();
  // Keying by company + approval resets any armed confirmation, reason draft, error or banner
  // immediately when navigating directly from one approval to another or switching companies.
  return (
    <ApprovalDetailView
      key={`${activeCompanyId ?? ""}:${approvalId ?? ""}`}
      approvalId={approvalId}
    />
  );
}

function ApprovalDetailView({ approvalId }: { approvalId: string | undefined }) {
  const { activeCompanyId, connection, reconnectNow } = useApi();

  const approvalQuery = useApproval(activeCompanyId, approvalId ?? null);
  const approval = approvalQuery.data;
  const hasAgent = Boolean(approval?.agent_id);
  const hasRun = Boolean(approval?.run_id);
  const agentQuery = useAgent(activeCompanyId, hasAgent ? approval!.agent_id : null);
  const knownAgentsQuery = useKnownAgents(activeCompanyId);
  const taskQuery = useTask(activeCompanyId, approval?.task_id ?? null);
  const chat = useChatOfTask(activeCompanyId, taskQuery.data, { approval_id: approval?.id });
  const memoryQuery = useMemoryPages(activeCompanyId);
  const projectsQuery = useProjects(
    hasAgentProjects(connection.server) ? activeCompanyId : null,
  );

  const [error, setError] = useState<string | null>(null);
  const [confirmation, setConfirmation] = useState<string | null>(null);

  const back = (
    <Link
      to="/approvals"
      className="inline-flex min-h-11 items-center gap-1.5 text-sm font-medium text-[var(--text-muted)] hover:text-[var(--text)]"
    >
      <ArrowLeft className="h-4 w-4" aria-hidden="true" />
      Approvals
    </Link>
  );

  if (approvalQuery.isLoading) return <LoadingState label="Loading approval…" />;

  if (!approval && !approvalQuery.isError && connection.state !== "connected") {
    return (
      <div className="space-y-4">
        {back}
        <OfflineState resource="this approval" onReconnect={reconnectNow} />
      </div>
    );
  }

  if (approvalQuery.isError || !approval || !activeCompanyId) {
    return (
      <div className="space-y-4">
        {back}
        <ErrorState
          title="Could not load approval"
          message={formatErrorMessage(
            approvalQuery.error,
            "This approval may not exist.",
          )}
          onRetry={() => void approvalQuery.refetch()}
        />
      </div>
    );
  }

  const companyId = activeCompanyId;
  const agentsById = new Map((knownAgentsQuery.data ?? []).map((a) => [a.id, a]));
  const trackerWrite = trackerWriteFromApproval(approval);
  const agentName = hasAgent
    ? agentQuery.data
      ? agentDisplayName(agentQuery.data)
      : agentsById.get(approval.agent_id)?.name ?? `Agent ${approval.agent_id.slice(0, 8)}`
    : trackerWrite
      ? trackerWriteActorName(trackerWrite, agentsById)
      : "You";
  const task = taskQuery.data;
  const decisionPath = findApprovalDecisionPath(
    approval.id,
    (memoryQuery.data ?? []).map((p) => p.path),
  );

  return (
    <div className="space-y-4">
      {back}

      {confirmation ? (
        <InlineAlert tone="success" className="text-sm">
          {confirmation}
        </InlineAlert>
      ) : null}
      {error ? <InlineAlert className="text-sm">{error}</InlineAlert> : null}

      <Card className="space-y-3 p-4">
        <div className="flex flex-wrap items-center gap-2 text-xs">
          <span className="rounded bg-[var(--surface-subtle)] px-1.5 py-0.5 font-medium text-[var(--text-secondary)] break-all">
            {approvalKindLabel(approval.kind)}
          </span>
          {approval.status === "pending" ? (
            <span className="rounded bg-[var(--warning-soft)] px-1.5 py-0.5 font-semibold text-[var(--warning)]">
              Waiting for you
            </span>
          ) : approval.status === "approved" ? (
            <span className="inline-flex items-center gap-1 font-semibold text-[var(--success)]">
              <CheckCircle2 className="h-3.5 w-3.5" aria-hidden="true" />
              Approved
            </span>
          ) : (
            <span className="inline-flex items-center gap-1 font-semibold text-[var(--danger)]">
              <XCircle className="h-3.5 w-3.5" aria-hidden="true" />
              Rejected
            </span>
          )}
        </div>

        <h1 className="text-lg font-semibold [overflow-wrap:anywhere] text-[var(--text)]">
          {approval.title}
        </h1>

        <div className="flex flex-wrap items-center gap-x-4 gap-y-1 text-sm">
          {hasAgent ? (
            <Link
              to={`/agents/${approval.agent_id}`}
              className="inline-flex min-h-11 items-center gap-1.5 font-medium text-[var(--text)] hover:text-[var(--accent-text)] sm:min-h-0"
            >
              <Bot className="h-4 w-4 text-[var(--accent)]" aria-hidden="true" />
              {agentName}
            </Link>
          ) : (
            <span className="inline-flex min-h-11 items-center gap-1.5 font-medium text-[var(--text)] sm:min-h-0">
              {agentName}
            </span>
          )}
          {approval.task_id ? (
            <Link
              to={chat ? chat.path : `/tasks/${approval.task_id}`}
              className="inline-flex min-h-11 min-w-0 items-center gap-1.5 text-[var(--accent-text)] hover:underline sm:min-h-0"
            >
              {chat ? (
                <MessagesSquare className="h-4 w-4 shrink-0" aria-hidden="true" />
              ) : (
                <CheckSquare className="h-4 w-4 shrink-0" aria-hidden="true" />
              )}
              <span className="min-w-0 [overflow-wrap:anywhere]">
                {chat ? (chat.thread ? `Thread: ${chat.thread}` : `The chat with ${agentName}`) : task ? `#${task.number} ${task.title}` : `Task ${approval.task_id.slice(0, 8)}`}
              </span>
            </Link>
          ) : null}
          {hasRun ? (
            <Link
              to={`/runs/${approval.run_id}`}
              className="inline-flex min-h-11 items-center gap-1.5 text-[var(--accent-text)] hover:underline sm:min-h-0"
            >
              <Play className="h-4 w-4 shrink-0" aria-hidden="true" />
              The run that asked
            </Link>
          ) : null}
        </div>

        <p className="text-xs text-[var(--text-muted)] tabular-nums">
          Asked {formatTimestamp(approval.created_at)}
        </p>

        {approval.handoff && !approval.handoff.destination ? (
          <p className="text-sm [overflow-wrap:anywhere] text-[var(--text)]">{askedLine(approval, agentName)}</p>
        ) : null}

        {approval.external || approval.hire || approval.delete || approval.ask || trackerWrite ? null : (
          <div className="border-t border-[var(--border)] pt-3">
            <h2 className="mb-1 text-xs font-semibold tracking-wide text-[var(--text-muted)] uppercase">
              Details written by the agent
            </h2>
            {hasRunLimits(connection.server) && approval.kind === "automation_change" ? (
              <p className="whitespace-pre-wrap [overflow-wrap:anywhere]">{approval.details}</p>
            ) : approval.details.trim() ? (
              <SafeMarkdown content={approval.details} />
            ) : (
              <p className="text-sm text-[var(--text-muted)]">The agent gave no details.</p>
            )}
          </div>
        )}
      </Card>

      <OutsideWords companyId={companyId} approval={approval} agentName={agentName}>
        {trackerWrite ? (
          <TrackerWriteCard
            request={trackerWrite}
            status={approval.status}
            agentsById={agentsById}
          />
        ) : null}
        {approval.external ? <ExternalActionCard approval={approval} /> : null}
      </OutsideWords>
      {approval.hire ? (
        <HireCard hire={approval.hire} askedBy={agentName} projects={projectsQuery.data} />
      ) : null}
      {approval.delete ? (
        <DeleteCard request={approval.delete} askedBy={agentName} why={approval.details} />
      ) : null}

      {approval.ask ? (
        <AskQuestion companyId={companyId} approval={approval} asker={agentName} agentsById={agentsById} main />
      ) : approval.status === "pending" ? (
        <Decision
          companyId={companyId}
          approval={approval}
          agentName={agentName}
          onDecided={(message) => {
            setError(null);
            setConfirmation(message);
          }}
          onStale={setError}
        />
      ) : (
        <Card className="space-y-2 p-4 text-sm">
          <h2 className="text-sm font-semibold text-[var(--text)]">The decision</h2>
          <dl className="grid grid-cols-1 gap-2 sm:grid-cols-3">
            <div>
              <dt className="text-xs text-[var(--text-muted)]">Decided by</dt>
              <dd className="mt-0.5 font-medium text-[var(--text)]">
                {formatActor((approval.decided_by ?? "system") as Actor, new Map())}
              </dd>
            </div>
            <div>
              <dt className="text-xs text-[var(--text-muted)]">When</dt>
              <dd className="mt-0.5 text-[var(--text)] tabular-nums">
                {formatTimestamp(approval.decided_at)}
              </dd>
            </div>
            <div>
              <dt className="text-xs text-[var(--text-muted)]">Reason</dt>
              <dd className="mt-0.5 break-words text-[var(--text)]">
                {approval.reason ? approval.reason : "No reason given."}
              </dd>
            </div>
          </dl>
          {decisionPath ? (
            <Link
              to={memoryPageHref(decisionPath)}
              className="inline-flex min-h-11 items-center gap-1.5 text-sm font-medium text-[var(--accent-text)] underline underline-offset-2 sm:min-h-0"
            >
              <FileText className="h-4 w-4" aria-hidden="true" />
              Decision page in company memory
            </Link>
          ) : null}
        </Card>
      )}
    </div>
  );
}

/** What is sent, word for word, in work another bot asked for. Else the card for its kind. */
function OutsideWords({
  companyId,
  approval,
  agentName,
  children,
}: {
  companyId: CompanyId;
  approval: Approval;
  agentName: string;
  children: ReactNode;
}) {
  const outside = useOutsideAction(companyId, approval, agentName);
  const now = useNow(true, 30_000);
  if (!outside) return children;
  const state = approval.status === "pending" ? null : externalState(approval, now);
  return (
    <Card className="p-4 text-sm" data-testid="asked-outside">
      <h2 className="text-sm font-semibold text-[var(--text)]">
        {approval.status === "pending" ? "What would be sent" : "What was asked"}
      </h2>
      <OutsideDetails action={outside} />
      {state ? <p className="mt-2 text-xs text-[var(--text-secondary)]">{EXTERNAL_STATE_TEXT[state]}</p> : null}
    </Card>
  );
}

/** Nothing can be approved before its first words are on the screen. */
function Decision(props: ComponentProps<typeof ApprovalDecision>) {
  const outside = useOutsideAction(props.companyId, props.approval, props.agentName);
  return <ApprovalDecision {...props} unread={outside !== null && !canBeRead(outside)} />;
}
