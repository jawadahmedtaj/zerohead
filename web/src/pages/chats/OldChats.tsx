import { useId, useRef, useState, type FormEvent } from "react";
import { newChatKey } from "../../api/botChats";
import { useStandaloneChats } from "../../api/hooks";
import type { CompanyId, StandaloneChatId, StandaloneChatSummary } from "../../api/types";
import { dayWords } from "../../components/bots/chatWords";
import { Sheet, SheetStub } from "../../components/Sheet";
import { Button, Field, Input } from "../../components/ui";
import { formatErrorMessage } from "../../lib/errors";

/** More than these are found with the search. */
const SHOWN = 50;

/** The old chats a bot of this company may be shown, newest first: its own and the independent ones. */
export function oldChats(chats: readonly StandaloneChatSummary[], companyId: CompanyId, search: string): StandaloneChatSummary[] {
  const words = search.toLowerCase().split(/\s+/).filter(Boolean);
  return chats
    .filter((chat) => chat.company_id === null || chat.company_id === companyId)
    .filter((chat) => {
      const text = `${chat.title} ${chat.last_preview ?? ""}`.toLowerCase();
      return words.every((word) => text.includes(word));
    })
    .sort((a, b) => b.last_message_at - a.last_message_at);
}

/** Chooses the old chat a new thread starts from. Nothing of it goes anywhere before Start thread. */
export function OldChatSheet({ companyId, bot, now, onStart, onClose }: {
  companyId: CompanyId;
  bot: string;
  now: number;
  /** The same key again never makes a second thread. */
  onStart: (chat: StandaloneChatId, key: string) => Promise<unknown>;
  onClose: () => void;
}) {
  const id = useId();
  const query = useStandaloneChats(true);
  const [search, setSearch] = useState("");
  const [chosen, setChosen] = useState<StandaloneChatSummary | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const keys = useRef(new Map<string, string>());
  const going = useRef(false);
  const all = oldChats(query.data ?? [], companyId, "");
  const found = oldChats(query.data ?? [], companyId, search);
  const shown = found.slice(0, SHOWN);

  async function start(event: FormEvent) {
    event.preventDefault();
    if (!chosen || going.current) return;
    going.current = true;
    setBusy(true);
    setError(null);
    const key = keys.current.get(chosen.id) ?? newChatKey();
    keys.current.set(chosen.id, key);
    try {
      await onStart(chosen.id, key);
    } catch (problem) {
      setError(formatErrorMessage(problem, "The thread could not be started."));
    } finally {
      going.current = false;
      setBusy(false);
    }
  }

  return (
    <Sheet open busy={busy} size="lg" onOpenChange={(open) => !open && onClose()} title="New thread from an old chat">
      <form id={id} onSubmit={(event) => void start(event)} noValidate>
        <p className="tk-say">{bot} starts with a short summary of the chat you choose. The old chat stays as it is.</p>
        {query.isError ? (
          <p className="tk-note" role="alert">
            Your old chats could not be loaded.{" "}
            <button type="button" className="tk-link" onClick={() => void query.refetch()}>Try again</button>
          </p>
        ) : !query.data ? (
          <p className="tk-note" role="status">Loading your old chats…</p>
        ) : all.length === 0 ? (
          <p className="tk-note">There is no old chat to start from.</p>
        ) : (
          <>
            <Field label="Search" htmlFor={`${id}-search`}>
              <Input id={`${id}-search`} type="search" autoFocus autoComplete="off" value={search} onChange={(event) => setSearch(event.target.value)} disabled={busy} />
            </Field>
            <fieldset className="chats-old" disabled={busy}>
              <legend className="sr-only">Old chats</legend>
              {shown.map((chat) => (
                <label key={chat.id}>
                  <input type="radio" name={`${id}-chat`} checked={chosen?.id === chat.id} onChange={() => setChosen(chat)} />
                  <span>
                    <b dir="auto">{chat.title}</b>
                    <small>
                      {[chat.company_id === null ? "Independent" : null, dayWords(chat.last_message_at, now), chat.archived_at !== null ? "Archived" : null].filter(Boolean).join(" · ")}
                    </small>
                  </span>
                </label>
              ))}
            </fieldset>
            <p className="tk-note" role="status">
              {found.length === 0 ? "No old chat has these words." : found.length > SHOWN ? `These are the newest ${SHOWN}. Search for an older one.` : ""}
            </p>
          </>
        )}
        <SheetStub error={error} out={<Button variant="ghost" onClick={onClose} disabled={busy}>Cancel</Button>}>
          <Button type="submit" form={id} variant="primary" disabled={busy || !chosen}>{busy ? "Starting…" : "Start thread"}</Button>
        </SheetStub>
        {chosen?.company_id === null ? (
          <p className="tk-say" role="status">
            “<bdi>{chosen.title}</bdi>” belongs to no company. Its words will be shown to {bot}.
          </p>
        ) : null}
      </form>
    </Sheet>
  );
}
