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
  children,
}: {
  summary: string;
  steps: string[];
  children?: ReactNode;
}) {
  return (
    <details className="chat-work">
      <summary>
        <ChevronRight className="h-3.5 w-3.5" aria-hidden="true" />
        <span>{summary}</span>
      </summary>
      <div className="chat-work-body">
        {steps.length > 0 ? (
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
