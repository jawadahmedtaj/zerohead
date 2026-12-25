import { ArrowLeft, Trash2 } from "lucide-react";
import { useLayoutEffect, useRef, useState } from "react";
import { Link, Navigate, useNavigate, useParams } from "react-router";
import { newChatKey, useBotChats, useCreateThread } from "../api/botChats";
import {
  useCompanies, useDeleteStandaloneChat, useStandaloneChat, useStandaloneChatAttachments,
  useStandaloneChats, useStandaloneChatUiBlocks,
} from "../api/hooks";
import { useApi } from "../api/provider";
import type { Company, StandaloneChatMessage, StandaloneChatSummary } from "../api/types";
import { AttachmentGallery } from "../components/attachments/AttachmentGallery";
import { ConfirmSheet } from "../components/ConfirmSheet";
import { Message } from "../components/conversation/Message";
import { replyMeta } from "../components/conversation/replyMeta";
import { OlderMessages, Transcript } from "../components/conversation/Transcript";
import { Sheet, SheetStub } from "../components/Sheet";
import { PickRow } from "../components/ticket";
import { Button, ErrorState, LoadingState } from "../components/ui";
import { UiBlockStream } from "../components/ui-blocks";
import { agoWords } from "../lib/agentsState";
import { chatPath } from "../lib/botChats/address";
import { formatErrorMessage } from "../lib/errors";
import { useNow } from "../lib/useNow";
import "../styles/chat.css";

export default function OldChatsPage() {
  const { chatId } = useParams();
  const list = useStandaloneChats(true);
  const [search, setSearch] = useState("");
  const now = useNow(true, 30_000);
  if (!list.data) {
    return list.isError
      ? <ErrorState message="Could not load old chats." onRetry={() => void list.refetch()} />
      : <LoadingState label="Loading old chats…" />;
  }
  if (!list.data.length) return <Navigate to="/chats" replace />;
  const query = search.trim().toLowerCase();
  const matches = list.data.filter((chat) =>
    [chat.title, chat.last_preview, chat.company_name].some((text) => text?.toLowerCase().includes(query)),
  );
  const current = list.data.find((chat) => chat.id === chatId);
  if (chatId && !current) return <Navigate to="/chat" replace />;
  return (
    <div className="chat-page flex h-full min-h-0" data-pane={current ? "chat" : "list"}>
      <aside aria-label="Old chats"
        className={`${current ? "hidden md:flex" : "flex"} min-h-0 w-full shrink-0 flex-col border-r border-[var(--line)] bg-[var(--side)] md:w-72`}>
        <div className="space-y-2 p-4">
          <div className="flex items-center justify-between">
            <h1 className="text-lg font-semibold">Old chats</h1>
            <Link className="btn btn-plain" to="/chats">Open Chats</Link>
          </div>
          <p className="text-sm text-[var(--text-secondary)]">
            These are your chats from before bots had their own. You can read them, delete them, or go on with a bot.
          </p>
          <input type="search" aria-label="Search old chats" placeholder="Search old chats"
            className="min-h-11 w-full rounded-[var(--rounded-control)] border border-[var(--field-line)] bg-[var(--page)] px-3 md:min-h-9"
            value={search} onChange={(event) => setSearch(event.target.value)} />
        </div>
        <div className="min-h-0 flex-1 overflow-y-auto px-2 pb-2" data-testid="chat-list">
          {matches.length === 0 && <p className="p-2 text-sm" role="status">No matching chats.</p>}
          {matches.map((chat) => (
            <Link key={chat.id} to={`/chat/${encodeURIComponent(chat.id)}`}
              aria-current={current === chat ? "page" : undefined}
              className="block space-y-1 rounded-[var(--rounded-control)] p-2 hover:bg-[var(--hover)] aria-[current=page]:bg-[var(--current)]">
              <p className="truncate text-sm font-semibold" dir="auto">{chat.title}</p>
              <p className="truncate text-xs text-[var(--text-secondary)]" dir="auto">{chat.last_preview || "Empty chat"}</p>
              <p className="truncate text-xs text-[var(--text-muted)]">
                {chat.archived_at != null && "Archived · "}{chat.company_name ?? "Independent"} · {agoWords(chat.last_message_at, now)}
              </p>
            </Link>
          ))}
        </div>
      </aside>
      {current ? <OldChat key={current.id} chat={current} now={now} /> : (
        <p className="m-auto hidden text-sm text-[var(--text-muted)] md:block">Choose a chat to read.</p>
      )}
    </div>
  );
}

