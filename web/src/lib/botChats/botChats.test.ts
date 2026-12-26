import { describe, expect, it, vi } from "vitest";
import type { Approval, BotConversation, BotEntry, BotThread, BotWait, InboxItem } from "../../api/types";
import { ApiError } from "../../api/types";
import { holdWords } from "../../components/bots/chatWords";
import { botEntry, botRun, botWork, wireBot } from "../../test/botChats";
import { assistantsPath, chatPath, isChatsPath, readChatAddress } from "./address";
import { chatKey, Drafts } from "./drafts";
import { forgetBotChats } from "./forget";
import { aroundMapper, chatEntry, entryMapper, failureWords, stillOut, type Around, type EntryFacts } from "./entries";
import { liveReply, newestWords, replySteps } from "./live";
import { isLost, Outbox, type OutMessage } from "./outbox";
import { botMood } from "./mood";
import { botRow, botState, doingWords, isListed, previewWords, type WireBot } from "./rows";
import { startPoints, threadStart } from "./start";
import { waitHold, waitLine, waitNeedsYou } from "./wait";

const NOW = new Date(2026, 11, 25, 12, 0).getTime();
const FACTS: EntryFacts = {
  bot: "Ada",
  now: NOW,
  names: new Map([["bo", "Bo"]]),
  threads: new Map(),
  whole: new Map(),
};
const thread = (extra: Partial<BotThread> = {}): BotThread => ({
  task_id: "t1", number: 7, title: "Launch email", title_source: "auto", state: "done", by_bot: false, last_at: 1,
  unread: 0, generation: 1, last_seq: 3, last_read_seq: 3, cost_e7: 0, unpriced: false, brought: false, ...extra,
});

describe("addresses", () => {
  it.each([
    [{}, "/chats"],
    [{ agentId: "a" }, "/chats/a"],
    [{ agentId: "a", taskId: "t", at: 4 }, "/chats/a/t?at=4"],
    [{ agentId: "a", view: "results" as const }, "/chats/a?view=results"],
    [{ agentId: "a", panel: true, search: "blue sky" }, "/chats/a?panel=1&q=blue+sky"],
  ])("%o is %s, and is read back", (address, path) => {
    expect(chatPath(address)).toBe(path);
    const url = new URL(path, "http://x");
    const [, , agentId, taskId] = url.pathname.split("/");
    expect(readChatAddress({ agentId, taskId }, url.searchParams)).toEqual(address);
  });

  it("ignores what is no address of a chat", () => {
    expect(readChatAddress({ agentId: "a" }, new URLSearchParams("at=x&view=all&panel=yes"))).toEqual({ agentId: "a" });
    expect(readChatAddress({ agentId: "a" }, new URLSearchParams("at=0"))).toEqual({ agentId: "a" });
  });

  it("knows its own addresses, and where an older computer has the same chat", () => {
    expect(["/chats", "/chats/a", "/chat", "/chatsx"].map(isChatsPath)).toEqual([true, true, false, false]);
    expect(assistantsPath({})).toBe("/assistants");
    expect(assistantsPath({ agentId: "a", taskId: "t" })).toBe("/assistants/a/t");
  });
});

