import { useRef, useState } from "react";
import { formatErrorMessage } from "../lib/errors";
import { Sheet, SheetStub } from "./Sheet";
import { Button } from "./ui";

/**
 * A question with two answers: the action and Go back. It starts on Go back, so Enter held or
 * pressed twice sends nothing. The action is sent once per press (a second press while it is on
 * its way does nothing), and an error is said above the two buttons.
 */
export function ConfirmSheet({
  open,
  title,
  body,
  action,
  calm = false,
  onConfirm,
  onClose,
}: {
  open: boolean;
  title: string;
  body: string;
  action: string;
  /** For stopping, deleting, removing, archiving or discarding: a calm picture and an outline button. */
  calm?: boolean;
  onConfirm: () => Promise<void>;
  onClose: () => void;
}) {
  const sending = useRef(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function confirm() {
    if (sending.current) return;
    sending.current = true;
    setBusy(true);
    setError(null);
    try {
      await onConfirm();
    } catch (err) {
      setError(formatErrorMessage(err, "That did not work."));
    } finally {
      sending.current = false;
      setBusy(false);
    }
  }

  return (
    <Sheet
      open={open}
      onOpenChange={(next) => {
        if (!next && !sending.current) {
          setError(null);
          onClose();
        }
      }}
      title={title}
      tone={calm ? "calm" : "normal"}
    >
      <p className="tk-say">{body}</p>
      <SheetStub
        error={error}
        out={
          <Button
            variant="ghost"
            // The sheet keeps the focus where it already is when it opens.
            autoFocus
            disabled={busy}
            onClick={() => {
              setError(null);
              onClose();
            }}
          >
            Go back
          </Button>
        }
      >
        <Button variant={calm ? "danger" : "primary"} disabled={busy} onClick={() => void confirm()}>
          {action}
        </Button>
      </SheetStub>
    </Sheet>
  );
}
