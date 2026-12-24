import { FileText, Forward, ListChecks, Star } from "lucide-react";
import { useId } from "react";
import { whenWords } from "./botList";
import type { More } from "./BotTranscript";
import { LoadMore } from "./ChatSearch";
import { GoTo } from "./GoTo";
import type { Go, Loadable } from "./types";
import "./bots.css";
import "./botChat.css";

export interface ResultRow {
  id: string;
  kind: "file" | "work" | "handoff" | "star";
  title: string;
  /** What it is or who did it ("Bo did this", "In the thread Launch email"). */
  note?: string;
  at: number;
  /** Opens the file or the work. A starred message has only its place in the chat. */
  open?: Go;
  /** Its place in the chat. */
  back: Go;
}

const KINDS = [
  { kind: "file", title: "Files", icon: FileText },
  { kind: "work", title: "Finished work", icon: ListChecks },
  { kind: "handoff", title: "Hand-offs", icon: Forward },
  { kind: "star", title: "Starred messages", icon: Star },
] as const;

export interface ResultsProps {
  bot: string;
  /** Newest first. */
  rows: Loadable<ResultRow>;
  now: number;
  onRetry?: () => void;
  more?: More;
}

/** Everything that came out of a bot's chats, each with the way back to its place (plan 51 §3). */
export function Results({ bot, rows, now, onRetry, more }: ResultsProps) {
  const id = useId();
  return (
    <section className="chat-results" aria-labelledby={id}>
      <h1 id={id}>Results of {bot}</h1>
      {rows === "loading" ? (
        <p className="chat-small" role="status">Loading…</p>
      ) : rows === "failed" ? (
        <div className="chat-wait" role="alert">
          <p>The results could not be loaded.</p>
          {onRetry ? <button type="button" className="btn" onClick={onRetry}>Try again</button> : null}
        </div>
      ) : rows.length === 0 ? (
        <p className="chat-small">
          Nothing yet. Files, finished work, hand-offs and the messages you star are listed here.
        </p>
      ) : (
        KINDS.map(({ kind, title, icon: Icon }) => {
          const own = rows.filter((row) => row.kind === kind);
          return own.length > 0 ? (
            <section key={kind} aria-labelledby={`${id}-${kind}`}>
              <h2 id={`${id}-${kind}`}>{title}</h2>
              <ul>
                {own.map((row) => (
                  <li key={row.id}>
                    <GoTo go={row.open ?? row.back} className="chat-result">
                      <Icon className="icon" aria-hidden="true" />
                      <span>
                        <span dir="auto">{row.title}</span>
                        <small dir="auto">{[row.note, whenWords(row.at, now)].filter(Boolean).join(" · ")}</small>
                      </span>
                    </GoTo>
                    {row.open ? (
                      <GoTo go={row.back} className="btn btn-plain" aria-label={`Show ${row.title} in the chat`}>
                        Show in chat
                      </GoTo>
                    ) : null}
                  </li>
                ))}
              </ul>
            </section>
          ) : null;
        })
      )}
      {more && Array.isArray(rows) ? <LoadMore more={more} words="Show older results" /> : null}
    </section>
  );
}
