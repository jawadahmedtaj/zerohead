import type { AgentId, Approval, BotEntry, BotRun, BotThread, InboxItem, TaskStatus } from "../../api/types";
import type { ChatEntry, EntryOf, Hold, Quote, WorkRow } from "../../components/bots/chatTypes";
import { questionSettled } from "../../components/bots/handoffs/handoffWords";
import { needsAnswer } from "../inbox";
import { modelLabel } from "../models";
import { errorWords } from "../whatHappened";
import { askSettled, askedRow, namesOfAsk, returnedEntry } from "./handoffs";
import type { LiveReply } from "./live";
import type { OutMessage } from "./outbox";
import { threadWork, workRow } from "./rows";
import { SUMMARY_PROBLEMS } from "./start";
import { toolName } from "./wait";

/* From the entries of a conversation as the computer sends them to what its screen draws. */

/** What Continue allows, and the limit a card about it names (`plan/51` §11.3). */
const RUNS_PER_MESSAGE = 12;

export interface EntryFacts {
  bot: string;
  now: number;
  /** The names of all agents, archived and deleted ones too. */
  names: ReadonlyMap<AgentId, string>;
  /** The bot's threads, by task. Their state changes without a change of the entry. */
  threads: ReadonlyMap<string, BotThread>;
  /** The whole words of long entries that were loaded, by `seq`. */
  whole: ReadonlyMap<number, string>;
  /** The one failed or stopped reply that can be tried again. */
  retry?: number;
}

const quoteOf = (entry: BotEntry): { quote?: Quote } =>
  entry.reply_to
    ? {
        quote: {
          seq: entry.reply_to.seq,
          from: entry.reply_to.kind === "owner" ? "owner" : "bot",
          text: entry.reply_to.text,
        },
      }
    : {};

/** "Claude Code · Opus 5.6", from the run that answered. */
export function runModel(run: Pick<BotRun, "adapter" | "model">): string {
  return [run.adapter && toolName(run.adapter), run.model && modelLabel(run.model, [])].filter(Boolean).join(" · ");
}

/** Why a reply failed, as the end of a sentence, without words only a developer knows. */
export function failureWords(run: BotRun): string {
  if (run.refusal === "prompt_too_long") {
    return "the message is too long for this bot’s tool. Shorten it or send it in parts.";
  }
  if (run.refusal === "tool_unsupported") {
    if (run.purpose === "summary") return "this bot’s tool can’t do that.";
    const { sentence } = errorWords(run.error);
    return `${sentence ? `${sentence.replace(/[.\s]+$/, "")}. ` : "this tool can’t do that while it may only answer. "}Turn off Answer only, or choose another tool for this chat.`;
  }
  if (run.ended_by_time) {
    const minutes = Math.round(run.ended_by_time / 60_000);
    return `it reached ${minutes} ${minutes === 1 ? "minute" : "minutes"}, the most a reply may take.`;
  }
  const { sentence, lines, first } = errorWords(run.error);
  if (!sentence) return run.adapter ? `${toolName(run.adapter)} gave no reason.` : "no reason was given.";
  // With output of the tool, its first line says more than that it stopped.
  const said = lines.length > 0 ? first : sentence;
  return /[.!?]$/.test(said) ? said : `${said}.`;
}

function replyEntry(entry: BotEntry, run: BotRun | undefined, body: string, facts: EntryFacts): EntryOf<"reply"> {
  const state =
    !run || run.status === "succeeded" ? "done" : run.status === "cancelled" ? "stopped" : ("failed" as const);
  const from = run?.started_at ?? run?.created_at;
  return {
    kind: "reply",
    seq: entry.seq,
    created_at: entry.at,
    starred: entry.starred,
    body,
    state,
    ...quoteOf(entry),
    ...(run
      ? {
          run_id: run.id,
          model: runModel(run) || undefined,
          // Without a price it is said so, and never shown as $0.
          cost_e7: run.cost_e7 ?? null,
          unpriced: run.unpriced,
          estimated: run.estimated,
          ...(run.finished_at !== undefined && from !== undefined
            ? { seconds: Math.max(0, Math.round((run.finished_at - from) / 1000)) }
            : {}),
        }
      : {}),
    ...(state === "failed" && run ? { error: failureWords(run) } : {}),
    // It goes on as a task instead of once more from the start.
    ...(state !== "done" ? { retry: facts.retry === entry.seq && !entry.as_work } : {}),
    ...(entry.as_work ? { as_work: true } : {}),
  };
}

