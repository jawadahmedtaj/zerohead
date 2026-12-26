import type {
  BotChatsListResult,
  BotDoing,
  BotEntryKind,
  BotPreview,
  BotRun,
  BotThread,
  BotWork,
  WorkStep,
} from "../../api/types";
import type { WorkRow } from "../../components/bots/chatTypes";
import type { BotRow, BotState, ThreadRow, ThreadState } from "../../components/bots/types";
import { botMood } from "./mood";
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
    look: bot.look,
    mood: botMood(bot),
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

/** What work does now. Only the kind is known, never what it reads or writes. */
export const STEP_WORDS: Record<WorkStep, string> = {
  reading: "Reading",
  searching: "Searching",
  writing: "Writing",
  running: "Running a command",
  browsing: "Using the browser",
  looking_up: "Looking something up",
  using_app: "Using an app",
  remembering: "Using its memory",
  planning: "Planning",
  thinking: "Thinking",
};

/** The work of a card, by the ID its row and its buttons use: the thread's, or else the task's. */
export const workKey = (work: BotWork): string | undefined => work.thread?.task_id ?? work.task?.id;

/** What does not change with where the line is drawn. */
function lineOf(state: WorkRow["state"], from: Pick<BotThread, "wait" | "cost_e7" | "unpriced">, bot: string, now: number) {
  return {
    state,
    ...(from.wait && state !== "working" ? { hold: waitHold(from.wait, bot, now) } : {}),
    ...(from.cost_e7 > 0 || from.unpriced ? { cost_e7: from.cost_e7, unpriced: from.unpriced } : {}),
  };
}

/** What only work a bot started has. */
function resultOf({ answer, held, can_retry, step, failed }: BotWork, state: WorkRow["state"], why: (run: BotRun) => string) {
  return {
    ...(answer ? { answer } : {}),
    ...(held ? { by_bot: true } : {}),
    can_retry,
    ...(state === "working" && step ? { step: STEP_WORDS[step] } : {}),
    ...(state === "failed" && failed ? { step: why(failed) } : {}),
  };
}

/** A thread as a line on the live card of the main chat. `why` says why a run failed. */
export function threadWork(thread: BotThread, bot: string, now: number, why: (run: BotRun) => string): WorkRow {
  const { state, work } = thread;
  const row: WorkRow = {
    task_id: thread.task_id,
    title: thread.title,
    ...lineOf(state, thread, bot, now),
    ...(work ? resultOf(work, state, why) : {}),
  };
  // Its work ended well and a later answer failed: that one can be tried again.
  if (state === "failed" && work && work.state !== "failed") delete row.can_retry;
  // While the bot waits, only its result counts. After that he can bring over every new answer.
  if (!work?.held) {
    if (thread.brought) row.answer = "brought";
    else if (row.answer === "brought") delete row.answer;
  }
  return row;
}

/** One line of a card as the computer sent it. The list knows a thread better, when it has it. */
export function workRow(
  work: BotWork,
  threads: ReadonlyMap<string, BotThread>,
  bot: string,
  now: number,
  why: (run: BotRun) => string,
): WorkRow | null {
  const known = work.thread && threads.get(work.thread.task_id);
  if (known) return threadWork(known, bot, now, why);
  const task_id = workKey(work);
  const title = work.thread?.title ?? work.task?.title;
  if (!task_id || title === undefined) return null;
  return {
    task_id,
    title,
    ...(work.thread ? {} : { is_task: true }),
    ...(work.archived ? { archived: true } : {}),
    ...lineOf(work.state, work, bot, now),
    ...resultOf(work, work.state, why),
  };
}

/** The state of the top row in a thread, where only its own state counts. */
export function threadAsBot(state: ThreadState): BotState {
  if (state === "needs" || state === "failed") return "needs";
  return state === "working" ? "working" : "idle";
}
