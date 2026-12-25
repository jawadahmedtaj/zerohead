import { useEffect, useRef, useState } from "react";
import { CheckCircle2, XCircle } from "lucide-react";
import { useDecideApproval } from "../api/hooks";
import type { Approval, ApprovalDecision as Decision, CompanyId } from "../api/types";
import { describeDecideError } from "../lib/approvals";
import { decidedWords } from "../lib/hiring";
import { TRACKER_WRITE_KIND, trackerProviderLabel, trackerWriteFromApproval } from "../lib/trackers";
import { useUnsavedGuard } from "./UnsavedGuard";
import { SheetStub } from "./Sheet";
import { useInSheet } from "./sheetSlot";
import { Button, Card, Field, InlineAlert, Textarea } from "./ui";
import { VoiceDictateButton } from "./voice/VoiceDictateButton";

const MAX_REASON = 2000;

/**
 * The owner's decision on a pending approval: an optional reason, then Approve or Reject, then a
 * confirmation. Nothing is sent before the confirmation. `initialChoice` opens it at the
 * confirmation (Home's Approve), where Back returns to the two choices. In a dialog the buttons
 * are on its stub, with `onClose` as the way out.
 */
export function ApprovalDecision({
  companyId,
  approval,
  agentName,
  initialChoice = null,
  unread = false,
  onDecided,
  onStale,
  onClose,
}: {
  companyId: CompanyId;
  approval: Approval;
  agentName: string;
  initialChoice?: Decision | null;
  /** What would be sent is not on the screen yet, so it can only be rejected. */
  unread?: boolean;
  /** The decision was saved; the message says what happens next. */
  onDecided: (message: string) => void;
  /** The approval was decided elsewhere or no longer exists: this form is out of date. */
  onStale: (message: string) => void;
  onClose?: () => void;
}) {
  const { setUnsavedGuard } = useUnsavedGuard();
  const decide = useDecideApproval();
  const inSheet = useInSheet();
  const reasonRef = useRef<HTMLTextAreaElement>(null);
  const [reason, setReason] = useState("");
  const [choice, setChoice] = useState<Decision | null>(initialChoice);
  const [error, setError] = useState<string | null>(null);
  // `isPending` arrives a render late, and a double click sends one answer.
  const going = useRef(false);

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
    if (going.current || !choice || (choice === "approved" && unread)) return;
    going.current = true;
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
    } finally {
      going.current = false;
    }
  }

  const reasonField = (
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
  );
  const question = isTrackerWrite
    ? choice === "approved"
      ? `Approve this request? Zerohead will send this update to ${trackerTarget}.`
      : `Reject this request? Nothing will be sent to ${trackerTarget}.`
    : `${choice === "approved" ? "Approve" : "Reject"} this request? ${agentName} will be woken once and told your decision.`;
  const confirmWords = decide.isPending
    ? "Saving…"
    : choice === "approved"
      ? "Confirm approval"
      : "Confirm rejection";

  if (inSheet) {
    const out = (
      <Button variant="ghost" autoFocus disabled={decide.isPending} onClick={onClose}>
        Not now
      </Button>
    );
    // Deleting an agent for good is never the filled button.
    const approve = approval.delete ? "danger" : "primary";
    return (
      <>
        {reasonField}
        {choice === null ? (
          <SheetStub key="choose" out={out} error={error}>
            <Button variant="danger" onClick={() => setChoice("rejected")}>
              Reject
            </Button>
            <Button variant={approve} disabled={unread} onClick={() => setChoice("approved")}>
              Approve
            </Button>
          </SheetStub>
        ) : (
          <>
            <p className="tk-say">{question}</p>
            <SheetStub
              key="confirm"
              out={out}
              error={error}
              more={
                <Button variant="ghost" disabled={decide.isPending} onClick={() => setChoice(null)}>
                  Back
                </Button>
              }
            >
              <Button
                variant={choice === "approved" ? approve : "danger"}
                disabled={decide.isPending || (choice === "approved" && unread)}
                onClick={() => void submit()}
              >
                {confirmWords}
              </Button>
            </SheetStub>
          </>
        )}
      </>
    );
  }

  return (
    <Card className="space-y-3 p-4">
      <h2 className="text-sm font-semibold text-[var(--text)]">Your decision</h2>
      {error ? <InlineAlert className="text-sm">{error}</InlineAlert> : null}
      {reasonField}

      {choice === null ? (
        <div className="grid grid-cols-2 gap-2">
          <Button variant="primary" disabled={unread} onClick={() => setChoice("approved")}>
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
          <p className="text-sm text-[var(--text)]">{question}</p>
          <div className="grid grid-cols-2 gap-2">
            <Button variant="ghost" disabled={decide.isPending} onClick={() => setChoice(null)}>
              Back
            </Button>
            <Button
              variant={choice === "approved" ? "primary" : "danger"}
              disabled={decide.isPending || (choice === "approved" && unread)}
              onClick={() => void submit()}
            >
              {confirmWords}
            </Button>
          </div>
        </div>
      )}
    </Card>
  );
}
