import { StateDot } from "../ThreadCards";
import type { QuestionAnswer, SentFile, Settled } from "./handoffTypes";
import { questionSettled } from "./handoffWords";
import { useSettledHere } from "./useSettledHere";
import { usePress } from "./usePress";
import { ExactWords, SentFiles } from "./Words";
import "../bots.css";
import "../botChat.css";
import "./handoffs.css";

export interface HandoffPermissionProps {
  /** The bot that wants to ask. */
  asker: string;
  bot: string;
  /** The owner's own script or web service is asked about every time, so there is no Always. */
  kind?: "bot" | "script" | "service";
  /** Whether there is **Always allow**. Unset: for every bot but a script and a web service. */
  always?: boolean;
  /** Why the owner is asked, in a sentence. */
  why?: string;
  /** The exact words that would be sent. */
  brief: string;
  done_when?: string;
  files: readonly SentFile[];
  now: number;
  /** It has the one main button of the screen. */
  main?: boolean;
  /** Answered, here or in another place. */
  settled?: Settled<QuestionAnswer | "ended">;
  /** Resolves when it is saved. A rejection is said on the card. */
  onAnswer: (answer: QuestionAnswer) => Promise<unknown>;
}

/** "Ada wants to ask Bo" (plan 51 §5, "Who may ask whom"): nothing is sent before the answer. */
export function HandoffPermission(props: HandoffPermissionProps) {
  const { asker, bot, kind = "bot", always = kind === "bot", why, brief, done_when, files, now, main = false, settled, onAnswer } = props;
  const { busy, error, press } = usePress<QuestionAnswer>();
  const { shown, settle, ref } = useSettledHere(settled);
  if (shown) {
    return (
      <p ref={ref} className="chat-note handoff-settled" tabIndex={-1}>
        {questionSettled(shown, asker, bot, now)}
      </p>
    );
  }
  const answer = (choice: QuestionAnswer) =>
    void press(choice, () => onAnswer(choice)).then((worked) => worked && settle({ answer: choice }));
  const button = (choice: QuestionAnswer, word: string, className: string) => (
    <button type="button" className={className} aria-disabled={busy !== null || undefined} onClick={() => answer(choice)}>
      {word}
    </button>
  );
  return (
    <section className="chat-card" aria-label={`${asker} wants to ask ${bot}`}>
      <p className="chat-card-title">
        <StateDot tone="needs" />
        <b><bdi>{asker}</bdi> wants to ask <bdi>{bot}</bdi></b>
      </p>
      {why ? <p className="chat-small">{why}</p> : null}
      <ExactWords text={brief} label={`${bot} would get exactly this:`} />
      {done_when ? <ExactWords text={done_when} label="It counts as done when:" /> : null}
      <SentFiles files={files} />
      {kind === "bot" ? null : (
        <p className="chat-small handoff-warning">
          {bot} is your own {kind === "script" ? "script" : "web service"}. zerohead does not see what it does with
          this, so you are asked every time.
        </p>
      )}
      <div className="chat-card-acts">
        {button("once", "Allow once", main ? "btn btn-main" : "btn")}
        {always ? button("always", "Always allow", "btn") : null}
        {button("no", "No", "btn btn-plain")}
      </div>
      {error ? <p className="handoff-error" role="alert">{error}</p> : null}
      {always ? (
        <p className="chat-small">
          Always means {asker} may ask {bot} from now on, not the other way round. It never approves an outside
          action.
        </p>
      ) : null}
    </section>
  );
}
