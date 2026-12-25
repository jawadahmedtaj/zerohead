import { describe, expect, it } from "vitest";
import type { BotAsk, BotWait, HandoffView, InboxItem } from "../../api/types";
import type { ChatEntry } from "../../components/bots/chatTypes";
import { askedLine } from "../../components/bots/handoffs/handoffWords";
import { botEntry, botRun } from "../../test/botChats";
import { inWork, wireApproval, wireAsk } from "../../test/handoffsComputer";
import { aroundMapper, approvalClosed, chatEntry, entryMapper, failureWords } from "./entries";
import { chatPath, readChatAddress } from "./address";
import {
  askGrouper,
  askQuestion,
  askedAbove,
  askedRow,
  askedView,
  drawnSeq,
  fieldWords,
  isAskedOutside,
  openNeed,
  outsideAction,
  outsideAnswer,
  returnedEntry,
  stopReach,
  withoutQuestions,
} from "./handoffs";

const NOW = new Date(2026, 11, 24, 9, 42).getTime();
const NAMES = new Map([["ada", "Ada"], ["bo", "Bo"], ["cy", "Cy"]]);
const ask = (extra: Partial<BotAsk> = {}) => wireAsk("h", { sent_at: NOW - 240_000, ...extra });
const line = (extra: Partial<BotAsk>) => askedLine(askedRow(ask(extra), NAMES, NOW, failureWords), "Ada", NOW);
const root = { id: "r", agent_id: "ada", kind: "owner", used: 12, allowed: 12, revision: 3 } as unknown as Extract<BotWait, { why: "run_limit" }>["root"];
const need = (kind: InboxItem["kind"], title: string) => ({ state: "needs", needs: { kind, item_id: "i", title } }) as const;

