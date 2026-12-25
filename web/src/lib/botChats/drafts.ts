import type { Quote } from "../../components/bots/chatTypes";
import { DRAFT_PREFIX as PREFIX } from "./forget";

/*
 * What the owner wrote and did not send, one for each conversation. It is kept outside React, so a
 * press of a key draws only the message box, and in the browser's storage, so it outlives a reload.
 */

export interface Draft {
  text: string;
  quote?: Quote;
}

const SAVE_MS = 300;
const NONE: Draft = { text: "" };

/** One computer, one company, one conversation. */
export const chatKey = (computer: string | null, companyId: string, taskId: string) =>
  `${computer ?? "local"}/${companyId}/${taskId}`;

const isEmpty = (draft: Draft) => !draft.text.trim() && !draft.quote;

function read(raw: string | null): Draft | null {
  try {
    const value = JSON.parse(raw ?? "null") as Partial<Draft> | null;
    if (!value || typeof value.text !== "string") return null;
    const { quote } = value;
    const good = quote && typeof quote.seq === "number" && typeof quote.text === "string";
    return { text: value.text, ...(good ? { quote } : {}) };
  } catch {
    return null;
  }
}

export class Drafts {
  private known = new Map<string, Draft>();
  private saving = new Map<string, ReturnType<typeof setTimeout>>();
  private listeners = new Set<() => void>();
  /** The conversations with a draft. A new set only when one was added or went. */
  private held: ReadonlySet<string>;

  constructor(private storage: Storage | null) {
    const held = new Set<string>();
    try {
      for (let i = 0; storage && i < storage.length; i++) {
        const name = storage.key(i);
        if (!name?.startsWith(PREFIX)) continue;
        const draft = read(storage.getItem(name));
        if (!draft || isEmpty(draft)) continue;
        this.known.set(name.slice(PREFIX.length), draft);
        held.add(name.slice(PREFIX.length));
      }
    } catch {
      // Storage can be switched off. Drafts then last as long as the page.
    }
    this.held = held;
    globalThis.window?.addEventListener("pagehide", () => this.flush());
  }

  subscribe = (listener: () => void) => {
    this.listeners.add(listener);
    return () => void this.listeners.delete(listener);
  };
  get = (key: string): Draft => this.known.get(key) ?? NONE;
  heldKeys = (): ReadonlySet<string> => this.held;

  set(key: string, change: Partial<Draft>) {
    const draft = { ...this.get(key), ...change };
    if (!draft.quote) delete draft.quote;
    const empty = isEmpty(draft);
    if (empty && draft.text === "") this.known.delete(key);
    else this.known.set(key, draft);
    if (empty === this.held.has(key)) {
      const held = new Set(this.held);
      if (empty) held.delete(key);
      else held.add(key);
      this.held = held;
    }
    clearTimeout(this.saving.get(key));
    this.saving.set(key, setTimeout(() => this.save(key), SAVE_MS));
    this.listeners.forEach((listener) => listener());
  }

  clear(key: string) {
    this.set(key, { text: "", quote: undefined });
    this.save(key);
  }

  /** Puts words back in front of what was written since, as after taking a message back. */
  putBack(key: string, text: string, quote?: Quote) {
    const now = this.get(key);
    this.set(key, {
      text: now.text.trim() ? `${text}\n\n${now.text}` : text,
      quote: now.quote ?? quote,
    });
  }

  /** Nothing of it is written any more, not even what waits to be. */
  drop() {
    this.saving.forEach((timer) => clearTimeout(timer));
    this.saving.clear();
    this.known.clear();
    this.held = new Set();
    this.listeners.forEach((listener) => listener());
  }

  flush() {
    for (const key of [...this.saving.keys()]) this.save(key);
  }

  private save(key: string) {
    clearTimeout(this.saving.get(key));
    this.saving.delete(key);
    const draft = this.known.get(key);
    try {
      if (draft && !isEmpty(draft)) this.storage?.setItem(PREFIX + key, JSON.stringify(draft));
      else this.storage?.removeItem(PREFIX + key);
    } catch {
      // Full or switched off: the draft stays in the page.
    }
  }
}
