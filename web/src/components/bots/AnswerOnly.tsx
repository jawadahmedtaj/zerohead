import { PencilOff } from "lucide-react";

export interface AnswerOnlyProps {
  on: boolean;
  /** On its way to the computer. */
  busy?: boolean;
  onPress: () => void;
}

/** The switch in the top row. On a phone it stays there too, so it is one press away. */
export function AnswerOnlySwitch({ on, busy = false, onPress }: AnswerOnlyProps) {
  return (
    <button
      type="button"
      className="bot-square"
      aria-label="Answer only"
      title={on ? "Answer only is on" : "Answer only: change nothing"}
      aria-pressed={on}
      aria-disabled={busy || undefined}
      onClick={() => !busy && onPress()}
    >
      <PencilOff className="icon" aria-hidden="true" />
    </button>
  );
}

/** Under the top row while it is on. Quiet, because nothing here waits for the owner. */
export function AnswerOnlyLine({ bot, busy = false, onOff }: { bot: string; busy?: boolean; onOff?: () => void }) {
  return (
    <div className="chat-only">
      <p>
        <b>Answer only.</b> {bot} reads its memory and what you send here, and changes nothing.
      </p>
      {onOff ? (
        <button type="button" className="btn btn-plain" aria-disabled={busy || undefined} onClick={() => !busy && onOff()}>
          Turn off
        </button>
      ) : null}
    </div>
  );
}
