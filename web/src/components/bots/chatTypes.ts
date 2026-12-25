import type { SlashInvocation } from "../../api/types";
import type { AskedAct, AskedRow, ReturnedRow } from "./handoffs/handoffTypes";
import type { ThreadState } from "./types";

/*
 * What the conversation of Chats needs to know. An entry is close to `ChatEntry` of plan 51's
 * contract, with the same names where they mean the same. Give an entry that did not change as the
 * same object again: only changed ones are drawn anew.
 */

/** A place an entry or a reason leads to. The screen answers with a `Go`. */
export type ChatPlace =
  | { to: "main" }
  | { to: "thread"; task_id: string }
  /** What was sent, the work and its result. */
  | { to: "work"; id: string }
  /** What one bot asked another, beside the chat: the exact words, the work and the result. */
  | { to: "handoff"; id: string }
  /** Settings → Company, "Agents that ask each other". */
  | { to: "handoff_settings" }
  /** "Look first" of an approval. */
  | { to: "request"; id: string }
  /** The log of the run behind a reply. */
  | { to: "log"; run_id: string }
  | { to: "old_chats" }
  /** Settings → General, how many runs may go at once. */
  | { to: "run_limit" }
  | { to: "agent_tools" }
  | { to: "openrouter" }
  /** Spending, where a record that failed is acknowledged. */
  | { to: "spending" };

/** Everything the owner can press in a chat. The screen does it, and asks first where that is due. */
export type ChatAct =
  /** Opens the confirmation, which the screen owns. */
  | { do: "approve"; id: string }
  | { do: "answer"; id: string; answer: string }
  /** A change to a file, or a line suggested for the main chat. */
  | { do: "accept" | "ignore"; id: string }
  /** Work one bot asked another for. */
  | { do: "asked"; act: AskedAct }
  /** Work or a thread, by the ID of its task. */
  | { do: "stop" | "retry" | "dismiss"; task_id: string }
  /** Twelve more runs. With the ID of a card, or of a thread on one. Else: the reason above the message box. */
  | { do: "continue"; id?: string; task_id?: string }
  /** The reply being written. */
  | { do: "stop_reply" }
  /** A reply or a summary that failed. Without `seq`: the last one. */
  | { do: "retry_reply"; seq?: number }
  /** A message of the owner that did not get out: send it again, or put it back in the box. */
  | { do: "send_again" | "take_out"; key: string }
  /** Its files are on their way, and it is stopped. */
  | { do: "cancel_upload"; key: string }
  /** A reply that ran out of time goes on as a task. */
  | { do: "continue_as_work"; seq: number }
  /** Opens the sheet. With `seq`: that message, else the last finished reply of the thread. */
  | { do: "bring"; task_id?: string; seq?: number }
  | { do: "always_off" }
  | { do: "start_without"; without: boolean }
  | { do: "retry_start" }
  | { do: "raise_budget" | "resume" | "restore" };

/** Why there is no answer. `held`: the message is kept. `closed`: nothing can be written. */
export type Hold =
  | { why: "budget"; whose?: string }
  | { why: "usage"; tool: string; resets_at?: number | null }
  /** How often the bot worked on one message of the owner, and how much more Continue allows. */
  | { why: "limit"; runs: number; more?: number }
  /** Three threads work already, or the computer runs as much at once as the owner allows. */
  | { why: "room"; limit: "threads" | "computer" }
  /** The owner's own messages in one hour. */
  | { why: "messages"; per_hour: number; again_at?: number | null }
  | { why: "paused" | "archived" | "archived_thread" | "sandbox" }
  | { why: "tool"; tool: string }
  /** Anything else, in words. */
  | { why: "other"; words: string; closed?: boolean; needs_you?: boolean; button?: string; place?: ChatPlace };

/** One thread or one piece of work on a card. */
export interface WorkRow {
  task_id: string;
  title: string;
  state: ThreadState;
  /** A normal task (`start_work`) and not a thread, so nothing is brought over from it. */
  is_task?: boolean;
  archived?: boolean;
  /** What it is doing, what it waits for, or why it failed. */
  step?: string | null;
  hold?: Hold | null;
  /** The bot started it and waits for the answer, until that is brought over or dismissed. */
  by_bot?: boolean;
  /** Whether a failed or stopped one can be tried again. Unset: a failed one can. */
  can_retry?: boolean;
  /** `too_long`: over 2,000 characters, so the owner shortens it first. */
  answer?: "ready" | "too_long" | "brought" | "dismissed";
  cost_e7?: number | null;
  unpriced?: boolean;
}