describe("the line of work a bot was asked for", () => {
  it.each<[string, Partial<BotAsk>, string, string, string | undefined, boolean]>([
    ["asking", { state: "asking", task: undefined, approval_id: "a" }, "Waiting for your yes", "needs", undefined, false],
    ["about to start", { state: "waiting", wait: { why: "next_pass" } }, "Waiting for its turn. It starts by itself.", "still", undefined, true],
    ["another run first", { state: "waiting", wait: { why: "lane_busy", run_id: "r" } }, "Waiting: Bo does other work first. It starts by itself.", "still", undefined, true],
    ["the computer is full", { state: "waiting", wait: { why: "computer_full", max_runs: 2 } }, "Waiting: this computer already does as much at once as you allow. It starts by itself.", "still", "Change the limit", true],
    ["no usage", { state: "held", wait: { why: "usage_full", adapter: "claude_code", until: new Date(2026, 11, 24, 14).getTime() } }, "Claude Code has no usage left until 14:00. It goes on by itself then.", "still", undefined, true],
    ["its budget", { state: "held", wait: { why: "budget_reached", budget_id: "b", scope: "agent" } }, "Bo’s monthly budget is used up. The work is kept and goes on when there is room.", "needs", "Raise budget", true],
    ["the company's", { state: "held", wait: { why: "budget_reached", budget_id: "b", scope: "company" } }, "The company’s monthly budget is used up. The work is kept and goes on when there is room.", "needs", "Raise budget", true],
    ["the limit", { state: "held", wait: { why: "run_limit", root } }, "The bots worked 12 times on your message, which is the limit. Continue allows 12 more.", "needs", "Continue", true],
    ["no tool", { state: "waiting", wait: { why: "not_connected", adapter: "codex" } }, "Codex is not connected, so Bo can’t work.", "needs", "Open Agent tools", true],
    ["paused", { state: "waiting", wait: { why: "paused" } }, "Bo is paused. It goes on once you resume Bo.", "still", "Resume", true],
    ["a sandbox", { state: "waiting", wait: { why: "sandbox_required" } }, "Bo may only work in a sandbox, and this work has none.", "needs", undefined, true],
    ["a spend fault", { state: "waiting", wait: { why: "spend_fault" } }, "What was spent could not be recorded, so nothing starts until you have looked at it.", "needs", "Open Spending", true],
    ["working", { state: "working", step: "searching" }, "Working, 4 min: Searching", "working", undefined, true],
    ["an approval", need("approval", "Add a file to Google Drive."), "Waiting on you: Add a file to Google Drive", "needs", undefined, true],
    ["a question", need("question", "Which list?"), "Bo asks you: Which list?", "needs", undefined, true],
    ["a takeover", need("action_needed", "Sign in to the shop"), "Bo needs you: Sign in to the shop", "needs", undefined, true],
    ["in review", { state: "review" }, "In review, waiting on you", "needs", undefined, true],
    ["finished", { state: "done", ended_at: NOW, cost_e7: 4_200_000 }, "Finished in 4 min · $0.42", "still", undefined, false],
    ["finished without a price", { state: "done", ended_at: NOW, unpriced: true }, "Finished in 4 min · Price not known", "still", undefined, false],
    ["finished with an estimate", { state: "done", ended_at: NOW, cost_e7: 4_200_000, estimated: true }, "Finished in 4 min · About $0.42", "still", undefined, false],
    ["finished with a part unknown", { state: "done", ended_at: NOW, cost_e7: 4_200_000, unpriced: true }, "Finished in 4 min · At least $0.42", "still", undefined, false],
    ["advice", { state: "done", ended_at: NOW, reply: "advice" }, "Gave advice in 4 min", "still", undefined, false],
    ["its result waits", { state: "done", ended_at: NOW, result_held: true }, "Finished in 4 min", "still", "Open the setting", false],
    ["failed", { state: "failed", ended_at: NOW, failed: botRun("r", { status: "failed", error: "Claude Code lost its connection" }) }, "Failed after 4 min: Claude Code lost its connection.", "still", undefined, false],
    ["stopped by the owner", { state: "stopped", ended_at: NOW }, "You stopped this after 4 min", "still", undefined, false],
    ["stopped by the bot that asked", { state: "stopped", ended_at: NOW, stopped_by: "ada" }, "Ada stopped this after 4 min", "still", undefined, false],
    ["refused", { state: "refused", task: undefined, ended_at: NOW }, "You said no, so Bo was not asked", "still", undefined, false],
    ["archived", { state: "archived", ended_at: NOW }, "Bo was archived, so this ended without a result", "still", undefined, false],
    ["deleted", { state: "deleted", bot: "gone", ended_at: NOW }, "Another bot was deleted, so this ended without a result", "still", undefined, false],
  ])("%s", (_name, extra, words, tone, button, stop) => {
    const said = line(extra);
    expect([said.words, said.tone, said.button?.word, said.stop]).toEqual([words, tone, button, stop]);
    expect(said.words).not.toMatch(/\$0(?!\.)/);
  });

  it("says that it takes long, was opened again, and that its result waits", () => {
    expect(line({ late: true }).more).toMatch(/more than 24 hours/);
    expect(line({ state: "done", reopened: true }).more).toBe("Its task was opened again later. Ada is not told.");
    expect(line({ state: "done", result_held: true }).more).toBe("You paused bots that ask each other, so Ada gets this when you turn it on again.");
  });

  it("lets the time go on without a new row", () => {
    const row = askedRow(ask(), NAMES, NOW, failureWords);
    expect(askedLine(row, "Ada", NOW + 60_000).words).toBe("Working, 5 min");
  });
});

