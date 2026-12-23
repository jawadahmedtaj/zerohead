import { useEffect, useRef, useState } from "react";
import { CheckCircle2, XCircle } from "lucide-react";
import { useDecideApproval } from "../api/hooks";
import type { Approval, ApprovalDecision as Decision, CompanyId } from "../api/types";
import { describeDecideError } from "../lib/approvals";
import { decidedWords } from "../lib/hiring";
import { TRACKER_WRITE_KIND, trackerProviderLabel, trackerWriteFromApproval } from "../lib/trackers";
import { useUnsavedGuard } from "./UnsavedGuard";
import { Button, Card, Field, InlineAlert, Textarea } from "./ui";
import { VoiceDictateButton } from "./voice/VoiceDictateButton";

const MAX_REASON = 2000;

/**
 * The owner's decision on a pending approval: an optional reason, then Approve or Reject, then a
 * confirmation. Nothing is sent before the confirmation. `initialChoice` opens it at the
 * confirmation (Home's Approve), where Back returns to the two choices.
 */
export function ApprovalDecision({
  companyId,
  approval,
  agentName,
  initialChoice = null,
  onDecided,
  onStale,
}: {
  companyId: CompanyId;
  approval: Approval;
  agentName: string;
  initialChoice?: Decision | null;
  /** The decision was saved; the message says what happens next. */
  onDecided: (message: string) => void;
  /** The approval was decided elsewhere or no longer exists: this form is out of date. */
  onStale: (message: string) => void;
}) {
  const { setUnsavedGuard } = useUnsavedGuard();
  const decide = useDecideApproval();
  const reasonRef = useRef<HTMLTextAreaElement>(null);
  const [reason, setReason] = useState("");
  const [choice, setChoice] = useState<Decision | null>(initialChoice);
  const [error, setError] = useState<string | null>(null);

  const trackerWrite = trackerWriteFromApproval(approval);
  const isTrackerWrite = approval.kind === TRACKER_WRITE_KIND;
  const trackerTarget = trackerWrite
    ? `${trackerProviderLabel(trackerWrite.kind)} (${trackerWrite.external_key})`
    : "the external tracker";

  // Text typed as a reason is unsaved until the decision is made.
  useEffect(() => {
    setUnsavedGuard(reason.trim().length > 0);
    return () => setUnsavedGuard(false);
  }, [reason, setUnsavedGuard]);

  async function submit() {
    if (!choice) return;
    setError(null);
    const trimmed = reason.trim();
    try {
      const saved = await decide.mutateAsync({
        company_id: companyId,
        approval_id: approval.id,
        decision: choice,
        ...(trimmed ? { reason: trimmed } : {}),
      });
      setReason("");
      setChoice(null);
      onDecided(decidedWords(choice, saved, agentName, Boolean(trimmed)));
    } catch (err) {
      const described = describeDecideError(err, { isTrackerWrite });
      if (described.stale) {
        setChoice(null);
        setReason("");
        onStale(described.message);
      } else {
        setError(described.message);
      }
    }
  }

  return (
    <Card className="space-y-3 p-4">
      <h2 className="text-sm font-semibold text-[var(--text)]">Your decision</h2>
      {error ? <InlineAlert className="text-sm">{error}</InlineAlert> : null}
      <Field
        label="Reason (optional)"
        htmlFor="approval-reason"
        hint={
          isTrackerWrite
            ? "Saved in the approval record for your audit trail."
            : `${agentName} is shown this the next time it runs.`
        }
        action={
          <VoiceDictateButton
            variant="field"
            inputRef={reasonRef}
            value={reason}
            onChange={setReason}
            companyId={companyId}
            disabled={decide.isPending}
            label="Dictate reason"
          />
        }
      >
        <Textarea
          ref={reasonRef}
          id="approval-reason"
          rows={3}
          maxLength={MAX_REASON}
          value={reason}
          onChange={(e) => setReason(e.target.value)}
          disabled={decide.isPending}
        />
      </Field>

      {choice === null ? (
        <div className="grid grid-cols-2 gap-2">
          <Button variant="primary" onClick={() => setChoice("approved")}>
            <CheckCircle2 className="h-4 w-4" aria-hidden="true" />
            Approve
          </Button>
          <Button variant="danger" onClick={() => setChoice("rejected")}>
            <XCircle className="h-4 w-4" aria-hidden="true" />
            Reject
          </Button>
        </div>
      ) : (
        <div
          role="group"
          aria-label="Confirm your decision"
          className="space-y-2.5 rounded-lg border border-[var(--border-strong)] bg-[var(--surface-subtle)] p-3"
        >
          <p className="text-sm text-[var(--text)]">
            {isTrackerWrite
              ? choice === "approved"
                ? `Approve this request? Zerohead will send this update to ${trackerTarget}.`
                : `Reject this request? Nothing will be sent to ${trackerTarget}.`
              : `${choice === "approved" ? "Approve" : "Reject"} this request? ${agentName} will be woken once and told your decision.`}
          </p>
          <div className="grid grid-cols-2 gap-2">
            <Button variant="ghost" disabled={decide.isPending} onClick={() => setChoice(null)}>
              Back
            </Button>
            <Button
              variant={choice === "approved" ? "primary" : "danger"}
              disabled={decide.isPending}
              onClick={() => void submit()}
            >
              {decide.isPending
                ? "Saving…"
                : choice === "approved"
                  ? "Confirm approval"
                  : "Confirm rejection"}
            </Button>
          </div>
        </div>
      )}
    </Card>
  );
}
