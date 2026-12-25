import { StateDot } from "../ThreadCards";
import type { Settled } from "./handoffTypes";
import { limitWords } from "./handoffWords";
import { usePress } from "./usePress";
import { useSettledHere } from "./useSettledHere";
import "../bots.css";
import "../botChat.css";
import "./handoffs.css";

export interface LimitCardProps {
  /** The bot the owner wrote to. */
  bot: string;
  /** The bots that worked on it with that one. */
  others: readonly string[];
  /** How often they worked, and how much more Continue allows. */
  runs: number;
  more: number;
  /** Continued, here or in another place, or over because the work was stopped. */
  settled?: Settled<"continued" | "ended">;
  /** Resolves when it is allowed. A rejection is said on the card. */
  onContinue: () => Promise<unknown>;
  /** Opens `StopWorkSheet`. */
  onStop?: () => void;
}

/** The limit of one message of the owner (plan 51 §5, "Limits"). It is one limit for all of them. */
export function LimitCard({ bot, others, runs, more, settled, onContinue, onStop }: LimitCardProps) {
  const { busy, error, press } = usePress<"go">();
  const { shown, settle, ref } = useSettledHere(settled);
  if (shown) {
    return (
      <p ref={ref} className="chat-note handoff-settled" tabIndex={-1}>
        {shown.answer === "continued"
          ? `You let the work go on${shown.where ? ` in ${shown.where}` : ""}, up to ${more} more times.`
          : "The work ended at the limit."}
      </p>
    );
  }
  const title = limitWords(bot, others, runs);
  return (
    <section className="chat-card" aria-label={title}>
      <p className="chat-card-title">
        <StateDot tone="needs" />
        <b dir="auto">{title}</b>
      </p>
      <p className="chat-small">
        What they have so far is kept. Continue allows {more} more, for all of them together.
      </p>
      <div className="chat-card-acts">
        <button
          type="button"
          className="btn"
          aria-disabled={busy !== null || undefined}
          onClick={() => void press("go", onContinue).then((worked) => worked && settle({ answer: "continued" }))}
        >
          Continue
        </button>
        {onStop ? <button type="button" className="btn btn-plain" onClick={onStop}>Stop</button> : null}
      </div>
      {error ? <p className="handoff-error" role="alert">{error}</p> : null}
    </section>
  );
}