describe("the entries of the chat", () => {
  const facts = { bot: "Ada", now: NOW, names: NAMES, threads: new Map(), whole: new Map() };
  const handoff = (seq: number, extra: Partial<BotAsk> = {}) => botEntry(seq, "handoff", { text: "Look", handoff: wireAsk(`h${seq}`, extra) });

  it("has the work with its own ID, and what came back with the name of the bot", () => {
    expect(chatEntry(handoff(3), facts)).toMatchObject({ kind: "handoff", id: "h3:1", task_id: "task-h3", bot: "Bo", state: "working" });
    const back = botEntry(4, "result", { text: "Three are wrong.", from_agent_id: "bo", handoff: wireAsk("h3", { state: "done", cost_e7: 1 }) });
    expect(chatEntry(back, facts)).toMatchObject({ kind: "result", id: "h3:1", who: "Bo", body: "Three are wrong.", ended: "done" });
    expect(returnedEntry(back, wireAsk("h", { state: "deleted" }), "", NAMES)).toMatchObject({ ended: "deleted", body: "" });
  });

  it("keeps the same object until the work changes, or a name in it", () => {
    const map = entryMapper();
    const wire = [handoff(1), handoff(2)];
    const first = map(wire, facts);
    expect(map(wire, facts)[0]).toBe(first[0]);
    const next = map([wire[0]!, handoff(2, { state: "done" })], facts);
    expect(next[0]).toBe(first[0]);
    expect(next[1]).not.toBe(first[1]);
    expect(map(wire, { ...facts, names: new Map([...NAMES, ["bo", "Bob"]]) })[0]).toMatchObject({ bot: "Bob" });
  });

  it("puts what was asked in one reply together, at the place of the last", () => {
    const map = entryMapper();
    const group = askGrouper();
    const wire = [botEntry(1, "owner", { text: "Go" }), handoff(2), handoff(3), botEntry(4, "reply", { text: "Asked." }), handoff(5)];
    const out = group(map(wire, facts));
    expect(out.map((entry) => entry.seq)).toEqual([1, 3, 4, 5]);
    expect(out[1]).toMatchObject({ kind: "handoff", seqs: [2, 3], group: [{ id: "h2:1" }, { id: "h3:1" }] });
    expect(out[3]).not.toHaveProperty("group");
    expect([2, 3, 4, 9].map((seq) => drawnSeq(out, seq))).toEqual([3, 3, 4, 9]);
    // Nothing changed, so the group is the same object, and one more line keeps the others.
    expect(group(map(wire, facts))[1]).toBe(out[1]);
    expect(group(map([...wire, handoff(6)], facts)).at(-1)).toMatchObject({ seqs: [5, 6] });
  });

  it("leaves out the question before each line, which would keep them apart", () => {
    const question = (seq: number, id: string, status: "pending" | "approved" = "pending") =>
      botEntry(seq, "request", {
        approval_id: `a-${id}`,
        approval: wireApproval(`a-${id}`, {
          kind: "ask_bot", agent_id: "ada", status,
          ask: { handoff_id: `${id}:1`, bot_id: "bo", bot_name: "Bo", brief: "Look", reply: "result", because: "low_trust", can_always: false },
        }),
      });
    const other = botEntry(6, "request", { approval_id: "b", approval: wireApproval("b") });
    const wire = [question(1, "h2", "approved"), handoff(2), question(3, "h4"), handoff(4, { state: "asking", approval_id: "a-h4" }), other];
    const kept = withoutQuestions(wire);
    expect(kept.map(({ seq }) => seq)).toEqual([2, 4, 6]);
    const out = askGrouper()(entryMapper()(kept, facts));
    expect(out[0]).toMatchObject({ kind: "handoff", seqs: [2, 4] });
    // A link to the question leads to the line that has its card.
    expect([1, 3].map((seq) => drawnSeq(out, seq))).toEqual([4, 4]);
    // One without its line stays, and a list without any is the same one.
    expect(withoutQuestions([question(1, "gone"), handoff(2)])).toHaveLength(2);
    const plain = [handoff(2), other];
    expect(withoutQuestions(plain)).toBe(plain);
  });

  it("leaves the hand-offs of an older computer as they are", () => {
    const old: ChatEntry[] = [1, 2].map((seq) => ({ seq, created_at: 0, kind: "handoff", task_id: `${seq}`, bot: "Bo", what: "Look", state: "done" }));
    expect(askGrouper()(old)).toEqual(old);
  });

  it("puts what a bot needs under the line of its work, once", () => {
    const wire = [handoff(1), botEntry(2, "reply", { text: "Asked." })];
    const mapped = entryMapper()(wire, facts);
    const item = openNeed(wire[0]!.handoff!, []) ?? openNeed(wireAsk("h1", { state: "needs", needs: { kind: "question", item_id: "q", title: "Which list?" } }), undefined)!;
    const around = { files: [], limitShown: false, out: [], has_before: false, has_after: false };
    const out = aroundMapper()(mapped, wire, "Ada", { ...around, asks: [item], needs: [{ item, bot: "Bo", after: 1 }] });
    expect(out.map((entry) => entry.kind)).toEqual(["handoff", "request", "reply"]);
    expect(out[1]).toMatchObject({ id: "q", request: { type: "need", bot: "Bo", title: "Which list?", approval: false } });
  });

  it("does not draw an approval twice that has its own line already", () => {
    const wire = [handoff(1), botEntry(2, "request", { approval_id: "a", approval: wireApproval("a") })];
    const mapped = entryMapper()(wire, facts);
    const item = openNeed(wireAsk("h1", { state: "asking", approval_id: "a" }), undefined)!;
    const out = aroundMapper()(mapped, wire, "Ada", { asks: [], needs: [{ item, bot: "Ada", after: 1 }], files: [], limitShown: false, out: [], has_before: false, has_after: false });
    expect(out).toHaveLength(2);
  });
});

