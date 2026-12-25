import { CornerDownRight, FileText, Star } from "lucide-react";
import { memo, useState, type ReactNode } from "react";
import { Message } from "../conversation/Message";
import { WorkFold } from "../conversation/WorkFold";
import { SafeMarkdown } from "../memory/SafeMarkdown";
import { clockWords } from "./botList";
import type { ChatEntry, EntryOf, Quote } from "./chatTypes";
import { costWords, requestTitle, secondsWords } from "./chatWords";
import { MessageMenu } from "./ChatMenu";
import { GoTo } from "./GoTo";
import { HandoffCard, HandoffResult } from "./handoffs/HandoffCard";
import { idOf } from "./handoffs/handoffWords";
import { StateDot, WorkCard, type CardContext } from "./ThreadCards";
import type { Go, MenuChoice } from "./types";

/** What every entry can use. The transcript keeps it the same object, so entries stay as they are. */
export interface EntryTools extends Omit<CardContext, "now"> {
  /** The items of a message's ⋯ menu: Reply, Start a thread here, Turn into a task, Star. */
  messageMenu?: (entry: ChatEntry) => readonly MenuChoice[];
  /**
   * The pictures, sound and files of an entry, and its cards (`AttachmentGallery`,
   * `UiBlockStream`). Asked for once per entry, so what it returns loads and updates itself.
   */
  files?: (entry: ChatEntry) => ReactNode;
  cards?: (entry: ChatEntry) => ReactNode;
  /**
   * An approval, or what another bot needs, drawn by the screen, which knows more of it: the card of
   * a question whether one bot may ask another, or of a step outside in such work. `plain` is the
   * card for everything else. It loads and updates itself.
   */
  request?: (entry: EntryOf<"request">, main: boolean, plain: ReactNode) => ReactNode;
  /** What a reply did, for one without `steps`. Asked for when its fold is opened, not before. */
  steps?: (entry: EntryOf<"reply">) => ReactNode;
  onQuote: (seq: number) => void;
}

interface EntryProps {
  entry: ChatEntry;
  tools: EntryTools;
  /** It has the one main button of the screen. */
  main: boolean;
  /** Found by a search, a star or a link. */
  marked: boolean;
  /** Only for what says a time of day that is still to come. */
  now: number;
}

/** One entry of a conversation, drawn by its kind (plan 51 §3 to §5). It owns no state. */
export const Entry = memo(function Entry({ entry, tools, main, marked, now }: EntryProps) {
  return (
    <div
      className="chat-entry"
      data-kind={entry.kind}
      data-seq={entry.seq}
      data-marked={marked || undefined}
      tabIndex={marked ? -1 : undefined}
    >
      {body(entry, tools, main, now)}
    </div>
  );
});

