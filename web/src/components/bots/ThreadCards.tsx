import { ChevronRight } from "lucide-react";
import { useId, useState, type FormEvent } from "react";
import { formatErrorMessage } from "../../lib/errors";
import { SafeMarkdown } from "../memory/SafeMarkdown";
import { Sheet, SheetStub } from "../Sheet";
import { Button, Field, Textarea } from "../ui";
import { threadTone, type LineTone } from "./botList";
import type { ChatAct, ChatPlace, ThreadStart, WorkRow } from "./chatTypes";
import { BRING_LIMIT, charCount, grouped, holdWords, pointWords, rowWords } from "./chatWords";
import { GoTo } from "./GoTo";
import type { Go } from "./types";

export interface CardContext {
  bot: string;
  now: number;
  onAct: (act: ChatAct) => void;
  link: (place: ChatPlace) => Go;
}

export function StateDot({ tone }: { tone: LineTone }) {
  return <span className="panel-dot" data-tone={tone} aria-hidden="true" />;
}

/**
 * The live card of the main chat: every thread the bot started in one reply, or the one the owner
 * started here, with its state and what can be done (plan 51 §4.2). Also the work of `start_work`.
 */
export function WorkCard({ rows, bot, now, onAct, link }: CardContext & { rows: readonly WorkRow[] }) {
  return (
    <ul className="chat-fleet" aria-label={rows.every((row) => row.is_task) ? `Work of ${bot}` : `Threads of ${bot}`}>
      {rows.map((row) => {
        const { task_id, title } = row;
        const { words, actions } = rowWords(row, bot, now);
        const hold = row.hold ? holdWords(row.hold, bot, now) : null;
        const tone = row.archived ? "still" : hold ? (hold.needs_you ? "needs" : "still") : threadTone(row.state);
        const press = (word: string, act: ChatAct, name: string) => (
          <button key={word} type="button" className="btn btn-plain" aria-label={name} onClick={() => onAct(act)}>
            {word}
          </button>
        );
        return (
          <li key={task_id}>
            <StateDot tone={tone} />
            <span className="chat-fleet-text">
              <span dir="auto">{title}</span>
              <small dir="auto">{words}</small>
            </span>
            <span className="chat-acts">
              {actions.map((action) => {
                switch (action) {
                  case "retry":
                    return press("Retry", { do: "retry", task_id }, `Try ${title} again`);
                  case "stop":
                    return press("Stop", { do: "stop", task_id }, `Stop ${title}`);
                  case "bring":
                    return press("Bring over", { do: "bring", task_id }, `Bring over the result of ${title}`);
                  case "dismiss":
                    return press("Dismiss", { do: "dismiss", task_id }, `Dismiss the result of ${title}`);
                  case "hold":
                    return hold?.act ? (
                      press(hold.button!, hold.act.do === "continue" ? { ...hold.act, task_id } : hold.act, `${hold.button} for ${title}`)
                    ) : (
                      <GoTo key={action} go={link(hold!.place!)} className="btn btn-plain">{hold!.button}</GoTo>
                    );
                }
              })}
              <GoTo
                go={link(row.is_task ? { to: "work", id: task_id } : { to: "thread", task_id })}
                className="btn btn-plain"
                aria-label={`Open ${title}`}
              >
                Open
              </GoTo>
            </span>
          </li>
        );
      })}
    </ul>
  );
}

export interface StartCardProps extends CardContext {
  start: ThreadStart;
  /** Saves the points, one per line of the sheet. A rejection is said in the sheet. */
  onSavePoints: (points: string[]) => Promise<void>;
}

