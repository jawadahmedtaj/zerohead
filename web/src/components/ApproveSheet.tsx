import { useState } from "react";
import { Link } from "react-router";
import type { Agent, AgentId, Approval, CompanyId, Task } from "../api/types";
import { agoWords } from "../lib/agentsState";
import { ApprovalDecision } from "./ApprovalDecision";
import { ExternalActionCard } from "./connectors/ExternalActionCard";
import { DeleteCard } from "./DeleteCard";
import { HireCard } from "./HireCard";
import { TrackerWriteCard } from "./TrackerWriteCard";
import { SafeMarkdown } from "./memory/SafeMarkdown";
import { trackerWriteFromApproval } from "../lib/trackers";
import { Sheet } from "./Sheet";
import { InlineAlert } from "./ui";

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
  const trackerWrite = trackerWriteFromApproval(approval);
  return (
    <Sheet
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      title="Approve this request?"
      description={`${agentName} asked ${agoWords(approval.created_at, now)}.`}
    >
      <div className="space-y-4">
        {stale ? <InlineAlert className="text-sm">{stale}</InlineAlert> : null}
        <div className="space-y-2">
          <p className="text-sm font-semibold break-words text-[var(--text)]">{approval.title}</p>
          {taskLabel(task) ? (
            <p className="text-xs text-[var(--text-muted)]">{taskLabel(task)}</p>
          ) : null}
          {trackerWrite ? (
            <TrackerWriteCard request={trackerWrite} agentsById={agentsById} />
          ) : approval.external ? (
            <ExternalActionCard approval={approval} />
          ) : approval.hire ? (
            <HireCard hire={approval.hire} askedBy={agentName} />
          ) : approval.delete ? (
            <DeleteCard request={approval.delete} askedBy={agentName} why={approval.details} />
          ) : approval.details.trim() ? (
            <SafeMarkdown content={approval.details} />
          ) : (
            <p className="text-sm text-[var(--text-muted)]">The agent gave no details.</p>
          )}
          <Link
            to={`/approvals/${approval.id}`}
            onClick={onClose}
            className="inline-flex min-h-11 items-center text-sm underline underline-offset-2 sm:min-h-0"
          >
            Open the approval
          </Link>
        </div>
        {stale ? null : (
          <ApprovalDecision
            companyId={companyId}
            approval={approval}
            agentName={agentName}
            initialChoice="approved"
            onDecided={onDecided}
            onStale={setStale}
          />
        )}
      </div>
    </Sheet>
  );
}
