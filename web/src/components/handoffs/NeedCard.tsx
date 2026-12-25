import { useId, useState, type FormEvent } from "react";
import { useAnswerInbox } from "../../api/hooks";
import type { CompanyId, InboxItem } from "../../api/types";
import { GoTo } from "../bots/GoTo";
import { usePress } from "../bots/handoffs/usePress";
import { StateDot } from "../bots/ThreadCards";
import type { Go } from "../bots/types";
import "../bots/bots.css";
import "../bots/botChat.css";
import "../bots/handoffs/handoffs.css";

/**
 * A question of a bot that was asked, in the chat of the bot that asked it (`plan/51` §5). It is the
 * one that stands in Needs you. The message box of this chat writes to another bot, so the answer
 * is given here.
 */
export function NeedCard({ companyId, item, bot, look }: { companyId: CompanyId; item: InboxItem; bot: string; look?: Go & { label?: string } }) {
  const id = useId();
  const answer = useAnswerInbox();
  const { busy, error, press } = usePress<"answer">();
  const [text, setText] = useState("");
  const [said, setSaid] = useState<string | null>(null);
  const title = item.title.trim() || `${bot} needs you`;
  if (said !== null || (item.done_at !== undefined && item.done_at !== null)) {
    return (
      <p className="chat-note handoff-settled" dir="auto">
        {said ? `You answered ${bot}: ${said}` : `${bot} has its answer.`}
      </p>
    );
  }
  // A decision is one of its choices, and never free words.
  const decision = item.kind === "decision";
  const answers = item.kind === "question" || item.kind === "action_needed";
  const send = (words: string) =>
    void press("answer", () =>
      answer.mutateAsync({ company_id: companyId, item_id: item.id, ...(decision ? { choice: words } : { body: words }) }),
    ).then((worked) => worked && setSaid(words));
  const body = item.body.trim();
  return (
    <section className="chat-card" aria-label={`${bot} needs you: ${title}`}>
      <p className="chat-card-title">
        <StateDot tone="needs" />
        <b dir="auto">{title}</b>
      </p>
      <p className="chat-small">
        <bdi>{bot}</bdi> asks this.
      </p>
      {body && body !== title ? <p className="chat-small chat-as-typed" dir="auto">{body}</p> : null}
      {item.options.length > 0 || look ? (
        <div className="chat-card-acts">
          {item.options.map((option) => (
            <button key={option} type="button" className="btn" dir="auto" aria-disabled={busy !== null || undefined} onClick={() => send(option)}>
              {option}
            </button>
          ))}
          {look ? <GoTo go={look} className="btn btn-plain">{look.label ?? "Look"}</GoTo> : null}
        </div>
      ) : null}
      {answers ? (
        <form
          className="handoff-answer"
          onSubmit={(event: FormEvent) => {
            event.preventDefault();
            if (text.trim()) send(text.trim());
          }}
        >
          <label className="sr-only" htmlFor={id}>Answer {bot}</label>
          <textarea
            id={id}
            rows={1}
            dir="auto"
            placeholder={item.options.length > 0 ? "Or write something else" : `Answer ${bot}`}
            value={text}
            readOnly={busy !== null}
            onChange={(event) => setText(event.target.value)}
          />
          <button type="submit" className="btn" aria-disabled={busy !== null || !text.trim() || undefined}>Send</button>
        </form>
      ) : null}
      {error ? <p className="handoff-error" role="alert">{error}</p> : null}
    </section>
  );
}
