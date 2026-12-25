import { useState } from "react";
import { Link } from "react-router";
import { useApproval } from "../api/hooks";
import { useApi } from "../api/provider";
import { hasRunLimits } from "../api/serverInfo";
import { ApiError } from "../api/types";
import type { Agent, AgentId, Approval, CompanyId, Task } from "../api/types";
import { agoWords } from "../lib/agentsState";
import { ApprovalDecision } from "./ApprovalDecision";
import { isThreadWords } from "../lib/connectors";
import {
  EXTERNAL_HEADING,
  ExternalActionCard,
  THREAD_HEADING,
} from "./connectors/ExternalActionCard";
import { canBeRead } from "./bots/handoffs/handoffTypes";
import { OutsideDetails } from "./bots/handoffs/OutsideActionCard";
import { DeleteCard, deleteHeading } from "./DeleteCard";
import { askedFacts, useOutsideAction } from "./handoffs/AskedOutside";
import { HireCard, hireHeading } from "./HireCard";
import { TrackerWriteCard, trackerWriteHeading } from "./TrackerWriteCard";
import { SafeMarkdown } from "./memory/SafeMarkdown";
import { TRACKER_WRITE_KIND, trackerWriteFromApproval } from "../lib/trackers";
import { Sheet, SheetStub } from "./Sheet";
import { Facts, type Fact } from "./ticket";
import { Button } from "./ui";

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
  const automatic = hasRunLimits(useApi().connection.server) && approval.kind === "automation_change";
  const liveQuery = useApproval(
    isTrackerWrite ? companyId : null,
    isTrackerWrite ? approval.id : null,
  );
  const activeApproval = isTrackerWrite && liveQuery.data ? liveQuery.data : approval;
  const trackerWrite = trackerWriteFromApproval(activeApproval);
  // In work another bot asked for: who asked, for which task, and every word that is sent.
  const outside = useOutsideAction(companyId, activeApproval, agentName);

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

  // Whether one bot may ask another has a card of its own, with three answers.
  const canDecide = !activeApproval.ask && !stale && !liveChecking && !liveNotFound && !liveLoadError && !liveSettled;

  const problem = canDecide
    ? null
    : (stale ??
      (liveNotFound
        ? "This approval no longer exists."
        : liveLoadError
          ? "Could not verify the current approval status. Try again or open the approval before deciding."
          : settledNotice));
  const asked: Fact = { label: "Asked by", value: `${agentName}, ${agoWords(activeApproval.created_at, now)}` };
  const about = taskLabel(task);
  const when: Fact = { label: "Asked", value: agoWords(activeApproval.created_at, now) };
  const inWork = askedFacts(activeApproval, agentName);
  const lead = inWork ? [when, ...inWork] : about ? [asked, { label: "Task", value: about }] : [asked];
  const [proposed, before, extra] = activeApproval.details.split("\n\nBefore\n");
  const change: Fact[] = before != null && extra == null && proposed?.startsWith("Proposed\n")
    ? [
        { label: "Proposed", long: true, value: proposed.slice("Proposed\n".length) },
        { label: "Before", long: before.includes("\n"), value: before },
      ]
    : [{ label: "Automatic work", long: true, value: activeApproval.details }];

  // The agent wrote the title, so what kind of request it is stays said under it, by the app.
  const kindLine = automatic ? "This changes what runs automatically" : trackerWrite
    ? trackerWriteHeading(trackerWrite, activeApproval.status)
    : isTrackerWrite
      ? "This will update an outside tracker"
      : activeApproval.external
        ? isThreadWords(activeApproval.external)
          ? THREAD_HEADING
          : EXTERNAL_HEADING
        : activeApproval.hire
          ? hireHeading(agentName)
          : activeApproval.delete
            ? deleteHeading(agentName)
            : `${agentName} asks for your approval`;

  return (
    <Sheet
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      title={activeApproval.title.trim() || "Approve this request?"}
      description={
        <>
          <span className="sr-only">Approve this request? </span>
          {kindLine}
        </>
      }
      tone={activeApproval.delete ? "calm" : "normal"}
    >
      {outside ? (
        <OutsideDetails action={outside} lead={[when]} />
      ) : automatic ? (
        <Facts facts={[...lead, ...change]} />
      ) : trackerWrite ? (
        <TrackerWriteCard
          request={trackerWrite}
          status={activeApproval.status}
          agentsById={agentsById}
          lead={[asked]}
        />
      ) : activeApproval.external ? (
        <ExternalActionCard approval={activeApproval} lead={lead} />
      ) : activeApproval.hire ? (
        <HireCard hire={activeApproval.hire} askedBy={agentName} lead={lead} />
      ) : activeApproval.delete ? (
        <DeleteCard
          request={activeApproval.delete}
          askedBy={agentName}
          why={activeApproval.details}
          lead={lead}
        />
      ) : (
        <>
          <Facts facts={lead} />
          <div className="mt-3">
            {activeApproval.details.trim() ? (
              <SafeMarkdown content={activeApproval.details} />
            ) : (
              <p className="text-[var(--text-muted)]">The agent gave no details.</p>
            )}
          </div>
        </>
      )}
      <Link
        to={`/approvals/${activeApproval.id}`}
        onClick={onClose}
        className="tk-link mt-2 inline-flex min-h-11 items-center sm:min-h-0"
      >
        Open the approval
      </Link>
      {liveChecking ? (
        <p className="tk-say text-[var(--text-muted)]">Checking current approval status…</p>
      ) : null}
      {canDecide ? (
        <ApprovalDecision
          companyId={companyId}
          approval={activeApproval}
          agentName={agentName}
          initialChoice="approved"
          unread={outside !== null && !canBeRead(outside)}
          onDecided={onDecided}
          onStale={setStale}
          onClose={onClose}
        />
      ) : (
        <SheetStub
          error={problem}
          out={
            <Button variant="ghost" autoFocus onClick={onClose}>
              Close
            </Button>
          }
        >
          {!stale && liveLoadError ? (
            <Button onClick={() => void liveQuery.refetch()}>Try again</Button>
          ) : null}
        </SheetStub>
      )}
    </Sheet>
  );
}