describe("why there is no answer", () => {
  const root = { id: "r", kind: "owner", used: 12, allowed: 12, bounded: true, held: true, revision: 1 } as never;
  const WAITS: [BotWait, needs: boolean, line: string, words: RegExp][] = [
    [{ why: "next_pass" }, false, "Starts in a moment", /starts in a moment/],
    [{ why: "run_limit", root }, true, "Stopped at its limit, waiting on you", /worked 12 times .* Continue allows 12 more/],
    [{ why: "unknown_start" }, true, "Waiting on you", /Write to Ada again/],
    [{ why: "updating" }, false, "Waits for the update", /being updated/],
    [{ why: "paused" }, false, "Paused", /Ada is paused/],
    [{ why: "lane_busy", run_id: "r" }, false, "Waits for its turn", /what Ada does before it/],
    [{ why: "threads_busy", threads: ["a"] }, false, "Waits for room", /three threads/],
    [{ why: "folder_in_use", run_id: "r" }, false, "Waits for the project folder", /folder of this project/],
    [{ why: "owner_limit", per_hour: 60, until: NOW + 60_000 }, false, "Waits until 12:01, message limit", /60 messages in an hour/],
    [{ why: "owner_limit", per_hour: 0 }, true, "Set to answer no messages", /answer no messages/],
    [{ why: "automatic_limit", per_hour: 12, until: NOW + 60_000 }, false, "Waits until 12:01, hourly limit", /goes on after 12:01/],
    [{ why: "spend_fault" }, true, "Held until you look at Spending", /could not be recorded/],
    [{ why: "budget_reached", budget_id: "b", scope: "agent" }, true, "Held, budget used up", /^Ada’s monthly budget is used up/],
    [{ why: "budget_reached", budget_id: "b", scope: "company" }, true, "Held, company budget used up", /^The company’s monthly budget/],
    [{ why: "budget_reached", budget_id: "b", scope: "team" }, true, "Held, team budget used up", /^The team’s monthly budget/],
    [{ why: "budget_reached" }, false, "Held, budget not checked", /could not be checked/],
    [{ why: "budget_reserved", budget_id: "b" }, false, "Waits for room in the budget", /room in the budget/],
    [{ why: "sandbox_required" }, true, "Can’t chat without a sandbox", /only in a sandbox/],
    [{ why: "not_connected", adapter: "claude_code" }, true, "Claude Code is not connected", /Claude Code is not connected/],
    [{ why: "key_missing" }, true, "OpenRouter is not set up", /OpenRouter is not set up/],
    [{ why: "usage_full", adapter: "codex", until: NOW + 60_000 }, false, "Waits until 12:01, no usage left", /no usage left until 12:01/],
    [{ why: "computer_full", max_runs: 2 }, false, "Waits for room", /as much at once as you allow/],
    [{ why: "unknown" }, false, "Waits, tried again soon", /could not be checked/],
  ];
  it.each(WAITS)("%o", (wait, needs, line, words) => {
    expect(waitNeedsYou(wait)).toBe(needs);
    expect(waitLine(wait, NOW)).toBe(line);
    const said = holdWords(waitHold(wait, "Ada", NOW), "Ada", NOW).words;
    expect(said).toMatch(words);
    // The words of the code stay in the code.
    expect(`${line} ${said}`).not.toMatch(/\b(lane|root|generation|token|key|heartbeat|wakeup)\b/i);
  });
});

describe("the list", () => {
  it.each([
    [undefined, null],
    [{ is: "run", run_id: "r", purpose: "chat" }, "Answering"],
    [{ is: "run", run_id: "r", purpose: "summary" }, "Summing up older messages"],
    [{ is: "run", run_id: "r", task: { id: "t", number: 1, title: "Check the prices", kind: "work", status: "in_progress" } }, "Check the prices"],
    [{ is: "run", run_id: "r" }, "Checking in"],
    [{ is: "ask", kind: "question", item_id: "i", title: "Blue or green?" }, "Waiting on you: Blue or green?"],
    [{ is: "waits", wait: { why: "paused" } }, "Paused"],
  ] as const)("says what a bot does: %o", (doing, words) => {
    expect(doingWords(doing as never, NOW)).toBe(words);
  });

  it.each([
    [undefined, null],
    [{ kind: "owner", text: "Hello" }, "You: Hello"],
    [{ kind: "owner", text: "" }, "You sent files"],
    [{ kind: "reply", text: "Hi" }, "Hi"],
    [{ kind: "request", text: "" }, "Asks for your approval"],
    [{ kind: "failure", text: "Half an answer" }, "Could not answer: Half an answer"],
    [{ kind: "notice", text: "" }, null],
  ] as const)("shows the last line: %o", (preview, words) => {
    expect(previewWords(preview)).toBe(words);
  });

  it("is only held when it goes on with the owner alone", () => {
    const held = (wait: BotWait) => botState({ state: "held", doing: { is: "waits", wait } });
    expect(held({ why: "spend_fault" })).toBe("held");
    expect(held({ why: "usage_full", adapter: "codex", until: NOW })).toBe("waiting");
    expect(botState({ state: "working" })).toBe("working");
  });

  it("leaves out an empty thread nobody is in", () => {
    const empty = thread({ state: "not_sent" });
    expect(isListed(empty, new Set())).toBe(false);
    expect(isListed(empty, new Set(["t1"]))).toBe(true);
    expect(isListed(empty, new Set(), "t1")).toBe(true);
    expect(isListed({ ...empty, title_source: "owner" }, new Set())).toBe(true);
    const bot = wireBot({ id: "ada", name: "Ada" }, { threads: [empty, thread({ task_id: "t2" })], closed: "archived" });
    expect(botRow(bot, new Set(), NOW)).toMatchObject({ read_only: true, threads: [{ task_id: "t2" }] });
  });
});

