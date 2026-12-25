import { ChevronRight } from "lucide-react";
import type { ReactNode } from "react";
import "./conversation.css";

/**
 * What the agent did for one reply, folded under it. The browser owns whether it is open. The page
 * reads the run's log and passes the words, and any link to the log as `children`.
 */
export function WorkFold({
  summary,
  steps,
  onOpen,
  children,
}: {
  summary: string;
  /** Lines, or an element that draws them, as for a log that is read when the fold is opened. */
  steps: string[] | ReactNode;
  onOpen?: () => void;
  children?: ReactNode;
}) {
  return (
    <details className="chat-work" onToggle={onOpen && ((event) => event.currentTarget.open && onOpen())}>
      <summary>
        <ChevronRight className="h-3.5 w-3.5" aria-hidden="true" />
        <span>{summary}</span>
      </summary>
      <div className="chat-work-body">
        {!isLines(steps) ? (
          steps
        ) : steps.length > 0 ? (
          <ul className="chat-work-steps">
            {steps.map((step, index) => (
              <li key={index}>{step}</li>
            ))}
          </ul>
        ) : (
          <span>No tool calls recorded.</span>
        )}
        {children}
      </div>
    </details>
  );
}

function isLines(steps: string[] | ReactNode): steps is string[] {
  return Array.isArray(steps) && steps.every((step) => typeof step === "string");
}