export type Request =
  /** A step outside. Only this and `change` take the one main button. */
  | { type: "approval"; title: string; detail?: string }
  /** Something another bot needs in work this one asked it for. The screen's `request` draws it. */
  | { type: "need"; bot: string; title: string; /** An approval, which can have the main button. */ approval: boolean }
  | { type: "question"; question: string; detail?: string; options: readonly string[] }
  | { type: "change"; file: string; added?: string; removed?: string }
  | { type: "bring"; text: string }
  | { type: "limit"; runs: number };

export interface Quote {
  seq: number;
  from: "owner" | "bot";
  text: string;
}

interface Base {
  /** Its place in the conversation. Entries are given in this order. */
  seq: number;
  created_at: number;
  starred?: boolean;
}

/** A message of the owner that the computer has not confirmed yet. */
export interface Delivery {
  key: string;
  /** `offline`: it goes out by itself when the connection is back. */
  state: "sending" | "offline" | "failed";
  /** How much of its files is there. */
  percent?: number;
  error?: string;
}

export type ChatEntry = Base &
  (
    | {
        kind: "owner";
        body: string;
        quote?: Quote;
        invocation?: SlashInvocation;
        /** Not answered yet: it waits for the reply before it, or for a reason that ends. */
        waiting?: boolean;
        delivery?: Delivery;
      }
    /** `thread_send`: the bot wrote it in its main chat. With `from`: another agent wrote it. */
    | { kind: "from_main"; body: string; from?: string }
    | {
        kind: "reply";
        body: string;
        state: "writing" | "done" | "stopped" | "failed";
        quote?: Quote;
        /** What it did, in words. */
        steps?: readonly string[];
        seconds?: number;
        run_id?: string;
        /** Tool and model, in words. */
        model?: string;
        /** Null: not known. It is said, and never shown as $0. */
        cost_e7?: number | null;
        /** Part of it has no known price. */
        unpriced?: boolean;
        estimated?: boolean;
        error?: string;
        /** `false`: a stopped or failed one that cannot be tried again from here. */
        retry?: boolean;
        /** It ran out of time and can go on as a task. */
        as_work?: boolean;
      }
    /** What a run showed: the screen's `cards` draws it. */
    | { kind: "card" }
    /** A quiet line: what happened to a thread, an answer that was given, a line that went over. */
    | { kind: "note"; body: string; place?: ChatPlace; place_label?: string }
    /** Text the owner brought over, or a final answer that came by itself. */
    | { kind: "brought"; body: string; title: string; /** Unset: the thread is gone. */ task_id?: string; by_itself?: boolean }
    | { kind: "request"; id: string; request: Request; closed?: string }
    /** The live card of threads or of `start_work`. */
    | { kind: "work"; rows: readonly WorkRow[] }
    /** One bot this one asked. `group`: all it asked in one reply, when that is more than one. */
    | ({ kind: "handoff"; group?: readonly AskedRow[]; /** The places it stands for. */ seqs?: readonly number[] } & AskedRow)
    | ({ kind: "result" } & Omit<ReturnedRow, "created_at">)
    /** Older messages in short, for the bot. */
    | { kind: "summary"; body: string }
    | { kind: "reset" }
    /** What a command answered. */
    | { kind: "notice"; body: string }
    /** Something did not work and nothing was written. */
    | { kind: "failure"; body: string; retry?: boolean; as_work?: boolean }
  );

export type EntryOf<K extends ChatEntry["kind"]> = Extract<ChatEntry, { kind: K }>;

/** What a thread starts from: the card at its top. */
export type ThreadStart =
  | { from: "bot"; brief: string; task_number?: number }
  | {
      from: "main" | "old_chat";
      /** The fixed point: nothing said later is in it. */
      up_to?: number | null;
      /** `unsent`: nothing was written yet. `without`: the owner turned the summary off. */
      state: "unsent" | "writing" | "ready" | "failed" | "without";
      points?: readonly string[];
      /** The owner changed it, and it counts from his next message. */
      changed?: boolean;
      error?: string;
    };

/** One line above the message box. The screen picks the one that matters most. */
export type ChatStatus =
  | { is: "working"; step?: string }
  | { is: "failed"; error: string }
  | { is: "held"; hold: Hold }
  /** In a thread: nothing goes back by itself. */
  | { is: "stays" }
  /** In a thread the bot started, with "Always do this". */
  | { is: "always" };

export interface SearchHit {
  agent_id: string;
  bot: string;
  task_id: string;
  /** The thread it was said in. */
  thread?: string;
  archived?: boolean;
  seq: number;
  at: number;
  from: "owner" | "bot";
  /** The passage around the words found. */
  text: string;
}
