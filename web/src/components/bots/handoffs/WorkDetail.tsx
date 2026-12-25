import { ArrowLeft, ChevronRight, X } from "lucide-react";
import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import type { PageBase } from "../../../lib/memory";
import type { Passage } from "../../../lib/whatHappened";
import { SafeMarkdown } from "../../memory/SafeMarkdown";
import { Story } from "../../run/Story";
import { pointWords } from "../chatWords";
import { GoTo } from "../GoTo";
import { StateDot } from "../ThreadCards";
import type { Go, Loadable } from "../types";
import { LineButton } from "./HandoffCard";
import type { AskedAct, AskedPlace, AskedView } from "./handoffTypes";
import { aboveWords, askedLine, detailCost, idOf } from "./handoffWords";
import { usePress } from "./usePress";
import { ExactWords, SentFiles } from "./Words";
import "../bots.css";
import "../botChat.css";
import "./handoffs.css";

export interface WorkDetailProps {
  view: AskedView | "loading" | "failed";
  now: number;
  /** Where Back leads, in words: "Ada’s chat", "Needs you". */
  from: string;
  /** Closes it. The chat stays under it, or beside it, at the same line. */
  onBack: () => void;
  onRetry?: () => void;
  onAct: (act: AskedAct) => void | Promise<unknown>;
  link: (place: AskedPlace) => Go;
  /** What the bot needs from the owner now: an `OutsideActionCard`, a question, a takeover. */
  needs?: ReactNode;
  /** `AttachmentGallery` with what came back. */
  resultFiles?: ReactNode;
  /** The task in Workspace. */
  task?: Go;
  /** Where the memory pages of the story are. */
  base?: PageBase;
}

/**
 * Everything about one hand-off (plan 51 §5): the exact words that were sent, what was done, and the
 * result in full. On a computer it stands beside the chat, on a phone it is the whole screen.
 */
export function WorkDetail(props: WorkDetailProps) {
  const { view, from, onBack } = props;
  const back = `Back to ${from}`;
  const root = useFocusWhileOpen();
  const ready = typeof view === "string" ? null : view;
  return (
    <aside
      ref={root}
      className="handoff-open"
      tabIndex={-1}
      aria-label={ready ? `What ${ready.asker} asked ${ready.bot}` : "Work of another bot"}
    >
      <div className="handoff-open-top">
        <button type="button" className="btn btn-plain" onClick={onBack}>
          <ArrowLeft className="icon handoff-back-arrow" aria-hidden="true" />
          <span>{back}</span>
        </button>
        <button type="button" className="bot-square handoff-close" aria-label="Close" onClick={onBack}>
          <X className="icon" aria-hidden="true" />
        </button>
      </div>
      {ready ? (
        <Detail {...props} view={ready} />
      ) : view === "loading" ? (
        <p className="chat-wait" role="status">Loading…</p>
      ) : (
        <div className="chat-wait" role="alert">
          <p>This work could not be loaded.</p>
          {props.onRetry ? <button type="button" className="btn" onClick={props.onRetry}>Try again</button> : null}
        </div>
      )}
    </aside>
  );
}

