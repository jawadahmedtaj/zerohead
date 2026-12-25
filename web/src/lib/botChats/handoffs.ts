import type {
  Agent,
  AgentId,
  Approval,
  ApprovalPayload,
  BotAsk,
  BotEntry,
  BotRun,
  BotWait,
  HandoffAbove,
  HandoffNeed,
  HandoffView,
  InboxItem,
} from "../../api/types";
import type { ChatEntry, EntryOf } from "../../components/bots/chatTypes";
import type { HandoffPermissionProps } from "../../components/bots/handoffs/HandoffPermission";
import type {
  AskedAbove,
  AskedRow,
  AskedView,
  AskedWait,
  OutsideAction,
  OutsideContent,
  QuestionAnswer,
  Settled,
} from "../../components/bots/handoffs/handoffTypes";
import type { StopReach } from "../../components/bots/handoffs/handoffWords";
import type { Go } from "../../components/bots/types";
import { STEP_WORDS } from "./rows";
import { waitHold } from "./wait";

/* From work one bot asked another for, as the computer sends it, to what its parts draw (`plan/51` §5). */

/** How much more **Continue** allows (`roots.continue`). */
const CONTINUE_ALLOWS = 12;

export type Names = ReadonlyMap<AgentId, string>;
export const nameIn = (names: Names, id: AgentId): string => names.get(id) ?? "Another bot";

const OVER: ReadonlySet<BotAsk["state"]> = new Set(["done", "failed", "stopped", "refused", "archived", "deleted"]);
export const askIsOver = (ask: Pick<BotAsk, "state">): boolean => OVER.has(ask.state);

/** What it waits for, in the words of the line. A reason of a normal chat keeps its own. */
function waitOf(wait: BotWait, bot: string, now: number): AskedWait | null {
  // It starts in a moment, which the line says without a reason.
  if (wait.why === "next_pass") return null;
  if (wait.why === "lane_busy" || wait.why === "threads_busy") return { for: "turn" };
  const hold = waitHold(wait, bot, now);
  switch (hold.why) {
    case "limit":
      return { for: "limit", runs: hold.runs, more: CONTINUE_ALLOWS };
    case "usage":
      return { for: "usage", tool: hold.tool, resets_at: hold.resets_at };
    case "budget":
      return { for: "budget", ...(hold.whose ? { whose: hold.whose } : {}) };
    case "room":
      return { for: "room" };
    case "tool":
      return { for: "tool", tool: hold.tool };
    case "paused":
      return { for: "paused" };
    case "sandbox":
      return {
        for: "other",
        words: `${bot} may only work in a sandbox, and this work has none.`,
        needs_you: true,
      };
    case "other":
      return {
        for: "other",
        words: hold.words,
        ...(hold.needs_you ? { needs_you: true } : {}),
        ...(hold.button && hold.place ? { button: { word: hold.button, place: hold.place } } : {}),
      };
    default:
      return null;
  }
}

function needOf({ kind, title }: HandoffNeed): AskedWait {
  const what = title.trim() ? { what: title.trim().replace(/[.!]$/, "") } : {};
  if (kind === "approval") return { for: "approval", ...what };
  if (kind === "question" || kind === "decision") return { for: "question", ...what };
  return { for: "action", ...what };
}

