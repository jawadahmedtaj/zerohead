import { ChevronUp } from "lucide-react";
import type { ComponentProps, KeyboardEvent, ReactNode } from "react";
import "./conversation.css";

/**
 * The docked message box: what belongs above it, then the field and its button in one row. It owns
 * no state. The page owns the draft, the queued files and the recording, and passes the pieces that
 * hold them, with the paste and drop handlers as plain props. While `reading`, CSS hides the box and
 * keeps it mounted, so nothing in it is lost, and a button to bring it back takes its place.
 */
export function Composer({
  above,
  field,
  action,
  compact = false,
  reading = false,
  onShow,
  className = "",
  ...dock
}: Omit<ComponentProps<"div">, "children"> & {
  above?: ReactNode;
  field: ReactNode;
  action: ReactNode;
  /** On a phone, attach, the field and the button share one row, and their labels are hidden. */
  compact?: boolean;
  /** A phone's reading mode (`useReadingMode`). */
  reading?: boolean;
  onShow?: (byKeyboard: boolean) => void;
}) {
  return (
    <>
      <div
        {...dock}
        className={`chat-composer ${className}`.trimEnd()}
        data-compact={compact ? "true" : undefined}
        data-reading={reading ? "true" : undefined}
      >
        <div className="chat-composer-above">{above}</div>
        <div className="chat-composer-row">
          {field}
          {action}
        </div>
      </div>
      {reading ? (
        <button
          type="button"
          className="chat-restore"
          data-testid="chat-restore"
          onClick={(e) => onShow?.(e.detail === 0)}
        >
          {/* Shown by the hidden box's own dictation state (conversation.css). */}
          <span className="chat-restore-voice" data-voice="recording">
            <span className="chat-restore-dot" aria-hidden="true" />
            Recording ·
          </span>
          <span className="chat-restore-voice" data-voice="transcribing">Transcribing ·</span>
          <span className="chat-restore-voice" data-voice="error">Dictation stopped ·</span>
          Show message box
          <ChevronUp className="icon" aria-hidden="true" />
        </button>
      ) : null}
    </>
  );
}

function isCoarsePointer(): boolean {
  return typeof window !== "undefined" && typeof window.matchMedia === "function"
    ? window.matchMedia("(pointer: coarse)").matches
    : false;
}

/**
 * Enter sends and Shift+Enter starts a new line. Enter that ends an input method's word never sends,
 * and on a touch screen Enter is always a new line.
 */
export function sendOnEnter(e: KeyboardEvent<HTMLTextAreaElement>, send: () => void): void {
  if (e.key !== "Enter") return;
  if (e.shiftKey || e.nativeEvent.isComposing || e.keyCode === 229 || isCoarsePointer()) return;
  e.preventDefault();
  send();
}