/** What became of an approval, in a line. */
export function approvalClosed(approval: Approval, bot: string, now: number): string | undefined {
  if (approval.status === "pending") return undefined;
  if (approval.ask) return questionSettled(askSettled(approval), bot, approval.ask.bot_name, now);
  const title = approval.title.trim() || "The request";
  const why = approval.reason?.trim();
  // Closed by the app, as when its thread was archived: nobody said yes or no.
  if (approval.decided_by === "system") return `Not answered: ${title}`;
  return `You ${approval.status === "approved" ? "approved" : "said no to"}: ${title}${why ? ` (${why})` : ""}`;
}

const ENDED = { done: "done", cancelled: "stopped", blocked: "failed" } as const;
const endedOf = (status: TaskStatus | undefined) =>
  status === "cancelled" || status === "blocked" ? ENDED[status] : ENDED.done;

const WORK_STATE: Record<TaskStatus, WorkRow["state"]> = {
  backlog: "waiting",
  todo: "waiting",
  in_progress: "working",
  in_review: "needs",
  blocked: "needs",
  done: "done",
  cancelled: "stopped",
};
const HANDOFF_STATE: Record<TaskStatus, EntryOf<"handoff">["state"]> = {
  backlog: "waiting",
  todo: "waiting",
  in_progress: "working",
  in_review: "review",
  blocked: "needs",
  done: "done",
  cancelled: "stopped",
};

