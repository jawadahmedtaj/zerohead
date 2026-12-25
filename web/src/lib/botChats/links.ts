import { useQueryClient, type QueryClient } from "@tanstack/react-query";
import { useCallback, useMemo } from "react";
import { useBotChats } from "../../api/botChats";
import { queryKeys } from "../../api/events";
import { useAssistantThreads } from "../../api/hooks";
import { useApi } from "../../api/provider";
import { hasBotChats, type ServerInfo } from "../../api/serverInfo";
import type { AgentId, BotChatsListResult, BotEntriesPage, CompanyId, Task, TaskId } from "../../api/types";
import { assistantsPath, chatPath } from "./address";

/* Links into Chats from the rest of the app. */

/** What a link is about, to open the chat at that message. */
export interface ChatAbout {
  approval_id?: string | null;
  run_id?: string | null;
}

/** The place of an entry in a chat that was read before. Never asked for: then it opens at its end. */
function knownPlace(queryClient: QueryClient, companyId: CompanyId, taskId: TaskId, about: ChatAbout): number | undefined {
  const entries = queryClient.getQueryData<BotEntriesPage>(queryKeys.botChat(companyId, taskId))?.entries;
  const found =
    (about.approval_id && entries?.find((entry) => entry.approval_id === about.approval_id)) ||
    (about.run_id && entries?.findLast((entry) => entry.run?.id === about.run_id));
  return found ? found.seq : undefined;
}

/** Where a conversation is on this computer. The main chat finds its shorter address itself. */
export function conversationPath(server: ServerInfo | null, agentId: AgentId, taskId?: TaskId, at?: number): string {
  return hasBotChats(server) ? chatPath({ agentId, taskId, at }) : assistantsPath({ agentId, taskId });
}

/** The address of the chat a task is, or null for work. For Home and the Inbox, which know only IDs. */
export function useChatPaths(companyId: CompanyId | null): (taskId: TaskId | null | undefined, about?: ChatAbout) => string | null {
  const { connection } = useApi();
  const queryClient = useQueryClient();
  const threads = useAssistantThreads(companyId, { include_archived: true }).data;
  const agentOf = useMemo(() => new Map((threads ?? []).map((thread) => [thread.id, thread.agent_id])), [threads]);
  const { server } = connection;
  return useCallback(
    (taskId, about = {}) => {
      const agentId = taskId && agentOf.get(taskId);
      if (!companyId || !agentId) return null;
      return conversationPath(server, agentId, taskId, knownPlace(queryClient, companyId, taskId, about));
    },
    [agentOf, companyId, queryClient, server],
  );
}

export interface ChatLink {
  path: string;
  /** The bot of the chat. */
  agentId: AgentId;
  /** The name of the thread. Unset: the bot's main chat. */
  thread?: string;
}

/** The chat a loaded task is, on a computer whose bots have chats. For the pages of one run or approval. */
export function useChatOfTask(companyId: CompanyId | null, task: Task | undefined, about: ChatAbout = {}): ChatLink | null {
  const { connection } = useApi();
  const queryClient = useQueryClient();
  const chat = hasBotChats(connection.server) && task?.kind === "chat" ? task : undefined;
  // The shell counts the unread chats, so this list is there already.
  const bots = useBotChats(companyId, Boolean(chat)).data?.bots;
  if (!companyId || !chat?.assignee_agent_id) return null;
  const agentId = chat.assignee_agent_id;
  const isMain = bots?.some((bot) => bot.task_id === chat.id) ?? false;
  return {
    path: chatPath({ agentId, ...(isMain ? {} : { taskId: chat.id }), at: knownPlace(queryClient, companyId, chat.id, about) }),
    agentId,
    ...(isMain ? {} : { thread: chat.title }),
  };
}

/** Chats and threads with something new, without those of a muted bot. */
export function unreadChats(list: BotChatsListResult | undefined): number {
  return (list?.bots ?? [])
    .filter((bot) => !bot.muted)
    .reduce((sum, bot) => sum + Number(bot.unread > 0) + bot.threads.filter((thread) => thread.unread > 0).length, 0);
}