function body(entry: ChatEntry, tools: EntryTools, main: boolean, now: number): ReactNode {
  const { bot, link } = tools;
  switch (entry.kind) {
    case "owner":
      return <Owner entry={entry} tools={tools} />;
    case "reply":
      return <Reply entry={entry} tools={tools} />;
    case "request":
      return <RequestCard entry={entry} tools={tools} main={main} />;
    case "work":
      return <WorkCard rows={entry.rows} bot={bot} now={now} onAct={tools.onAct} link={link} />;
    case "handoff":
      return (
        <HandoffCard
          bot={bot}
          rows={entry.group ?? [entry]}
          now={now}
          onAct={(act) => tools.onAct({ do: "asked", act })}
          link={askedLink(tools, entry.group ?? [entry])}
        />
      );
    case "from_main":
      return (
        <Line note={`From ${entry.from ?? `${bot}’s main chat`} · ${clockWords(entry.created_at)}`}>
          <span className="chat-as-typed" dir="auto">{entry.body}</span>
        </Line>
      );
    case "brought":
      return (
        <Line
          note={
            <>
              {entry.by_itself ? "The final answer of" : "You brought this from"} the thread “
              <bdi>{entry.title}</bdi>”
            </>
          }
          actions={
            entry.task_id ? (
              <GoTo
                go={link({ to: "thread", task_id: entry.task_id })}
                className="btn btn-plain"
                aria-label={`Open the thread ${entry.title}`}
              >
                Open
              </GoTo>
            ) : null
          }
        >
          <SafeMarkdown content={entry.body} className="chat-prose" />
        </Line>
      );
    case "result":
      return <HandoffResult row={entry} link={askedLink(tools, [entry])} files={tools.files?.(entry)} />;
    case "card":
      return tools.cards?.(entry);
    case "note":
      return (
        <p className="chat-note">
          <span dir="auto">{entry.body}</span>
          {entry.place ? (
            <GoTo go={link(entry.place)} className="btn btn-plain">{entry.place_label ?? "Open"}</GoTo>
          ) : null}
        </p>
      );
    case "notice":
      return <p className="chat-note chat-as-typed" dir="auto">{entry.body}</p>;
    case "summary":
      return (
        <details className="chat-summary">
          <summary>Older messages summarised</summary>
          <SafeMarkdown content={entry.body} className="chat-prose" />
          <p className="chat-small">{bot} reads this instead of the messages above. You still have them all.</p>
        </details>
      );
    case "reset":
      return <p className="chat-rule"><span>Fresh start. {bot} no longer uses the messages above.</span></p>;
    case "failure":
      return (
        <div className="chat-line" data-failed="">
          <p className="chat-line-text" dir="auto">{entry.body}</p>
          {entry.retry || entry.as_work ? (
            <div className="chat-acts">
              {entry.as_work ? <AsWork tools={tools} seq={entry.seq} /> : null}
              {entry.retry ? <Retry tools={tools} seq={entry.seq} /> : null}
            </div>
          ) : null}
        </div>
      );
  }
}

/** A hand-off is opened beside the chat, by its own ID. Work of an older computer is a task. */
function askedLink(tools: EntryTools, rows: readonly { id?: string; task_id?: string }[]): EntryTools["link"] {
  return (place) =>
    place.to === "work" && rows.some((row) => row.id && idOf(row) === place.id)
      ? tools.link({ to: "handoff", id: place.id })
      : tools.link(place);
}

/** A box with a line: what was said or done, a quieter line under it, and its buttons. */
function Line({ note, actions, children }: { note: ReactNode; actions?: ReactNode; children: ReactNode }) {
  return (
    <div className="chat-line">
      <div className="chat-line-text">
        {children}
        <p className="chat-small">{note}</p>
      </div>
      {actions ? <div className="chat-acts">{actions}</div> : null}
    </div>
  );
}

function Retry({ tools, seq }: { tools: EntryTools; seq: number }) {
  return (
    <button type="button" className="btn btn-plain" onClick={() => tools.onAct({ do: "retry_reply", seq })}>
      Retry
    </button>
  );
}

function AsWork({ tools, seq }: { tools: EntryTools; seq: number }) {
  return (
    <button type="button" className="btn btn-plain" onClick={() => tools.onAct({ do: "continue_as_work", seq })}>
      Continue as work
    </button>
  );
}

function Quoted({ quote, tools }: { quote: Quote; tools: EntryTools }) {
  return (
    <button type="button" className="chat-quoted" onClick={() => tools.onQuote(quote.seq)}>
      <CornerDownRight className="icon" aria-hidden="true" />
      <span className="sr-only">Reply to {quote.from === "owner" ? "you" : tools.bot}: </span>
      <span className="bots-cut" dir="auto">{quote.text}</span>
    </button>
  );
}

function Time({ entry, children }: { entry: ChatEntry; children?: ReactNode }) {
  return (
    <span className="chat-time">
      {entry.starred ? (
        <>
          <Star className="icon" aria-hidden="true" />
          <span className="sr-only">Starred </span>
        </>
      ) : null}
      {children}
      <time dateTime={new Date(entry.created_at).toISOString()}>{clockWords(entry.created_at)}</time>
    </span>
  );
}

const DELIVERY = { sending: "Sending", offline: "Waiting for the connection", failed: "Not sent" } as const;

