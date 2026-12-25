import { formatMoneyE7 } from "../../lib/money";
import { spanWords } from "../../lib/whatHappened";
import type { ChatAct, ChatEntry, ChatPlace, EntryOf, Hold, WorkRow } from "./chatTypes";
import { clockWords, type LineTone } from "./botList";

/* The words and the order of a conversation: no element, no state. */

const DAY_MS = 86_400_000;
const dayStart = (at: number) => new Date(at).setHours(0, 0, 0, 0);

/** "Today", "Yesterday", "Tuesday" within a week, then "12 December", with another year's number. */
export function dayWords(at: number, now: number): string {
  // Rounded, because a day has 23 or 25 hours when the clocks change.
  const days = Math.round((dayStart(now) - dayStart(at)) / DAY_MS);
  if (days === 0) return "Today";
  if (days === 1) return "Yesterday";
  const date = new Date(at);
  if (days > 1 && days < 7) return date.toLocaleDateString("en-GB", { weekday: "long" });
  const year = date.getFullYear() === new Date(now).getFullYear() ? undefined : "numeric";
  return date.toLocaleDateString("en-GB", { day: "numeric", month: "long", year });
}

/** "9:41", or "Monday, 10:02" on another day. */
export function pointWords(at: number, now: number): string {
  const day = dayWords(at, now);
  return day === "Today" ? clockWords(at) : `${day === "Yesterday" ? "yesterday" : day}, ${clockWords(at)}`;
}

export interface Line {
  entry: ChatEntry;
  /** A new day starts here. */
  day?: string;
  /** Unread starts here. */
  first_new: boolean;
}

/** Where unread starts, when `read` is the last entry already read. His own words are never new to him. */
export function firstUnread(entries: readonly ChatEntry[], read: number): number | undefined {
  return entries.find((entry) => entry.seq > read && entry.kind !== "owner")?.seq;
}

/** Puts the days and the "New" line between the entries. */
export function chatLines(entries: readonly ChatEntry[], firstNew: number | undefined, now: number): Line[] {
  let day = NaN;
  return entries.map((entry) => {
    const start = dayStart(entry.created_at);
    const line: Line = { entry, first_new: entry.seq === firstNew };
    if (start !== day) line.day = dayWords(entry.created_at, now);
    day = start;
    return line;
  });
}

/** What counts as a new message. A quiet line does not. */
const COUNTED: ReadonlySet<ChatEntry["kind"]> = new Set([
  "reply", "from_main", "brought", "request", "card", "work", "handoff", "result", "failure",
]);

export function countNew(entries: readonly ChatEntry[], seen: number): number {
  let count = 0;
  for (let i = entries.length - 1; i >= 0 && entries[i]!.seq > seen; i--) {
    if (COUNTED.has(entries[i]!.kind)) count++;
  }
  return count;
}

export const newWords = (count: number) => (count === 1 ? "1 new message" : `${count} new messages`);

/** The newest approval or change that is open: it has the one main button of the screen. */
export function mainRequest(entries: readonly ChatEntry[]): string | null {
  return entries.findLast(isMain)?.id ?? null;
}
const isMain = (entry: ChatEntry): entry is EntryOf<"request"> =>
  entry.kind === "request" && !entry.closed && (entry.request.type === "approval" || entry.request.type === "change");

/** Something in the chat waits for the owner, so Send is a plain button. */
export function hasOpenRequest(entries: readonly ChatEntry[]): boolean {
  return entries.some((entry) => entry.kind === "request" && !entry.closed && entry.request.type !== "bring");
}

/** "$0.02", "About $0.02", "At least $0.02" or "Price not known". Null: there is nothing to say. */
export function costWords(cost: { cost_e7?: number | null; unpriced?: boolean; estimated?: boolean }): string | null {
  if (cost.cost_e7 === undefined && !cost.unpriced) return null;
  if (!cost.cost_e7) return cost.unpriced || cost.cost_e7 === null ? "Price not known" : null;
  const money = formatMoneyE7(cost.cost_e7);
  return cost.unpriced ? `At least ${money}` : cost.estimated ? `About ${money}` : money;
}

export const secondsWords = (seconds: number) => spanWords(0, seconds * 1000);

export interface HoldWords {
  words: string;
  /** It waits for the owner. Everything else ends by itself. */
  needs_you: boolean;
  /** Nothing can be written. */
  closed: boolean;
  button?: string;
  act?: ChatAct;
  place?: ChatPlace;
}

