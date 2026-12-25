import type { BotChatsSendParams, CompanyId, TaskId } from "../../api/types";
import { isApiError } from "../../api/types";
import type { Quote } from "../../components/bots/chatTypes";
import { formatErrorMessage } from "../errors";
import { OUTBOX_PREFIX as STORE } from "./forget";

/*
 * The owner's messages on their way to the computer. A message is on the screen from the press on. It
 * has one key for its whole life, so sending it again after a lost answer never writes it twice.
 */

export interface OutMessage {
  key: string;
  /** Computer, company and conversation (`chatKey`). */
  chat: string;
  company_id: CompanyId;
  task_id: TaskId;
  generation: number;
  body: string;
  quote?: Quote;
  files: readonly File[];
  at: number;
  /** The last entry when it was sent: its own comes after this one. */
  after: number;
  state: "sending" | "offline" | "failed" | "sent";
  error?: string;
  /** How much of its files is on the computer. */
  percent?: number;
  /** The place the computer gave it. */
  seq?: number;
  /** Its files are gone with a reload, so it can only be written again. */
  lost_files?: boolean;
  /** The computer said no, or its files did not get there: nothing of it was written. */
  refused?: boolean;
}

export interface OutboxPorts {
  send: (params: BotChatsSendParams) => Promise<{ entry: { seq: number } }>;
  /** Brings one file to the computer and answers with its ID there. */
  stage: (message: OutMessage, file: File, progress: (bytes: number) => void, signal: AbortSignal) => Promise<string>;
  /** Forgets a file that was brought there and not used. */
  unstage: (id: string) => void;
  connected: () => boolean;
}

/** How often a message is sent again by itself while the connection says that it is there. */
const TRIES = 3;

/** The answer never came. The message may be there, and its key finds out. */
export function isLost(error: unknown): boolean {
  if (isApiError(error) && error.code !== "internal") return false;
  const words = error instanceof Error ? error.message : "";
  return /connection lost|could not reach the server|socket is not open|timed out|cancelled before/i.test(words);
}

export class Outbox {
  private messages: readonly OutMessage[] = [];
  private listeners = new Set<() => void>();
  private busy = new Set<string>();
  private staged = new Map<string, string[]>();
  private tries = new Map<string, number>();
  private stop = new Map<string, AbortController>();

  constructor(
    private ports: OutboxPorts,
    private storage: Storage | null,
    /** The computer it is for: another one has its own. */
    private computer = "local",
  ) {
    this.messages = this.restore();
  }

  /** The page was opened again, with new functions. */
  use(ports: OutboxPorts) {
    this.ports = ports;
  }

  subscribe = (listener: () => void) => {
    this.listeners.add(listener);
    return () => void this.listeners.delete(listener);
  };
  all = (): readonly OutMessage[] => this.messages;

  add(message: Omit<OutMessage, "state">) {
    this.change([...this.messages, { ...message, state: this.ports.connected() ? "sending" : "offline" }]);
    void this.run(message.chat);
  }

  /** The connection is back. */
  resume() {
    if (!this.messages.some((message) => message.state === "offline")) return;
    this.tries.clear();
    this.change(this.messages.map((m) => (m.state === "offline" ? { ...m, state: "sending" as const } : m)));
    for (const chat of new Set(this.messages.map((message) => message.chat))) void this.run(chat);
  }

  sendAgain(key: string) {
    this.tries.delete(key);
    this.patch(key, { state: this.ports.connected() ? "sending" : "offline", error: undefined, refused: undefined });
    const message = this.messages.find((m) => m.key === key);
    if (message) void this.run(message.chat);
  }

  /** Forgets every message, and stops what is on its way. */
  drop() {
    this.stop.forEach((controller) => controller.abort());
    this.change([]);
  }

  /** Takes one out, as to change it. */
  take(key: string): OutMessage | undefined {
    const message = this.messages.find((m) => m.key === key);
    this.forget(key);
    return message;
  }

  /** Stops the files of a message that is on its way. */
  cancelUpload(key: string) {
    this.stop.get(key)?.abort();
  }

  /** These are among the entries now. */
  settled(chat: string, still: readonly OutMessage[]) {
    const keep = new Set(still.map((message) => message.key));
    const next = this.messages.filter((m) => m.chat !== chat || keep.has(m.key) || m.state === "sending");
    if (next.length !== this.messages.length) this.change(next);
  }

  /** One after the other, so they arrive in the order they were written. */
  private async run(chat: string) {
    if (this.busy.has(chat)) return;
    this.busy.add(chat);
    try {
      for (let message = this.next(chat); message; message = this.next(chat)) await this.deliver(message);
    } finally {
      this.busy.delete(chat);
    }
  }