export function askedRow(ask: BotAsk, names: Names, now: number, why: (run: BotRun) => string): AskedRow {
  const { state, task, sent_at, ended_at } = ask;
  const bot = nameIn(names, ask.bot);
  const over = askIsOver(ask);
  const wait: AskedWait | null =
    state === "asking" ? { for: "yes" } : over ? null : ask.needs ? needOf(ask.needs) : ask.wait && state !== "working" ? waitOf(ask.wait, bot, now) : null;
  const detail =
    state === "failed" && ask.failed ? why(ask.failed) : state === "working" && ask.step ? STEP_WORDS[ask.step] : undefined;
  return {
    id: ask.id,
    ...(task ? { task_id: task.id } : {}),
    bot,
    what: ask.what,
    state,
    reply: ask.reply,
    ...(wait ? { wait } : {}),
    ...(detail ? { detail } : {}),
    ...(state === "working" ? { since: sent_at } : {}),
    ...(over && ended_at !== undefined && state !== "refused" ? { seconds: Math.max(0, Math.round((ended_at - sent_at) / 1000)) } : {}),
    // Nothing spent and nothing unknown is no fact. An unknown price is one, and it is never $0.
    ...(ask.cost_e7 > 0 || ask.unpriced ? { cost_e7: ask.cost_e7 || null, unpriced: ask.unpriced, estimated: ask.estimated } : {}),
    ...(ask.stopped_by ? { stopped_by: nameIn(names, ask.stopped_by) } : {}),
    ...(ask.late ? { late: true } : {}),
    ...(ask.reopened ? { reopened: true } : {}),
    ...(ask.result_held ? { result_held: true } : {}),
  };
}

/** What came back. Without words of the bot the text is zerohead's own, and it says how it ended. */
export function returnedEntry(entry: BotEntry, ask: BotAsk, body: string, names: Names): Omit<EntryOf<"result">, "seq" | "created_at" | "starred"> {
  const ended = ask.state === "failed" || ask.state === "stopped" || ask.state === "archived" || ask.state === "deleted" ? ask.state : "done";
  return {
    kind: "result",
    id: ask.id,
    task_id: ask.task?.id ?? entry.task?.id ?? "",
    who: nameIn(names, entry.from_agent_id ?? ask.bot),
    body,
    ended,
    reply: ask.reply,
    ...(ask.cost_e7 > 0 || ask.unpriced ? { cost_e7: ask.cost_e7 || null, unpriced: ask.unpriced, estimated: ask.estimated } : {}),
  };
}

/** The names a line about it is made of, to know when it must be drawn again. */
export const namesOfAsk = (ask: BotAsk, names: Names) => [names.get(ask.bot), ask.stopped_by && names.get(ask.stopped_by)];

/**
 * Puts what a bot asked several others in one reply into one entry. The computer writes one entry
 * for each, right after another. The group stands at the place of the last, so that reading it reads
 * all of them. A group that did not change is the same object again.
 */
export function askGrouper(): (mapped: readonly ChatEntry[]) => ChatEntry[] {
  let known = new Map<number, { parts: readonly ChatEntry[]; entry: ChatEntry }>();
  return (mapped) => {
    const next: typeof known = new Map();
    const out: ChatEntry[] = [];
    for (let i = 0; i < mapped.length; ) {
      const first = mapped[i]!;
      let end = i + 1;
      // Without an ID it is from an older computer, which had no groups.
      if (first.kind === "handoff" && first.id) {
        while (mapped[end]?.kind === "handoff") end++;
      }
      if (end === i + 1) {
        out.push(first);
      } else {
        const parts = mapped.slice(i, end) as EntryOf<"handoff">[];
        const last = parts.at(-1)!;
        const old = known.get(first.seq);
        const same = old && old.parts.length === parts.length && old.parts.every((part, n) => part === parts[n]);
        const made = same ? old : { parts, entry: { ...last, created_at: first.created_at, group: parts, seqs: parts.map((part) => part.seq) } };
        next.set(first.seq, made);
        out.push(made.entry);
      }
      i = end;
    }
    known = next;
    return out;
  };
}

/** The ID without its try. */
const askOfId = (id: string) => id.split(":")[0];

/**
 * The computer writes the question whether one bot may ask another as a request of its own, right
 * before the line that says it was asked. That line and the card under it say it already, and
 * between two lines it would keep them out of one group. The same list again when there is none.
 */