function OldChat({ chat, now }: { chat: StandaloneChatSummary; now: number }) {
  const { client, activeCompanyId } = useApi();
  const companies = useCompanies().data;
  const company = companies?.find((c) => c.id === (chat.company_id ?? activeCompanyId));
  const latest = useStandaloneChat(chat.id);
  const files = useStandaloneChatAttachments(chat.id);
  const cards = useStandaloneChatUiBlocks(chat.id);
  const remove = useDeleteStandaloneChat();
  const [dialog, setDialog] = useState<"delete" | "continue" | null>(null);
  const [earlier, setEarlier] = useState<StandaloneChatMessage[]>([]);
  const [more, setMore] = useState<boolean>();
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState("");
  const pane = useRef<HTMLDivElement>(null);
  const before = useRef<number | null>(null);
  const messages = [...earlier, ...(latest.data?.messages ?? [])];

  // Start at the newest words. Prepending another page leaves the first visible line in place.
  const loaded = Boolean(latest.data);
  useLayoutEffect(() => {
    const el = pane.current;
    if (!loaded || !el) return;
    el.scrollTop = el.scrollHeight - (before.current ?? 0);
  }, [loaded, earlier]);

  async function loadEarlier() {
    const first = messages[0];
    if (!first || loading) return;
    setLoading(true);
    setError("");
    try {
      const page = await client.rpc("standalone_chat.get", {
        chat_id: chat.id, before_message_id: first.id, limit: 100,
      });
      const el = pane.current;
      if (el) before.current = el.scrollHeight - el.scrollTop;
      setEarlier([...page.messages, ...earlier]);
      setMore(page.has_more);
    } catch (err) {
      setError(formatErrorMessage(err, "Could not load earlier messages."));
    } finally {
      setLoading(false);
    }
  }

  return (
    <section className="flex min-w-0 flex-1 flex-col" aria-label="Conversation">
      <header className="flex flex-wrap items-center gap-2 border-b border-[var(--line)] p-3">
        <div className="flex min-w-0 grow basis-full items-center gap-2 md:basis-28">
          <Link to="/chat" className="btn btn-plain md:hidden" aria-label="Back to old chats">
            <ArrowLeft className="icon" aria-hidden="true" />
          </Link>
          <h2 className="min-w-0 truncate font-semibold" dir="auto">{chat.title}</h2>
        </div>
        <Button variant="secondary" onClick={() => setDialog("delete")}>
          <Trash2 className="icon" aria-hidden="true" />Delete chat
        </Button>
        <Button variant="primary" onClick={() => setDialog("continue")}>Continue with a bot</Button>
      </header>
      <Transcript ref={pane} className="p-4" data-testid="chat-messages">
        {latest.isError ? <ErrorState message="Could not load this chat." onRetry={() => void latest.refetch()} />
          : !loaded ? <LoadingState label="Loading messages…" />
          : !messages.length && <p>No messages in this chat.</p>}
        {(files.isError || cards.isError) && <p role="alert">Some cards or attachments could not be loaded.</p>}
        {error && <p role="alert">{error}</p>}
        {(more ?? latest.data?.has_more) && <OlderMessages loading={loading} onLoad={() => void loadEarlier()} />}
        {messages.map((message) => {
          const owner = message.role === "user";
          const blocks = cards.data?.filter((block) => block.turn_id === message.id);
          const attachments = files.data?.filter((file) => file.message_id === message.id);
          const meta = owner ? agoWords(message.created_at, now) : replyMeta(message);
          return (
            <Message key={message.id} from={owner ? "owner" : "reply"} text={message.content}
              invocation={message.invocation}
              className={owner
                ? "chat-owner ml-auto w-fit max-w-[85%] rounded-[var(--rounded-card)] bg-[var(--raised)] px-3.5 py-2.5"
                : "space-y-1.5"}
              textClassName={owner ? "whitespace-pre-wrap text-sm [overflow-wrap:anywhere]" : "text-sm leading-relaxed"}
              cards={blocks?.length ? <UiBlockStream blocks={blocks} scope={{ kind: "old_chat" }} now={now} /> : null}
              files={attachments?.length ? <AttachmentGallery attachments={attachments} scope={{ chatId: chat.id }} /> : null}>
              {meta && <p className="mt-1 text-xs">{meta}</p>}
              {(message.status === "cancelled" || message.status === "failed") && (
                <p className="text-xs">{message.error || (message.status === "failed" ? "Reply failed." : "Stopped.")}</p>
              )}
            </Message>
          );
        })}
      </Transcript>
      <ConfirmSheet open={dialog === "delete"} title="Delete this chat?" calm action="Delete chat"
        body={`This permanently deletes “${chat.title}” and its files.`}
        onClose={() => setDialog(null)}
        onConfirm={async () => {
          // The list also changes on deletion in another window. It owns the redirect in both cases.
          await remove.mutateAsync({ chat_id: chat.id });
        }} />
      {dialog === "continue" && <ContinueChat key={company?.id} chat={chat} company={company} close={() => setDialog(null)} />}
    </section>
  );
}