describe("what the owner is asked", () => {
  it("is the question while it may not be sent, and the need after that", () => {
    const asking = wireAsk("h", { state: "asking", approval_id: "a" });
    expect(openNeed(asking, undefined)).toMatchObject({ kind: "approval", approval_id: "a", agent_id: "ada" });
    const known = { id: "i", kind: "question", title: "Which?", options: ["A", "B"] } as unknown as InboxItem;
    const needs = wireAsk("h", need("question", "Which?"));
    expect(openNeed(needs, [known])).toBe(known);
    expect(openNeed(needs, [])).toMatchObject({ id: "i", title: "Which?", agent_id: "bo", options: [] });
    expect(openNeed(needs, [{ ...known, done_at: 1 }])).toBeNull();
    expect(openNeed(wireAsk("h"), [known])).toBeNull();
  });

  const question = (over: object = {}, extra: object = {}) =>
    wireApproval("a", {
      kind: "ask_bot", agent_id: "ada", ...extra,
      ask: { handoff_id: "h:1", bot_id: "bo", bot_name: "Bo", brief: "Look", reply: "result", because: "other_team", can_always: true, files: [{ kind: "link", title: "prices.pdf", caption: "Of Monday", url: "https://example.com/a?b=c" }], ...over },
    });

  it.each([
    [{}, "bot", true, "Bo is not in the team of Ada, so you are asked."],
    [{ because: "on_its_own" }, "bot", true, "One of the two works on its own, so you are asked."],
    [{ because: "program", can_always: false }, "script", false, undefined],
    [{ because: "low_trust", can_always: false }, "bot", false, "Ada has low trust, so you are asked every time. Read what it wants to send."],
  ])("%o", (over, kind, always, why) => {
    expect(askQuestion(question(over), "Ada")).toMatchObject({ kind, always, brief: "Look", files: [{ title: "prices.pdf", caption: "Of Monday", url: "https://example.com/a?b=c" }] });
    expect(askQuestion(question(over), "Ada")?.why).toBe(why);
  });

  it("knows a web service, and nothing about any other approval", () => {
    const agents = new Map([["bo", { name: "Bo", adapter: "http" as const }]]);
    expect(askQuestion(question({ because: "program", can_always: false }), "Ada", agents)?.kind).toBe("service");
    // Low trust is the reason, and that the words go to a web service is said too.
    expect(askQuestion(question({ because: "low_trust", can_always: false }), "Ada", agents)).toMatchObject({ kind: "service", always: false });
    expect(askQuestion(wireApproval("a"), "Ada")).toBeNull();
  });

  it("says in the chat what became of it", () => {
    const at = new Date(2026, 11, 24, 9, 40).getTime();
    expect(approvalClosed(question({ answer: "always" }, { status: "approved", decided_at: at }), "Ada", NOW)).toBe("You let Ada always ask Bo, 9:40.");
    expect(approvalClosed(question({}, { status: "rejected", decided_by: "system", decided_at: at }), "Ada", NOW)).toBe(
      "Ada no longer asks Bo. The question ended without an answer.",
    );
    expect(approvalClosed(question(), "Ada", NOW)).toBeUndefined();
  });
});