/** Why there is no answer, and what to press (plan 51 §4 and §4.2). */
export function holdWords(hold: Hold, bot: string, now: number): HoldWords {
  const kept = "Your message is kept";
  const say = (words: string, more: Partial<HoldWords> = {}): HoldWords => ({
    words,
    needs_you: false,
    closed: false,
    ...more,
  });
  switch (hold.why) {
    case "budget":
      return say(`${hold.whose ?? `${bot}’s monthly budget`} is used up. ${kept}.`, {
        needs_you: true,
        button: "Raise budget",
        act: { do: "raise_budget" },
      });
    case "usage":
      return say(
        hold.resets_at
          ? `${hold.tool} has no usage left until ${pointWords(hold.resets_at, now)}. ${kept} and answered then.`
          : `${hold.tool} has no usage left for now. ${kept} and answered when there is some again.`,
      );
    case "limit":
      return say(`${bot} worked ${hold.runs} times on one message, which is the limit. Continue allows ${hold.more ?? hold.runs} more.`, {
        needs_you: true,
        button: "Continue",
        act: { do: "continue" },
      });
    case "room":
      return hold.limit === "threads"
        ? say("Waiting: three threads are working already. It starts by itself.")
        : say("Waiting: this computer already runs as much at once as you allow. It starts by itself.", {
            button: "Change the limit",
            place: { to: "run_limit" },
          });
    case "messages":
      return say(
        `You sent ${bot} ${hold.per_hour} messages in an hour, which is the limit. ${kept} and answered ${
          hold.again_at ? `after ${pointWords(hold.again_at, now)}` : "a little later"
        }.`,
      );
    case "paused":
      return say(`${bot} is paused. It answers what you write once you resume it.`, {
        button: "Resume",
        act: { do: "resume" },
      });
    case "archived":
      return say(`${bot} is archived. You can read this chat, but not write in it.`, { closed: true });
    case "archived_thread":
      return say("This thread is archived. Writing in it restores it.", { button: "Restore", act: { do: "restore" } });
    case "sandbox":
      return say(
        `${bot} can’t chat. This company lets bots you trust less work only in a sandbox, and a chat has none.`,
        { closed: true },
      );
    case "tool":
      return say(`${hold.tool} is not connected, so ${bot} can’t answer. ${kept}.`, {
        needs_you: true,
        button: "Open Agent tools",
        place: { to: "agent_tools" },
      });
    case "other":
      return say(hold.words, {
        needs_you: hold.needs_you ?? false,
        closed: hold.closed ?? false,
        ...(hold.button && hold.place ? { button: hold.button, place: hold.place } : {}),
      });
  }
}

export interface RowWords {
  words: string;
  actions: ("retry" | "stop" | "bring" | "dismiss" | "hold")[];
}

/** The line and the buttons of a thread on the live card. **Open** is always there. */
export function rowWords(row: WorkRow, bot: string, now: number): RowWords {
  const base = stateWords(row, bot, now);
  const cost = costWords(row);
  return { ...base, words: cost ? `${base.words.replace(/\.$/, "")} · ${cost}` : base.words };
}

function stateWords(row: WorkRow, bot: string, now: number): RowWords {
  if (row.archived) return { words: "Archived", actions: [] };
  if (row.hold) {
    const hold = holdWords(row.hold, bot, now);
    // Nothing runs behind a reason that needs the owner. One that ends by itself can be stopped.
    return { words: hold.words, actions: [...(hold.button ? ["hold" as const] : []), ...(hold.needs_you ? [] : ["stop" as const])] };
  }
  switch (row.state) {
    case "working":
      return { words: row.step || "Working", actions: ["stop"] };
    case "waiting":
      return { words: row.step || "Waiting", actions: ["stop"] };
    case "failed":
      return {
        words: row.step ? `Failed: ${row.step}` : "Failed",
        actions: [...(row.can_retry === false ? [] : ["retry" as const]), ...(row.by_bot ? ["dismiss" as const] : [])],
      };
    case "needs":
      return { words: row.step ? `Needs you: ${row.step}` : "Needs you", actions: [] };
    case "stopped":
      return {
        words: "Stopped",
        actions: [...(row.can_retry ? ["retry" as const] : []), ...(row.by_bot ? ["dismiss" as const] : [])],
      };
    case "not_sent":
      return { words: "Not sent", actions: [] };
    case "done":
      if (row.is_task) return { words: "Done", actions: [] };
      if (row.answer === "brought") return { words: "Done. The result is in this chat.", actions: [] };
      if (row.answer === "dismissed") return { words: "Done. You kept the result in the thread.", actions: ["bring"] };
      return {
        words: row.answer === "too_long" ? "Done. The answer is too long to come over." : "Done. Nothing brought over yet.",
        // Only a bot that waits for the answer can be told not to.
        actions: row.by_bot ? ["bring", "dismiss"] : ["bring"],
      };
  }
}

const HANDOFF: Record<EntryOf<"handoff">["state"], { words: string; tone: LineTone }> = {
  waiting: { words: "Waiting", tone: "still" },
  working: { words: "Working", tone: "working" },
  needs: { words: "Waiting on you", tone: "needs" },
  held: { words: "Held", tone: "needs" },
  review: { words: "In review, waiting on you", tone: "needs" },
  done: { words: "Finished", tone: "still" },
  failed: { words: "Failed", tone: "still" },
  stopped: { words: "Stopped", tone: "still" },
};