/** What a thread starts from, folded at its top. The owner can read it, change it or leave it out. */
export function StartCard(props: StartCardProps) {
  const { start, bot, now, onAct, link, onSavePoints } = props;
  const [open, setOpen] = useState(false);
  const [editing, setEditing] = useState(false);
  const id = useId();
  const main = (
    <GoTo go={link({ to: "main" })} className="btn btn-plain">Open the main chat</GoTo>
  );

  if (start.from === "bot") {
    return (
      <Fold
        id={id}
        open={open}
        onOpen={setOpen}
        title={[`${bot} started this thread`, start.task_number && `Task ${start.task_number}`, "The request"]
          .filter(Boolean)
          .join(" · ")}
      >
        <SafeMarkdown content={start.brief} className="chat-prose" />
        <div className="chat-acts">{main}</div>
      </Fold>
    );
  }

  const upTo = start.up_to ? pointWords(start.up_to, now) : null;
  const old = start.from === "old_chat";
  const from = old ? "your old chat" : `${bot}’s chat`;
  const points = start.points ?? [];
  const sheet = (
    <StartSheet open={editing} onOpenChange={setEditing} bot={bot} points={points} onSave={onSavePoints} />
  );
  const back = old ? (
    <GoTo go={link({ to: "old_chats" })} className="btn btn-plain">See old chats</GoTo>
  ) : (
    main
  );

  switch (start.state) {
    case "without":
      return (
        <div className="chat-start">
          <p>{bot} starts this thread with its files only.</p>
          <div className="chat-acts">
            <button type="button" className="btn btn-plain" onClick={() => onAct({ do: "start_without", without: false })}>
              Use the summary
            </button>
          </div>
        </div>
      );
    case "unsent":
      return (
        <div className="chat-start">
          <p>
            {bot} starts with a short summary of {old ? "your old chat" : "the main chat"}
            {upTo ? `, up to ${upTo}` : ""}. It is written when you send your first message. You see it with
            the answer, and a change counts from your next message.
          </p>
          <div className="chat-acts">
            <button type="button" className="btn btn-plain" onClick={() => onAct({ do: "start_without", without: true })}>
              Start without it
            </button>
          </div>
        </div>
      );
    case "writing":
      return (
        <div className="chat-start">
          <p>
            <StateDot tone="working" />
            Summing up {from}
            {upTo ? `, up to ${upTo}` : ""}
          </p>
        </div>
      );
    case "failed":
      return (
        <div className="chat-start">
          <p>
            The summary of {from} could not be written{start.error ? `: ${start.error}` : "."}{" "}
            {bot} gets the newest messages{upTo ? ` up to ${upTo}` : ""} until there is one.
          </p>
          <div className="chat-acts">
            <button type="button" className="btn btn-plain" onClick={() => onAct({ do: "retry_start" })}>
              Try again
            </button>
            <button type="button" className="btn btn-plain" onClick={() => setEditing(true)}>
              Write it myself
            </button>
          </div>
          {sheet}
        </div>
      );
    case "ready":
      return (
        <Fold
          id={id}
          open={open}
          onOpen={setOpen}
          title={`Starts from ${from}${upTo ? `, up to ${upTo}` : ""} · ${points.length} ${points.length === 1 ? "point" : "points"}`}
          note={start.changed ? "Changed. It counts from your next message." : undefined}
        >
          <ul className="chat-points">
            {points.map((point, i) => (
              <li key={i} dir="auto">{point}</li>
            ))}
          </ul>
          <div className="chat-acts">
            <button type="button" className="btn btn-plain" onClick={() => setEditing(true)}>Edit</button>
            {back}
          </div>
          {sheet}
        </Fold>
      );
  }
}

function Fold({
  id,
  title,
  note,
  open,
  onOpen,
  children,
}: {
  id: string;
  title: string;
  note?: string;
  open: boolean;
  onOpen: (open: boolean) => void;
  children: React.ReactNode;
}) {
  return (
    <div className="chat-start" data-fold="">
      <button type="button" className="chat-start-row" aria-expanded={open} aria-controls={id} onClick={() => onOpen(!open)}>
        <ChevronRight className="icon" aria-hidden="true" />
        <span>
          {title}
          {note ? <small>{note}</small> : null}
        </span>
      </button>
      <div id={id} hidden={!open}>{children}</div>
    </div>
  );
}

/** The points a thread starts from, one on each line. */
function StartSheet({
  open,
  onOpenChange,
  bot,
  points,
  onSave,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  bot: string;
  points: readonly string[];
  onSave: (points: string[]) => Promise<void>;
}) {
  const id = useId();
  const saved = points.join("\n");
  const [text, setText] = useState(saved);
  const [wasOpen, setWasOpen] = useState(open);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  if (open !== wasOpen) {
    setWasOpen(open);
    if (open) {
      setText(saved);
      setError(null);
    }
  }
  const over = charCount(text) - BRING_LIMIT;

  async function save(event: FormEvent) {
    event.preventDefault();
    if (busy || over > 0) return;
    setBusy(true);
    setError(null);
    try {
      await onSave(text.split("\n").map((line) => line.trim()).filter(Boolean));
      onOpenChange(false);
    } catch (err) {
      setError(formatErrorMessage(err, "It could not be saved."));
    } finally {
      setBusy(false);
    }
  }

  return (
    <Sheet
      open={open}
      busy={busy}
      onOpenChange={onOpenChange}
      title={`What ${bot} starts from`}
      description="One point on each line. Your change counts from your next message."
    >
      <form id={id} onSubmit={save}>
        <Field
          label="Points"
          htmlFor={`${id}-points`}
          error={over > 0 ? `Shorten it by ${grouped(over)} characters. The most is ${grouped(BRING_LIMIT)}.` : null}
        >
          <Textarea
            id={`${id}-points`}
            rows={6}
            autoFocus
            dir="auto"
            value={text}
            onChange={(event) => setText(event.target.value)}
            disabled={busy}
          />
        </Field>
        <SheetStub
          error={error}
          out={<Button variant="ghost" onClick={() => onOpenChange(false)} disabled={busy}>Cancel</Button>}
        >
          <Button type="submit" form={id} variant="primary" disabled={busy || over > 0}>
            {busy ? "Saving…" : "Save"}
          </Button>
        </SheetStub>
      </form>
    </Sheet>
  );
}
