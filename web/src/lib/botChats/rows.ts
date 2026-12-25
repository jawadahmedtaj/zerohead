import type { BotChatsListResult, BotDoing, BotEntryKind, BotPreview, BotThread } from "../../api/types";
import type { WorkRow } from "../../components/bots/chatTypes";
import type { BotRow, BotState, ThreadRow, ThreadState } from "../../components/bots/types";
import { waitHold, waitLine, waitNeedsYou } from "./wait";

/* From what the computer says of the bots to the rows of the list (`components/bots/types.ts`). */

export type WireBot = BotChatsListResult["bots"][number];

/** What a bot does or waits for, in words. */
export function doingWords(doing: BotDoing | undefined, now: number): string | null {
  switch (doing?.is) {
    case "run":
      if (doing.purpose === "summary") return "Summing up older messages";
      if (doing.purpose === "chat" || doing.task?.kind === "chat") return "Answering";
      return doing.task?.title.trim() || "Checking in";
    case "ask":
      return doing.title.trim() ? `Waiting on you: ${doing.title.trim()}` : "Waiting on you";
    case "waits":
      return waitLine(doing.wait, now);
    default:
      return null;
  }
}

/** For an entry without words of its own. */
const PREVIEW: Partial<Record<BotEntryKind, string>> = {
  owner: "You sent files",
  reply: "Answered",
  message: "Got a message",
  brought: "You brought something over",
  request: "Asks for your approval",
  card: "Shows a card",
  work: "Started work",
  handoff: "Asked another bot",
  result: "Got a result",
  summary: "Older messages summarised",
  reset: "Fresh start",
  failure: "Could not answer",
};

export function previewWords(preview: BotPreview | undefined): string | null {
  if (!preview) return null;
  const text = preview.text.trim();
  if (!text) return PREVIEW[preview.kind] ?? null;
  if (preview.kind === "owner") return `You: ${text}`;
  return preview.kind === "failure" ? `Could not answer: ${text}` : text;
}

/** The computer says `held` for every limit. Only one that needs the owner is shown as such. */
export function botState(bot: Pick<WireBot, "state" | "doing">): BotState {
  if (bot.state !== "held" || bot.doing?.is !== "waits") return bot.state;
  return waitNeedsYou(bot.doing.wait) ? "held" : "waiting";
}

export function threadRow({ task_id, title, state, last_at, unread }: BotThread): ThreadRow {
  return { task_id, title, state, last_at, unread };
}

/**
 * Whether a thread is in the list. An empty one is there while it is open or holds a draft, so a
 * press on **New thread** that led to nothing leaves nothing behind (`plan/51` §4.2).
 */
export function isListed(thread: BotThread, drafts: ReadonlySet<string>, openId?: string): boolean {
  return (
    thread.state !== "not_sent" ||
    thread.title_source === "owner" ||
    thread.task_id === openId ||
    drafts.has(thread.task_id)
  );
}

export function botRow(bot: WireBot, drafts: ReadonlySet<string>, now: number, openId?: string): BotRow {
  return {
    agent_id: bot.agent_id,
    name: bot.name,
    state: botState(bot),
    doing: doingWords(bot.doing, now),
    preview: previewWords(bot.preview),
    last_at: bot.last_at ?? null,
    unread: bot.unread,
    lead: bot.lead,
    pinned: bot.pinned,
    muted: bot.muted,
    read_only: Boolean(bot.closed),
    threads: bot.threads.filter((thread) => isListed(thread, drafts, openId)).map(threadRow),
  };
}

/**
 * A thread as a line on the live card of the main chat. It leaves out who started it: only then the
 * card offers Dismiss, and the computer cannot do that yet.
 */
export function threadWork(thread: BotThread, bot: string, now: number): WorkRow {
  return {
    task_id: thread.task_id,
    title: thread.title,
    state: thread.state,
    ...(thread.brought ? { answer: "brought" as const } : {}),
    ...(thread.wait && thread.state !== "working" ? { hold: waitHold(thread.wait, bot, now) } : {}),
    ...(thread.cost_e7 > 0 || thread.unpriced ? { cost_e7: thread.cost_e7, unpriced: thread.unpriced } : {}),
  };
}

/** The state of the top row in a thread, where only its own state counts. */
export function threadAsBot(state: ThreadState): BotState {
  if (state === "needs" || state === "failed") return "needs";
  return state === "working" ? "working" : "idle";
}