function Owner({ entry, tools }: { entry: EntryOf<"owner">; tools: EntryTools }) {
  const { delivery } = entry;
  const message = (
    <div className="chat-mine">
      {tools.messageMenu && !delivery ? (
        <MessageMenu label="More for your message" items={() => tools.messageMenu!(entry)} />
      ) : null}
      <Message
        from="owner"
        text={entry.body}
        invocation={entry.invocation}
        className="chat-box"
        textClassName="chat-as-typed"
        head={
          <>
            <span className="sr-only">You: </span>
            {entry.quote ? <Quoted quote={entry.quote} tools={tools} /> : null}
          </>
        }
        files={tools.files?.(entry)}
      >
        {delivery ? (
          <span className="chat-time">
            {DELIVERY[delivery.state]}
            {delivery.state === "sending" && delivery.percent !== undefined ? (
              <>
                <span>{delivery.percent}%</span>
                <button
                  type="button"
                  className="btn btn-plain"
                  onClick={() => tools.onAct({ do: "cancel_upload", key: delivery.key })}
                >
                  Cancel
                </button>
              </>
            ) : null}
          </span>
        ) : (
          <Time entry={entry}>{entry.waiting ? "Waiting · " : ""}</Time>
        )}
      </Message>
    </div>
  );
  if (delivery?.state !== "failed") return message;
  const press = (word: string, act: "send_again" | "take_out") => (
    <button type="button" className="btn btn-plain" onClick={() => tools.onAct({ do: act, key: delivery.key })}>{word}</button>
  );
  return (
    <>
      {message}
      <p className="chat-ended chat-unsent" role="alert">
        <span dir="auto">{delivery.error ?? "It could not be sent."}</span>
        {press("Send again", "send_again")}
        {press("Edit", "take_out")}
      </p>
    </>
  );
}

function Reply({ entry, tools }: { entry: EntryOf<"reply">; tools: EntryTools }) {
  const { bot } = tools;
  const writing = entry.state === "writing";
  // Before the first word there is nothing to draw: the line above the message box says it.
  if (writing && !entry.body) return null;
  const log: Go = entry.run_id ? tools.link({ to: "log", run_id: entry.run_id }) : {};
  const facts = writing ? "" : [entry.model, costWords(entry)].filter(Boolean).join(" · ");
  const steps = entry.steps ?? [];
  return (
    <>
      {entry.body ? (
        <Message
          from="reply"
          text={entry.body}
          className="chat-box"
          textClassName="chat-prose"
          head={
            <>
              <span className="sr-only">{bot}: </span>
              {entry.quote ? <Quoted quote={entry.quote} tools={tools} /> : null}
            </>
          }
        >
          {writing ? <span className="chat-time">Writing…</span> : <Time entry={entry} />}
        </Message>
      ) : null}
      {tools.cards?.(entry)}
      {tools.files?.(entry)}
      {writing ? null : (
        <>
          <div className="chat-under">
            {steps.length > 0 || facts ? (
              <Did entry={entry} tools={tools}>
                {facts ? <span>{facts}</span> : null}
                {log.href || log.onPress ? <GoTo go={log} className="chat-log">Show the raw log</GoTo> : null}
              </Did>
            ) : null}
            {tools.messageMenu ? (
              <MessageMenu label="More for this message" items={() => tools.messageMenu!(entry)} />
            ) : null}
          </div>
          {entry.state === "stopped" || entry.state === "failed" ? (
            <p className="chat-ended">
              <span dir="auto">
                {/* By the owner, or by zerohead when it was restarted. The computer says the same of both. */}
                {entry.state === "stopped" ? "This reply was stopped." : `This reply failed${entry.error ? `: ${entry.error}` : "."}`}
              </span>
              {entry.as_work ? <AsWork tools={tools} seq={entry.seq} /> : null}
              {entry.retry === false ? null : <Retry tools={tools} seq={entry.seq} />}
            </p>
          ) : null}
        </>
      )}
    </>
  );
}

/** What the bot did for a reply. Its log is read only once the fold is opened. */
function Did({ entry, tools, children }: { entry: EntryOf<"reply">; tools: EntryTools; children: ReactNode }) {
  const [opened, setOpened] = useState(false);
  const { steps, seconds } = entry;
  const later = steps ? undefined : tools.steps;
  return (
    <WorkFold
      summary={[`What ${tools.bot} did`, seconds !== undefined && secondsWords(seconds)].filter(Boolean).join(" · ")}
      steps={later ? (opened ? later(entry) : null) : steps?.length ? [...steps] : ["Answered without other steps"]}
      onOpen={later ? () => setOpened(true) : undefined}
    >
      {children}
    </WorkFold>
  );
}