function Detail({ view, now, onAct, link, needs, resultFiles, task, base = "/memory" }: Omit<WorkDetailProps, "view"> & { view: AskedView }) {
  const { asker, bot, above, files, story, result } = view;
  const line = askedLine(view, asker, now);
  const cost = detailCost(view, line.live);
  const { busy, error, press } = usePress<"go" | "stop">();
  const sent = view.state !== "asking" && view.state !== "refused";
  const act = (what: AskedAct) => void press(what.do === "stop" ? "stop" : "go", () => onAct(what));
  // Its own request is a card further down, with its own buttons.
  const button = needs && line.button?.place?.to === "request" ? undefined : line.button;
  // The line has the cost of work that has ended. Here it is a fact of its own.
  const { words } = askedLine({ ...view, cost_e7: undefined, unpriced: false }, asker, now);
  const facts = [cost, view.number ? `Task ${view.number}` : null].filter(Boolean).join(" · ");
  return (
    <div className="handoff-open-body">
      <h2>
        <bdi>{asker}</bdi> {line.verb} <bdi>{bot}</bdi>: <span dir="auto">{view.what}</span>
      </h2>
      <p className="chat-small" role="status" dir="auto">
        <StateDot tone={line.tone} />
        {words}
      </p>
      {facts ? <p className="chat-small">{facts}</p> : null}
      {line.more ? <p className="chat-small">{line.more}</p> : null}
      {button || line.stop || task ? (
        <div className="chat-acts">
          {button ? (
            <LineButton
              button={button}
              name={`${button.word}, for the work of ${bot}`}
              link={link}
              busy={busy !== null}
              onAct={act}
              className="btn"
            />
          ) : null}
          {line.stop ? (
            <button
              type="button"
              className={button ? "btn btn-plain" : "btn"}
              aria-disabled={busy !== null || undefined}
              onClick={() => act({ do: "stop", id: idOf(view) })}
            >
              Stop the work
            </button>
          ) : null}
          {task ? <GoTo go={task} className="btn btn-plain">Open in Workspace</GoTo> : null}
        </div>
      ) : null}
      {error ? <p className="handoff-error" role="alert">{error}</p> : null}

      <Section title={`What ${asker} ${sent ? "sent" : "wants to send"}`}>
        <ExactWords text={view.brief} whole />
        {view.done_when ? <ExactWords text={view.done_when} label="It counts as done when:" whole /> : null}
        <SentFiles files={files} />
        <p className="chat-small">
          {sent
            ? `${pointWords(view.sent_at, now)}. ${bot} got ${files.length > 0 ? "these words and files" : "these words"} and nothing else from ${asker}.`
            : view.state === "refused"
              ? `Nothing was sent to ${bot}.`
              : `Nothing is sent to ${bot} before you say yes.`}
        </p>
      </Section>

      {needs ? <Section title={`What ${bot} needs from you`}>{needs}</Section> : null}
      {sent ? (
        <Section title={line.live ? `What ${bot} did so far` : `What ${bot} did`}>
          <Work story={story} now={now} base={base} folded={!line.live && Boolean(result)} />
        </Section>
      ) : null}

      {result?.trim() || resultFiles ? (
        <Section title={view.reply === "advice" ? `${bot}’s advice` : "Result"}>
          {result?.trim() ? (
            <div className="handoff-result">
              <SafeMarkdown content={result} className="chat-prose" />
            </div>
          ) : null}
          {resultFiles}
        </Section>
      ) : view.state === "done" ? (
        <Section title="Result">
          <p className="chat-small">{view.reply === "none" ? `${asker} wanted no answer.` : `${bot} wrote no result.`}</p>
        </Section>
      ) : null}

      {above.length > 0 ? (
        <Section title="Who asked whom">
          <ol className="handoff-above">
            {above.map((step, i) => (
              <li key={i}>
                <GoTo go={step.go ?? {}} className="handoff-step" dir="auto">{aboveWords(step)}</GoTo>
              </li>
            ))}
            <li aria-current="step">
              <div className="handoff-step"><b dir="auto">{asker} {line.verb} {bot}</b></div>
            </li>
          </ol>
        </Section>
      ) : null}
    </div>
  );
}

function Section({ title, children }: { title: string; children: ReactNode }) {
  const id = useId();
  return (
    <section aria-labelledby={id}>
      <h3 id={id}>{title}</h3>
      {children}
    </section>
  );
}

/** The passages of the task's page. Once there is a result they are folded, so it is not far away. */
function Work({ story, now, base, folded }: { story: Loadable<Passage>; now: number; base: PageBase; folded: boolean }) {
  if (story === "loading") return <p className="chat-small" role="status">Loading…</p>;
  if (story === "failed") return <p className="chat-small" role="alert">This could not be loaded.</p>;
  if (story.length === 0) return <p className="chat-small">Nothing yet.</p>;
  if (!folded) return <Story passages={story} now={now} base={base} />;
  return (
    <details className="round-fold">
      <summary>
        <ChevronRight className="fold-icon" aria-hidden="true" />
        <span>Show the {story.length === 1 ? "step" : `${story.length} steps`}</span>
      </summary>
      <Story passages={story} now={now} base={base} />
    </details>
  );
}

/** It takes the focus while it is open, and gives it back to the line it was opened from. */
function useFocusWhileOpen() {
  const root = useRef<HTMLElement>(null);
  const [opener] = useState(() => document.activeElement);
  useEffect(() => {
    root.current?.focus({ preventScroll: true });
    return () => {
      // After the screen has shown the chat again: before that it could not take the focus.
      if (opener instanceof HTMLElement && opener.isConnected && opener !== document.body) {
        opener.focus({ preventScroll: true });
      }
    };
  }, [opener]);
  return root;
}
