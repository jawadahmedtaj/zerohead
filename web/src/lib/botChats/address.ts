/**
 * The addresses of Chats (`plan/51` §3): `/chats`, `/chats/:agentId` and `/chats/:agentId/:taskId`
 * for a thread. What Back should close is in the address too: `?at=` one message, `?view=` a list in
 * place of the chat, `?work=` what one bot asked another, `?panel=1` the panel where it covers the
 * chat, and `?q=` the search.
 */

export type ChatView = "results" | "archived";

export interface ChatAddress {
  agentId?: string;
  /** A thread. Unset: the bot's main chat. */
  taskId?: string;
  /** The place of one entry. */
  at?: number;
  view?: ChatView;
  /** Work one bot asked another for, by its ID (`BotAsk.id`). */
  work?: string;
  panel?: boolean;
  search?: string;
}

export function chatPath({ agentId, taskId, at, view, work, panel, search }: ChatAddress): string {
  const path = ["/chats", ...(agentId ? [agentId, ...(taskId ? [taskId] : [])] : [])]
    .map((part, i) => (i === 0 ? part : encodeURIComponent(part)))
    .join("/");
  const query = new URLSearchParams();
  if (at !== undefined) query.set("at", String(at));
  if (view) query.set("view", view);
  if (work) query.set("work", work);
  if (panel) query.set("panel", "1");
  if (search?.trim()) query.set("q", search);
  const words = query.toString();
  return words ? `${path}?${words}` : path;
}

export function readChatAddress(
  params: { agentId?: string; taskId?: string },
  query: URLSearchParams,
): ChatAddress {
  const at = Number(query.get("at"));
  const view = query.get("view");
  return {
    ...(params.agentId ? { agentId: params.agentId } : {}),
    ...(params.agentId && params.taskId ? { taskId: params.taskId } : {}),
    ...(query.has("at") && Number.isInteger(at) && at > 0 ? { at } : {}),
    ...(view === "results" || view === "archived" ? { view } : {}),
    ...(params.agentId && query.get("work") ? { work: query.get("work")! } : {}),
    ...(query.get("panel") === "1" ? { panel: true } : {}),
    ...(query.get("q") ? { search: query.get("q")! } : {}),
  };
}

/** Chats or one of its conversations: the shell leaves its own bars out there. */
export function isChatsPath(pathname: string): boolean {
  return pathname === "/chats" || pathname.startsWith("/chats/");
}

/** Where the same conversation is on a computer whose bots have no chat of their own yet. */
export function assistantsPath({ agentId, taskId }: Pick<ChatAddress, "agentId" | "taskId">): string {
  return ["/assistants", agentId, agentId && taskId]
    .filter(Boolean)
    .map((part, i) => (i === 0 ? part! : encodeURIComponent(part!)))
    .join("/");
}