export function handoffWords(entry: EntryOf<"handoff">): { words: string; tone: LineTone; live: boolean } {
  const { words, tone } = HANDOFF[entry.state];
  const time = entry.seconds === undefined ? "" : secondsWords(entry.seconds);
  const line = !time ? words : entry.state === "done" ? `${words} in ${time}` : entry.state === "working" ? `${words}, ${time}` : words;
  return {
    words: entry.detail ? `${line}: ${entry.detail}` : line,
    tone,
    live: !["done", "failed", "stopped"].includes(entry.state),
  };
}

/** Markdown as it sounds: without its marks. Only for a screen reader. */
const spokenText = (text: string) =>
  text
    .replace(/```[\s\S]*?(```|$)/g, " Code. ")
    .replace(/!?\[([^\]]*)\]\([^)]*\)/g, "$1")
    .replace(/^\s*(#{1,6}|[-*+>]|\|)\s+/gm, "")
    .replace(/[*_`|~]/g, "")
    .replace(/\s+/g, " ")
    .trim();

/** A long answer is read in the chat, not announced whole. */
const SPOKEN_CHARS = 400;

/** What a screen reader hears when an entry is there, or null for one that says nothing new. */
export function spokenWords(entry: ChatEntry, bot: string): string | null {
  const text = (() => {
    switch (entry.kind) {
      case "reply":
        if (entry.state === "writing") return null;
        if (entry.state === "failed") return `${bot} could not answer. ${entry.error ?? ""}`;
        return `${bot}: ${entry.body}`;
      case "request":
        if (entry.closed) return null;
        return `${bot} needs you: ${requestTitle(entry.request, bot)}`;
      case "result":
        return `${entry.who} finished: ${entry.body}`;
      case "card":
        return `${bot} shows a card.`;
      case "brought":
      case "from_main":
      case "note":
      case "notice":
      case "failure":
        return entry.body;
      default:
        return null;
    }
  })();
  if (!text) return null;
  const spoken = spokenText(text);
  return spoken.length > SPOKEN_CHARS ? `${spoken.slice(0, SPOKEN_CHARS)}…` : spoken;
}

export function requestTitle(request: EntryOf<"request">["request"], bot: string): string {
  switch (request.type) {
    case "approval":
      return request.title;
    case "question":
      return request.question;
    case "change":
      return `${bot} wants to change ${request.file}`;
    case "bring":
      return "For the main chat?";
    case "limit":
      return `${bot} worked ${request.runs} times on your message, which is the limit.`;
  }
}

/** Letters without case and accents, each with its place in the text it came from. */
function folded(text: string): { letters: string; at: number[] } {
  let letters = "";
  const at: number[] = [];
  let i = 0;
  for (const char of text) {
    for (const letter of char.normalize("NFD").replace(/\p{Diacritic}/gu, "").toLowerCase()) {
      letters += letter;
      for (let n = 0; n < letter.length; n++) at.push(i);
    }
    i += char.length;
  }
  at.push(text.length);
  return { letters, at };
}

/** A word found later than this is out of view in the list, so the line starts closer to it. */
const IN_VIEW_CHARS = 30;
const BEFORE_CHARS = 18;

/** The passage in pieces, the words found marked, and started close to the first of them. */
export function markWords(text: string, search: string): { text: string; found: boolean }[] {
  const flat = text.replace(/\s+/g, " ").trim();
  const { letters, at } = folded(flat);
  const words = [...new Set(folded(search).letters.split(/\s+/).filter(Boolean))];
  const hits: [number, number][] = [];
  for (const word of words) {
    for (let i = letters.indexOf(word); i >= 0; i = letters.indexOf(word, i + word.length)) {
      let end = i + word.length;
      // An accent belongs to the letter before it.
      while (end < at.length - 1 && at[end] === at[end - 1]) end++;
      hits.push([at[i]!, at[end]!]);
    }
  }
  hits.sort((a, b) => a[0] - b[0]);
  const first = hits[0]?.[0] ?? 0;
  const cut = first > IN_VIEW_CHARS;
  const space = cut ? flat.lastIndexOf(" ", first - BEFORE_CHARS) : -1;
  const start = cut ? (space >= 0 ? space + 1 : first - BEFORE_CHARS) : 0;
  const pieces: { text: string; found: boolean }[] = [];
  let from = start;
  for (const [a, b] of hits) {
    if (b <= from) continue;
    const begin = Math.max(a, from);
    if (begin > from) pieces.push({ text: flat.slice(from, begin), found: false });
    pieces.push({ text: flat.slice(begin, b), found: true });
    from = b;
  }
  if (from < flat.length) pieces.push({ text: flat.slice(from), found: false });
  if (start > 0) pieces.unshift({ text: "…", found: false });
  return pieces;
}

/** Characters as a person counts them, and as the computer does (not UTF-16 units). */
export const charCount = (text: string) => [...text].length;
export const BRING_LIMIT = 2_000;
export const MESSAGE_LIMIT = 64_000;
export const grouped = (count: number) => count.toLocaleString("en-US");
