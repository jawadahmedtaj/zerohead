import { ConfirmSheet } from "../../ConfirmSheet";
import { stopWords, type StopReach } from "./handoffWords";

export interface StopWorkSheetProps {
  open: boolean;
  /** What stops with it. */
  reach: StopReach;
  onClose: () => void;
  /** Resolves when it is stopped. A rejection is said in the dialog. */
  onStop: () => Promise<unknown>;
}

/** "Stop Bo’s work?", with everything that stops together with it. */
export function StopWorkSheet({ open, reach, onClose, onStop }: StopWorkSheetProps) {
  return (
    <ConfirmSheet
      open={open}
      title={`Stop ${reach.bot}’s work?`}
      body={stopWords(reach)}
      action="Stop the work"
      calm
      onClose={onClose}
      onConfirm={async () => {
        await onStop();
        onClose();
      }}
    />
  );
}