describe("a step outside in such work", () => {
  const work = wireAsk("h1");
  const approval = wireApproval("a", { handoff: inWork(work, [{ agent_id: "ada", name: "Ada" }], "Google Drive") });
  it("has who asked, for which task, where it goes and the words as they are", () => {
    const parts = [{ label: "file_name", text: "Prices" }, { text: "  as it is \n" }];
    const action = outsideAction(approval, "Bo", { parts, more: false, hidden: true, chars: 9 }, { state: "ready" });
    expect(action).toMatchObject({
      bot: "Bo", for: ["Ada"], task: "Check the prices on every page", task_number: 41, to: "Google Drive", hidden: true,
      sends: [{ label: "File name", text: "Prices" }, { text: "  as it is \n" }],
    });
  });
  it("is only one that goes out", () => {
    expect(isAskedOutside(approval)).toBe(true);
    expect(isAskedOutside(wireApproval("a", { handoff: inWork(work, []) }))).toBe(false);
    expect(isAskedOutside(wireApproval("a"))).toBe(false);
  });
  it("says what became of it", () => {
    expect(outsideAnswer(approval)).toBeUndefined();
    expect(outsideAnswer({ ...approval, status: "approved", decided_by: "user", decided_at: 5 })).toEqual({ answer: "approved", at: 5 });
    expect(outsideAnswer({ ...approval, status: "rejected", decided_by: "system" })).toEqual({ answer: "ended" });
  });
  it("leaves a name that is no word as it is", () => {
    expect(["to", "parent_id", "Subject", "x-y"].map(fieldWords)).toEqual(["To", "Parent id", "Subject", "x-y"]);
  });
});

describe("the work, opened", () => {
  const view: HandoffView = {
    handoff: ask({ state: "done", ended_at: NOW }), brief: "Look", files: [], runs: [], result: "Fine.",
    above: [
      { by: { is: "routine", title: "Mondays" }, bot: "ada" },
      { by: { is: "bot", agent_id: "ada" }, bot: "bo", handoff_id: "h0:1" },
      { by: { is: "other" }, bot: "cy" },
    ],
    asked: [wireAsk("c", { bot: "cy", needs: { kind: "approval", item_id: "i", title: "Send" }, state: "needs" }), wireAsk("d", { bot: "cy", state: "done" })],
  };
  it("names everybody, and says no price only when there is none to say", () => {
    const above = askedAbove(view.above, NAMES, (step) => (step.handoff_id ? { href: step.handoff_id } : {}));
    expect(above).toEqual([
      { by: { is: "routine", title: "Mondays" }, bot: "Ada", go: {} },
      { by: { is: "bot", name: "Ada" }, bot: "Bo", go: { href: "h0:1" } },
      { by: { is: "other" }, bot: "Cy", go: {} },
    ]);
    const shown = askedView(view, { names: NAMES, now: NOW, why: failureWords, story: [], above });
    expect(shown).toMatchObject({ asker: "Ada", bot: "Bo", number: 41, brief: "Look", result: "Fine.", cost_e7: 0 });
  });
  it("says what stops with it", () => {
    expect(stopReach(view.handoff, view, NAMES)).toEqual({ bot: "Bo", asker: "Ada", below: ["Cy"], requests: 1 });
    expect(stopReach(ask(need("question", "Which?")), undefined, NAMES)).toEqual({ bot: "Bo", asker: "Ada", below: [], requests: 1 });
  });
  it("has an address that can be shared", () => {
    const path = chatPath({ agentId: "ada", work: "h:1" });
    expect(path).toBe("/chats/ada?work=h%3A1");
    expect(readChatAddress({ agentId: "ada" }, new URL(path, "http://x").searchParams)).toEqual({ agentId: "ada", work: "h:1" });
    expect(readChatAddress({}, new URLSearchParams("work=h"))).toEqual({});
  });
});
