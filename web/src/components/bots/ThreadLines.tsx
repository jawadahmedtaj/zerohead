import { ChevronRight } from "lucide-react";
import { foldThreads, hiddenWords, orderThreads, threadTone, threadWord } from "./botList";
import { GoTo } from "./GoTo";
import type { Go, ThreadRow } from "./types";
import "./bots.css";

/**
 * A bot's threads under it (plan 51 §4.2): one dotted main line from its face down to the last
 * thread, and a short branch to each in that thread's colour. The lines are SVG with their colour
 * and motion in the stylesheet, and hidden from a screen reader, because every row says its state.
 */
export function ThreadLines({
  botName,
  threads,
  currentId,
  open,
  onToggle,
  link,
}: {
  botName: string;
  threads: readonly ThreadRow[];
  /** The thread being read. It stays in the list when the rest is closed. */
  currentId?: string;
  open: boolean;
  onToggle: () => void;
  link: (thread: ThreadRow) => Go;
}) {
  if (threads.length === 0) return null;
  const { shown, hideable } = foldThreads(orderThreads(threads), open, currentId);
  const working = threads.some((thread) => thread.state === "working");
  const hidden = open ? "" : hiddenWords(hideable);
  const hiddenTone = hideable.some((thread) => threadTone(thread.state) === "needs") ? "needs" : "working";
  const more = `${hideable.length} more`;
  return (
    <div className="bot-threads">
      <div className="thread-wires">
        <svg className="thread-trunk" aria-hidden="true">
          <line data-tone={working ? "working" : "still"} y2="100%" />
        </svg>
        <ul aria-label={`Threads of ${botName}`}>
          {shown.map((thread) => {
            const word = threadWord(thread);
            const tone = threadTone(thread.state);
            return (
              <li key={thread.task_id}>
                <svg className="thread-branch" aria-hidden="true">
                  <line data-tone={tone} x1="30.5" x2="41.7" y1="50%" y2="50%" />
                </svg>
                <GoTo
                  go={link(thread)}
                  className="thread-row"
                  aria-current={thread.task_id === currentId ? "page" : undefined}
                  aria-label={`${thread.title}, thread with ${botName}, ${word}`}
                >
                  <span className="bots-cut" dir="auto">{thread.title}</span>
                  <span className="thread-word" data-tone={tone} data-new={word === "Done, new" || undefined}>
                    {word}
                  </span>
                </GoTo>
              </li>
            );
          })}
        </ul>
      </div>
      {hideable.length > 0 ? (
        <button
          type="button"
          className="thread-row"
          aria-expanded={open}
          aria-label={
            open
              ? `Show less, threads of ${botName}`
              : [`${more}, threads of ${botName}`, hidden.replace(" · ", ", ")].filter(Boolean).join(", ")
          }
          onClick={onToggle}
        >
          <ChevronRight className="thread-chevron" aria-hidden="true" />
          <span className="bots-cut">{open ? "Show less" : more}</span>
          {hidden ? (
            <span className="thread-word" data-tone={hiddenTone}>
              {hidden}
            </span>
          ) : null}
        </button>
      ) : null}
    </div>
  );
}
