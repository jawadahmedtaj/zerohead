import type {
  Agent,
  BotConversation,
  BotEntry,
  BotRun,
  BotThread,
  BotWait,
  BotWork,
  InboxItem,
  BotSearchHit,
  BotResultItem,
  BotStart,
} from "../api/types";
import type { BotChatsListResult } from "../api/types";

/*
 * A small computer that answers `bot_chats.*` (API level 75, and 77 with `answer_only` and the like) from memory, for component tests and
 * for the browser test, which answers the page's socket with it. It keeps the rules the page relies
 * on: places go up by one, a key is used once, reading never goes back, and every change is told
 * with `bot_chat.changed`. It runs no bot: a test calls `reply`, `write` and the like.
 */

type WireBot = BotChatsListResult["bots"][number];
export type Failure = { code: string; message: string };
type Params = Record<string, unknown>;

export const botRun = (id: string, extra: Partial<BotRun> = {}): BotRun => ({
  id,
  status: "succeeded",
  purpose: "chat",
  adapter: "claude_code",
  model: "claude-opus-5-6",
  created_at: 0,
  started_at: 0,
  finished_at: 12_000,
  cost_e7: 200_000,
  estimated: false,
  unpriced: false,
  retried: false,
  ...extra,
});

export const botEntry = (seq: number, kind: BotEntry["kind"], extra: Partial<BotEntry> = {}): BotEntry => ({
  task_id: "chat-ada",
  seq,
  generation: 1,
  kind,
  at: seq * 60_000,
  starred: false,
  ...extra,
});

export const botWork = (id: string, extra: Partial<BotWork> = {}): BotWork => ({
  id: `${id}:1`,
  task: { id, number: 70, title: id, kind: "work", status: "in_progress" },
  archived: false,
  state: "working",
  held: false,
  can_retry: false,
  cost_e7: 0,
  unpriced: false,
  ...extra,
});

export const wireBot = (agent: Pick<Agent, "id" | "name">, extra: Partial<WireBot> = {}): WireBot => ({
  agent_id: agent.id,
  name: agent.name,
  title: "Engineer",
  adapter: "claude_code",
  state: "idle",
  unread: 0,
  generation: 1,
  last_seq: 0,
  last_read_seq: 0,
  pinned: false,
  muted: false,
  lead: false,
  threads_return: "ask",
  owner_per_hour: 60,
  threads: [],
  archived_threads: 0,
  ...extra,
});

interface Chat {
  conversation: BotConversation;
  entries: BotEntry[];
  /** Whole texts of entries that are sent short. */
  whole: Map<number, string>;
  run_id?: string;
  /** Something of it was brought over since its last reply. */
  brought?: boolean;
  /** The words of the reply being written, for `bot_chats.live`. */
  written?: string;
}

const bytes = (text: string) => new TextEncoder().encode(text).length;

export class FakeBotChats {
  ready = true;
  revision = 1;
  bots = new Map<string, WireBot>();
  chats = new Map<string, Chat>();
  /** Work bots started, by the ID of its task. Cards and threads hold the same object. */
  works = new Map<string, { work: BotWork; chats: string[] }>();
  results: BotResultItem[] = [];
  open = { running: 0, waiting: 0, asks: 0 };
  /** The tools that cannot promise to change nothing. */
  noAnswerOnly: string[] = [];
  /** Set to refuse the next call of a method. */
  refuse = new Map<string, Failure>();
  calls: { method: string; params: Params }[] = [];
  onEvent: (event: string, data: unknown) => void = () => {};
  /** What time it is there. */
  now = () => Date.now();
  private keys = new Map<string, { said: string; answer: unknown }>();
  private made = 0;

  bot(agent: Pick<Agent, "id" | "name">, extra: Partial<WireBot> = {}): WireBot {
    const bot = wireBot(agent, extra);
    this.bots.set(bot.agent_id, bot);
    if (bot.task_id) this.chat(bot.agent_id, bot.task_id);
    return bot;
  }

