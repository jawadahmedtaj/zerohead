import { useCallback, useEffect, useState } from "react";
import { useInfiniteQuery, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import type { QueryClient } from "@tanstack/react-query";
import { botsAreFresh, queryKeys, staleBotsOf } from "./events";
import { useApi } from "./provider";
import { hasBotChats, hasChatWork, hasChatParity } from "./serverInfo";
import type {
  AgentId,
  BotChatsBringParams,
  BotChatsClearParams,
  BotChatsMakeTaskParams,
  BotChatsOptionsParams,
  OperatorPromoteParams,
  RunId,
  BotChatsContinueAsWorkParams,
  BotChatsCreateThreadParams,
  BotChatsListResult,
  BotChatsOpenResult,
  BotChatsResultsResult,
  BotChatsRetryWorkParams,
  BotChatsSearchResult,
  BotChatsSendParams,
  BotChatsSetModelParams,
  BotChatsSettingsParams,
  BotChatsWorkParams,
  BotConversation,
  BotEntriesPage,
  BotEntry,
  BotThread,
  CompanyId,
  StartChange,
  TaskId,
} from "./types";

/**
 * `bot_chats.*` (`plan/51` §4, API level 73): the list of bots, one conversation in pages, and
 * what the owner does there. `events.ts` marks what changed. The list then asks for that bot and a
 * chat for its newest entries, and both keep the rest as it is. A reconnect asks once for what is
 * shown.
 */

type Client = ReturnType<typeof useApi>["client"];

const PAGE = 50;

function useSupported(): boolean {
  const { connection } = useApi();
  return connection.state === "connected" && hasBotChats(connection.server);
}

/** The order of the list: the lead, the pinned ones, then the newest. As the computer sorts it. */
function inOrder(bots: BotChatsListResult["bots"]): BotChatsListResult["bots"] {
  return [...bots].sort(
    (a, b) =>
      Number(b.lead) - Number(a.lead) ||
      Number(b.pinned) - Number(a.pinned) ||
      (b.last_at ?? 0) - (a.last_at ?? 0) ||
      a.name.localeCompare(b.name),
  );
}

async function readList(client: Client, queryClient: QueryClient, companyId: CompanyId, signal: AbortSignal): Promise<BotChatsListResult> {
  const key = queryKeys.botChats(companyId);
  let list = queryClient.getQueryData<BotChatsListResult>(key);
  let whole = false;
  for (;;) {
    const stale = staleBotsOf(queryClient, companyId);
    const part = !whole && list?.ready && stale.length > 0;
    const answer = await client.rpc("bot_chats.list", { company_id: companyId, ...(part ? { agent_ids: stale } : {}) });
    // The next change cut this one short. Its request asks for these bots too.
    if (signal.aborted) return answer;
    const now = queryClient.getQueryData<BotChatsListResult>(key) ?? list;
    if (!part || !now) list = answer;
    else if (answer.revision < now.revision) {
      // It was overtaken and says less than what is there. The whole list is taken as it is, so a
      // computer whose numbers went back is not asked without end.
      whole = true;
      continue;
    } else {
      const others = now.bots.filter((bot) => !stale.includes(bot.agent_id));
      const lead = answer.bots.some((bot) => bot.lead);
      list = {
        ...answer,
        bots: inOrder([...others.map((bot) => (lead && bot.lead ? { ...bot, lead: false } : bot)), ...answer.bots]),
      };
    }
    botsAreFresh(queryClient, companyId, stale);
    // A change during the first load does not cut it short, so it is read here.
    if (part || staleBotsOf(queryClient, companyId).length === 0) return list;
  }
}

/** Every bot with its threads, its state and its settings. `ready: false`: chats are not prepared. */
export function useBotChats(companyId: CompanyId | null, enabled = true) {
  const { client } = useApi();
  const queryClient = useQueryClient();
  const supported = useSupported();
  return useQuery<BotChatsListResult>({
    queryKey: queryKeys.botChats(companyId ?? ""),
    queryFn: ({ signal }) => readList(client, queryClient, companyId!, signal),
    enabled: enabled && supported && Boolean(companyId),
  });
}

const same = (a: BotEntry, b: BotEntry) => JSON.stringify(a) === JSON.stringify(b);

/** The entries of both, in order. One that did not change stays the same object. */
export function mergeEntries(known: readonly BotEntry[], page: readonly BotEntry[]): BotEntry[] {
  const bySeq = new Map(known.map((entry) => [entry.seq, entry]));
  for (const entry of page) {
    const old = bySeq.get(entry.seq);
    if (!old || !same(old, entry)) bySeq.set(entry.seq, entry);
  }
  return [...bySeq.values()].sort((a, b) => a.seq - b.seq);
}

/** Puts one page next to what is there. They touch, or `page` replaces it. */
export function joinPages(known: BotEntriesPage | undefined, page: BotEntriesPage): BotEntriesPage {
  const first = page.entries[0];
  const last = page.entries.at(-1);
  const from = known?.entries[0];
  const to = known?.entries.at(-1);
  if (!known || !from || !to || !first || !last || (!page.has_before && first.kind === "reset") || first.seq > to.seq + 1 || last.seq < from.seq - 1) return page;
  const newer = page.revision >= known.revision ? page : known;
  return {
    chat: newer.chat,
    revision: newer.revision,
    entries: mergeEntries(known.entries, page.entries),
    has_before: first.seq <= from.seq ? page.has_before : known.has_before,
    has_after: last.seq >= to.seq ? page.has_after : known.has_after,
  };
}

/** The newest entries, joined with what is there. A chat that is read further back stays there. */
async function readNewest(client: Client, queryClient: QueryClient, companyId: CompanyId, taskId: TaskId) {
  const params = { company_id: companyId, task_id: taskId };
  const key = queryKeys.botChat(companyId, taskId);
  let page = await client.rpc("bot_chats.entries", { ...params, limit: PAGE });
  const known = queryClient.getQueryData<BotEntriesPage>(key);
  const to = known?.entries.at(-1);
  if (!known || !to || (!page.has_before && page.entries[0]?.kind === "reset")) return page;
  if (known.has_after) {
    const overlap = page.entries.filter((entry) => entry.seq <= to.seq);
    return { ...known, chat: page.chat, revision: page.revision, entries: mergeEntries(known.entries, overlap) };
  }
  // Many entries at once, as after a long time away: the ones between are asked for too.
  for (let first = page.entries[0]; first && first.seq > to.seq + 1; first = page.entries[0]) {
    const before = await client.rpc("bot_chats.entries", { ...params, before_seq: first.seq, limit: 4 * PAGE });
    if (before.entries.length === 0) break;
    page = joinPages(page, { ...before, chat: page.chat, revision: page.revision });
  }
  return joinPages(queryClient.getQueryData<BotEntriesPage>(key), page);
}

/**
 * One conversation: the newest entries, and older or newer ones on request. What the bot writes
 * now comes with `useRunLog(chat.reply.id)`, and is an entry when the run has ended.
 */
export function useBotChat(companyId: CompanyId | null, taskId: TaskId | null, enabled = true) {
  const { client } = useApi();
  const queryClient = useQueryClient();
  const supported = useSupported();
  const query = useQuery<BotEntriesPage>({
    queryKey: queryKeys.botChat(companyId ?? "", taskId ?? ""),
    queryFn: () => readNewest(client, queryClient, companyId!, taskId!),
    enabled: enabled && supported && Boolean(companyId) && Boolean(taskId),
    // Entries keep their identity by `seq`, which the default sharing by position would lose.
    structuralSharing: false,
  });

  const load = useCallback(
    async (place: { before_seq: number } | { after_seq: number } | { around_seq: number } | null) => {
      if (!companyId || !taskId) return;
      const key = queryKeys.botChat(companyId, taskId);
      const page = await client.rpc("bot_chats.entries", {
        company_id: companyId,
        task_id: taskId,
        limit: PAGE,
        ...place,
      });
      queryClient.setQueryData<BotEntriesPage>(key, (known) => joinPages(known, page));
    },
    [client, companyId, queryClient, taskId],
  );
  const loadOlder = useCallback(async () => {
    const first = queryClient.getQueryData<BotEntriesPage>(queryKeys.botChat(companyId ?? "", taskId ?? ""))?.entries[0];
    if (first) await load({ before_seq: first.seq });
  }, [companyId, load, queryClient, taskId]);
  const loadNewer = useCallback(async () => {
    const last = queryClient
      .getQueryData<BotEntriesPage>(queryKeys.botChat(companyId ?? "", taskId ?? ""))
      ?.entries.at(-1);
    if (last) await load({ after_seq: last.seq });
  }, [companyId, load, queryClient, taskId]);
  /** The entries around one, in place of the others when they do not touch. */
  const showAround = useCallback((seq: number) => load({ around_seq: seq }), [load]);
  const showNewest = useCallback(() => load(null), [load]);
  return { ...query, loadOlder, loadNewer, showAround, showNewest };
}

/** All the words of an entry whose `more` is set. */
export function useEntryText() {
  const { client } = useApi();
  return useMutation({
    mutationFn: async (params: { company_id: CompanyId; task_id: TaskId; seq: number }) => {
      let text = "";
      let offset: number | undefined;
      do {
        const part = await client.rpc("bot_chats.content", { ...params, ...(offset ? { offset } : {}) });
        text += part.text;
        offset = part.next_offset;
      } while (offset !== undefined);
      return text;
    },
  });
}

export function useArchivedThreads(companyId: CompanyId | null, agentId: AgentId | null, enabled = true) {
  const { client } = useApi();
  const supported = useSupported();
  return useQuery<BotThread[]>({
    queryKey: queryKeys.botArchived(companyId ?? "", agentId ?? ""),
    queryFn: async () =>
      (await client.rpc("bot_chats.archived_threads", { company_id: companyId!, agent_id: agentId! })).threads,
    enabled: enabled && supported && Boolean(companyId) && Boolean(agentId),
  });
}

/** Files, finished work and starred messages of a bot, newest first. */
export function useBotResults(companyId: CompanyId | null, agentId: AgentId | null, enabled = true) {
  const { client } = useApi();
  const supported = useSupported();
  return useInfiniteQuery<BotChatsResultsResult>({
    queryKey: queryKeys.botResults(companyId ?? "", agentId ?? ""),
    initialPageParam: undefined as string | undefined,
    queryFn: ({ pageParam }) =>
      client.rpc("bot_chats.results", {
        company_id: companyId!,
        agent_id: agentId!,
        ...(typeof pageParam === "string" ? { cursor: pageParam } : {}),
      }),
    getNextPageParam: (last) => last.next,
    enabled: enabled && supported && Boolean(companyId) && Boolean(agentId),
  });
}

/** Messages in every chat and thread, archived ones too. The names of bots are in the list already. */
export function useBotSearch(companyId: CompanyId | null, query: string, agentId?: AgentId | null) {
  const { client } = useApi();
  const supported = useSupported();
  const words = query.trim();
  return useInfiniteQuery<BotChatsSearchResult>({
    queryKey: queryKeys.botSearch(companyId ?? "", words, agentId),
    initialPageParam: undefined as string | undefined,
    queryFn: ({ pageParam }) =>
      client.rpc("bot_chats.search", {
        company_id: companyId!,
        query: words,
        ...(agentId ? { agent_id: agentId } : {}),
        ...(typeof pageParam === "string" ? { cursor: pageParam } : {}),
      }),
    getNextPageParam: (last) => last.next,
    enabled: supported && Boolean(companyId) && words !== "",
    // What was said a moment ago can be searched for again.
    staleTime: 0,
  });
}

/** A key for one press. The same key again never sends or makes a second one. */
export function newChatKey(): string {
  // A browser has `randomUUID` only on https and on this computer, not on a plain address in the
  // home network.
  if (typeof crypto.randomUUID === "function") return crypto.randomUUID();
  return Array.from(crypto.getRandomValues(new Uint8Array(16)), (byte) => byte.toString(16).padStart(2, "0")).join("");
}

function keepChat(queryClient: QueryClient, companyId: CompanyId, chat: BotConversation) {
  queryClient.setQueryData<BotEntriesPage>(queryKeys.botChat(companyId, chat.task_id), (page) =>
    page ? { ...page, chat } : page,
  );
}

/** Reloads what one conversation shows, when an answer was lost or something was refused. */
function reload(queryClient: QueryClient, companyId: CompanyId, taskId: TaskId) {
  void queryClient.invalidateQueries({ queryKey: queryKeys.botChat(companyId, taskId) });
}

/** The bot's main chat, made when there is none. It starts nothing. */
export function useOpenBotChat() {
  const { client } = useApi();
  return useMutation({
    mutationFn: (params: { company_id: CompanyId; agent_id: AgentId }): Promise<BotChatsOpenResult> =>
      client.rpc("bot_chats.open", params),
  });
}

/**
 * Sends one message or `/` command. Make `key` once for each press and use it again when the
 * answer was lost: then the message is not written twice.
 */
export function useSendToBot() {
  const { client } = useApi();
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (params: BotChatsSendParams) => client.rpc("bot_chats.send", params),
    onSuccess: ({ entry, chat }, { company_id }) => {
      queryClient.setQueryData<BotEntriesPage>(queryKeys.botChat(company_id, chat.task_id), (page) => {
        const last = page?.entries.at(-1);
        // Only next to what is there: a gap would hide what came between.
        if (!page || page.has_after || (last && entry.seq > last.seq + 1)) return page && { ...page, chat };
        return { ...page, chat, entries: mergeEntries(page.entries, [entry]) };
      });
      reload(queryClient, company_id, chat.task_id);
    },
    onError: (_error, params) => reload(queryClient, params.company_id, params.task_id),
  });
}