function RequestCard({ entry, tools, main }: { entry: EntryOf<"request">; tools: EntryTools; main: boolean }) {
  const { request, closed } = entry;
  if (closed) return <p className="chat-note" dir="auto">{closed}</p>;
  if (request.type === "need") return tools.request?.(entry, main, null);
  if (request.type === "approval" && tools.request) {
    return tools.request(entry, main, <PlainRequest entry={entry} request={request} tools={tools} main={main} />);
  }
  return <PlainRequest entry={entry} request={request} tools={tools} main={main} />;
}

function PlainRequest({
  entry: { id },
  request,
  tools,
  main,
}: {
  entry: EntryOf<"request">;
  request: Exclude<EntryOf<"request">["request"], { type: "need" }>;
  tools: EntryTools;
  main: boolean;
}) {
  const { bot, onAct } = tools;
  const title = requestTitle(request, bot);
  const plain = (word: string, act: Parameters<typeof onAct>[0]) => (
    <button key={word} type="button" className="btn btn-plain" onClick={() => onAct(act)}>{word}</button>
  );
  const first = main ? "btn btn-main" : "btn";

  if (request.type === "bring") {
    return (
      <Line
        note={`${bot} suggests this. Only this text goes over.`}
        actions={
          <>
            {plain("Bring over", { do: "accept", id })}
            {plain("Not now", { do: "ignore", id })}
          </>
        }
      >
        <b className="chat-lead">{title}</b>{" "}
        <SafeMarkdown content={request.text} className="chat-prose" />
      </Line>
    );
  }

  const parts = (() => {
    switch (request.type) {
      case "approval":
        return {
          detail: request.detail,
          buttons: (
            <>
              <button type="button" className={first} onClick={() => onAct({ do: "approve", id })}>Approve</button>
              <GoTo go={tools.link({ to: "request", id })} className="btn btn-plain">Look first</GoTo>
            </>
          ),
        };
      case "change":
        return {
          diff: (
            <div className="chat-diff">
              {request.removed ? <Changed sign="−" word="Removed" text={request.removed} /> : null}
              {request.added ? <Changed sign="+" word="Added" text={request.added} /> : null}
            </div>
          ),
          buttons: (
            <>
              <button type="button" className={first} onClick={() => onAct({ do: "accept", id })}>Use it</button>
              {plain("Ignore", { do: "ignore", id })}
            </>
          ),
        };
      case "question":
        return {
          detail: request.detail,
          buttons: request.options.map((answer) => (
            <button key={answer} type="button" className="btn" dir="auto" onClick={() => onAct({ do: "answer", id, answer })}>
              {answer}
            </button>
          )),
          foot: request.options.length > 0 ? "Or write something else below." : "Write your answer below.",
        };
      case "limit":
        return {
          detail: `What it has so far is kept. Continue allows ${request.runs} more.`,
          buttons: (
            <button type="button" className="btn" onClick={() => onAct({ do: "continue", id })}>Continue</button>
          ),
        };
    }
  })();

  return (
    <section className="chat-card" aria-label={title}>
      <p className="chat-card-title">
        <StateDot tone="needs" />
        <b dir="auto">{title}</b>
      </p>
      {"detail" in parts && parts.detail ? <p className="chat-small" dir="auto">{parts.detail}</p> : null}
      {"diff" in parts ? parts.diff : null}
      <div className="chat-card-acts">{parts.buttons}</div>
      {"foot" in parts ? <p className="chat-small">{parts.foot}</p> : null}
    </section>
  );
}

function Changed({ sign, word, text }: { sign: string; word: string; text: string }) {
  return (
    <p>
      <span aria-hidden="true">{sign} </span>
      <span className="sr-only">{word}: </span>
      <span dir="auto">{text}</span>
    </p>
  );
}

/** A file or page that was made, as a line to press. For the screen's `files`. */
export function FileCard({ title, go }: { title: string; go: Go }) {
  return (
    <GoTo go={go} className="chat-file">
      <FileText className="icon" aria-hidden="true" />
      <span dir="auto">{title}</span>
    </GoTo>
  );
}