  /** A conversation with what was said in it. */
  chat(agentId: string, taskId: string, entries: BotEntry[] = [], extra: Partial<BotConversation> = {}): Chat {
    const own = entries.map((entry) => ({ ...entry, task_id: taskId }));
    const last = own.at(-1)?.seq ?? 0;
    const main = this.bots.get(agentId)?.task_id === taskId || extra.is_main === true;
    const chat: Chat = {
      conversation: {
        task_id: taskId,
        agent_id: agentId,
        number: 40 + this.chats.size,
        title: main ? "Chat" : "New thread",
        title_source: "auto",
        is_main: main,
        ...(main ? {} : { main_task_id: this.bots.get(agentId)?.task_id }),
        by_bot: false,
        generation: 1,
        last_seq: last,
        last_read_seq: last,
        unread: 0,
        state: last ? "done" : "not_sent",
        model: { model_from: "bot", effort_from: "bot" },
        asks: [],
        ...extra,
      },
      entries: own,
      whole: new Map(),
    };
    this.chats.set(taskId, chat);
    this.sync(taskId);
    return chat;
  }

  thread(agentId: string, taskId: string, title: string, entries: BotEntry[] = [], extra: Partial<BotConversation> = {}): Chat {
    return this.chat(agentId, taskId, entries, { title, ...extra });
  }

  /** What `start_thread` does: a thread with its brief, and a card in both chats. */
  startThread(agentId: string, threadId: string, title: string, brief: string, extra: Partial<BotWork> = {}): BotWork {
    return this.startThreads(agentId, [{ id: threadId, title, brief, ...extra }])[0]!;
  }

  /** The threads of one reply share one card in the main chat. */
  startThreads(agentId: string, threads: (Partial<Omit<BotWork, "id">> & { id: string; title: string; brief: string })[]): BotWork[] {
    const main = this.bots.get(agentId)!.task_id!;
    const lines: BotWork[] = [];
    const made = threads.map(({ id, title, brief, ...extra }) => {
      const task = `${id}-task`;
      const work = botWork(task, { task: { id: task, number: 70 + this.works.size, title, kind: "work", status: "in_progress" }, ...extra });
      const { conversation } = this.thread(agentId, id, title, [], {
        by_bot: true, state: work.state, work, start: { source: "brief", text: brief, can_return: false },
      });
      this.works.set(task, { work, chats: [main, id] });
      lines.push({ ...work, thread: { task_id: id, number: conversation.number, title, is_main: false } });
      this.add(id, "work", { work: [work] });
      return work;
    });
    this.add(main, "work", { work: lines });
    return made;
  }

  /** Changes work and tells every chat that shows it. */
  setWork(taskId: string, change: Partial<BotWork>) {
    const { work, chats } = this.works.get(taskId)!;
    Object.assign(work, change);
    for (const id of chats) {
      const chat = this.of(id);
      if (chat.conversation.work === work) chat.conversation.state = work.state;
      for (const entry of chat.entries) {
        for (const line of entry.work ?? []) if (line.task?.id === taskId && line !== work) Object.assign(line, change);
      }
      this.tell(id);
    }
  }

  private workBy(id: unknown): BotWork {
    const found = [...this.works.values()].find(({ work }) => work.id === id);
    if (!found) throw { code: "conflict", message: "This work was changed on another device." } satisfies Failure;
    return found.work;
  }

  /** Writes one entry at the end and tells everybody. */
  add(taskId: string, kind: BotEntry["kind"], extra: Partial<BotEntry> = {}): BotEntry {
    const chat = this.of(taskId);
    const { conversation: c } = chat;
    const entry = botEntry(c.last_seq + 1, kind, { task_id: taskId, generation: c.generation, at: this.now(), ...extra });
    chat.entries.push(entry);
    if (kind === "failure") c.retry_seq = entry.seq;
    else if (kind === "owner" || kind === "reply") delete c.retry_seq;
    if (kind === "reply") chat.brought = false;
    c.last_seq = entry.seq;
    if (kind === "owner" || kind === "taken_back") c.last_read_seq = Math.max(c.last_read_seq, c.unread ? c.last_read_seq : entry.seq);
    else c.unread++;
    this.tell(taskId);
    return entry;
  }