/** Marks everything up to `through_seq` as read. It never goes back. */
export function useReadBotChat() {
  const { client } = useApi();
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (params: { company_id: CompanyId; task_id: TaskId; through_seq: number }) =>
      client.rpc("bot_chats.read", params),
    onSuccess: ({ last_read_seq, unread }, { company_id, task_id }) => {
      const read = { last_read_seq, unread };
      queryClient.setQueryData<BotEntriesPage>(queryKeys.botChat(company_id, task_id), (page) =>
        page && page.chat.last_read_seq < last_read_seq ? { ...page, chat: { ...page.chat, ...read } } : page,
      );
      queryClient.setQueryData<BotChatsListResult>(queryKeys.botChats(company_id), (list) =>
        list && {
          ...list,
          bots: list.bots.map((bot) =>
            bot.task_id === task_id
              ? { ...bot, ...read }
              : bot.threads.some((thread) => thread.task_id === task_id)
                ? { ...bot, threads: bot.threads.map((t) => (t.task_id === task_id ? { ...t, ...read } : t)) }
                : bot,
          ),
        },
      );
    },
  });
}

export function useStarEntry() {
  const { client } = useApi();
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (params: { company_id: CompanyId; task_id: TaskId; seq: number; starred: boolean }) =>
      client.rpc("bot_chats.star", params),
    onSuccess: ({ starred }, { company_id, task_id, seq }) => {
      queryClient.setQueryData<BotEntriesPage>(queryKeys.botChat(company_id, task_id), (page) =>
        page && {
          ...page,
          entries: page.entries.map((entry) => (entry.seq === seq ? { ...entry, starred } : entry)),
        },
      );
      void queryClient.invalidateQueries({ queryKey: queryKeys.botResultsAll(company_id) });
    },
  });
}