describe("what a thread starts from", () => {
  // A bot's chat is always named. Only an old chat has no name here.
  const chat = (start: BotConversation["start"], from: string | undefined = "chat-ada") =>
    ({ is_main: false, start: start && { ...start, source_task_id: from } }) as BotConversation;
  const none = { written: false, changed: false };
  const summary = (state: string, problem?: string) => ({ id: 1, kind: "start", state, problem, through_seq: 3, at: 1 }) as never;
  it.each([
    ["nothing", undefined, none, undefined],
    ["the bot’s own request", { source: "brief", text: "Find a printer", can_return: false }, none, { from: "bot", brief: "Find a printer" }],
    ["a summary that is made later", { source: "summary", up_to: 5, can_return: false }, none, { from: "main", up_to: 5, state: "unsent" }],
    ["one that is being written", { source: "summary", can_return: false }, { written: true, changed: false }, { from: "main", up_to: null, state: "writing" }],
    ["one that is there", { source: "summary", text: "- One\n* Two\n\n3. Three", can_return: false }, none, { from: "main", up_to: null, state: "ready", points: ["One", "Two", "Three"], changed: false }],
    ["his own text", { source: "owner", text: "One", can_return: false }, { written: true, changed: true }, { from: "main", up_to: null, state: "ready", points: ["One"], changed: true }],
    ["one that failed", { source: "summary", can_return: false, summary: summary("failed", "timed_out") }, none, { from: "main", up_to: null, state: "failed", error: "it took longer than ten minutes." }],
    ["one he stopped", { source: "summary", can_return: false, summary: summary("stopped") }, none, { from: "main", up_to: null, state: "failed", error: "it was stopped." }],
    ["nothing, by his choice", { source: "none", can_return: true }, none, { from: "main", up_to: null, state: "without" }],
    ["nothing from the beginning", { source: "none", can_return: false }, none, undefined],
  ] as const)("%s", (_name, start, facts, card) => {
    expect(threadStart(chat(start as never), facts)).toEqual(card);
  });

  it("knows a start from an old chat by what it does not name", () => {
    const start = { source: "summary", can_return: false } as const;
    expect(threadStart({ is_main: false, start } as never, none)).toMatchObject({ from: "old_chat", state: "unsent" });
    expect(threadStart(chat(start), none)).toMatchObject({ from: "main" });
  });

  it("reads one point from each line", () => expect(startPoints(" - a \n\n2) b")).toEqual(["a", "b"]));
});

