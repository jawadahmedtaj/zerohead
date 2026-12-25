import { useInSheet } from "../../sheetSlot";
import { Facts, type Fact } from "../../ticket";
import { GoTo } from "../GoTo";
import { StateDot } from "../ThreadCards";
import type { Go } from "../types";
import type { OutsideAction, Settled } from "./handoffTypes";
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
        <button type="button" className={main ? "btn btn-main" : "btn"} onClick={onApprove}>Approve</button>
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
  const cut = action.shortened
    ? "Secrets were taken out and long values cut here, so this is not every word of it."
    : "This is exactly what is sent.";
  if (inSheet) {
    return (
      <>
        <Facts facts={[...lead, ...facts, { label: "Counts for", value: "This one time" }]} />
        {action.sends.map(({ label, text }, i) => (
          <div key={i} className="tk-part">
            <h3 className="tk-part-title">{label ?? "What is sent"}</h3>
            <p className="tk-quote" dir="auto">{text}</p>
          </div>
        ))}
        <p className="tk-note">{cut} It allows this one time and nothing else.</p>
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
      {action.sends.map(({ label, text }, i) => (
        <ExactWords key={i} text={text} label={label ?? "What is sent:"} />
      ))}
      <p className="chat-small">{cut}</p>
    </>
  );
}
