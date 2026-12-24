import { useId, useRef, useState, type FormEvent } from "react";
import { formatErrorMessage } from "../../lib/errors";
import { Sheet, SheetStub } from "../Sheet";
import { Check } from "../ticket";
import { Button, Field, Textarea } from "../ui";
import { BRING_LIMIT, charCount, grouped } from "./chatWords";

export interface Bring {
  text: string;
  to_memory: boolean;
  /** From now on the final answers of threads this bot starts come over by themselves. */
  always: boolean;
}

export interface BringOverSheetProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  bot: string;
  /** The message that was chosen, or the last finished reply. Empty when there is none. */
  text: string;
  /** The bot started the thread: it waits for the text and answers once. */
  byBot: boolean;
  /** Resolves when it went over. A rejection is said in the sheet. */
  onBring: (bring: Bring) => Promise<void>;
}

/**
 * The exact text that goes from a thread to the main chat (plan 51 §4.2). Nothing else goes. What
 * was changed stays when it is closed by accident, until another text is given or it went over.
 */
export function BringOverSheet({ open, onOpenChange, bot, text: given, byBot, onBring }: BringOverSheetProps) {
  const id = useId();
  const [from, setFrom] = useState(given);
  const [text, setText] = useState(given);
  const [toMemory, setToMemory] = useState(false);
  const [always, setAlways] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  // One press brings it once: `busy` arrives a render late.
  const sending = useRef(false);
  if (from !== given) {
    setFrom(given);
    setText(given);
    setToMemory(false);
    setAlways(false);
    setError(null);
  }
  const over = charCount(text) - BRING_LIMIT;

  async function bring(event: FormEvent) {
    event.preventDefault();
    if (sending.current || over > 0) return;
    if (!text.trim()) {
      setError("Write what the main chat should know.");
      return;
    }
    sending.current = true;
    setBusy(true);
    setError(null);
    try {
      await onBring({ text: text.trim(), to_memory: toMemory, always: byBot && always });
      setText(given);
      setToMemory(false);
      setAlways(false);
      onOpenChange(false);
    } catch (err) {
      setError(formatErrorMessage(err, "It could not be brought over."));
    } finally {
      sending.current = false;
      setBusy(false);
    }
  }

  function change(next: boolean) {
    setError(null);
    onOpenChange(next);
  }

  return (
    <Sheet open={open} busy={busy} onOpenChange={change} title="Bring this to the main chat?">
      <form id={id} onSubmit={bring} noValidate>
        <Field
          label="Text"
          htmlFor={`${id}-text`}
          error={
            over > 0
              ? `This has ${grouped(charCount(text))} characters. Shorten it to ${grouped(BRING_LIMIT)}, so ${grouped(over)} fewer.`
              : null
          }
        >
          <Textarea
            id={`${id}-text`}
            rows={4}
            autoFocus
            dir="auto"
            required
            aria-invalid={over > 0 || undefined}
            placeholder="Write what the main chat should know"
            value={text}
            onChange={(event) => setText(event.target.value)}
            disabled={busy}
          />
        </Field>
        <Check
          label="Add to memory.md as well"
          checked={toMemory}
          onChange={(event) => setToMemory(event.target.checked)}
          disabled={busy}
        />
        {byBot ? (
          <Check
            label={`Always do this for threads ${bot} starts`}
            hint="Only the final answer comes over, never the talk. One over 2,000 characters waits for you."
            checked={always}
            onChange={(event) => setAlways(event.target.checked)}
            disabled={busy}
          />
        ) : null}
        <p className="tk-note">
          Only this text goes over.{" "}
          {byBot
            ? `${bot} waits for it and answers once.`
            : `Nothing runs now. ${bot} reads it with your next message in the main chat.`}
        </p>
        <SheetStub
          error={error}
          out={<Button variant="ghost" onClick={() => change(false)} disabled={busy}>Go back</Button>}
        >
          <Button type="submit" form={id} variant="primary" disabled={busy || over > 0}>
            {busy ? "Bringing over…" : "Bring over"}
          </Button>
        </SheetStub>
      </form>
    </Sheet>
  );
}
