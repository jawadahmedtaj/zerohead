import type {
  Approval,
  ApprovalPayload,
  AskDecision,
  BotAsk,
  HandoffSettings,
  HandoffView,
  InboxItem,
  RunLogEntry,
} from "../api/types";
import { botRun, type Failure, type FakeBotChats } from "./botChats";

/*
 * What a computer with API level 78 answers about bots that ask each other, for the page tests and
 * the browser test. It keeps the rules the screens rely on: a question is answered once and settles
 * everywhere, `approvals.decide` refuses it, a change of the settings needs the revision it was made
 * from, and what is sent is told only by `approvals.payload`. The entries in the chat hold the same
 * object as `handoffs.get`, as on the computer.
 */

type Params = Record<string, unknown>;
const FIRST = 6_000;
const BRIEF = "Check the price on every page of our site against the price list.\n\nDon’t change the site.";

export const wireAsk = (id: string, extra: Partial<BotAsk> = {}): BotAsk => ({
  id: `${id}:1`,
  asked_by: "ada",
  bot: "bo",
  what: "Check the prices on every page",
  reply: "result",
  state: "working",
  task: { id: `task-${id}`, number: 41, title: "Check the prices on every page", kind: "work", status: "in_progress" },
  result_held: false,
  sent_at: Date.now() - 4 * 60_000,
  cost_e7: 0,
  unpriced: false,
  estimated: false,
  late: false,
  reopened: false,
  ...extra,
});

export const wireApproval = (id: string, extra: Partial<Approval> = {}): Approval => ({
  id,
  kind: "external_action",
  title: "Add a file to Google Drive",
  details: "",
  agent_id: "bo",
  run_id: "run-bo",
  task_id: "task-h1",
  blocked_task: false,
  status: "pending",
  decided_by: null,
  decided_at: null,
  reason: null,
  created_at: Date.now() - 60_000,
  updated_at: Date.now() - 60_000,
  ...extra,
});

/** How an approval says which work it was asked in. */
export const inWork = (ask: BotAsk, by: { agent_id: string; name: string }[], destination?: string): Approval["handoff"] => ({
  handoff_id: ask.id.split(":")[0]!,
  generation: 1,
  asked_by: by,
  task_id: ask.task!.id,
  task_number: ask.task!.number,
  task_title: ask.task!.title,
  ...(destination ? { destination } : {}),
});

export class FakeHandoffs {
  settings: HandoffSettings = { mode: "team", paused: false, pairs: [], revision: 1, held: 0 };
  views = new Map<string, HandoffView>();
  approvals = new Map<string, Approval>();
  /** Every word an approval sends. */
  words = new Map<string, { parts: ApprovalPayload["parts"]; hidden?: boolean }>();
  items: InboxItem[] = [];
  logs = new Map<string, RunLogEntry[]>();
  refuse = new Map<string, Failure>();
  calls: { method: string; params: Params }[] = [];
  constructor(readonly chats: FakeBotChats) {}

  private tell(event: string, data: unknown) {
    this.chats.onEvent(event, data);
  }

  private chatOf(agentId: string): string {
    return this.chats.bots.get(agentId)!.task_id!;
  }

  /** One bot asks another: a line in its chat, and everything about it. */
  ask(ask: BotAsk, view: Partial<Omit<HandoffView, "handoff">> = {}): BotAsk {
    this.views.set(ask.id, {
      handoff: ask,
      brief: BRIEF,
      files: [],
      above: [{ by: { is: "owner" }, bot: ask.asked_by, task: { id: this.chatOf(ask.asked_by), number: 1, title: "Chat", kind: "chat", status: "in_progress" } }],
      runs: ask.task ? [botRun("run-bo", { status: "running", purpose: undefined, finished_at: undefined, cost_e7: undefined })] : [],
      asked: [],
      ...view,
    });
    this.chats.add(this.chatOf(ask.asked_by), "handoff", { text: ask.what, handoff: ask, ...(ask.task ? { task: ask.task } : {}) });
    return ask;
  }