export function withoutQuestions(entries: readonly BotEntry[]): readonly BotEntry[] {
  const lines = entries.flatMap(({ handoff }) => (handoff ? [handoff] : []));
  if (lines.length === 0) return entries;
  const asked = new Set(lines.map(({ id }) => askOfId(id)));
  const waiting = new Set(lines.map(({ approval_id }) => approval_id));
  const kept = entries.filter(
    ({ kind, approval, approval_id }) =>
      kind !== "request" ||
      !(approval?.ask ? asked.has(askOfId(approval.ask.handoff_id)) : approval_id !== undefined && waiting.has(approval_id)),
  );
  return kept.length === entries.length ? entries : kept;
}

/** The entry that stands for a place: its group, or the line after a question that is not drawn. */
export function drawnSeq(entries: readonly ChatEntry[], seq: number): number {
  const line = (at: number) => entries.find((entry) => entry.seq === at || (entry.kind === "handoff" && entry.seqs?.includes(at)));
  const next = line(seq + 1);
  return (line(seq) ?? (next?.kind === "handoff" ? next : undefined))?.seq ?? seq;
}

/** Who asked whom above it. `link` leads to the chat, the task or the work it was said in. */
export function askedAbove(above: readonly HandoffAbove[], names: Names, link: (step: HandoffAbove) => Go): AskedAbove[] {
  return above.map((step) => ({
    by: step.by.is === "bot" ? { is: "bot", name: nameIn(names, step.by.agent_id) } : step.by,
    bot: nameIn(names, step.bot),
    go: link(step),
  }));
}

export function askedView(
  view: HandoffView,
  { names, now, why, story, above }: {
    names: Names;
    now: number;
    why: (run: BotRun) => string;
    story: AskedView["story"];
    above: AskedView["above"];
  },
): AskedView {
  const { handoff } = view;
  return {
    ...askedRow(handoff, names, now, why),
    asker: nameIn(names, handoff.asked_by),
    ...(handoff.task ? { number: handoff.task.number } : {}),
    sent_at: handoff.sent_at,
    brief: view.brief,
    ...(view.done_when?.trim() ? { done_when: view.done_when } : {}),
    files: view.files.map(({ id, title, caption, url }) => ({ id, title, ...(caption ? { caption } : {}), ...(url ? { url } : {}) })),
    above,
    story,
    ...(view.result ? { result: view.result } : {}),
    // Known only with the whole of it: work that ended and cost nothing has a price, and it is none.
    ...(askIsOver(handoff) && handoff.cost_e7 === 0 && !handoff.unpriced ? { cost_e7: 0 } : {}),
  };
}

/** What stops together with it. Without the whole of it only what the line knows. */
export function stopReach(ask: BotAsk, view: HandoffView | undefined, names: Names): StopReach {
  const below = (view?.asked ?? []).filter((one) => !askIsOver(one));
  const asks = [ask, ...below].filter((one) => one.needs || one.state === "asking").length;
  return {
    bot: nameIn(names, ask.bot),
    asker: nameIn(names, ask.asked_by),
    below: [...new Set(below.filter((one) => one.state !== "asking").map((one) => nameIn(names, one.bot)))],
    requests: asks,
  };
}

// ---- The question whether one bot may ask another -----------------------------

const WHY = {
  other_team: (asker: string, bot: string): string => `${bot} is not in the team of ${asker}, so you are asked.`,
  on_its_own: (): string => "One of the two works on its own, so you are asked.",
  // Said by the card itself, with what it means.
  program: (): undefined => undefined,
  low_trust: (asker: string): string => `${asker} has low trust, so you are asked every time. Read what it wants to send.`,
};