function ContinueChat({ chat, company, close }: { chat: StandaloneChatSummary; company?: Company; close: () => void }) {
  const { setActiveCompanyId, connection } = useApi();
  const navigate = useNavigate();
  const list = useBotChats(company?.id ?? null);
  const bots = list.data?.bots.filter((bot) => !bot.closed) ?? [];
  const [choice, setChoice] = useState("");
  const chosen = bots.find((bot) => bot.agent_id === choice);
  const create = useCreateThread();
  const keys = useRef(new Map<string, string>());

  function start() {
    if (!company || !chosen || create.isPending) return;
    // Reuse the key after a lost answer. Never copy the transcript into a message.
    const agentId = chosen.agent_id;
    const key = keys.current.get(agentId) ?? newChatKey();
    keys.current.set(agentId, key);
    create.mutate({
      company_id: company.id, agent_id: agentId, key, from: { at: "old_chat", chat_id: chat.id },
    }, {
      onSuccess: ({ chat: thread }) => {
        setActiveCompanyId(company.id);
        void navigate(chatPath({ agentId, taskId: thread.task_id }), { state: { focusBox: true } });
      },
    });
  }

  return (
    <Sheet open title="Continue with a bot" description={chat.title} onOpenChange={close} busy={create.isPending}>
      {!company ? <p className="tk-say">Create a company and a bot in Chats first.</p>
        : list.isError || list.data?.ready === false
          ? <ErrorState message="Could not load bots." onRetry={() => void list.refetch()} />
          : !list.data ? <LoadingState label="Loading bots…" />
          : !bots.length ? <p className="tk-say">There are no bots you can chat with in {company.name}.</p>
          : <>
            <PickRow label={`Bot in ${company.name}`} value={choice} disabled={create.isPending}
              onChange={(event) => { setChoice(event.target.value); create.reset(); }}>
              <option value="">Choose a bot</option>
              {bots.map((bot) => <option key={bot.agent_id} value={bot.agent_id}>{bot.name}</option>)}
            </PickRow>
            <p className="tk-say">
              {!chat.company_id && "This chat was independent. "}
              {chosen?.name ?? "The bot"} will see a summary of this chat in a new thread.
              Nothing runs until you send a message.
            </p>
          </>}
      <SheetStub error={create.isError ? formatErrorMessage(create.error, "Could not start the thread.") : null}
        out={<Button variant="ghost" disabled={create.isPending} onClick={close}>Go back</Button>}>
        {!company || (list.data?.ready && !bots.length)
          ? <Link className="btn btn-main" to="/chats" onClick={() => company && setActiveCompanyId(company.id)}>Open Chats</Link>
          : <Button variant="primary" disabled={!chosen || create.isPending || connection.state !== "connected"} onClick={start}>Start thread</Button>}
      </SheetStub>
    </Sheet>
  );
}