  /** Before it is sent the owner is asked. The request stands in the chat, in Needs you and on Approvals. */
  question(id: string, over: Partial<NonNullable<Approval["ask"]>> = {}, extra: Partial<BotAsk> = {}): Approval {
    const approval_id = `ap-${id}`;
    const line = wireAsk(id, { state: "asking", task: undefined, approval_id, ...extra });
    const approval = wireApproval(approval_id, {
      kind: "ask_bot",
      title: "Ada wants to ask Bo",
      agent_id: line.asked_by,
      run_id: "run-ada",
      task_id: this.chatOf(line.asked_by),
      ask: {
        handoff_id: line.id, bot_id: line.bot, bot_name: this.chats.bots.get(line.bot)?.name ?? "Bo", brief: BRIEF, reply: "result",
        because: "other_team", can_always: true, ...over,
      },
    });
    // The computer writes the request first, and the line that it was asked right after it.
    this.chats.add(this.chatOf(line.asked_by), "request", { approval_id, approval });
    this.ask(line);
    this.request(approval);
    return approval;
  }

  /** An approval, and its item in Needs you. */
  request(approval: Approval, words?: ApprovalPayload["parts"], hidden = false) {
    this.approvals.set(approval.id, approval);
    if (words) this.words.set(approval.id, { parts: words, hidden });
    this.item({ id: `item-${approval.id}`, kind: "approval", title: approval.title, agent_id: approval.agent_id, approval_id: approval.id });
    this.tell("approval.requested", { approval });
  }

  item(item: Partial<InboxItem> & Pick<InboxItem, "id" | "kind" | "title">): InboxItem {
    const at = Date.now() - 60_000;
    const made: InboxItem = { source: "system", body: "", options: [], created_at: at, updated_at: at, ...item };
    this.items.push(made);
    return made;
  }

  /** The work goes on, stops or ends. Every chat that shows it is told. */
  set(id: string, change: Partial<BotAsk>, view: Partial<Omit<HandoffView, "handoff">> = {}) {
    const found = this.view(id);
    Object.assign(found.handoff, change);
    for (const key of Object.keys(change) as (keyof BotAsk)[]) if (change[key] === undefined) delete found.handoff[key];
    Object.assign(found, view);
    this.chats.tell(this.chatOf(found.handoff.asked_by));
  }

  /** It is over, and what came back is in the chat of the bot that asked. */
  returns(id: string, text: string, state: BotAsk["state"] = "done") {
    const { handoff } = this.view(id);
    this.set(id, { state, needs: undefined, wait: undefined, ended_at: Date.now(), cost_e7: 4_200_000 }, { result: text });
    this.chats.add(this.chatOf(handoff.asked_by), "result", {
      text, handoff, from_agent_id: handoff.bot, ...(handoff.task ? { task: handoff.task } : {}),
    });
  }

  view(id: unknown): HandoffView {
    const found = this.views.get(id as string);
    if (!found) throw { code: "not_found", message: "This work does not exist." } satisfies Failure;
    return found;
  }

  private settle(approval: Approval, change: Partial<Approval>) {
    Object.assign(approval, { decided_by: "user", decided_at: Date.now(), ...change });
    for (const item of this.items) if (item.approval_id === approval.id) item.done_at = Date.now();
    for (const chat of this.chats.chats.values()) {
      for (const entry of chat.entries) if (entry.approval?.id === approval.id) entry.approval = approval;
    }
    this.tell("approval.decided", { approval: structuredClone(approval) });
    this.tell("inbox.updated", { item: this.items.find((item) => item.approval_id === approval.id) });
  }

  private change(params: Params, change: Partial<HandoffSettings>): HandoffSettings {
    if (params.expected_revision !== this.settings.revision) {
      throw { code: "conflict", message: "The setting was changed on another device." } satisfies Failure;
    }
    Object.assign(this.settings, change, { revision: this.settings.revision + 1 });
    if (change.paused === false) this.settings.held = 0;
    this.tell("handoffs.settings_changed", { revision: this.settings.revision });
    return this.settings;
  }

  /** Whether this computer answers the method. Everything else is another part's. */
  knows(method: string): boolean {
    return method.startsWith("handoffs.") || ["approvals.list", "approvals.get", "approvals.payload", "approvals.decide", "inbox.list", "inbox.answer", "runs.log"].includes(method);
  }