describe("entries", () => {
  const approval = (extra: Partial<Approval>): Approval => ({
    id: "ap", kind: "external_action", title: "Send the email", details: "", agent_id: "ada", run_id: "r", task_id: "chat-ada",
    blocked_task: false, status: "pending", decided_by: null, decided_at: null, reason: null, created_at: 1, updated_at: 1, ...extra,
  });
  const source = { task_id: "t1", number: 7, title: "Launch email", is_main: false };
  const task = { id: "w1", number: 9, title: "Check prices", kind: "work", status: "done" } as const;

  it.each([
    ["his message", botEntry(1, "owner", { text: "Hi", waiting: true, reply_to: { seq: 0, kind: "reply", text: "Before" } }), { kind: "owner", body: "Hi", waiting: true, quote: { seq: 0, from: "bot", text: "Before" } }],
    ["a reply", botEntry(1, "reply", { text: "Hello", run: botRun("r") }), { kind: "reply", state: "done", body: "Hello", run_id: "r", seconds: 12, cost_e7: 200_000, model: expect.stringMatching(/^Claude Code · /) }],
    ["a reply without a price", botEntry(1, "reply", { text: "Hello", run: botRun("r", { cost_e7: undefined }) }), { cost_e7: null }],
    ["a stopped reply", botEntry(1, "failure", { text: "Half", run: botRun("r", { status: "cancelled" }) }), { kind: "reply", state: "stopped", body: "Half", retry: false }],
    ["a failed reply", botEntry(1, "failure", { run: botRun("r", { status: "failed", error: "lost the connection" }) }), { kind: "reply", state: "failed", error: "Lost the connection.", retry: false }],
    ["one that another model answered", botEntry(1, "failure", { run: botRun("r", { status: "failed", retried: true }) }), { kind: "note", body: expect.stringContaining("so another one answered") }],
    ["a failure without a reply", botEntry(1, "failure"), { kind: "failure", body: "Ada could not answer." }],
    ["words of the main chat", botEntry(1, "message", { text: "Look here" }), { kind: "from_main", body: "Look here" }],
    ["words of another bot", botEntry(1, "message", { text: "Look here", from_agent_id: "bo" }), { kind: "from_main", from: "Bo" }],
    ["words of an unknown bot", botEntry(1, "message", { text: "x", from_agent_id: "gone" }), { from: "Another bot" }],
    ["what he brought over", botEntry(1, "brought", { text: "Friday", source }), { kind: "brought", title: "Launch email", task_id: "t1" }],
    ["what he brought from a deleted thread", botEntry(1, "brought", { text: "Friday" }), { kind: "brought", title: "a deleted thread" }],
    ["an open approval", botEntry(1, "request", { approval_id: "ap", approval: approval({}) }), { kind: "request", id: "ap", request: { type: "approval", title: "Send the email" } }],
    ["an approval that is too long to send", botEntry(1, "request", { approval_id: "ap" }), { request: { type: "approval", title: "Ada asks for your approval" } }],
    ["an approved one", botEntry(1, "request", { approval_id: "ap", approval: approval({ status: "approved", decided_by: "user" }) }), { closed: "You approved: Send the email" }],
    ["a rejected one", botEntry(1, "request", { approval_id: "ap", approval: approval({ status: "rejected", decided_by: "user", reason: "too early" }) }), { closed: "You said no to: Send the email (too early)" }],
    ["one the app closed", botEntry(1, "request", { approval_id: "ap", approval: approval({ status: "rejected", decided_by: "system" }) }), { closed: "Not answered: Send the email" }],
    ["a card", botEntry(1, "card"), { kind: "card" }],
    ["a thread that is gone from the list", botEntry(1, "work", { source }), { kind: "work", rows: [{ task_id: "t1", title: "Launch email", state: "done", archived: true }] }],
    ["work", botEntry(1, "work", { task: { ...task, status: "in_progress" } }), { kind: "work", rows: [{ task_id: "w1", title: "Check prices", state: "working", is_task: true }] }],
    ["everything one reply started", botEntry(1, "work", { work: [
      botWork("a", { task: undefined, thread: source, state: "done", held: true, answer: "ready", cost_e7: 200_000 }),
      botWork("b", { step: "looking_up" }),
      botWork("c", { state: "failed", held: true, can_retry: true, failed: botRun("r", { status: "failed", error: "lost the connection" }) }),
      botWork("d", { state: "waiting", wait: { why: "threads_busy", threads: [] } }),
      botWork("e", { state: "stopped", archived: true }),
    ] }), { kind: "work", rows: [
      { task_id: "t1", title: "Launch email", state: "done", answer: "ready", by_bot: true, cost_e7: 200_000, can_retry: false },
      { task_id: "b", title: "b", state: "working", is_task: true, step: "Looking something up", can_retry: false },
      { task_id: "c", state: "failed", step: "Lost the connection.", by_bot: true, can_retry: true },
      { task_id: "d", state: "waiting", hold: { why: "room", limit: "threads" } },
      { task_id: "e", archived: true },
    ] }],
    ["work without a result", botEntry(1, "result", { task, text: "Task #9 failed." }), { kind: "note", body: "Task #9 failed.", place: { to: "work", id: "w1" } }],
    ["the result of its own work", botEntry(1, "result", { task, text: "Cheap", run: botRun("r") }), { kind: "result", who: "Check prices", ended: "done", body: "Cheap" }],
    ["an answer that came by itself", botEntry(1, "brought", { text: "Friday", source, by_itself: true }), { kind: "brought", by_itself: true }],
    ["a reply that ran out of time", botEntry(1, "failure", { text: "Half", as_work: true, run: botRun("r", { status: "timed_out", ended_by_time: 600_000 }) }), { state: "failed", as_work: true, retry: false }],
    ["a hand-off", botEntry(1, "handoff", { task: { ...task, status: "in_review" }, from_agent_id: "bo" }), { kind: "handoff", bot: "Bo", what: "Check prices", state: "review" }],
    ["a result", botEntry(1, "result", { task, from_agent_id: "bo", text: "All right" }), { kind: "result", who: "Bo", ended: "done", body: "All right" }],
    ["a summary", botEntry(1, "summary", { text: "Short" }), { kind: "summary", body: "Short" }],
    ["a summary that failed", botEntry(1, "summary", { summary: { id: 1, kind: "older", state: "failed", problem: "empty", through_seq: 1, at: 1 } }), { kind: "note", body: expect.stringContaining("the tool wrote nothing") }],
    ["a fresh start", botEntry(1, "reset"), { kind: "reset" }],
    ["the answer of a command", botEntry(1, "notice", { text: "Done" }), { kind: "notice", body: "Done" }],
    ["a quiet line", botEntry(1, "note", { text: "It went over.", source: { ...source, is_main: true } }), { kind: "note", place: { to: "main" }, place_label: "Open the main chat" }],
    ["a message he took back", botEntry(1, "taken_back"), { kind: "note", body: "You took a message back." }],
  ] as [string, BotEntry, object][])("%s", (_name, entry, drawn) => {
    expect(chatEntry(entry, FACTS)).toMatchObject(drawn);
  });

  it("draws nothing for what says nothing", () => {
    for (const kind of ["summary", "work", "handoff", "result", "note", "notice", "request"] as const) {
      expect(chatEntry(botEntry(1, kind), FACTS)).toBeNull();
    }
  });

  it.each([
    [{ refusal: "prompt_too_long" }, /too long for this bot’s tool/],
    [{ refusal: "tool_unsupported" }, /can’t do that/],
    [{ ended_by_time: 600_000 }, /reached 10 minutes/],
    [{ error: undefined }, /Claude Code gave no reason/],
  ] as const)("says why a reply failed: %o", (run, words) => {
    expect(failureWords(botRun("r", { status: "failed", ...run }))).toMatch(words);
  });

  it("takes the state of a thread on a card from the list, which is newer", () => {
    const wire = botEntry(1, "work", { work: [botWork("a", { thread: source })] });
    const row = (known: BotThread) => {
      const entry = chatEntry(wire, { ...FACTS, threads: new Map([["t1", known]]) });
      return entry?.kind === "work" ? entry.rows[0] : null;
    };
    const work = botWork("a", { state: "done", held: true, answer: "too_long" });
    expect(row(thread({ title: "New name", state: "done", work }))).toMatchObject({ title: "New name", answer: "too_long", by_bot: true });
    // He looks at it again after it went over, and the thread has a newer answer.
    expect(row(thread({ work: { ...work, held: false, answer: "brought" } }))).not.toHaveProperty("answer");
    expect(row(thread({ brought: true, work: { ...work, held: false, answer: "brought" } }))).toMatchObject({ answer: "brought" });
    // Only a later answer failed, not the work.
    expect(row(thread({ state: "failed", work }))).not.toHaveProperty("can_retry");
  });

  it("gives an entry that did not change as the same object", () => {
    const map = entryMapper();
    const wire = [botEntry(1, "owner", { text: "a" }), botEntry(2, "work", { source }), botEntry(3, "reply", { text: "b", run: botRun("r") })];
    const facts = { ...FACTS, threads: new Map([["t1", thread({ state: "working" })]]) };
    const first = map(wire, facts);
    const again = map([...wire, botEntry(4, "note", { text: "c" })], { ...facts, now: NOW + 5 });
    expect(again.slice(0, 3).every((entry, i) => entry === first[i])).toBe(true);
    // The state of a thread is no part of its entry.
    const done = map(wire, { ...facts, threads: new Map([["t1", thread({ state: "done" })]]) });
    expect(done[0]).toBe(first[0]);
    expect(done[1]).toMatchObject({ rows: [{ state: "done" }] });
    // Its result came over, so the card says so.
    expect(map(wire, { ...facts, threads: new Map([["t1", thread({ brought: true })]]) })[1]).toMatchObject({ rows: [{ answer: "brought" }] });
    expect(map(wire, { ...facts, whole: new Map([[3, "b and more"]]) })[2]).toMatchObject({ body: "b and more" });
  });
});