/** Pinned, muted, lead, how threads return, and the limit of messages an hour. */
export function useBotSettings() {
  const { client } = useApi();
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (params: BotChatsSettingsParams) => client.rpc("bot_chats.settings", params),
    onSuccess: ({ bot }, { company_id }) => {
      queryClient.setQueryData<BotChatsListResult>(queryKeys.botChats(company_id), (list) =>
        list && {
          ...list,
          bots: inOrder(
            list.bots.map((known) =>
              known.agent_id === bot.agent_id ? bot : bot.lead && known.lead ? { ...known, lead: false } : known,
            ),
          ),
        },
      );
    },
  });
}

/** What every method about one conversation shares: its answer holds the conversation. */
function useChatCall<P extends { company_id: CompanyId }, R>(
  call: (client: Client, params: P) => Promise<R>,
  chatOf: (result: R) => BotConversation | null,
) {
  const { client } = useApi();
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (params: P) => call(client, params),
    onSuccess: (result, params) => {
      const chat = chatOf(result);
      if (!chat) return;
      keepChat(queryClient, params.company_id, chat);
      reload(queryClient, params.company_id, chat.task_id);
    },
  });
}

type Chat = { company_id: CompanyId; task_id: TaskId };

/** Stops the reply and everything this conversation started. */
export function useStopBotChat() {
  return useChatCall((client, params: Chat) => client.rpc("bot_chats.stop", params), (r) => r.chat);
}