/** One entry, or null for one that says nothing. */
export function chatEntry(entry: BotEntry, facts: EntryFacts): ChatEntry | null {
  const { bot, names, threads } = facts;
  const base = { seq: entry.seq, created_at: entry.at, starred: entry.starred };
  const body = facts.whole.get(entry.seq) ?? entry.text ?? "";
  const who = entry.from_agent_id && (names.get(entry.from_agent_id) ?? "Another bot");
  const { source, task } = entry;
  switch (entry.kind) {
    case "owner":
      return {
        ...base,
        kind: "owner",
        body,
        ...quoteOf(entry),
        ...(entry.invocation ? { invocation: entry.invocation } : {}),
        ...(entry.waiting ? { waiting: true } : {}),
      };
    case "reply":
      return replyEntry(entry, entry.run, body, facts);
    case "failure": {
      const { run } = entry;
      if (!run) return { ...base, kind: "failure", body: body || `${bot} could not answer.` };
      // The reply after it tells the rest.
      if (run.retried) {
        return { ...base, kind: "note", body: `${runModel(run) || "The first model"} failed, so another one answered.` };
      }
      return replyEntry(entry, run, body, facts);
    }
    case "message":
      return { ...base, kind: "from_main", body, ...(who ? { from: who } : {}) };
    case "brought":
      return { ...base, kind: "brought", body, title: source?.title ?? "a deleted thread", ...(source ? { task_id: source.task_id } : {}), ...(entry.by_itself ? { by_itself: true } : {}) };
    case "request": {
      const { approval } = entry;
      const id = entry.approval_id ?? approval?.id;
      if (!id) return null;
      const closed = approval && approvalClosed(approval, bot, facts.now);
      return {
        ...base,
        kind: "request",
        id,
        request: { type: "approval", title: approval?.title.trim() || `${bot} asks for your approval` },
        ...(closed ? { closed } : {}),
      };
    }
    case "card":
      return { ...base, kind: "card" };
    case "work": {
      if (entry.work?.length) {
        const rows = entry.work.flatMap((work) => workRow(work, threads, bot, facts.now, failureWords) ?? []);
        if (rows.length > 0) return { ...base, kind: "work", rows };
      }
      // A computer below API level 74 names only the thread.
      const thread = source && threads.get(source.task_id);
      const row: WorkRow | null = thread
        ? threadWork(thread, bot, facts.now, failureWords)
        : source
          ? // Not in the list any more, so it was archived.
            { task_id: source.task_id, title: source.title, state: "done", archived: true }
          : task
            ? { task_id: task.id, title: task.title, state: WORK_STATE[task.status], is_task: true }
            : null;
      return row ? { ...base, kind: "work", rows: [row] } : body ? { ...base, kind: "note", body } : null;
    }
    case "handoff":
      if (entry.handoff) return { ...base, kind: "handoff", ...askedRow(entry.handoff, names, facts.now, failureWords) };
      if (!task) return body ? { ...base, kind: "note", body } : null;
      return {
        ...base,
        kind: "handoff",
        task_id: task.id,
        bot: who ?? "another bot",
        what: body || task.title,
        state: HANDOFF_STATE[task.status],
      };
    case "result":
      if (entry.handoff) return { ...base, ...returnedEntry(entry, entry.handoff, body, names) };
      if (!task) return body ? { ...base, kind: "note", body } : null;
      // Without words of the work the text is zerohead's own, and says how it ended.
      if (entry.run?.status !== "succeeded" && !who) {
        return body ? { ...base, kind: "note", body, place: { to: "work", id: task.id }, place_label: "Open" } : null;
      }
      return { ...base, kind: "result", task_id: task.id, who: who ?? task.title, body, ended: endedOf(task.status) };
    case "summary":
      if (body) return { ...base, kind: "summary", body };
      if (entry.summary?.problem) {
        return {
          ...base,
          kind: "note",
          body: `Older messages could not be summarised: ${SUMMARY_PROBLEMS[entry.summary.problem]}. You still have them all.`,
        };
      }
      return null;
    case "reset":
      return { ...base, kind: "reset" };
    case "notice":
      return body ? { ...base, kind: "notice", body } : null;
    case "note":
      if (!body) return null;
      return {
        ...base,
        kind: "note",
        body,
        ...(source
          ? source.is_main
            ? { place: { to: "main" as const }, place_label: "Open the main chat" }
            : { place: { to: "thread" as const, task_id: source.task_id }, place_label: "Open" }
          : task
            ? { place: { to: "work" as const, id: task.id }, place_label: "Open" }
            : {}),
      };
    case "taken_back":
      return { ...base, kind: "note", body: "You took a message back." };
  }
}

/**
 * Maps the entries of one conversation. An entry that did not change comes out as the same object,
 * which is what lets a long chat stay as it is when one line is added.
 */
export function entryMapper(): (entries: readonly BotEntry[], facts: EntryFacts) => ChatEntry[] {
  let known = new Map<number, { deps: readonly unknown[]; entry: ChatEntry | null }>();
  return (entries, facts) => {
    const next: typeof known = new Map();
    const out: ChatEntry[] = [];
    for (const wire of entries) {
      const deps = [
        wire,
        facts.bot,
        facts.whole.get(wire.seq),
        facts.retry === wire.seq,
        wire.from_agent_id && facts.names.get(wire.from_agent_id),
        wire.kind === "work" && wire.source ? facts.threads.get(wire.source.task_id) : null,
        ...(wire.handoff ? namesOfAsk(wire.handoff, facts.names) : []),
        ...(wire.kind === "work" ? (wire.work ?? []) : []).map((work) => work.thread && facts.threads.get(work.thread.task_id)),
      ];
      const old = known.get(wire.seq);
      const made =
        old && old.deps.length === deps.length && old.deps.every((dep, i) => dep === deps[i]) ? old : { deps, entry: chatEntry(wire, facts) };
      next.set(wire.seq, made);
      if (made.entry) out.push(made.entry);
    }
    known = next;
    return out;
  };
}