describe("what stands between the entries", () => {
  const wire = [botEntry(1, "owner", { text: "a" }), botEntry(2, "reply", { text: "b", run: botRun("r2") }), botEntry(3, "owner", { text: "c" })];
  const mapped = entryMapper()(wire, FACTS);
  const around = (extra: Partial<Around> = {}): Around => ({
    asks: [], files: [], limitShown: false, live: null, out: [], has_before: false, has_after: false, ...extra,
  });
  const item = (extra: Partial<InboxItem>): InboxItem => ({
    id: "i1", kind: "question", source: "agent", title: "Blue or green?", body: "", options: ["Blue", "Green"], created_at: 125_000, updated_at: 1, ...extra,
  });
  const out = (extra: Partial<OutMessage> = {}): OutMessage => ({
    key: "k", chat: "c", company_id: "co", task_id: "chat-ada", generation: 1, body: "On its way", files: [], at: 9, after: 3, state: "sending", ...extra,
  });
  const seqs = (extra: Partial<Around>) => aroundMapper()(mapped, wire, "Ada", around(extra)).map((entry) => entry.seq);

  it("puts a question after the reply that asked it, or where it was asked", () => {
    expect(seqs({ asks: [item({ run_id: "r2", created_at: 999_999 })] })).toEqual([1, 2, 2.101, 3]);
    expect(seqs({ asks: [item({})] })).toEqual([1, 2, 2.101, 3]);
    expect(seqs({ asks: [item({ created_at: 0 })], has_before: true })).toEqual([1, 2, 3, 3.101]);
    expect(seqs({ asks: [item({ done_at: 5 })] })).toEqual([1, 2, 3]);
  });

  it("asks each thing once", () => {
    const ask = aroundMapper()(mapped, [...wire, botEntry(4, "request", { approval_id: "ap" })], "Ada", around({ asks: [item({ kind: "approval", approval_id: "ap" })] }));
    expect(ask).toHaveLength(3);
    const limit = item({ kind: "run_limit", title: "" });
    expect(seqs({ asks: [limit], limitShown: true })).toHaveLength(3);
    expect(aroundMapper()(mapped, wire, "Ada", around({ asks: [limit] }))[2]).toMatchObject({ request: { type: "limit", runs: 12 } });
    expect(seqs({ asks: [item({ kind: "failed_run" })] })).toHaveLength(3);
  });

  it("ends with the reply being written and what is on its way", () => {
    const list = aroundMapper()(mapped, wire, "Ada", around({ live: { text: "I", step: null, at: 5 }, out: [out(), out({ key: "k2", state: "failed", error: "No." })] }));
    expect(list.slice(3)).toMatchObject([
      { seq: 3.5, state: "writing" },
      { seq: 3.6, delivery: { key: "k", state: "sending" } },
      { seq: 3.601, delivery: { state: "failed", error: "No." } },
    ]);
    // None of it is there while the newest entries are not loaded.
    expect(seqs({ live: { text: "I", step: null, at: 5 }, out: [out()], has_after: true })).toEqual([1, 2, 3]);
  });

  it("begins with a quiet line when what stood above was deleted", () => {
    const left = [botEntry(9, "reset"), botEntry(10, "owner", { text: "New" })];
    const drawn = (extra: Partial<Around>) => aroundMapper()(entryMapper()(left, FACTS), left, "Ada", around(extra))[0];
    expect(drawn({})).toMatchObject({ kind: "note", seq: 9, body: "This chat starts here." });
    // More stands above it: then it is a fresh start.
    expect(drawn({ has_before: true })).toMatchObject({ kind: "reset", seq: 9 });
  });

  it("keeps what did not change", () => {
    const map = aroundMapper();
    const asks = [item({})];
    const first = map(mapped, wire, "Ada", around({ asks, live: { text: "I", step: null, at: 5 } }));
    const next = map(mapped, wire, "Ada", around({ asks, live: { text: "I am", step: null, at: 5 } }));
    expect(next[2]).toBe(first[2]);
    expect(next.at(-1)).not.toBe(first.at(-1));
  });

  it("drops a message once its entry is there, also when the answer was lost", () => {
    const entry = botEntry(4, "owner", { text: "On its way" });
    expect(stillOut([out()], wire)).toHaveLength(1);
    expect(stillOut([out()], [...wire, entry])).toHaveLength(0);
    expect(stillOut([out({ state: "sent", seq: 4 })], [...wire, entry])).toHaveLength(0);
    // The same words twice are two messages.
    expect(stillOut([out(), out({ key: "k2" })], [...wire, entry])).toHaveLength(1);
    expect(stillOut([out({ body: "c", after: 3 })], wire)).toHaveLength(1);
  });
});

