import type { Mood } from "../character/moods";
import type { BotRow, BotState, ThreadRow, ThreadState } from "./types";

/** The word beside a thread (plan 51 §4.2). The colour only repeats it. */
const THREAD_WORDS: Record<ThreadState, string> = {
  needs: "Needs you",
  failed: "Failed",
  working: "Working",
  waiting: "Waiting",
  stopped: "Stopped",
  not_sent: "Not sent",
  done: "Done",
};

export function threadWord(thread: Pick<ThreadRow, "state" | "unread">): string {
  return thread.state === "done" && thread.unread > 0 ? "Done, new" : THREAD_WORDS[thread.state];
}

/** The four colours of a line: amber, water, green and grey. */
export type LineTone = "needs" | "working" | "done" | "still";

export function threadTone(state: ThreadState): LineTone {
  if (state === "needs" || state === "failed") return "needs";
  return state === "working" || state === "done" ? state : "still";
}

const THREAD_RANK: Record<ThreadState, number> = {
  needs: 0,
  failed: 0,
  working: 1,
  waiting: 2,
  // A draft waits too: it needs only the owner's Send.
  not_sent: 2,
  stopped: 3,
  done: 4,
};

/** Needs you and failed, working, waiting, stopped, done, and the newest first in each. */
export function orderThreads(threads: readonly ThreadRow[]): ThreadRow[] {
  return [...threads].sort((a, b) => THREAD_RANK[a.state] - THREAD_RANK[b.state] || b.last_at - a.last_at);
}

/** A bot with more threads than this gets the toggle. */
const THREADS_SHOWN = 3;

export interface ThreadFold {
  shown: ThreadRow[];
  /** What closing hides. Empty: no toggle, because it would do nothing. */
  hideable: ThreadRow[];
}

/** The first three and the one being read, or all of them when open. `threads` is in order. */
export function foldThreads(threads: readonly ThreadRow[], open: boolean, currentId?: string): ThreadFold {
  const stays = (thread: ThreadRow, i: number) => i < THREADS_SHOWN || thread.task_id === currentId;
  return {
    shown: threads.filter((thread, i) => open || stays(thread, i)),
    hideable: threads.filter((thread, i) => !stays(thread, i)),
  };
}

/** "1 needs you · 2 working", or an empty string. */
export function hiddenWords(hidden: readonly ThreadRow[]): string {
  const count = (tone: LineTone) => hidden.filter((thread) => threadTone(thread.state) === tone).length;
  const needs = count("needs");
  const working = count("working");
  return [needs ? `${needs} ${needs === 1 ? "needs" : "need"} you` : "", working ? `${working} working` : ""]
    .filter(Boolean)
    .join(" · ");
}

/** The lead, then the pinned ones, then the rest, newest first in each. Archived ones come last. */
export function orderBots(bots: readonly BotRow[]): BotRow[] {
  const rank = (bot: BotRow) => (bot.state === "archived" ? 3 : bot.lead ? 0 : bot.pinned ? 1 : 2);
  return [...bots].sort((a, b) => rank(a) - rank(b) || (b.last_at ?? 0) - (a.last_at ?? 0));
}

const BOT_WORDS: Record<Exclude<BotState, "idle">, string> = {
  working: "Working",
  needs: "Waiting on you",
  held: "Held, budget used up",
  waiting: "Waiting",
  paused: "Paused",
  archived: "Archived",
};

/** The line under a bot's name: what it does or waits for, or else the last thing said. */
export function botLine(bot: BotRow): string {
  if (bot.state === "working" || bot.state === "needs" || bot.state === "held" || bot.state === "waiting") {
    return bot.doing || BOT_WORDS[bot.state];
  }
  const words = bot.state !== "idle" ? BOT_WORDS[bot.state] : bot.read_only ? "Read only" : null;
  if (!words) return bot.preview || "Say hello";
  return bot.preview ? `${words} · ${bot.preview}` : words;
}

const MOODS: Record<BotState, Mood> = {
  idle: "idle",
  working: "build",
  needs: "needs",
  held: "broke",
  waiting: "idle",
  paused: "sleep",
  archived: "sleep",
};

/** What the character of a row acts out. */
export const moodOfRow = (bot: Pick<BotRow, "state" | "mood">): Mood => bot.mood ?? MOODS[bot.state];

export function countWords(count: number): string {
  return count > 99 ? "99+" : String(count);
}

/** The whole row in one name, for a screen reader. */
export function botName(bot: BotRow, when: string): string {
  return [
    bot.name,
    bot.lead && "lead",
    bot.pinned && "pinned",
    botLine(bot),
    when,
    bot.unread > 0 && `${countWords(bot.unread)} new`,
    bot.muted && "muted",
  ]
    .filter(Boolean)
    .join(", ");
}

const DAY_MS = 86_400_000;

/** "9:41", as the mockup writes a time. */
export function clockWords(at: number): string {
  return new Date(at).toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" }).replace(/^0/, "");
}

/** "9:41" today, "Tue" within a week, then "12 Dec", with the year when it is another one. */
export function whenWords(at: number | null | undefined, now: number): string {
  if (!at) return "";
  const date = new Date(at);
  const today = new Date(now);
  const midnight = new Date(today.getFullYear(), today.getMonth(), today.getDate());
  if (at >= midnight.getTime()) return clockWords(at);
  if (at >= midnight.getTime() - 6 * DAY_MS) return date.toLocaleDateString("en-GB", { weekday: "short" });
  const year = date.getFullYear() === today.getFullYear() ? undefined : "numeric";
  return date.toLocaleDateString("en-GB", { day: "numeric", month: "short", year });
}

const plain = (text: string) => text.normalize("NFD").replace(/\p{Diacritic}/gu, "").toLowerCase();

export interface NameHit {
  bot: BotRow;
  /** Unset: the bot's own name was found. */
  thread?: ThreadRow;
}

/** Bots and threads whose name has the words in it, whatever the case and accents. */
export function findNames(bots: readonly BotRow[], search: string): NameHit[] {
  const wanted = plain(search.trim());
  return bots.flatMap((bot) => [
    ...(plain(bot.name).includes(wanted) ? [{ bot }] : []),
    ...orderThreads(bot.threads)
      .filter((thread) => plain(thread.title).includes(wanted))
      .map((thread) => ({ bot, thread })),
  ]);
}