/** Runs once more for the messages the last reply was for. `seq` is `chat.retry_seq`, or a thread's `last_seq`. */
export function useRetryReply() {
  return useChatCall(
    (client, params: Chat & { seq: number; key: string }) => client.rpc("bot_chats.retry", params),
    (r) => r.chat,
  );
}

/** Takes back a message no run has yet. The answer has its words for the message box. */
export function useTakeBack() {
  return useChatCall(
    (client, params: Chat & { seq: number }) => client.rpc("bot_chats.take_back", params),
    (r) => r.chat,
  );
}

/** The bot forgets the chat. The messages stay above a line. */
export function useStartFresh() {
  return useChatCall(
    (client, params: Chat & { generation: number; key: string }) => client.rpc("bot_chats.start_fresh", params),
    (r) => r.chat,
  );
}

/** A new, empty thread. Its starting point is fixed now, and nothing runs before the first message. */
export function useCreateThread() {
  return useChatCall(
    (client, params: BotChatsCreateThreadParams) => client.rpc("bot_chats.create_thread", params),
    (r) => r.chat,
  );
}

/** Changes what a thread starts from, turns it off, or goes back to it. */
export function useSetThreadStart() {
  return useChatCall(
    (client, params: Chat & { start: StartChange }) => client.rpc("bot_chats.set_start", params),
    (r) => r.chat,
  );
}