describe("the reply being written", () => {
  const log = (...events: object[]) => events.map((event, i) => ({ seq: i + 1, at: i * 1000, event })) as never;
  it("shows the newest words and what it does now", () => {
    expect(liveReply(undefined, "claude_code")).toEqual({ text: "", step: null });
    expect(liveReply(log({ type: "text", text: "Let me look." }), "claude_code")).toEqual({ text: "Let me look.", step: null });
    const tool = { type: "tool_call", name: "Read", summary: "prices.md" };
    const working = liveReply(log({ type: "text", text: "Let me look." }, tool), "claude_code");
    expect(working.text).toBe("Let me look.");
    expect(working.step).toMatch(/prices\.md/);
    expect(replySteps(log({ type: "text", text: "Let me look." }), "claude_code")).toEqual([]);
  });

  it("shows from the stream only what came since the last step", () => {
    expect(newestWords("Let me", "")).toBe("Let me");
    expect(newestWords("Let me look.The price", "The")).toBe("The price");
    // The log knows a step the stream has not reached.
    expect(newestWords("Let me look.", "The price is")).toBe("The price is");
  });
});

class Memory implements Storage {
  private map = new Map<string, string>();
  get length() { return this.map.size; }
  clear() { this.map.clear(); }
  getItem(key: string) { return this.map.get(key) ?? null; }
  key(i: number) { return [...this.map.keys()][i] ?? null; }
  removeItem(key: string) { this.map.delete(key); }
  setItem(key: string, value: string) { this.map.set(key, value); }
}