/** A change to a file the bot suggests, or that was made on the computer. */
export interface FileAsk {
  id: string;
  file: string;
  added?: string;
  removed?: string;
  at: number;
  run_id?: string;
}

/** What a bot that was asked needs from the owner, under the line of its work. */
export interface NeedAsk {
  item: InboxItem;
  bot: string;
  /** The place of that line. Unset: where it was asked. */
  after?: number;
}

export interface Around {
  asks: readonly InboxItem[];
  needs?: readonly NeedAsk[];
  files: readonly FileAsk[];
  /** The status line above the message box offers Continue already. */
  limitShown: boolean;
  /** The reply being written. */
  live?: (LiveReply & { at: number }) | null;
  out: readonly OutMessage[];
  has_before: boolean;
  /** Newer entries are not loaded: what belongs at the end is left out. */
  has_after: boolean;
}

type Ask = { at: number; run_id?: string; entry: Omit<EntryOf<"request">, "seq" | "created_at"> | Omit<EntryOf<"note">, "seq" | "created_at"> };

function askOf(item: InboxItem, bot: string, limitShown: boolean): Ask["entry"] | null {
  const title = item.title.trim();
  const detail = item.body.trim() && item.body.trim() !== title ? { detail: item.body.trim() } : {};
  switch (item.kind) {
    case "question":
    case "decision":
    case "action_needed":
      return { kind: "request", id: item.id, request: { type: "question", question: title, options: item.options, ...detail } };
    case "approval":
      return item.approval_id
        ? { kind: "request", id: item.approval_id, request: { type: "approval", title: title || `${bot} asks for your approval`, ...detail } }
        : null;
    case "run_limit":
      return limitShown ? null : { kind: "request", id: item.id, request: { type: "limit", runs: RUNS_PER_MESSAGE } };
    default:
      return needsAnswer(item.kind)
        ? { kind: "note", body: title, place: { to: "request", id: item.id }, place_label: "Look" }
        : null;
  }
}

/** Is it the owner's message that is still on its way here? */
const arrived = (message: OutMessage, entries: readonly BotEntry[], taken: Set<number>): boolean => {
  const found = entries.find(
    (entry) =>
      !taken.has(entry.seq) &&
      (message.seq !== undefined
        ? entry.seq === message.seq
        : entry.kind === "owner" && entry.seq > message.after && (entry.text ?? "").trim() === message.body.trim()),
  );
  if (found) taken.add(found.seq);
  return found !== undefined;
};

/** The messages of the outbox that are not among the entries yet. */
export function stillOut(out: readonly OutMessage[], entries: readonly BotEntry[]): OutMessage[] {
  const taken = new Set<number>();
  return out.filter((message) => !arrived(message, entries, taken));
}

/**
 * Puts what is no entry between and after the entries: open questions where they were asked, the
 * reply being written, and messages on their way. Their places are fractions, so `Math.floor` of any
 * place is an entry the computer knows.
 */