  /** The bot starts to answer. */
  begin(taskId: string, runId = `run-${++this.made}`): string {
    const chat = this.of(taskId);
    const at = this.now();
    chat.run_id = runId;
    chat.conversation.reply = botRun(runId, { status: "running", created_at: at, started_at: at, finished_at: undefined, cost_e7: undefined });
    chat.conversation.state = "working";
    delete chat.conversation.wait;
    delete chat.conversation.retry_seq;
    for (const entry of chat.entries) delete entry.waiting;
    this.tell(taskId);
    return runId;
  }

  /** The bot writes on. Only an open chat of a computer with level 77 hears it. */
  write(taskId: string, text: string) {
    const chat = this.of(taskId);
    chat.written = (chat.written ?? "") + text;
    this.onEvent("bot_chat.delta", { task_id: taskId, run_id: chat.run_id, seq: bytes(chat.written), text });
  }

  /** It ends, with its words as an entry. */
  end(taskId: string, text: string, run: Partial<BotRun> = {}): BotEntry {
    const { conversation: c } = this.of(taskId);
    const going = c.reply;
    delete this.of(taskId).written;
    delete c.reply;
    const done = botRun(going?.id ?? `run-${++this.made}`, { ...going, status: "succeeded", finished_at: this.now(), cost_e7: 200_000, ...run });
    c.state = done.status === "succeeded" ? "done" : done.status === "cancelled" ? "stopped" : "failed";
    return this.add(taskId, done.status === "succeeded" ? "reply" : "failure", { text, run: done });
  }

  wait(taskId: string, wait: BotWait | undefined) {
    const { conversation: c } = this.of(taskId);
    if (wait) c.wait = wait;
    else delete c.wait;
    this.tell(taskId);
  }

  ask(taskId: string, item: Partial<InboxItem> & Pick<InboxItem, "id" | "kind" | "title">) {
    const { conversation: c } = this.of(taskId);
    c.asks = [
      ...c.asks,
      { source: "agent", body: "", options: [], agent_id: c.agent_id, task_id: taskId, created_at: this.now(), updated_at: this.now(), ...item },
    ];
    c.state = "needs";
    this.tell(taskId);
  }

  change(taskId: string, change: Partial<BotConversation>) {
    Object.assign(this.of(taskId).conversation, change);
    this.tell(taskId);
  }

  of(taskId: string): Chat {
    const chat = this.chats.get(taskId);
    if (!chat) throw { code: "not_found", message: "This chat does not exist." } satisfies Failure;
    return chat;
  }

  /** The row of the list, brought in line with its conversations. */
  private sync(taskId: string) {
    const { conversation: c, entries, brought = false } = this.of(taskId);
    const bot = this.bots.get(c.agent_id);
    if (!bot) return;
    if (c.is_main) {
      const last = entries.findLast((entry) => entry.text);
      Object.assign(bot, {
        task_id: taskId, unread: c.unread, generation: c.generation, last_seq: c.last_seq, last_read_seq: c.last_read_seq,
        last_at: entries.at(-1)?.at, preview: last && { kind: last.kind, text: last.text!.split("\n")[0]!.slice(0, 120) },
      });
      if (c.reply) {
        bot.state = "working";
        bot.doing = { is: "run", run_id: c.reply.id, purpose: "chat" };
      } else if (bot.doing?.is === "run") {
        bot.state = "idle";
        delete bot.doing;
      }
      return;
    }
    bot.threads = bot.threads.filter((thread) => thread.task_id !== taskId);
    if (c.archived_at === undefined) {
      const thread: BotThread = {
        task_id: taskId, number: c.number, title: c.title, title_source: c.title_source, state: c.state, by_bot: c.by_bot,
        last_at: entries.at(-1)?.at ?? this.now(), unread: c.unread, generation: c.generation, last_seq: c.last_seq,
        last_read_seq: c.last_read_seq, cost_e7: c.work?.cost_e7 ?? 0, unpriced: false, brought, ...(c.work ? { work: c.work } : {}), ...(c.wait ? { wait: c.wait } : {}), ...(c.reply ? { run_id: c.reply.id } : {}),
      };
      bot.threads.push(thread);
    }
    bot.archived_threads = [...this.chats.values()].filter(({ conversation: o }) => o.agent_id === c.agent_id && o.archived_at !== undefined).length;
  }