describe("drafts", () => {
  it("keeps one for each conversation, through a reload", () => {
    vi.useFakeTimers();
    const storage = new Memory();
    const drafts = new Drafts(storage);
    const a = chatKey(null, "co", "a");
    const b = chatKey("other", "co", "a");
    drafts.set(a, { text: "Hello" });
    drafts.set(a, { quote: { seq: 1, from: "bot", text: "Hi" } });
    expect(storage.length).toBe(0);
    vi.advanceTimersByTime(400);
    expect(new Drafts(storage).get(a)).toEqual({ text: "Hello", quote: { seq: 1, from: "bot", text: "Hi" } });
    expect(new Drafts(storage).get(b)).toEqual({ text: "" });
    drafts.clear(a);
    expect(storage.length).toBe(0);
    vi.useRealTimers();
  });

  it("says which conversations have one, and only when that changes", () => {
    const drafts = new Drafts(null);
    drafts.set("a", { text: "H" });
    const held = drafts.heldKeys();
    expect([...held]).toEqual(["a"]);
    drafts.set("a", { text: "He" });
    expect(drafts.heldKeys()).toBe(held);
    drafts.set("a", { text: " " });
    expect(drafts.heldKeys().size).toBe(0);
  });

  it("puts words back in front of newer ones, and survives broken storage", () => {
    const storage = new Memory();
    storage.setItem("zerohead.bot_draft.x", "{");
    const drafts = new Drafts(storage);
    expect(drafts.get("x")).toEqual({ text: "" });
    drafts.set("x", { text: "newer" });
    drafts.putBack("x", "older");
    expect(drafts.get("x").text).toBe("older\n\nnewer");
  });
});

describe("signing out", () => {
  it("leaves no unsent word in the browser, not even one that was about to be written", async () => {
    vi.useFakeTimers();
    const { drafts, forgetStores } = await import("./useStores");
    localStorage.clear();
    forgetStores();
    localStorage.setItem("zerohead.bot_outbox.local", "[]");
    localStorage.setItem("zerohead.theme", "dark");
    drafts().set("local/co/a", { text: "Private" });
    vi.advanceTimersByTime(400);
    drafts().set("local/co/b", { text: "Just typed" });
    expect(localStorage.getItem("zerohead.bot_draft.local/co/a")).toContain("Private");
    forgetBotChats();
    vi.advanceTimersByTime(400);
    window.dispatchEvent(new Event("pagehide"));
    expect(Object.keys(localStorage)).toEqual(["zerohead.theme"]);
    expect(drafts().get("local/co/a")).toEqual({ text: "" });
    vi.useRealTimers();
  });
});

