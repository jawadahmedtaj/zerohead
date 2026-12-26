import { useId, useRef, useState, type FormEvent } from "react";
import type { BotLook, BotVoice } from "../../api/types";
import { formatErrorMessage } from "../../lib/errors";
import { Sheet, SheetStub } from "../Sheet";
import { Button, Field, Textarea } from "../ui";
import { LengthRow, LookFields, sampleOf, TONE_MOOD, ToneRow } from "./CharacterFields";

/** As long as the computer takes it. */
const WORDS = 1000;

/** How a bot looks and how it talks to the owner. Mounted only while it is open. */
export function CharacterSheet({ bot, look, voice, onSave, onClose }: {
  bot: string;
  look: BotLook;
  voice?: BotVoice;
  onSave: (change: { look: BotLook; voice: BotVoice }) => Promise<unknown>;
  onClose: () => void;
}) {
  const id = useId();
  const [newLook, setLook] = useState(look);
  const [said, setVoice] = useState<BotVoice>(voice ?? { words: "" });
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const sending = useRef(false);
  const sample = sampleOf(said);

  async function save(event: FormEvent) {
    event.preventDefault();
    if (sending.current) return;
    if ([...said.words].length > WORDS) return setError(`Use at most ${WORDS} characters for your own words.`);
    sending.current = true;
    setBusy(true);
    setError(null);
    try {
      await onSave({ look: newLook, voice: { ...said, words: said.words.trim() } });
      onClose();
    } catch (err) {
      setError(formatErrorMessage(err, "It could not be saved."));
      setBusy(false);
      sending.current = false;
    }
  }

  return (
    <Sheet open busy={busy} onOpenChange={(open) => !open && onClose()} title={`Look and voice of ${bot}`}>
      <form id={id} onSubmit={save} noValidate>
        <LookFields look={newLook} onChange={setLook} mood={said.tone ? TONE_MOOD[said.tone] : "idle"} disabled={busy} />
        <ToneRow tone={said.tone} onChange={(tone) => setVoice({ ...said, tone })} disabled={busy} />
        <LengthRow length={said.length} onChange={(length) => setVoice({ ...said, length })} disabled={busy} />
        <Field label="In your own words" htmlFor={`${id}-words`}>
          <Textarea
            id={`${id}-words`}
            rows={2}
            dir="auto"
            placeholder="Call me boss. Say so when you are not sure."
            value={said.words}
            onChange={(event) => setVoice({ ...said, words: event.target.value })}
            disabled={busy}
          />
        </Field>
        {sample ? (
          <p className="tk-note" aria-live="polite">For example: “{sample}”</p>
        ) : null}
        <p className="tk-note">{bot} talks like this from its next answer. It changes nothing about what it may do.</p>
        <SheetStub error={error} out={<Button variant="ghost" onClick={onClose} disabled={busy}>Cancel</Button>}>
          <Button type="submit" form={id} variant="primary" disabled={busy}>{busy ? "Saving…" : "Save"}</Button>
        </SheetStub>
      </form>
    </Sheet>
  );
}