/** The model and thinking level of this conversation. Left out or null is the bot's own again. */
export function useSetChatModel() {
  return useChatCall(
    (client, params: BotChatsSetModelParams) => client.rpc("bot_chats.set_model", params),
    (r) => r.chat,
  );
}

/** Asks again for a summary that failed or was stopped. */
export function useAskSummary() {
  return useChatCall(
    (client, params: Chat & { summary_id: number }) => client.rpc("bot_chats.ask_summary", params),
    (r) => r.chat,
  );
}

export function useRenameThread() {
  return useChatCall(
    (client, params: Chat & { title: string }) => client.rpc("bot_chats.rename", params),
    (r) => r.chat,
  );
}

/**
 * Archives a thread. With `archived: false` in the answer something is still open and nothing
 * changed: ask the owner, then send `confirm`.
 */
export function useArchiveThread() {
  return useChatCall(
    (client, params: Chat & { confirm?: boolean }) => client.rpc("bot_chats.archive", params),
    (r) => r.chat,
  );
}

export function useRestoreThread() {
  return useChatCall((client, params: Chat) => client.rpc("bot_chats.restore", params), (r) => r.chat);
}

/** Deletes what was said in an archived thread. Tasks, files and costs stay. */
export function useDeleteThread() {
  const { client } = useApi();
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (params: Chat) => client.rpc("bot_chats.delete", params),
    onSuccess: (_result, { company_id, task_id }) => {
      queryClient.removeQueries({ queryKey: queryKeys.botChat(company_id, task_id) });
      void queryClient.invalidateQueries({ queryKey: queryKeys.botArchivedAll(company_id) });
    },
  });
}

/** Ends work a bot started, and everything that work started. */
export function useStopWork() {
  return useChatCall((client, params: BotChatsWorkParams) => client.rpc("bot_chats.stop_work", params), (r) => r.chat);
}

/** Runs failed or stopped work once more. Make `key` once for each press. */
export function useRetryWork() {
  return useChatCall(
    (client, params: BotChatsRetryWorkParams) => client.rpc("bot_chats.retry_work", params),
    (r) => r.chat,
  );
}

/** The bot stops waiting for this result. Nothing runs. */
export function useDismissResult() {
  return useChatCall(
    (client, params: BotChatsWorkParams) => client.rpc("bot_chats.dismiss_result", params),
    (r) => r.chat,
  );
}

/** A reply that reached its ten minutes goes on as a task, once. */
export function useContinueAsWork() {
  return useChatCall(
    (client, params: BotChatsContinueAsWorkParams) => client.rpc("bot_chats.continue_as_work", params),
    (r) => r.chat,
  );
}

/** The computer keeps it for a minute, so a hidden or closed app is soon forgotten. */
const LOOKING_MS = 25_000;

/**
 * Tells the computer that this conversation is on the screen, so the owner gets no notification
 * about work he can see. `looking` is false while something lies over it.
 */
export function useLooking(companyId: CompanyId, taskId: TaskId, looking: boolean) {
  const { client, connection } = useApi();
  const live = hasChatParity(connection.server);
  const can = connection.state === "connected" && hasChatWork(connection.server);
  useEffect(() => {
    if (!can || !looking) return;
    let told = false;
    const tell = (here: boolean) => {
      if (!here && !told) return;
      told = here;
      // Without an answer he gets a notification too many, and that is all.
      client.rpc("bot_chats.looking", { company_id: companyId, ...(here ? { task_id: taskId, ...(live ? { live } : {}) } : {}) }).catch(() => {});
    };
    const look = () => tell(document.visibilityState === "visible");
    look();
    const timer = setInterval(look, LOOKING_MS);
    document.addEventListener("visibilitychange", look);
    return () => {
      clearInterval(timer);
      document.removeEventListener("visibilitychange", look);
      tell(false);
    };
  }, [can, client, companyId, looking, taskId, live]);
}