describe("the outbox", () => {
  const lost = () => new ApiError({ code: "internal", message: "Connection lost while sending your request." });
  const message = (key: string, extra: Partial<OutMessage> = {}) => ({
    key, chat: "c", company_id: "co", task_id: "t", generation: 1, body: key, files: [] as File[], at: 1, after: 0, ...extra,
  });
  function setUp(storage: Storage | null = null) {
    const state = { connected: true, sent: [] as string[], answers: [] as (Error | number)[], unstaged: [] as string[] };
    const ports = {
      connected: () => state.connected,
      send: vi.fn(async (params: { key: string }) => {
        state.sent.push(params.key);
        const answer = state.answers.shift() ?? state.sent.length;
        if (typeof answer !== "number") throw answer;
        return { entry: { seq: answer } };
      }),
      stage: vi.fn(async (_m: OutMessage, file: File, _p: (n: number) => void, signal: AbortSignal) => {
        await Promise.resolve();
        signal.throwIfAborted();
        return `up-${file.name}`;
      }),
      unstage: (id: string) => void state.unstaged.push(id),
    };
    return { state, ports, outbox: new Outbox(ports, storage) };
  }
  const settle = () => new Promise((done) => setTimeout(done, 0));
  const states = (outbox: Outbox) => outbox.all().map((m) => m.state);

  it("sends one after the other", async () => {
    const { outbox, state } = setUp();
    outbox.add(message("a"));
    outbox.add(message("b"));
    expect(states(outbox)).toEqual(["sending", "sending"]);
    await settle();
    expect(state.sent).toEqual(["a", "b"]);
    expect(outbox.all()).toMatchObject([{ state: "sent", seq: 1 }, { state: "sent", seq: 2 }]);
    outbox.settled("c", []);
    expect(outbox.all()).toEqual([]);
  });

  it("sends again with the same key when the answer was lost, and gives up after a while", async () => {
    const { outbox, state } = setUp();
    state.answers = [lost(), 7];
    outbox.add(message("a"));
    await settle();
    expect(state.sent).toEqual(["a", "a"]);
    expect(outbox.all()[0]).toMatchObject({ state: "sent", seq: 7 });
    state.answers = [lost(), lost(), lost()];
    outbox.add(message("b"));
    await settle();
    expect(state.sent.filter((key) => key === "b")).toHaveLength(3);
    expect(outbox.all()[1]).toMatchObject({ state: "failed", error: expect.stringContaining("does not write it twice") });
    // It may be there, so it is not his again.
    expect(outbox.all()[1]!.refused).toBeUndefined();
  });

  it("waits for the connection", async () => {
    const { outbox, state } = setUp();
    state.connected = false;
    outbox.add(message("a"));
    await settle();
    expect(states(outbox)).toEqual(["offline"]);
    expect(state.sent).toEqual([]);
    state.connected = true;
    outbox.resume();
    await settle();
    expect(states(outbox)).toEqual(["sent"]);
  });

  it("says why the computer refused, and lets the next one through", async () => {
    const { outbox, state } = setUp();
    state.answers = [new ApiError({ code: "conflict", message: "This chat started fresh." })];
    outbox.add(message("a"));
    outbox.add(message("b"));
    await settle();
    expect(outbox.all()).toMatchObject([{ state: "failed", refused: true, error: "This chat started fresh." }, { state: "sent" }]);
    outbox.sendAgain("a");
    expect(outbox.all()[0]!.refused).toBeUndefined();
    await settle();
    expect(states(outbox)).toEqual(["sent", "sent"]);
    expect(outbox.take("b")?.body).toBe("b");
    expect(outbox.all()).toHaveLength(1);
  });

  it("brings files once, and forgets them when the message was refused", async () => {
    const { outbox, state, ports } = setUp();
    const file = new File(["x"], "a.png");
    state.answers = [lost(), new ApiError({ code: "invalid", message: "No." })];
    outbox.add(message("a", { files: [file] }));
    await settle();
    expect(ports.stage).toHaveBeenCalledTimes(1);
    expect(ports.send).toHaveBeenLastCalledWith(expect.objectContaining({ staged_upload_ids: ["up-a.png"] }));
    expect(state.unstaged).toEqual(["up-a.png"]);
    expect(states(outbox)).toEqual(["failed"]);
  });

  it("stops an upload when he cancels it", async () => {
    const { outbox, state } = setUp();
    outbox.add(message("a", { files: [new File(["x"], "a.png")] }));
    expect(outbox.all()[0]).toMatchObject({ percent: 0 });
    outbox.cancelUpload("a");
    await settle();
    expect(outbox.all()[0]).toMatchObject({ state: "failed", error: "You cancelled the upload." });
    expect(state.sent).toEqual([]);
    expect(outbox.all()[0]!.percent).toBeUndefined();
  });

  it("never sends by itself what was on its way before a reload", async () => {
    const storage = new Memory();
    const first = setUp(storage);
    first.state.connected = false;
    first.outbox.add(message("a"));
    first.outbox.add(message("b", { files: [new File(["x"], "a.png")] }));
    const second = setUp(storage);
    await settle();
    expect(second.state.sent).toEqual([]);
    expect(second.outbox.all()).toMatchObject([
      { state: "failed", error: expect.stringContaining("may not have been sent") },
      { state: "failed", lost_files: true, error: expect.stringContaining("add them again") },
    ]);
  });

  it.each([
    [lost(), true],
    [new ApiError({ code: "internal", message: "Request bot_chats.send timed out." }), true],
    [new ApiError({ code: "conflict", message: "Connection lost" }), false],
    [new ApiError({ code: "internal", message: "disk is full" }), false],
  ])("%s was lost: %s", (error, was) => expect(isLost(error)).toBe(was));
});

describe("what a character acts out", () => {
  const run = (extra = {}) => ({ is: "run" as const, run_id: "r", ...extra });
  const mood = (extra: Partial<WireBot>) => botMood({ state: "idle", unread: 0, ...extra } as WireBot);

  it("follows what the bot does, what it waits for and how it went", () => {
    expect(mood({ state: "working", doing: run({ step: "reading" }) })).toBe("read");
    expect(mood({ state: "working", doing: run({ step: "running" }) })).toBe("build");
    expect(mood({ state: "working", doing: run({ step: "planning", asking: true }) })).toBe("ask");
    // A computer that does not say the step yet.
    expect(mood({ state: "working", doing: run() })).toBe("think");
    expect(mood({ state: "needs" })).toBe("needs");
    expect(mood({ state: "held", doing: { is: "waits", wait: { why: "budget_reached", scope: "agent", budget_id: "b" } } } as Partial<WireBot>)).toBe("broke");
    expect(mood({ state: "held", doing: { is: "waits", wait: { why: "usage_full", adapter: "codex" } } } as Partial<WireBot>)).toBe("tired");
    expect(mood({ state: "paused" })).toBe("sleep");
    expect(mood({ preview: { kind: "failure", text: "" } })).toBe("failed");
    expect(mood({ unread: 1 })).toBe("done");
    expect(mood({})).toBe("idle");
  });
});
