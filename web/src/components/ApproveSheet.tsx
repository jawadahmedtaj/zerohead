import { useState } from "react";
import { Link } from "react-router";
import { useApproval } from "../api/hooks";
import { ApiError } from "../api/types";
import type { Agent, AgentId, Approval, CompanyId, Task } from "../api/types";
import { agoWords } from "../lib/agentsState";
import { ApprovalDecision } from "./ApprovalDecision";
import { ExternalActionCard } from "./connectors/ExternalActionCard";
import { DeleteCard } from "./DeleteCard";
import { HireCard } from "./HireCard";
import { TrackerWriteCard } from "./TrackerWriteCard";
import { SafeMarkdown } from "./memory/SafeMarkdown";
import { TRACKER_WRITE_KIND, trackerWriteFromApproval } from "../lib/trackers";
import { Sheet } from "./Sheet";
import { Button, InlineAlert } from "./ui";

/** "Task 14, Fix the login redirect", for the line that says which task a request is about. */
export function taskLabel(task: Task | undefined): string | null {
  return task ? `Task ${task.number}, ${task.title}` : null;
}

/**
 * The app's confirmation for an approval: its details, and the one place Approve is decided
 * (with the optional reason). Home and a task's page both open it; nothing else decides.
 */
export function ApproveSheet({
  companyId,
  approval,
  agentName,
  agentsById,
  task,
  now,
  onClose,
  onDecided,
}: {
  companyId: CompanyId;
  approval: Approval;
  agentName: string;
  agentsById?: ReadonlyMap<AgentId, Agent>;
  task: Task | undefined;
  now: number;
  onClose: () => void;
  /** The decision was saved; the message is the one the approval's own page shows. */
  onDecided: (message: string) => void;
}) {
  const [stale, setStale] = useState<string | null>(null);
  const isTrackerWrite = approval.kind === TRACKER_WRITE_KIND;
  const liveQuery = useApproval(
    isTrackerWrite ? companyId : null,
    isTrackerWrite ? approval.id : null,
  );
  const activeApproval = isTrackerWrite && liveQuery.data ? liveQuery.data : approval;
  const trackerWrite = trackerWriteFromApproval(activeApproval);

  const liveNotFound =
    isTrackerWrite &&
    liveQuery.isError &&
    liveQuery.error instanceof ApiError &&
    liveQuery.error.code === "not_found";
  const liveLoadError = isTrackerWrite && liveQuery.isError && !liveNotFound;
  const liveChecking = isTrackerWrite && !liveQuery.data && liveQuery.isPending;
  const liveSettled =
    isTrackerWrite && !liveQuery.isError && activeApproval.status !== "pending";

  const settledNotice = (() => {
    if (!liveSettled) return null;
    const why = activeApproval.reason?.trim();
    if (activeApproval.status === "approved") {
      return why
        ? `This request is already approved (${why}). Check the task or Settings → Project trackers for delivery status.`
        : "This request is already approved. Check the task or Settings → Project trackers for delivery status.";
    }
    return why
      ? `This request is no longer pending (Rejected: ${why}).`
      : "This request is no longer pending (Rejected).";
  })();

  const canDecide = !stale && !liveChecking && !liveNotFound && !liveLoadError && !liveSettled;

  return (
    <Sheet
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      title="Approve this request?"
      description={`${agentName} asked ${agoWords(activeApproval.created_at, now)}.`}
    >
      <div className="space-y-4">
        {stale ? <InlineAlert className="text-sm">{stale}</InlineAlert> : null}
        {!stale && liveNotFound ? (
          <InlineAlert className="text-sm">This approval no longer exists.</InlineAlert>
        ) : null}
        {!stale && liveLoadError ? (
          <InlineAlert className="text-sm">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span>
                Could not verify the current approval status. Try again or open the approval before
                deciding.
              </span>
              <Button
                type="button"
                variant="secondary"
                size="sm"
                onClick={() => void liveQuery.refetch()}
              >
                Try again
              </Button>
            </div>
          </InlineAlert>
        ) : null}
        {!stale && settledNotice ? (
          <InlineAlert className="text-sm">{settledNotice}</InlineAlert>
        ) : null}
        <div className="space-y-2">
          <p className="text-sm font-semibold break-words text-[var(--text)]">
            {activeApproval.title}
          </p>
          {taskLabel(task) ? (
            <p className="text-xs text-[var(--text-muted)]">{taskLabel(task)}</p>
          ) : null}
          {trackerWrite ? (
            <TrackerWriteCard
              request={trackerWrite}
              status={activeApproval.status}
              agentsById={agentsById}
            />
          ) : activeApproval.external ? (
            <ExternalActionCard approval={activeApproval} />
          ) : activeApproval.hire ? (
            <HireCard hire={activeApproval.hire} askedBy={agentName} />
          ) : activeApproval.delete ? (
            <DeleteCard
              request={activeApproval.delete}
              askedBy={agentName}
              why={activeApproval.details}
            />
          ) : activeApproval.details.trim() ? (
            <SafeMarkdown content={activeApproval.details} />
          ) : (
            <p className="text-sm text-[var(--text-muted)]">The agent gave no details.</p>
          )}
          <Link
            to={`/approvals/${activeApproval.id}`}
            onClick={onClose}
            className="inline-flex min-h-11 items-center text-sm underline underline-offset-2 sm:min-h-0"
          >
            Open the approval
          </Link>
        </div>
        {liveChecking ? (
          <p className="text-sm text-[var(--text-muted)]">Checking current approval status…</p>
        ) : null}
        {canDecide ? (
          <ApprovalDecision
            companyId={companyId}
            approval={activeApproval}
            agentName={agentName}
            initialChoice="approved"
            onDecided={onDecided}
            onStale={setStale}
          />
        ) : null}
      </div>
    </Sheet>
  );
}