  answer(method: string, params: Params): unknown {
    this.calls.push({ method, params });
    const no = this.refuse.get(method);
    if (no) {
      this.refuse.delete(method);
      throw no;
    }
    const copy = <T>(value: T): T => structuredClone(value);
    const approval = () => {
      const found = this.approvals.get(params.approval_id as string);
      if (!found) throw { code: "not_found", message: "This approval does not exist." } satisfies Failure;
      return found;
    };
    switch (method) {
      case "handoffs.settings":
        return copy(this.settings);
      case "handoffs.configure":
        return copy(
          this.change(params, {
            ...(params.mode !== undefined ? { mode: params.mode as HandoffSettings["mode"] } : {}),
            ...(params.paused !== undefined ? { paused: params.paused as boolean } : {}),
          }),
        );
      case "handoffs.revoke":
        return copy(this.change(params, { pairs: this.settings.pairs.filter((pair) => pair.from_id !== params.from_id || pair.to_id !== params.to_id) }));
      case "handoffs.get":
        return copy(this.view(params.handoff_id));
      case "handoffs.stop": {
        const view = this.view(params.handoff_id);
        this.set(view.handoff.id, { state: "stopped", needs: undefined, wait: undefined, ended_at: Date.now() });
        return copy({ handoff: view.handoff });
      }
      case "handoffs.decide": {
        const found = approval();
        const decision = params.decision as AskDecision;
        const { ask } = found;
        if (!ask) throw { code: "invalid", message: "This is no question between two bots." } satisfies Failure;
        const { handoff } = this.view(ask.handoff_id);
        if (found.status !== "pending") {
          if (ask.answer !== decision) throw { code: "conflict", message: "This was answered already." } satisfies Failure;
          return copy({ approval: found, handoff });
        }
        ask.answer = decision;
        if (decision === "always") {
          this.settings.pairs.push({ from_id: found.agent_id, to_id: ask.bot_id });
          this.settings.revision++;
        }
        this.settle(found, { status: decision === "no" ? "rejected" : "approved" });
        const task = { id: `task-${handoff.id}`, number: 42, title: handoff.what, kind: "work", status: "in_progress" } as const;
        this.set(handoff.id, decision === "no" ? { state: "refused", ended_at: Date.now() } : { state: "working", task: { ...task }, sent_at: Date.now() });
        return copy({ approval: found, handoff });
      }
      case "approvals.list":
        return copy({ approvals: [...this.approvals.values()].filter((one) => params.status !== "pending" || one.status === "pending") });
      case "approvals.get":
        return copy({ approval: approval() });
      case "approvals.payload": {
        const said = this.words.get(params.approval_id as string);
        if (!said) throw { code: "invalid", message: "This request sends nothing outside." } satisfies Failure;
        const chars = said.parts.reduce((sum, { text }) => sum + [...text].length, 0);
        let left = params.whole ? Infinity : FIRST;
        const parts = said.parts.flatMap((part) => {
          if (left <= 0) return [];
          const text = [...part.text].slice(0, left).join("");
          left -= [...part.text].length;
          return [{ ...part, text }];
        });
        return { parts, more: !params.whole && chars > FIRST, hidden: said.hidden ?? false, chars } satisfies ApprovalPayload;
      }
      case "approvals.decide": {
        const found = approval();
        if (found.ask) throw { code: "invalid", message: "Answer this with Allow once, Always allow or No." } satisfies Failure;
        if (found.status !== "pending") throw { code: "conflict", message: "This was decided already." } satisfies Failure;
        this.settle(found, { status: params.decision as Approval["status"], reason: (params.reason as string | undefined) ?? null });
        return copy({ approval: found });
      }
      case "inbox.list": {
        const items = this.items.filter((item) => !item.done_at || Date.now() - item.done_at < 60_000);
        return copy({ items, unread_count: items.filter((item) => !item.read_at).length, needs_count: items.filter((item) => !item.done_at).length });
      }
      case "inbox.answer": {
        const item = this.items.find((one) => one.id === params.item_id);
        if (!item) throw { code: "not_found", message: "This question ended." } satisfies Failure;
        item.done_at = Date.now();
        this.tell("inbox.updated", { item: copy(item) });
        return copy({ item });
      }
      case "runs.log":
        return copy({ entries: this.logs.get(params.run_id as string) ?? [] });
      default:
        throw { code: "internal", message: `unexpected ${method}` } satisfies Failure;
    }
  }
}
