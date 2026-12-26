import type { AdapterCatalogEntry } from "../model/UnifiedModelSelector";
import type { AdapterKind, BotLook, BotTone } from "../../api/types";
import type { Mood } from "../character/moods";

/*
 * What the bot list, the panel and the New bot sheet need to know. Close to `BotRow` of plan 51's
 * contract, with the same names where they mean the same, so the generated types can be mapped later.
 */

/**
 * Where a row leads. With `href` it is a link, and a plain press calls `onPress` instead of loading
 * the page. Without either it is only text.
 */
export interface Go {
  href?: string;
  onPress?: () => void;
}

/** One item of a menu the screen gives. */
export interface MenuChoice extends Go {
  id: string;
  label: string;
  /** A quieter line under it. */
  note?: string;
}

/** What is not there yet: a list that is on its way, or that could not be read. */
export type Loadable<T> = readonly T[] | "loading" | "failed";

export type ThreadState = "needs" | "failed" | "working" | "waiting" | "stopped" | "not_sent" | "done";

export interface ThreadRow {
  task_id: string;
  title: string;
  state: ThreadState;
  /** Epoch milliseconds of the newest entry. */
  last_at: number;
  /** Entries the owner has not opened. "Done" says "Done, new" while there are any. */
  unread: number;
}

/**
 * `needs`: a question, an approval or a change to accept. `held`: a budget or a limit stops it until
 * the owner does something. `waiting`: something else does, and it goes on by itself.
 */
export type BotState = "idle" | "working" | "needs" | "held" | "waiting" | "paused" | "archived";

export interface BotRow {
  agent_id: string;
  name: string;
  /** Unset: the one that comes with its ID. */
  look?: BotLook;
  /** What its character acts out. Unset: what its state says. */
  mood?: Mood;
  state: BotState;
  /** What it does now or waits for, in words ("Checking the prices", "Held, budget used up"). */
  doing?: string | null;
  /** The last line of its main chat, "You: " included when the owner wrote it. */
  preview?: string | null;
  last_at?: number | null;
  /** Unread messages of the main chat. */
  unread: number;
  lead: boolean;
  pinned: boolean;
  muted: boolean;
  /** It can be read and not written to. */
  read_only: boolean;
  /** Without the archived ones, in any order. */
  threads: readonly ThreadRow[];
}

export interface CompanyChoice {
  id: string;
  name: string;
}

/** Every place the list leads to. The screen answers with the address, the action, or both. */
export type RailPlace =
  | { to: "needs" | "company_memory" | "old_chats" | "routines" | "spending" | "settings" }
  | { to: "bot"; agent_id: string }
  | { to: "thread"; agent_id: string; task_id: string };

/** A line of the panel. */
export interface PanelRow extends Go {
  id: string;
  title: string;
  /** A quieter line under it: who asked, when, or what changed. */
  note?: string;
}

export interface PanelWork extends PanelRow {
  state: "needs" | "working" | "planned" | "closed";
}

export interface PanelFile extends PanelRow {
  /** A folder of pages instead of one page. */
  folder?: boolean;
}

/** One setting, with its value in words. */
export interface PanelSetting extends PanelRow {
  value: string;
}

export interface PanelSpending extends Go {
  /** What is known to have been spent this month, in units of $0.0000001. */
  spent_e7: number;
  /** Some replies have no known price. Never shown as $0. */
  unpriced: boolean;
  budget_e7?: number | null;
}

export interface NewBot {
  name: string;
  what: string;
  harness: AdapterKind;
  /** The model's id, or null for the tool's own default. */
  model: string | null;
  /** Unset: the one that comes with its ID. */
  look?: BotLook;
  /** Unset where the computer cannot keep one, or when it talks as it does by itself. */
  tone?: BotTone;
}

/** A connected tool with its models, as the model selector takes it. */
export type BotTool = AdapterCatalogEntry;
