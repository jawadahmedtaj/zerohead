import { Sheet, SheetStub } from "../Sheet";
import { Button } from "../ui";

export interface ConfirmDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  title: string;
  description: string;
  confirmLabel: string;
  cancelLabel?: string;
  confirmVariant?: "primary" | "danger";
  busy?: boolean;
  error?: string | null;
  onConfirm: () => void | Promise<void>;
}

export function ConfirmDialog({
  open,
  onOpenChange,
  title,
  description,
  confirmLabel,
  cancelLabel = "Cancel",
  confirmVariant = "danger",
  busy = false,
  error = null,
  onConfirm,
}: ConfirmDialogProps) {
  return (
    <Sheet
      open={open}
      onOpenChange={(next) => {
        if (!busy) onOpenChange(next);
      }}
      title={title}
      tone={confirmVariant === "danger" ? "calm" : "normal"}
    >
      <p className="tk-say">{description}</p>
      <SheetStub
        error={error}
        out={
          <Button variant="ghost" autoFocus disabled={busy} onClick={() => onOpenChange(false)}>
            {cancelLabel}
          </Button>
        }
      >
        <Button variant={confirmVariant} disabled={busy} onClick={() => void onConfirm()}>
          {confirmLabel}
        </Button>
      </SheetStub>
    </Sheet>
  );
}
