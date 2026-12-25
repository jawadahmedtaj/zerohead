import type { Passage } from "../../../lib/whatHappened";
import type { ChatPlace } from "../chatTypes";
import type { Go, Loadable } from "../types";

/*
 * What the parts for bots that ask each other need to know (plan 51 §5 and appendix D). Close to
 * `WorkView` of the contract, with the same names where they mean the same. An entry of kind
 * `handoff` or `result` (`chatTypes.ts`) can be given as it is: everything more is optional.
 */

export type AskedState =
  /** The owner has not said yes yet. */
  | "asking"
  /** For something that ends by itself. */
  | "waiting"
  | "working"
  /** An approval, a question or a browser takeover inside the work. */
  | "needs"
  /** Money, usage or the limit of one message. */
  | "held"
  | "review"
  | "done"
  | "failed"
  | "stopped"
  /** The owner said no. */
  | "refused"
  /** The bot that was asked was archived or deleted meanwhile. */
  | "archived"
  | "deleted";

/** Why it does not go on now, and what the owner can press. */
export type AskedWait =
  /** The bot that was asked does something else first. */
  | { for: "turn" }
  /** The computer runs as much at once as the owner allows. */
  | { for: "room" }
  | { for: "usage"; tool: string; resets_at?: number | null }
  | { for: "budget"; whose?: string }
  /** How often the bots worked on one message of the owner, and how much more Continue allows. */
  | { for: "limit"; runs: number; more?: number }
  | { for: "tool"; tool: string }
  /** The bot that was asked is paused. */
  | { for: "paused" }
  /** **Pause all** in Settings. */
  | { for: "all_paused" }
  /** One request, the same one as in Needs you. It has a card of its own. */
  | { for: "yes" | "approval" | "question" | "browser" | "action"; what?: string }
  /** Anything else, in words. */
  | { for: "other"; words: string; needs_you?: boolean; button?: { word: string; place: ChatPlace } };

/** One bot that asked another one for something. */
export interface AskedRow {
  /** The hand-off with its generation, however the screen writes it. Unset: `task_id` stands for it. */
  id?: string;
  /** Unset while there is no task, as before the owner said yes. */
  task_id?: string;
  /** The bot that was asked. */
  bot: string;
  /** In short, what it was asked. */
  what: string;
  state: AskedState;
  wait?: AskedWait | null;
  /** What it does now, or why it failed. Used only without `wait`. */
  detail?: string;
  seconds?: number;
  /** When it was sent. While it is open the time goes on from here, so the row stays the same. */
  since?: number;
  reply?: "result" | "advice" | "none";
  /** Null: not known. It is said, and never shown as $0. */
  cost_e7?: number | null;
  unpriced?: boolean;
  estimated?: boolean;
  /** Who stopped it, when it was not the owner. */
  stopped_by?: string;
  /** 24 hours without an end. */
  late?: boolean;
  /** Its task was opened again after it had ended. */
  reopened?: boolean;
  /** It has ended, and its result waits because the owner paused bots that ask each other. */
  result_held?: boolean;
}

/** What came back. */
export interface ReturnedRow {
  id?: string;
  task_id: string;
  who: string;
  /** Empty when there is nothing to show. */
  body: string;
  ended: "done" | "failed" | "stopped" | "archived" | "deleted";
  created_at: number;
  reply?: "result" | "advice" | "none";
  cost_e7?: number | null;
  unpriced?: boolean;
  estimated?: boolean;
}

/** A place these parts lead to: `work` with the row's own ID, or any other of a chat. */
export type AskedPlace = ChatPlace;

/** What the owner can press on a line. The screen asks first where that is due. */
export type AskedAct =
  /** Opens `StopWorkSheet`. */
  | { do: "stop"; id: string }
  | { do: "continue"; id: string }
  | { do: "raise_budget"; id: string }
  /** The bot that was asked is paused. */
  | { do: "resume"; id: string };

export interface SentFile {
  id: string;
  title: string;
  /** Goes along with it, so it is shown as it is. */
  caption?: string;
  /** The address of a link. */
  url?: string;
  go?: Go;
}

/** An answer that was given, here or in another place where the same request stands. */
export interface Settled<A extends string> {
  answer: A;
  at?: number;
  /** "Bo’s chat", "Needs you", "Telegram". Unset: here. */
  where?: string;
}

export type QuestionAnswer = "once" | "always" | "no";

/** Who asked whom, one step above the work that is open. */
export interface AskedAbove {
  by: { is: "owner" } | { is: "bot"; name: string } | { is: "routine" | "trigger"; title: string } | { is: "other" };
  bot: string;
  /** To that chat, or to that work. */
  go?: Go;
}

/** Everything about one hand-off, for `WorkDetail`. */
export interface AskedView extends AskedRow {
  /** The bot that asked. */
  asker: string;
  /** The number of the task. */
  number?: number;
  sent_at: number;
  /** The exact words that were sent. */
  brief: string;
  done_when?: string;
  files: readonly SentFile[];
  /** From the start down to the bot that asked. */
  above: readonly AskedAbove[];
  /** `runStory` of its runs, as on the task's page. */
  story: Loadable<Passage>;
  /** In full, as Markdown. */
  result?: string;
}

/** A step outside in work that one bot gave another. */
export interface OutsideAction {
  id: string;
  /** "Bo wants to add a file to Google Drive." */
  title: string;
  bot: string;
  /** The bot that asked it, then the one that asked that one. */
  for: readonly string[];
  /** For which task. */
  task: string;
  task_number?: number;
  /** The app or address it goes to. */
  to: string;
  /** Word for word. Several when it has several fields. */
  sends: readonly { label?: string; text: string }[];
  /** The computer took secrets out or cut long values, so this is not every word. */
  shortened?: boolean;
  /** Only a stored sign-in was taken out. The rest is word for word. */
  hidden?: boolean;
  /** Set where the exact words are asked for. Unset: `sends` has them. */
  content?: OutsideContent;
}

/** How much of the exact words is here. */
export interface OutsideContent {
  state: "loading" | "failed" | "ready";
  onRetry?: () => void;
  /** `sends` is only the first part of it. */
  more?: { chars: number; busy: boolean; failed: boolean; onShow: () => void };
}

/** The first part of what is sent can be read. Before that nothing can be approved. */
export const canBeRead = ({ content }: Pick<OutsideAction, "content">): boolean => !content || content.state === "ready";
