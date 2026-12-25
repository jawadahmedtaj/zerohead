import { SafeMarkdown } from "../../memory/SafeMarkdown";
import { clockWords } from "../botList";
import { GoTo } from "../GoTo";
import { StateDot } from "../ThreadCards";
import type { Go } from "../types";
import type { AskedAct, AskedPlace, AskedRow, ReturnedRow } from "./handoffTypes";
import { askedLine, groupNote, groupWords, idOf, returnedWords, type AskedButton } from "./handoffWords";
import { usePress } from "./usePress";
import "../bots.css";
import "../botChat.css";
import "./handoffs.css";

export interface HandoffCardProps {
  /** The bot that asked: the one whose chat this is. */
  bot: string;
  /** What it asked in one reply. More than one make a group. */
  rows: readonly AskedRow[];
  now: number;
  /** A promise keeps the buttons of the line still until it ends, and its rejection is said there. */
  onAct: (act: AskedAct) => void | Promise<unknown>;
  link: (place: AskedPlace) => Go;
}

/**
 * "Ada asked Bo: … · Working, 4 min · Open · Stop" in the chat of the bot that asked (plan 51 §5).
 * It is the live state of the work. What came back is a line of its own, `HandoffResult`.
 */
export function HandoffCard({ bot, rows, now, onAct, link }: HandoffCardProps) {
  const only = rows.length === 1 ? rows[0] : undefined;
  if (only) return <Line row={only} bot={bot} now={now} onAct={onAct} link={link} />;
  if (rows.length === 0) return null;
  const note = groupNote(rows, bot, now);
  return (
    <section className="handoff-group" aria-label={`What ${bot} asked ${rows.length} bots`}>
      <p className="handoff-group-head">
        <b><bdi>{bot}</bdi> asked {rows.length} bots</b>
        <span className="chat-small">{groupWords(rows, bot, now)}</span>
      </p>
      <ul>
        {rows.map((row, i) => (
          <li key={idOf(row) || i}>
            <Line row={row} bot={bot} now={now} onAct={onAct} link={link} grouped />
          </li>
        ))}
      </ul>
      {note ? <p className="chat-small handoff-group-note">{note}</p> : null}
    </section>
  );
}

function Line({
  row,
  bot,
  now,
  onAct,
  link,
  grouped = false,
}: Omit<HandoffCardProps, "rows"> & { row: AskedRow; grouped?: boolean }) {
  const line = askedLine(row, bot, now);
  const { busy, error, press } = usePress<"go" | "stop">();
  const id = idOf(row);
  return (
    <div className={grouped ? "handoff-row" : "chat-line"} data-state={row.state}>
      <div className="chat-line-text">
        {grouped ? (
          <b><bdi>{row.bot}</bdi>:</b>
        ) : (
          <b><bdi>{bot}</bdi> {line.verb} <bdi>{row.bot}</bdi>:</b>
        )}{" "}
        <span dir="auto">{row.what}</span>
        <p className="chat-small" dir="auto">
          <StateDot tone={line.tone} />
          {line.words}
        </p>
        {line.more ? <p className="chat-small">{line.more}</p> : null}
        {error ? <p className="handoff-error" role="alert">{error}</p> : null}
      </div>
      <div className="chat-acts">
        {line.button ? (
          <LineButton
            button={line.button}
            name={`${line.button.word}, for the work of ${row.bot}`}
            link={link}
            busy={busy !== null}
            onAct={(act) => void press("go", () => onAct(act))}
          />
        ) : null}
        {id ? (
          <GoTo go={link({ to: "work", id })} className="btn btn-plain" aria-label={`Open what ${bot} asked ${row.bot}`}>
            Open
          </GoTo>
        ) : null}
        {line.stop ? (
          <button
            type="button"
            className="btn btn-plain"
            aria-label={`Stop the work of ${row.bot}`}
            aria-disabled={busy !== null || undefined}
            onClick={() => void press("stop", () => onAct({ do: "stop", id }))}
          >
            Stop
          </button>
        ) : null}
      </div>
    </div>
  );
}

/** What gets the work going again: a press, or the way to where it is changed. */
export function LineButton({
  button: { word, act, place },
  name,
  link,
  busy,
  onAct,
  className = "btn btn-plain",
}: {
  button: AskedButton;
  name: string;
  link: (place: AskedPlace) => Go;
  busy: boolean;
  onAct: (act: AskedAct) => void;
  className?: string;
}) {
  if (place) {
    return <GoTo go={link(place)} className={className} aria-label={name}>{word}</GoTo>;
  }
  return act ? (
    <button type="button" className={className} aria-label={name} aria-disabled={busy || undefined} onClick={() => onAct(act)}>
      {word}
    </button>
  ) : null;
}

/** "Bo finished: three prices are out of date." The words of another bot, never the owner's. */
export function HandoffResult({
  row,
  link,
  files,
}: {
  row: ReturnedRow;
  link: (place: AskedPlace) => Go;
  /** `AttachmentGallery` with what came back. */
  files?: React.ReactNode;
}) {
  const { lead, note } = returnedWords(row);
  return (
    <div className="chat-line" data-ended={row.ended}>
      <div className="chat-line-text">
        <b className="chat-lead"><bdi>{row.who}</bdi> {lead}</b>{" "}
        {row.body.trim() ? <SafeMarkdown content={row.body} className="chat-prose" /> : null}
        {files}
        <p className="chat-small">{[clockWords(row.created_at), note].filter(Boolean).join(" · ")}</p>
      </div>
      <div className="chat-acts">
        <GoTo go={link({ to: "work", id: idOf(row) })} className="btn btn-plain" aria-label={`Open the result of ${row.who}`}>
          Open
        </GoTo>
      </div>
    </div>
  );
}