  tell(taskId: string) {
    this.revision++;
    this.sync(taskId);
    const { conversation: c } = this.of(taskId);
    this.onEvent("bot_chat.changed", {
      agent_id: c.agent_id, task_id: taskId, generation: c.generation, last_seq: c.last_seq, last_read_seq: c.last_read_seq, revision: this.revision,
    });
  }

  private once<T>(key: string, said: unknown, make: () => T): T & { duplicate?: boolean } {
    const words = JSON.stringify(said);
    const old = this.keys.get(key);
    if (old) {
      if (old.said !== words) throw { code: "conflict", message: "This key was used for something else." } satisfies Failure;
      return { ...(old.answer as T), duplicate: true };
    }
    const answer = make();
    this.keys.set(key, { said: words, answer });
    return answer as T & { duplicate?: boolean };
  }

  /** Answers one call, or throws a `Failure`. */
  answer(method: string, params: Params): unknown {
    this.calls.push({ method, params });
    const no = this.refuse.get(method);
    if (no) {
      this.refuse.delete(method);
      throw no;
    }
    const copy = <T>(value: T): T => structuredClone(value);
    const task = params.task_id as string;
    switch (method) {
      case "bot_chats.list": {
        const only = params.agent_ids as string[] | undefined;
        const bots = [...this.bots.values()].filter((bot) => !only || only.includes(bot.agent_id));
        return copy({ ready: this.ready, bots: this.ready ? bots : [], revision: this.revision });
      }
      case "bot_chats.open": {
        const bot = this.bots.get(params.agent_id as string);
        if (!bot) throw { code: "not_found", message: "This bot does not exist." } satisfies Failure;
        if (!bot.task_id) {
          bot.task_id = `chat-${bot.agent_id}`;
          this.chat(bot.agent_id, bot.task_id);
          this.tell(bot.task_id);
        }
        return copy({ bot, chat: this.of(bot.task_id).conversation });
      }
      case "bot_chats.entries": {
        const { conversation, entries, whole } = this.of(task);
        const limit = (params.limit as number | undefined) ?? 50;
        const at = (seq: number) => entries.findIndex((entry) => entry.seq >= seq);
        let from = Math.max(0, entries.length - limit);
        let to = entries.length;
        if (params.before_seq !== undefined) {
          to = at(params.before_seq as number);
          from = Math.max(0, to - limit);
        } else if (params.after_seq !== undefined) {
          from = entries.findIndex((entry) => entry.seq > (params.after_seq as number));
          if (from < 0) from = entries.length;
          to = Math.min(entries.length, from + limit);
        } else if (params.around_seq !== undefined) {
          from = Math.max(0, at(params.around_seq as number) - Math.floor(limit / 2));
          to = Math.min(entries.length, from + limit);
        }
        const page = entries.slice(from, to).map((entry) => (whole.has(entry.seq) ? { ...entry, more: true } : entry));
        return copy({ chat: conversation, entries: page, has_before: from > 0, has_after: to < entries.length, revision: this.revision });
      }
      case "bot_chats.content":
        return { text: this.of(task).whole.get(params.seq as number) ?? "" };
      case "bot_chats.send": {
        const chat = this.of(task);
        const { conversation: c } = chat;
        const { key, company_id: _company, ...said } = params;
        const sent = this.once(key as string, said, () => {
          if (params.generation !== c.generation) throw { code: "conflict", message: "This chat started fresh. Send it again." } satisfies Failure;
          delete c.archived_at;
          const body = params.body as string;
          const files = (params.staged_upload_ids as string[] | undefined) ?? [];
          if (body.startsWith("/")) return { entry: copy(this.add(task, "notice", { text: `Done: ${body}` })) };
          const quoted = chat.entries.find((entry) => entry.seq === params.reply_to_seq);
          if (!c.is_main && c.title_source === "auto" && c.last_seq === 0) c.title = body.slice(0, 60) || "New thread";
          if (c.start?.source === "summary" && !c.start.text) {
            c.start.summary = { id: 1, kind: "start", state: "running", through_seq: c.start.through_seq ?? 0, at: this.now() };
          }
          c.state = "waiting";
          return {
            entry: copy(
              this.add(task, "owner", {
                text: body,
                waiting: true,
                ...(files.length > 0
                  ? { attachments: files.map((id) => ({ id, task_id: task, kind: "image" as const, title: id, mime_type: "image/png", bytes: 68, created_at: this.now() })) }
                  : {}),
                ...(quoted ? { reply_to: { seq: quoted.seq, kind: quoted.kind, text: (quoted.text ?? "").slice(0, 120) } } : {}),
              }),
            ),
          };
        });
        return copy({ duplicate: false, ...sent, chat: c });
      }
      case "bot_chats.retry": {
        const { conversation: c } = this.of(task);
        this.once(params.key as string, params.seq, () => this.begin(task));
        return copy({ chat: c });
      }
      case "bot_chats.read": {
        const { conversation: c, entries } = this.of(task);
        c.last_read_seq = Math.max(c.last_read_seq, params.through_seq as number);
        c.unread = entries.filter((entry) => entry.seq > c.last_read_seq && entry.kind !== "owner").length;
        this.tell(task);
        return { last_read_seq: c.last_read_seq, unread: c.unread };
      }
      case "bot_chats.star": {
        const entry = this.of(task).entries.find((e) => e.seq === params.seq)!;
        entry.starred = params.starred as boolean;
        this.tell(task);
        return { starred: entry.starred };
      }
      case "bot_chats.settings": {
        const { company_id: _company, agent_id, ...change } = params;
        const bot = this.bots.get(agent_id as string)!;
        if (change.lead) for (const other of this.bots.values()) other.lead = false;
        Object.assign(bot, change);
        return copy({ bot });
      }
      case "bot_chats.stop": {
        const { conversation: c } = this.of(task);
        const stopped = c.reply ? 1 : 0;
        if (c.reply) this.end(task, "", { status: "cancelled" });
        c.state = "stopped";
        this.tell(task);
        return copy({ stopped, chat: c });
      }
      case "bot_chats.take_back": {
        const { conversation: c, entries } = this.of(task);
        const entry = entries.find((e) => e.seq === params.seq);
        if (!entry?.waiting) throw { code: "conflict", message: "The bot has read this message already." } satisfies Failure;
        const body = entry.text ?? "";
        Object.assign(entry, { kind: "taken_back", text: undefined, waiting: undefined });
        c.state = "done";
        this.tell(task);
        return copy({ body, chat: c });
      }
      case "bot_chats.start_fresh": {
        const { conversation: c } = this.of(task);
        c.generation++;
        const { seq } = this.add(task, "reset");
        return copy({ seq, chat: c });
      }
      case "bot_chats.create_thread": {
        const agent = params.agent_id as string;
        const { key, company_id: _company, ...said } = params;
        const { chat } = this.once(key as string, said, () => {
          const id = `thread-${++this.made}`;
          const main = this.bots.get(agent)?.task_id;
          const from = params.from as { at: string; seq?: number } | undefined;
          const answer_only = main ? this.of(main).conversation.answer_only : undefined;
          const through = from?.seq ?? (main ? this.of(main).conversation.last_seq : 0);
          const start: BotStart | undefined =
            from?.at === "old_chat"
              ? { source: "summary", can_return: false }
              : from?.at === "nothing" || !main || through === 0
              ? undefined
              : { source: "summary", source_task_id: main, through_seq: through, up_to: this.of(main).entries.find((e) => e.seq === through)?.at, can_return: false };
          const made = this.chat(agent, id, [], { ...(start ? { start } : {}), ...(answer_only ? { answer_only } : {}) });
          this.tell(id);
          return { chat: made.conversation };
        });
        return copy({ chat });
      }
      case "bot_chats.set_start": {
        const { conversation: c } = this.of(task);
        const change = params.start as { to: string; text?: string };
        const start = c.start!;
        if (change.to === "text") Object.assign(start, { source: "owner", text: change.text });
        else if (change.to === "without") Object.assign(start, { source: "none", can_return: true });
        else Object.assign(start, { source: start.text ? "owner" : "summary", can_return: false });
        this.tell(task);
        return copy({ chat: c });
      }
      case "bot_chats.set_model": {
        const { conversation: c } = this.of(task);
        const { model, effort } = params as { model?: string | null; effort?: string | null };
        c.model = {
          ...(model ? { model } : {}), model_from: model ? "chat" : "bot",
          ...(effort ? { effort } : {}), effort_from: effort ? "chat" : "bot",
        };
        this.tell(task);
        return copy({ chat: c });
      }
      case "bot_chats.options": {
        const { conversation: c } = this.of(task);
        const { adapter_override, answer_only } = params as { adapter_override?: BotConversation["adapter_override"] | null; answer_only?: boolean };
        if (c.reply) throw { code: "conflict", message: "Stop the reply before changing these settings." } satisfies Failure;
        const own = this.bots.get(c.agent_id)!.adapter;
        const before = c.adapter_override ?? own;
        const tool = adapter_override === undefined ? before : (adapter_override ?? own);
        if ((answer_only ?? c.answer_only) && this.noAnswerOnly.includes(tool)) {
          throw { code: "invalid", message: "Choose another tool for Answer only." } satisfies Failure;
        }
        const model_cleared = tool !== before && c.model.model_from === "chat";
        if (model_cleared) c.model = { model_from: "bot", effort_from: "bot" };
        if (adapter_override === null) delete c.adapter_override;
        else if (adapter_override !== undefined) c.adapter_override = adapter_override;
        if (answer_only !== undefined) c.answer_only = answer_only;
        this.tell(task);
        return copy({ chat: c, model_cleared });
      }
      case "bot_chats.make_task": {
        const entry = this.of(task).entries.find((one) => one.seq === params.seq);
        const { task: made } = this.once(params.key as string, params.seq, () => {
          const number = 43 + this.made++;
          return { task: { id: `made-${number}`, number, title: (entry?.text ?? "").slice(0, 100), status: "todo", kind: "work", assignee_agent_id: null } };
        });
        return copy({ task: made });
      }
      case "bot_chats.clear": {
        const chat = this.of(task);
        const { conversation: c } = chat;
        if (params.confirm !== true) throw { code: "invalid", message: "Confirm deletion of the messages and files first." } satisfies Failure;
        if (params.generation !== c.generation) throw { code: "conflict", message: "This chat changed. Check it again first." } satisfies Failure;
        chat.entries = [];
        chat.whole.clear();
        delete c.reply;
        delete c.retry_seq;
        c.asks = [];
        c.generation++;
        this.add(task, "reset");
        Object.assign(c, { state: "done", unread: 0, last_read_seq: c.last_seq });
        this.tell(task);
        return copy({ chat: c });
      }
      case "bot_chats.live": {
        const chat = this.of(task);
        if (chat.run_id !== params.run_id || !chat.conversation.reply) {
          throw { code: "conflict", message: "Reload the chat for the finished reply." } satisfies Failure;
        }
        const all = new TextEncoder().encode(chat.written ?? "");
        const offset = (params.offset as number | undefined) ?? 0;
        return { text: new TextDecoder().decode(all.slice(offset)), seq: all.length, more: false };
      }
      case "bot_chats.ask_summary": {
        const { conversation: c } = this.of(task);
        if (c.start?.summary) c.start.summary = { ...c.start.summary, state: "running", problem: undefined };
        this.tell(task);
        return copy({ chat: c });
      }
      case "bot_chats.rename":
        this.change(task, { title: params.title as string, title_source: "owner" });
        return copy({ chat: this.of(task).conversation });
      case "bot_chats.archive": {
        const { conversation: c } = this.of(task);
        const { running, waiting, asks } = this.open;
        if (running + waiting + asks > 0 && !params.confirm) return copy({ archived: false, open: this.open, chat: c });
        this.change(task, { archived_at: this.now() });
        return copy({ archived: true, chat: c });
      }
      case "bot_chats.restore": {
        const { conversation: c } = this.of(task);
        delete c.archived_at;
        this.tell(task);
        return copy({ chat: c });
      }
      case "bot_chats.delete": {
        const { agent_id } = this.of(task).conversation;
        this.chats.delete(task);
        const bot = this.bots.get(agent_id)!;
        bot.archived_threads = Math.max(0, bot.archived_threads - 1);
        this.onEvent("bot_chat.changed", { agent_id, generation: 1, last_seq: 0, last_read_seq: 0, revision: ++this.revision });
        return {};
      }
      case "bot_chats.archived_threads": {
        const threads = [...this.chats.values()]
          .filter(({ conversation: c }) => c.agent_id === params.agent_id && c.archived_at !== undefined)
          .map(({ conversation: c, entries }) => ({
            task_id: c.task_id, number: c.number, title: c.title, title_source: c.title_source, state: c.state, by_bot: c.by_bot,
            last_at: entries.at(-1)?.at ?? 0, unread: 0, generation: c.generation, last_seq: c.last_seq, last_read_seq: c.last_read_seq, cost_e7: 0, unpriced: false, brought: false,
          }));
        return copy({ threads });
      }
      case "bot_chats.bring": {
        const { conversation: c } = this.of(task);
        const main = c.main_task_id ?? this.bots.get(c.agent_id)!.task_id!;
        const { key, company_id: _company, ...said } = params;
        const waited = params.result_id ? this.workBy(params.result_id) : undefined;
        if (waited && !waited.held) throw { code: "conflict", message: "This result was settled on another device." } satisfies Failure;
        const brought = this.once(key as string, said, () => ({
          entry: copy(this.add(main, "brought", { text: params.text as string, source: { task_id: task, number: c.number, title: c.title, is_main: false } })),
          in_memory: params.to_memory === true,
        }));
        this.of(task).brought = true;
        if (waited) {
          this.setWork(waited.task!.id, { held: false, answer: "brought" });
          this.begin(main);
        }
        this.tell(task);
        return { duplicate: false, ...brought };
      }
      case "bot_chats.stop_work":
      case "bot_chats.dismiss_result":
      case "bot_chats.retry_work": {
        const work = this.workBy(params.work_id);
        const id = work.task!.id;
        if (method === "bot_chats.stop_work") this.setWork(id, { state: "stopped", can_retry: true });
        else if (method === "bot_chats.dismiss_result") {
          if (!work.held) throw { code: "conflict", message: "This result was settled on another device." } satisfies Failure;
          this.setWork(id, { held: false, answer: work.state === "done" ? "dismissed" : undefined });
        } else {
          if (!work.can_retry) throw { code: "conflict", message: "This work cannot be tried again." } satisfies Failure;
          const [name, generation] = work.id!.split(":");
          this.setWork(id, {
            id: `${name}:${Number(generation) + 1}`, state: "working", held: false, can_retry: false, answer: undefined, failed: undefined,
          });
        }
        return copy({ stopped: 1, chat: this.of(this.works.get(id)!.chats[0]!).conversation });
      }
      case "bot_chats.continue_as_work": {
        const { conversation: c, entries } = this.of(task);
        const entry = entries.find((one) => one.seq === params.seq);
        if (!entry?.as_work) throw { code: "conflict", message: "It goes on as work already." } satisfies Failure;
        delete entry.as_work;
        const id = `goes-on-${params.seq}`;
        const work = botWork(id, { task: { id, number: 90, title: "Go on with it", kind: "work", status: "in_progress" } });
        this.works.set(id, { work, chats: [task] });
        this.add(task, "work", { work: [work] });
        return copy({ chat: c });
      }
      case "bot_chats.looking":
        return {};
      case "bot_chats.search": {
        const words = (params.query as string).toLowerCase().split(/\s+/).filter(Boolean);
        const hits: BotSearchHit[] = [...this.chats.values()].flatMap(({ conversation: c, entries }) =>
          entries
            .filter((entry) => entry.text && words.every((word) => entry.text!.toLowerCase().includes(word)))
            .map((entry) => ({
              agent_id: c.agent_id, bot: this.bots.get(c.agent_id)?.name ?? "", task_id: c.task_id, archived: c.archived_at !== undefined,
              seq: entry.seq, kind: entry.kind, at: entry.at, text: entry.text!, ...(c.is_main ? {} : { thread: c.title }),
            })),
        );
        return copy({ hits: hits.sort((a, b) => b.at - a.at) });
      }
      case "bot_chats.results":
        return copy({ items: this.results });
      default:
        throw { code: "internal", message: `unexpected ${method}` } satisfies Failure;
    }
  }
}

export const isFailure = (error: unknown): error is Failure =>
  typeof error === "object" && error !== null && !(error instanceof Error) && "code" in error && "message" in error;