  private next(chat: string) {
    return this.ports.connected()
      ? this.messages.find((message) => message.chat === chat && message.state === "sending")
      : (this.wait(chat), undefined);
  }

  private wait(chat: string) {
    if (!this.messages.some((m) => m.chat === chat && m.state === "sending")) return;
    this.change(this.messages.map((m) => (m.chat === chat && m.state === "sending" ? { ...m, state: "offline" as const } : m)));
  }

  private async deliver(message: OutMessage) {
    const { key, chat } = message;
    try {
      // Files that got there stay there for the next try: a second set would make another message.
      const ids = this.staged.get(key) ?? (await this.bring(message));
      const { entry } = await this.ports.send({
        company_id: message.company_id,
        task_id: message.task_id,
        generation: message.generation,
        key,
        body: message.body,
        ...(message.quote ? { reply_to_seq: message.quote.seq } : {}),
        ...(ids.length ? { staged_upload_ids: ids } : {}),
      });
      this.staged.delete(key);
      this.tries.delete(key);
      this.patch(key, { state: "sent", seq: entry.seq, files: [], error: undefined });
    } catch (error) {
      if (isLost(error)) {
        const tries = (this.tries.get(key) ?? 0) + 1;
        this.tries.set(key, tries);
        if (!this.ports.connected()) return this.wait(chat);
        if (tries < TRIES) return;
        return this.patch(key, { state: "failed", error: "zerohead did not answer. It may have arrived, and sending it again does not write it twice." });
      }
      // The computer said no, so nothing of it is there.
      this.staged.get(key)?.forEach((id) => this.ports.unstage(id));
      this.staged.delete(key);
      this.patch(key, { state: "failed", refused: true, error: formatErrorMessage(error, "It could not be sent.") });
    }
  }

  private async bring(message: OutMessage): Promise<string[]> {
    const { key, files } = message;
    if (files.length === 0) return [];
    const whole = files.reduce((bytes, file) => bytes + file.size, 0) || 1;
    let before = 0;
    const controller = new AbortController();
    this.stop.set(key, controller);
    const ids: string[] = [];
    try {
      for (const file of files) {
        this.progress(key, Math.floor((100 * before) / whole));
        ids.push(
          await this.ports.stage(message, file, (sent) => this.progress(key, Math.floor((100 * (before + sent)) / whole)), controller.signal),
        );
        before += file.size;
      }
      this.staged.set(key, ids);
      return ids;
    } catch (error) {
      ids.forEach((id) => this.ports.unstage(id));
      if (controller.signal.aborted) throw new Error("You cancelled the upload.");
      throw error;
    } finally {
      this.stop.delete(key);
      this.progress(key, undefined);
    }
  }

  /** Not written to the storage: it changes many times a second. */
  private progress(key: string, percent: number | undefined) {
    this.messages = this.messages.map((message) => (message.key === key ? { ...message, percent } : message));
    this.tell();
  }

  private patch(key: string, change: Partial<OutMessage>) {
    this.change(this.messages.map((message) => (message.key === key ? { ...message, ...change } : message)));
  }

  private forget(key: string) {
    this.staged.get(key)?.forEach((id) => this.ports.unstage(id));
    this.staged.delete(key);
    this.tries.delete(key);
    this.change(this.messages.filter((message) => message.key !== key));
  }

  private change(messages: readonly OutMessage[]) {
    this.messages = messages;
    this.save();
    this.tell();
  }

  private tell() {
    this.listeners.forEach((listener) => listener());
  }

  private save() {
    const open = this.messages
      .filter((message) => message.state !== "sent")
      .map(({ files, error: _error, percent: _percent, ...message }) => ({ ...message, lost_files: message.lost_files || files.length > 0 }));
    try {
      if (open.length) this.storage?.setItem(STORE + this.computer, JSON.stringify(open));
      else this.storage?.removeItem(STORE + this.computer);
    } catch {
      // Full or switched off: the messages stay in the page.
    }
  }

  /** What was on its way when the page went. It is never sent by itself: the owner may not want it now. */
  private restore(): OutMessage[] {
    try {
      const saved = JSON.parse(this.storage?.getItem(STORE + this.computer) ?? "[]") as OutMessage[];
      return saved
        .filter((m) => typeof m?.key === "string" && typeof m.chat === "string" && typeof m.body === "string")
        .map((message) => ({
          ...message,
          files: [],
          refused: undefined,
          state: "failed" as const,
          error: message.lost_files
            ? "This may not have been sent, and its files are not here any more. Edit it and add them again."
            : "This may not have been sent. Sending it again does not write it twice.",
        }));
    } catch {
      return [];
    }
  }
}
