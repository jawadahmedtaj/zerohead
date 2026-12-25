import { useInSheet } from "../../sheetSlot";
import { Facts, type Fact } from "../../ticket";
import { GoTo } from "../GoTo";
import { StateDot } from "../ThreadCards";
import type { Go } from "../types";
import { canBeRead, type OutsideAction, type OutsideContent, type Settled } from "./handoffTypes";
import { grouped } from "../chatWords";
import { outsideAsker, outsideSettled, outsideTask } from "./handoffWords";
import { ExactWords } from "./Words";
import "../bots.css";
import "../botChat.css";
import "./handoffs.css";

export interface OutsideActionCardProps {
  action: OutsideAction;
  now: number;
  /** It has the one main button of the screen. */
  main?: boolean;
  /** Answered, here or in the other place where it stands. */
  settled?: Settled<"approved" | "rejected" | "ended">;
  /** Opens today's confirmation, which the screen owns. Nothing is sent by this press. */
  onApprove: () => void;
  /** To the work it belongs to. Left out where that is open already. */
  look?: Go;
}

/**
 * A step outside in work one bot gave another (plan 51 §5): who asked, for which task, and what is
 * sent word for word. The same request stands in the chat of the bot that asked and in Needs you.
 */
export function OutsideActionCard({ action, now, main = false, settled, onApprove, look }: OutsideActionCardProps) {
  const { title } = action;
  if (settled) {
    return (
      <p className="chat-note handoff-settled">
        <span dir="auto">{title}</span> {outsideSettled(settled, now)}
      </p>
    );
  }
  return (
    <section className="chat-card" aria-label={title}>
      <p className="chat-card-title">
        <StateDot tone="needs" />
        <b dir="auto">{title}</b>
      </p>
      <OutsideDetails action={action} />
      <div className="chat-card-acts">
        <button
          type="button"
          className={main ? "btn btn-main" : "btn"}
          aria-disabled={!canBeRead(action) || undefined}
          onClick={() => canBeRead(action) && onApprove()}
        >
          Approve
        </button>
        {look ? <GoTo go={look} className="btn btn-plain">Look first</GoTo> : null}
      </div>
    </section>
  );
}

/**
 * The facts of such a step and its exact content, on the card and, inside a `Sheet`, in the
 * confirmation. The screen puts it in `ApproveSheet` in place of the plain arguments.
 */
export function OutsideDetails({ action, lead = [] }: { action: OutsideAction; lead?: readonly Fact[] }) {
  const inSheet = useInSheet();
  const facts: Fact[] = [
    { label: "Asked by", value: <span dir="auto">{outsideAsker(action)}</span> },
    { label: "For", value: <span dir="auto">{outsideTask(action)}</span> },
    { label: "Goes to", value: <span dir="auto">{action.to}</span> },
  ];
  const { content } = action;
  const ready = canBeRead(action);
  const cut = action.shortened
    ? "Secrets were taken out and long values cut here, so this is not every word of it."
    : action.hidden
      ? "A stored sign-in was taken out here. Everything else is word for word."
      : content?.more
        ? "This is the beginning, word for word."
        : action.sends.length === 0
          ? "No words are sent with it."
          : "This is exactly what is sent.";
  const rest = content ? <Rest content={content} inSheet={inSheet} /> : null;
  if (inSheet) {
    return (
      <>
        <Facts facts={[...lead, ...facts, { label: "Counts for", value: "This one time" }]} />
        {ready
          ? action.sends.map(({ label, text }, i) => (
              <div key={i} className="tk-part">
                <h3 className="tk-part-title">{label ?? "What is sent"}</h3>
                <p className="tk-quote" dir="auto">{text}</p>
              </div>
            ))
          : null}
        {rest}
        {ready ? <p className="tk-note">{cut} It allows this one time and nothing else.</p> : null}
      </>
    );
  }
  return (
    <>
      <dl className="handoff-facts">
        {facts.map((fact) => (
          <div key={fact.label}>
            <dt>{fact.label}</dt>
            <dd>{fact.value}</dd>
          </div>
        ))}
      </dl>
      {ready
        ? action.sends.map(({ label, text }, i) => (
            <ExactWords key={i} text={text} label={label ?? "What is sent:"} part={Boolean(content?.more) && i === action.sends.length - 1} />
          ))
        : null}
      {rest}
      {ready ? <p className="chat-small">{cut}</p> : null}
    </>
  );
}

/** The words that are still on their way, could not be loaded, or go on after what is shown. */
function Rest({ content: { state, onRetry, more }, inSheet }: { content: OutsideContent; inSheet: boolean }) {
  const small = inSheet ? "tk-note" : "chat-small";
  if (state === "loading") return <p className={small} role="status">Loading what would be sent…</p>;
  if (state === "failed") {
    return (
      <div className="handoff-rest" role="alert">
        <p className={small}>What would be sent could not be loaded, so you can’t approve it yet.</p>
        {onRetry ? <button type="button" className="btn btn-plain" onClick={onRetry}>Try again</button> : null}
      </div>
    );
  }
  if (!more) return null;
  return (
    <div className="handoff-rest">
      {more.failed ? <p className={small} role="alert">The rest could not be loaded.</p> : null}
      <button type="button" className="btn btn-plain" aria-disabled={more.busy || undefined} onClick={() => !more.busy && more.onShow()}>
        {more.busy ? "Loading all of it…" : `Show all of it, ${grouped(more.chars)} characters`}
      </button>
    </div>
  );
}