/** What the owner is asked, for its card. Null for every other approval. */
export function askQuestion(
  approval: Approval,
  asker: string,
  agentsById?: ReadonlyMap<AgentId, Pick<Agent, "adapter" | "name">>,
): Omit<HandoffPermissionProps, "now" | "main" | "onAnswer"> | null {
  const { ask } = approval;
  if (!ask) return null;
  const bot = agentsById?.get(ask.bot_id);
  const name = bot?.name ?? ask.bot_name;
  // Low trust is said first, and the bot that would get it can still be the owner's own program.
  const program = ask.because === "program" || bot?.adapter === "process" || bot?.adapter === "http";
  return {
    asker,
    bot: name,
    kind: !program || ask.because === "other_team" || ask.because === "on_its_own" ? "bot" : bot?.adapter === "http" ? "service" : "script",
    always: ask.can_always,
    why: WHY[ask.because](asker, name),
    brief: ask.brief,
    ...(ask.done_when?.trim() ? { done_when: ask.done_when } : {}),
    files: (ask.files ?? []).map(({ title, caption, url }, i) => ({ id: `${i}`, title, ...(caption ? { caption } : {}), ...(url ? { url } : {}) })),
    ...(approval.status === "pending" ? {} : { settled: askSettled(approval) }),
  };
}

export function askSettled(approval: Approval): Settled<QuestionAnswer | "ended"> {
  return {
    answer: approval.ask?.answer ?? "ended",
    ...(approval.decided_at ? { at: approval.decided_at } : {}),
  };
}

// ---- A step outside in work another bot asked for -------------------------------

/** It goes out, in work another bot asked for: then every word of it is shown before Approve. */
export const isAskedOutside = (approval: Pick<Approval, "handoff">): boolean => approval.handoff?.destination !== undefined;

export function outsideAction(
  approval: Approval,
  bot: string,
  payload: ApprovalPayload | undefined,
  content: OutsideContent,
): OutsideAction | null {
  const { handoff } = approval;
  if (!handoff) return null;
  return {
    id: approval.id,
    title: approval.title.trim() || `${bot} asks for your approval`,
    bot,
    for: handoff.asked_by.map(({ name }) => name),
    task: handoff.task_title,
    task_number: handoff.task_number,
    to: handoff.destination ?? "Nowhere",
    sends: (payload?.parts ?? []).map(({ label, text }) => ({ ...(label ? { label: fieldWords(label) } : {}), text })),
    ...(payload?.hidden ? { hidden: true } : {}),
    content,
  };
}

/** "file_name" as "File name". A name that is no plain word stays as it is. */
export const fieldWords = (label: string): string =>
  /^[a-z][a-z0-9_]*$/.test(label) ? label.charAt(0).toUpperCase() + label.slice(1).replace(/_+/g, " ") : label;

export function outsideAnswer(approval: Approval): Settled<"approved" | "rejected" | "ended"> | undefined {
  if (approval.status === "pending") return undefined;
  return {
    answer: approval.decided_by === "system" ? "ended" : approval.status === "approved" ? "approved" : "rejected",
    ...(approval.decided_at ? { at: approval.decided_at } : {}),
  };
}

// ---- What a bot that was asked needs from the owner -------------------------------

/**
 * What this hand-off asks the owner now, as its item in the Inbox: whether it may be sent, or what
 * the bot needs in the work. One that is not in the list yet says what the line knows.
 */
export function openNeed(ask: BotAsk, items: readonly InboxItem[] | undefined): InboxItem | null {
  const { state, approval_id, needs, bot, asked_by, sent_at } = ask;
  const made = (item: Pick<InboxItem, "id" | "kind" | "title"> & Partial<InboxItem>): InboxItem => ({
    source: "system", body: "", options: [], created_at: sent_at, updated_at: sent_at, ...item,
  });
  if (state === "asking" && approval_id) {
    return (
      items?.find((item) => item.approval_id === approval_id) ??
      made({ id: `ask:${approval_id}`, kind: "approval", title: "", agent_id: asked_by, approval_id })
    );
  }
  if (state !== "needs" || !needs) return null;
  const { item_id: id, kind, title, approval_id: approval, task_id } = needs;
  const item = items?.find((one) => one.id === id);
  if (item?.done_at) return null;
  return item ?? made({ id, kind, title, agent_id: bot, ...(approval ? { approval_id: approval } : {}), ...(task_id ? { task_id } : {}) });
}
