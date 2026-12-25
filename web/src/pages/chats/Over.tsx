import { ArrowLeft } from "lucide-react";
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useArchivedThreads, useBotResults, useDeleteThread, useRestoreThread } from "../../api/botChats";
import type { BotResultItem, BotThread, CompanyId } from "../../api/types";
import { whenWords } from "../../components/bots/botList";
import { GoTo as GoLink } from "../../components/bots/GoTo";
import { Results, type ResultRow } from "../../components/bots/Results";
import { ConfirmSheet } from "../../components/ConfirmSheet";
import { chatPath } from "../../lib/botChats/address";
import type { WireBot } from "../../lib/botChats/rows";
import { formatErrorMessage } from "../../lib/errors";
import { linkTo, type GoTo } from "./places";
import { loadable, resultPlace } from "./Panel";

/* What takes the place of a chat for a moment. The chat stays under it, with its draft and place. */

export interface OverProps {
  companyId: CompanyId;
  bot: WireBot;
  now: number;
  search?: string;
  go: GoTo;
  onBack: () => void;
}

/** The frame of a list over the chat. It takes the focus, because the chat under it can't have it. */
function Over({ onBack, children }: { onBack: () => void; children: ReactNode }) {
  const root = useRef<HTMLDivElement>(null);
  useEffect(() => root.current?.focus({ preventScroll: true }), []);
  return (
    <div ref={root} className="chats-over" tabIndex={-1}>
      <div className="chats-over-top">
        <button type="button" className="btn btn-plain" onClick={onBack}>
          <ArrowLeft className="icon" aria-hidden="true" />
          Back to the chat
        </button>
      </div>
      {children}
    </div>
  );
}

const NOTES: Record<BotResultItem["kind"], string> = { file: "File", work: "Finished", star: "Starred" };

export function ResultsOver({ companyId, bot, now, search, go, onBack }: OverProps) {
  const query = useBotResults(companyId, bot.agent_id);
  const rows = useMemo(
    () =>
      loadable(query, (data) =>
        data.pages
          .flatMap((page) => page.items)
          .map((item, i): ResultRow => ({
            id: `${item.kind}-${item.task_id}-${item.seq ?? i}-${item.at}`,
            kind: item.kind,
            title: item.title,
            note: item.thread ? `In the thread ${item.thread}` : NOTES[item.kind],
            at: item.at,
            ...(item.kind === "work" && item.task ? { open: linkTo(go, `/tasks/${item.task.id}`) } : {}),
            back: linkTo(go, resultPlace(item, bot.agent_id, bot.task_id, search)),
          })),
      ),
    [bot.agent_id, bot.task_id, go, query, search],
  );
  return (
    <Over onBack={onBack}>
      <Results
        bot={bot.name}
        rows={rows}
        now={now}
        onRetry={() => void query.refetch()}
        more={
          query.hasNextPage
            ? { loading: query.isFetchingNextPage, failed: query.isFetchNextPageError, onLoad: () => void query.fetchNextPage() }
            : undefined
        }
      />
    </Over>
  );
}

export function ArchivedOver({ companyId, bot, now, search, go, onBack }: OverProps) {
  const query = useArchivedThreads(companyId, bot.agent_id);
  const restore = useRestoreThread();
  const remove = useDeleteThread();
  const [deleting, setDeleting] = useState<BotThread | null>(null);
  const [trouble, setTrouble] = useState<string | null>(null);
  const threads = query.data;
  const to = (thread: BotThread) => chatPath({ agentId: bot.agent_id, taskId: thread.task_id, search });
  return (
    <Over onBack={onBack}>
      <section className="chat-results" aria-labelledby="chats-archived">
        <h1 id="chats-archived">Archived threads of {bot.name}</h1>
        {trouble ? <p className="chat-problem" role="alert">{trouble}</p> : null}
        {!threads ? (
          query.isError ? (
            <div className="chat-wait" role="alert">
              <p>The archived threads could not be loaded.</p>
              <button type="button" className="btn" onClick={() => void query.refetch()}>Try again</button>
            </div>
          ) : (
            <p className="chat-small" role="status">Loading…</p>
          )
        ) : threads.length === 0 ? (
          <p className="chat-small">None. A thread is archived in its own menu.</p>
        ) : (
          <ul>
            {threads.map((thread) => (
              <li key={thread.task_id}>
                <GoLink go={linkTo(go, to(thread))} className="chat-result">
                  <span>
                    <span dir="auto">{thread.title}</span>
                    <small>{whenWords(thread.last_at, now)}</small>
                  </span>
                </GoLink>
                {bot.closed ? null : (
                  <button
                    type="button"
                    className="btn btn-plain"
                    aria-label={`Restore ${thread.title}`}
                    onClick={() => {
                      setTrouble(null);
                      restore
                        .mutateAsync({ company_id: companyId, task_id: thread.task_id })
                        .then(() => go(to(thread)))
                        .catch((error: unknown) => setTrouble(formatErrorMessage(error, "The thread could not be restored.")));
                    }}
                  >
                    Restore
                  </button>
                )}
                <button type="button" className="btn btn-plain" aria-label={`Delete ${thread.title}`} onClick={() => setDeleting(thread)}>
                  Delete
                </button>
              </li>
            ))}
          </ul>
        )}
      </section>
      <ConfirmSheet
        open={deleting !== null}
        title={`Delete “${deleting?.title ?? ""}”?`}
        body="What was said in it and its notes are gone for good. Tasks, files and what it cost stay."
        action="Delete thread"
        calm
        onClose={() => setDeleting(null)}
        onConfirm={async () => {
          await remove.mutateAsync({ company_id: companyId, task_id: deleting!.task_id });
          setDeleting(null);
        }}
      />
    </Over>
  );
}