export function aroundMapper(): (mapped: readonly ChatEntry[], wire: readonly BotEntry[], bot: string, around: Around) => ChatEntry[] {
  let known = new Map<string, { deps: readonly unknown[]; entry: ChatEntry }>();
  return (mapped, wire, bot, { asks, needs = [], files, limitShown, live, out, has_before, has_after }) => {
    const next: typeof known = new Map();
    const keep = (key: string, deps: readonly unknown[], make: () => ChatEntry): ChatEntry => {
      const old = known.get(key);
      const made = old && old.deps.every((dep, i) => dep === deps[i]) ? old : { deps, entry: make() };
      next.set(key, made);
      return made.entry;
    };
    const last = wire.at(-1);
    const end = last?.seq ?? 0;
    const added: ChatEntry[] = [];

    const place = (at: number, runId?: string): number | null => {
      const from =
        (runId && wire.findLast((entry) => entry.run?.id === runId)) || wire.findLast((entry) => entry.at <= at);
      // Asked after what is loaded, or before it: at the end, where it is seen.
      if (from === last) return has_after ? null : end;
      return from ? from.seq : has_before && !has_after ? end : has_before ? null : 0;
    };
    const drawn = new Set(wire.map((entry) => entry.approval_id).filter(Boolean));
    const used = new Map<number, number>();
    const put = (key: string, item: unknown, at: number, runId: string | undefined, make: (seq: number) => ChatEntry) => {
      const after = place(at, runId);
      if (after !== null) putAt(key, item, after, make);
    };
    const putAt = (key: string, item: unknown, after: number, make: (seq: number) => ChatEntry) => {
      const n = (used.get(after) ?? 0) + 1;
      used.set(after, n);
      const seq = after + 0.1 + n / 1000;
      added.push(keep(key, [item, seq, bot, limitShown], () => make(seq)));
    };
    for (const { item, bot: who, after } of needs) {
      if (item.approval_id && drawn.has(item.approval_id)) continue;
      const id = item.approval_id ?? item.id;
      const make = (seq: number): ChatEntry => ({
        kind: "request",
        seq,
        id,
        created_at: item.created_at,
        request: { type: "need", bot: who, title: item.title.trim(), approval: item.approval_id !== undefined },
      });
      if (after === undefined) put(`need:${item.id}`, item, item.created_at, item.run_id, make);
      else putAt(`need:${item.id}`, item, after, make);
    }
    const needed = new Set(needs.flatMap(({ item }) => [item.id, item.approval_id]));
    for (const item of asks) {
      if (needed.has(item.id) || (item.approval_id && needed.has(item.approval_id))) continue;
      if (item.done_at !== undefined && item.done_at !== null) continue;
      if (item.approval_id && drawn.has(item.approval_id)) continue;
      const entry = askOf(item, bot, limitShown);
      if (entry) put(`ask:${item.id}`, item, item.created_at, item.run_id, (seq) => ({ ...entry, seq, created_at: item.created_at }) as ChatEntry);
    }
    for (const file of files) {
      put(`file:${file.id}`, `${file.added}\n${file.removed}`, file.at, file.run_id, (seq) => ({
        kind: "request",
        id: file.id,
        seq,
        created_at: file.at,
        request: {
          type: "change",
          file: file.file,
          ...(file.added ? { added: file.added } : {}),
          ...(file.removed ? { removed: file.removed } : {}),
        },
      }));
    }
    if (!has_after) {
      if (live?.text) {
        const { text, at } = live;
        added.push(keep("live", [text, end], () => ({ kind: "reply", seq: end + 0.5, created_at: at, body: text, state: "writing" })));
      }
      stillOut(out, wire).forEach((message, i) => {
        const seq = end + 0.6 + i / 1000;
        added.push(
          keep(`out:${message.key}`, [message, seq], () => ({
            kind: "owner",
            seq,
            created_at: message.at,
            body: message.body,
            ...(message.quote ? { quote: message.quote } : {}),
            ...(message.state === "sent"
              ? {}
              : { delivery: { key: message.key, state: message.state, percent: message.percent, ...(message.error ? { error: message.error } : {}) } }),
          })),
        );
      });
    }
    // Its messages were deleted, so there is nothing above to speak of.
    const first = mapped[0];
    const rest =
      first?.kind === "reset" && !has_before
        ? [keep("start", [first], () => ({ kind: "note", seq: first.seq, created_at: first.created_at, body: "This chat starts here." })), ...mapped.slice(1)]
        : [...mapped];
    known = next;
    if (added.length === 0) return rest;
    return [...rest, ...added].sort((a, b) => a.seq - b.seq);
  };
}

/** A hold that a bot's own state gives, when the conversation names no reason itself. */
export function closedHold(closed: "archived" | "program" | "sandbox", bot: string): Hold {
  if (closed === "archived") return { why: "archived" };
  if (closed === "sandbox") return { why: "sandbox" };
  return {
    why: "other",
    words: `${bot} runs a program or a web service now, and those can’t chat. You can still read this.`,
    closed: true,
  };
}