/**
 * Writes a text of a thread into the main chat. Nothing runs, unless it is the result the bot
 * waits for (`result_id`): then it answers once.
 */
export function useBringOver() {
  const { client } = useApi();
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (params: BotChatsBringParams) => client.rpc("bot_chats.bring", params),
    onSuccess: ({ entry }, { company_id, task_id }) => {
      reload(queryClient, company_id, task_id);
      reload(queryClient, company_id, entry.task_id);
    },
  });
}

/** Change tool or Answer only here. Show a notice when model_cleared is true. */
export function useChatOptions() {
  return useChatCall(
    (client, params: BotChatsOptionsParams) => client.rpc("bot_chats.options", params),
    (r) => r.chat,
  );
}

/** Continue the operator discussion in a bot thread without starting a run. */
export function usePromoteToBot() {
  const { connection } = useApi();
  return useChatCall(
    async (client, params: Omit<OperatorPromoteParams, "with_bot">) => {
      if (!hasChatParity(connection.server)) throw new Error("Update zerohead to continue in Chats.");
      const result = await client.rpc("operator.promote", { ...params, with_bot: true });
      if (!("chat" in result)) throw new Error("This computer could not open a bot thread.");
      return result;
    },
    (result) => result.chat,
  );
}

export function useClearChat() {
  const { client } = useApi();
  const cache = useQueryClient();
  return useMutation({
    mutationFn: (params: BotChatsClearParams) => client.rpc("bot_chats.clear", params),
    onSuccess: (_, { company_id, task_id }) => {
      cache.setQueryData<BotEntriesPage>(queryKeys.botChat(company_id, task_id), (page) =>
        page && { ...page, entries: [], has_before: false, has_after: false },
      );
      void cache.invalidateQueries({ queryKey: queryKeys.botResultsAll(company_id) });
      void cache.invalidateQueries({ queryKey: ["bot-search", company_id] });
      reload(cache, company_id, task_id);
    },
  });
}

export function useMakeChatTask() {
  const { client } = useApi();
  return useMutation({
    mutationFn: (params: BotChatsMakeTaskParams) => client.rpc("bot_chats.make_task", params),
  });
}

/** Pair with useLooking. On opening, reconnect or a gap, read from the last known byte. */
export function useLiveReply(companyId: CompanyId, taskId: TaskId, runId?: RunId) {
  const { client, connection } = useApi();
  const [reply, show] = useState<{ runId: RunId; text: string }>();
  const can = connection.state === "connected" && hasChatParity(connection.server);
  useEffect(() => {
    if (!can || !runId) return;
    let closed = false;
    let text = "";
    let offset = 0;
    let reading = false;
    let wanted = 0;
    async function read(id: RunId) {
      if (reading) return;
      reading = true;
      try {
        while (!closed) {
          const part = await client.rpc("bot_chats.live", {
            company_id: companyId, task_id: taskId, run_id: id, offset,
          });
          if (closed) break;
          // A delta may have arrived while the server's empty first answer was in flight.
          if (part.seq <= offset) {
            if (wanted > offset) {
              wanted = 0;
              continue;
            }
            break;
          }
          offset = part.seq;
          text += part.text;
          show({ runId: id, text });
          if (!part.more && offset >= wanted) break;
        }
      } catch {
        // The finished entry replaces the stream when the run ends.
      } finally {
        reading = false;
      }
    }
    const off = client.onEvent((frame) => {
      if (frame.company_id !== companyId || frame.event !== "bot_chat.delta") return;
      const d = frame.data;
      if (d.task_id !== taskId || d.run_id !== runId || d.seq <= offset) return;
      wanted = Math.max(wanted, d.seq);
      if (reading || offset + new TextEncoder().encode(d.text).length !== d.seq) {
        void read(runId);
        return;
      }
      offset = d.seq;
      text += d.text;
      show({ runId, text });
    });
    void read(runId);
    return () => { closed = true; off(); };
  }, [can, client, companyId, taskId, runId]);
  return runId && reply?.runId === runId ? reply.text : "";
}
