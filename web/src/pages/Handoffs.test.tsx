import { cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { Agent, Task } from "../api/types";
import { forgetStores } from "../lib/botChats/useStores";
import { botEntry, botRun, FakeBotChats, isFailure } from "../test/botChats";
import { FakeHandoffs, inWork, wireApproval, wireAsk } from "../test/handoffsComputer";
import { ADA as AGENT, renderInShell, RpcFailure, type RpcHandlers } from "../test/harness";
import { ApprovalDetailPage } from "./ApprovalDetailPage";
import { ApprovalsPage } from "./ApprovalsPage";
import { BotChatsPage } from "./BotChatsPage";
import { HomePage } from "./HomePage";
import { InboxPage } from "./InboxPage";
import { CompanyHandoffsCard } from "./settings/HandoffsCard";
import { TaskDetailPage } from "./TaskDetailPage";

/* Bots that ask each other, in the app (`plan/51` §5): the pages against a computer of level 78. */

const ADA: Agent = { ...AGENT, id: "ada", name: "Ada" };
const BO: Agent = { ...AGENT, id: "bo", name: "Bo", title: "Researcher" };
const LETTER = "Good morning,\n\nwe would like to print 200 posters.\n\n  Ada";
const TASK: Task = {
  id: "task-h1", number: 41, title: "Check the prices on every page", description: "", status: "in_progress", kind: "work", priority: "medium",
  project_id: null, assignee_agent_id: "bo", parent_task_id: null, created_by: "agent:ada", checkout_run_id: null, blocked_by: [], status_version: 1,
  created_at: 1, updated_at: 1,
};

let chats: FakeBotChats;
let fake: FakeHandoffs;

async function open(entry: string, options: { level?: number; handlers?: RpcHandlers } = {}) {
  const answer = (method: string, from: { answer: (method: string, params: Record<string, unknown>) => unknown }) =>
    [
      method,
      (params: Record<string, unknown>) => {
        try {
          return from.answer(method, params);
        } catch (error) {
          if (isFailure(error)) throw new RpcFailure(error.code, error.message);
          throw error;
        }
      },
    ] as const;
  const handlers: RpcHandlers = {
    "agents.list": (params) => ({ agents: params.archived || params.deleted ? [] : [ADA, BO] }),
    "agents.get": (params) => ({ agent: params.agent_id === "bo" ? BO : ADA }),
    "companies.list": () => ({ companies: [{ id: "comp-1", name: "Acme", created_at: 1, updated_at: 1 }] }),
    "bot_files.get": () => ({ agent_id: "ada", revision: 1, company_read: false, files: [] }),
    "slash.catalog": () => ({ entries: [] }),
    "tasks.list": () => ({ tasks: [TASK] }),
    "tasks.get": () => ({ task: TASK }),
    "tasks.comments": () => ({ comments: [] }),
    "ui_blocks.list": () => ({ blocks: [] }),
    "lenses.list": () => ({ lenses: [] }),
    ...Object.fromEntries(["list", "open", "entries", "content", "read", "looking", "live", "settings", "send"].map((name) => answer(`bot_chats.${name}`, chats))),
    ...Object.fromEntries(
      [
        "handoffs.settings", "handoffs.configure", "handoffs.revoke", "handoffs.decide", "handoffs.get", "handoffs.stop",
        "approvals.list", "approvals.get", "approvals.payload", "approvals.decide", "inbox.list", "inbox.answer", "runs.log",
      ].map((method) => answer(method, fake)),
    ),
    "roots.continue": () => ({}),
    ...options.handlers,
  };
  const shell = await renderInShell({
    entry,
    serverApiLevel: options.level ?? 78,
    handlers,
    routes: [
      { index: true, element: <HomePage /> },
      { path: "/chats/:agentId?/:taskId?", element: <BotChatsPage /> },
      { path: "/approvals", element: <ApprovalsPage /> },
      { path: "/approvals/:approvalId", element: <ApprovalDetailPage /> },
      { path: "/inbox", element: <InboxPage /> },
      { path: "/tasks/:taskId", element: <TaskDetailPage /> },
      { path: "/company-settings", element: <CompanyHandoffsCard /> },
      { path: "*", element: <p>Somewhere else</p> },
    ],
  });
  const queue: [string, unknown][] = [];
  chats.onEvent = (event, data) => queue.push([event, data]);
  const news = async () => {
    for (let next = queue.shift(); next; next = queue.shift()) await shell.emit(...next);
  };
  return { ...shell, news, path: () => shell.router.state.location.pathname + shell.router.state.location.search };
}
const asked = (method: string) => fake.calls.filter((call) => call.method === method).map((call) => call.params);
const transcript = () => within(document.querySelector<HTMLElement>(".bot-transcript")!);
const main = () => within(screen.getByRole("main"));
const work = () => screen.findByRole("complementary", { name: "What Ada asked Bo" });

/** Bo wants to send a letter in the work Ada asked for. */
function letter(text = LETTER, hidden = false) {
  const ask = fake.ask(wireAsk("h1"));
  fake.request(
    wireApproval("ap-1", { title: "Send an email to the printer", external: { connector_id: "c", connector_name: "Gmail", tool: "send", exposed_name: "x_gmail_send", arguments_summary: "{…}", arguments_digest: "d" }, handoff: inWork(ask, [{ agent_id: "ada", name: "Ada" }], "Gmail, to print@example.com") }),
    [{ label: "subject", text: "Posters" }, { label: "body", text }],
    hidden,
  );
  fake.set("h1:1", { state: "needs", needs: { kind: "approval", item_id: "item-ap-1", title: "Send an email to the printer", approval_id: "ap-1" } });
  return ask;
}

beforeEach(() => {
  localStorage.clear();
  forgetStores();
  chats = new FakeBotChats();
  chats.bot(ADA, { task_id: "chat-ada" });
  chats.chat("ada", "chat-ada", [
    botEntry(1, "owner", { text: "Are the prices right?" }),
    botEntry(2, "reply", { text: "I’ll ask Bo.", run: botRun("run-ada") }),
  ]);
  chats.bot(BO, { task_id: "chat-bo" });
  chats.chat("bo", "chat-bo");
  fake = new FakeHandoffs(chats);
});
afterEach(cleanup);

describe("in the chat", () => {
  it("shows the work live, then what came back, and asks nothing for a line", async () => {
    fake.ask(wireAsk("h1", { step: "reading" }));
    const { news } = await open("/chats/ada");
    await waitFor(() => expect(transcript().getByText("Working, 4 min: Reading")).toBeInTheDocument());
    expect(transcript().getByText((_, el) => el?.tagName === "B" && el.textContent === "Ada asked Bo:")).toBeInTheDocument();
    fake.returns("h1:1", "Three prices are out of date.");
    await news();
    await waitFor(() => expect(transcript().getByText("Three prices are out of date.")).toBeInTheDocument());
    expect(transcript().getByText(/^Finished in 4 min · \$0\.42$/)).toBeInTheDocument();
    expect(asked("handoffs.get")).toEqual([]);
    expect(asked("runs.log")).toEqual([]);
  });

  it("puts what one reply asked together", async () => {
    fake.ask(wireAsk("h1"));
    fake.ask(wireAsk("h2", { what: "Ask the printer", state: "done", ended_at: Date.now() }));
    await open("/chats/ada");
    const group = await waitFor(() => transcript().getByRole("region", { name: "What Ada asked 2 bots" }));
    expect(within(group).getByText("1 working · 1 finished")).toBeInTheDocument();
  });

  it("opens the work beside the chat, tells it, and Back closes it", async () => {
    fake.logs.set("run-bo", [{ seq: 1, at: 1, event: { type: "text", text: "I read every page first." } }] as never);
    fake.ask(wireAsk("h1"), { done_when: "Every page was read." });
    const { path } = await open("/chats/ada");
    await userEvent.click(await waitFor(() => transcript().getByRole("link", { name: "Open what Ada asked Bo" })));
    expect(path()).toBe("/chats/ada?work=h1%3A1");
    const shown = await work();
    expect(await within(shown).findByText(/Check the price on every page of our site/)).toBeInTheDocument();
    expect(within(shown).getByText("Every page was read.")).toBeInTheDocument();
    expect(await within(shown).findByText("I read every page first.")).toBeInTheDocument();
    expect(within(shown).getByRole("link", { name: "You asked Ada" })).toBeInTheDocument();
    // The chat is still there, with its message box.
    expect(screen.getByLabelText("Message Ada")).toBeInTheDocument();
    await userEvent.click(within(shown).getByRole("button", { name: "Back to Ada’s chat" }));
    await waitFor(() => expect(path()).toBe("/chats/ada"));
    expect(screen.queryByRole("complementary", { name: "What Ada asked Bo" })).toBeNull();
  });

  it("opens from an address, and says when it is gone", async () => {
    await open("/chats/ada?work=nothing%3A1");
    const shown = await screen.findByRole("complementary", { name: "Work of another bot" });
    expect(await within(shown).findByText("This work could not be loaded.")).toBeInTheDocument();
    await userEvent.click(within(shown).getByRole("button", { name: "Back to Ada’s chat" }));
    await waitFor(() => expect(screen.queryByRole("complementary", { name: "Work of another bot" })).toBeNull());
  });

  it("asks before it stops, with everything that stops too, and stops once", async () => {
    fake.ask(wireAsk("h1"), { asked: [wireAsk("c", { bot: "cy", asked_by: "bo" })] });
    const { news } = await open("/chats/ada");
    await userEvent.click(await waitFor(() => transcript().getByRole("button", { name: "Stop the work of Bo" })));
    const sheet = await screen.findByRole("dialog", { name: "Stop Bo’s work?" });
    expect(await within(sheet).findByText(/Bo asked Another bot for help, and that work stops too\./)).toBeInTheDocument();
    expect(asked("handoffs.stop")).toEqual([]);
    await userEvent.dblClick(within(sheet).getByRole("button", { name: "Stop the work" }));
    await waitFor(() => expect(asked("handoffs.stop")).toEqual([{ company_id: "comp-1", handoff_id: "h1:1" }]));
    await news();
    await waitFor(() => expect(transcript().getByText(/^You stopped this/)).toBeInTheDocument());
  });

  it("continues at the limit with the start it belongs to", async () => {
    fake.ask(wireAsk("h1", { state: "held", wait: { why: "run_limit", root: { id: "root-1", used: 12, revision: 3 } as never } }));
    const { calls } = await open("/chats/ada");
    await userEvent.click(await waitFor(() => transcript().getByRole("button", { name: "Continue, for the work of Bo" })));
    await waitFor(() =>
      expect(calls.filter((call) => call.method === "roots.continue").map((call) => call.params)).toEqual([
        { company_id: "comp-1", root_id: "root-1", expected_revision: 3, request_id: "continue:3" },
      ]),
    );
  });

  it("answers a question of the other bot here, and not with this chat's message box", async () => {
    fake.ask(wireAsk("h1", { state: "needs", needs: { kind: "question", item_id: "q", title: "Which price list counts?" } }));
    fake.item({ id: "q", kind: "question", title: "Which price list counts?", agent_id: "bo", task_id: "task-h1", options: ["The new one"] });
    await open("/chats/ada");
    const card = await waitFor(() => transcript().getByRole("region", { name: "Bo needs you: Which price list counts?" }));
    await userEvent.type(within(card).getByRole("textbox", { name: "Answer Bo" }), "The one of May");
    await userEvent.click(within(card).getByRole("button", { name: "Send" }));
    await waitFor(() => expect(asked("inbox.answer")).toEqual([{ company_id: "comp-1", item_id: "q", body: "The one of May" }]));
  });

  it("asks an older computer nothing about this", async () => {
    const { calls } = await open("/chats/ada?work=h1%3A1", { level: 77 });
    await waitFor(() => expect(transcript().getByText("I’ll ask Bo.")).toBeInTheDocument());
    expect(calls.filter(({ method }) => method.startsWith("handoffs.") || method === "approvals.payload")).toEqual([]);
    expect(document.querySelector(".chats-work")).toBeNull();
  });
});

describe("whether one bot may ask another", () => {
  const card = () => screen.findByRole("region", { name: "Ada wants to ask Bo" });

  it.each([
    ["the chat", "/chats/ada"],
    ["Home", "/"],
    ["the Inbox", "/inbox"],
    ["Approvals", "/approvals"],
    ["the approval", "/approvals/ap-h1"],
  ])("has its three answers and never Approve: %s", async (_place, path) => {
    fake.question("h1");
    const { news } = await open(path);
    const question = await card();
    expect(within(question).getAllByRole("button").map((button) => button.textContent)).toEqual(["Allow once", "Always allow", "No"]);
    expect(within(question).getByText("Bo is not in the team of Ada, so you are asked.")).toBeInTheDocument();
    expect(main().queryByRole("button", { name: "Approve" })).toBeNull();
    expect(document.querySelectorAll(".btn-main").length).toBeLessThanOrEqual(1);
    await userEvent.dblClick(within(question).getByRole("button", { name: "Always allow" }));
    await waitFor(() => expect(asked("handoffs.decide")).toEqual([{ company_id: "comp-1", approval_id: "ap-h1", decision: "always" }]));
    await news();
    await waitFor(() => expect(main().queryByRole("button", { name: "Always allow" })).toBeNull());
    expect(asked("approvals.decide")).toEqual([]);
    expect(fake.settings.pairs).toEqual([{ from_id: "ada", to_id: "bo" }]);
  });

  it("is answered elsewhere, and says so here", async () => {
    fake.question("h1");
    const { news } = await open("/approvals/ap-h1");
    await card();
    fake.answer("handoffs.decide", { approval_id: "ap-h1", decision: "no" });
    await news();
    expect(await screen.findByText(/^You said no, so Ada did not ask Bo/)).toBeInTheDocument();
  });

  it("has no Always for the owner's own script", async () => {
    fake.question("h1", { because: "program", can_always: false });
    await open("/approvals");
    const question = await card();
    expect(within(question).queryByRole("button", { name: "Always allow" })).toBeNull();
    expect(within(question).getByText(/Bo is your own script\. zerohead does not see/)).toBeInTheDocument();
  });

  it("shows a bot with low trust with every word before the press, and no Always", async () => {
    fake.question("h1", { because: "low_trust", can_always: false, done_when: "A list is there.", files: [{ kind: "link", title: "prices.pdf", url: "https://example.com/a?b=c" }] });
    await open("/chats/ada");
    const question = await card();
    expect(within(question).getByText("Ada has low trust, so you are asked every time. Read what it wants to send.")).toBeInTheDocument();
    for (const words of [/Check the price on every page/, "A list is there.", "prices.pdf", "https://example.com/a?b=c"]) {
      expect(within(question).getByText(words)).toBeInTheDocument();
    }
    expect(within(question).getAllByRole("button").map((button) => button.textContent)).toEqual(["Allow once", "No"]);
    await userEvent.click(within(question).getByRole("button", { name: "Allow once" }));
    await waitFor(() => expect(asked("handoffs.decide")).toEqual([{ company_id: "comp-1", approval_id: "ap-h1", decision: "once" }]));
    expect(asked("approvals.decide")).toEqual([]);
  });

  it("stands on the task it was asked in", async () => {
    const question = fake.question("h1");
    question.task_id = "task-h1";
    await open("/tasks/task-h1");
    await card();
    expect(main().queryByRole("button", { name: "Approve" })).toBeNull();
  });

  it("keeps the card and says it when the answer was not saved", async () => {
    fake.question("h1");
    await open("/");
    const question = await card();
    fake.refuse.set("handoffs.decide", { code: "conflict", message: "This was answered already." });
    await userEvent.click(within(question).getByRole("button", { name: "Allow once" }));
    expect(await within(question).findByRole("alert")).toHaveTextContent("This was answered already.");
  });
});

describe("what will be sent, in work another bot asked for", () => {
  it("shows every word on the card in the chat and in the confirmation, and only then sends", async () => {
    letter();
    const { news } = await open("/chats/ada");
    const card = await waitFor(() => transcript().getByRole("region", { name: "Send an email to the printer" }));
    await waitFor(() => expect([...card.querySelectorAll(".chat-as-typed")].map((el) => el.textContent)).toEqual(["Posters", LETTER]));
    expect(within(card).getByText("Bo, for Ada")).toBeInTheDocument();
    expect(within(card).getByText("Gmail, to print@example.com")).toBeInTheDocument();
    await userEvent.click(within(card).getByRole("button", { name: "Approve" }));
    const sheet = await screen.findByRole("dialog");
    expect([...sheet.querySelectorAll(".tk-quote")].map((el) => el.textContent)).toEqual(["Posters", LETTER]);
    expect(asked("approvals.decide")).toEqual([]);
    await userEvent.click(within(sheet).getByRole("button", { name: "Confirm approval" }));
    await waitFor(() => expect(asked("approvals.decide")).toEqual([{ company_id: "comp-1", approval_id: "ap-1", decision: "approved" }]));
    await news();
  });

  it("cannot be approved before its first part is here, on Home and on its page", async () => {
    letter();
    fake.refuse.set("approvals.payload", { code: "internal", message: "Not now." });
    await open("/");
    expect(await main().findByText(/Bo, for Ada\. Task 41, Check the prices on every page\. Goes to Gmail/)).toBeInTheDocument();
    expect(asked("approvals.payload")).toEqual([]);
    await userEvent.click(main().getByRole("button", { name: "Approve" }));
    const sheet = await screen.findByRole("dialog");
    expect(await within(sheet).findByText("What would be sent could not be loaded, so you can’t approve it yet.")).toBeInTheDocument();
    expect(within(sheet).getByRole("button", { name: "Confirm approval" })).toBeDisabled();
    await userEvent.click(within(sheet).getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(within(sheet).getByRole("button", { name: "Confirm approval" })).toBeEnabled());
  });

  it("shows the beginning of a long text, and all of it on a press", async () => {
    const long = `${"We would like to print posters. ".repeat(400)}The end.`;
    letter(long);
    await open("/approvals/ap-1");
    const card = await screen.findByTestId("asked-outside");
    expect(await within(card).findByText("This is the beginning, word for word.")).toBeInTheDocument();
    await userEvent.click(within(card).getByRole("button", { name: /^Show all of it, / }));
    expect(await within(card).findByText("This is exactly what is sent.")).toBeInTheDocument();
    await userEvent.click(within(card).getByRole("button", { name: /^Show all .* characters$/ }));
    expect([...card.querySelectorAll(".chat-as-typed")].at(-1)!.textContent).toBe(long);
    expect(asked("approvals.payload").map((params) => params.whole)).toEqual([undefined, true]);
  });

  it("says that a stored sign-in was taken out, and loads it in the Inbox only when it is opened", async () => {
    letter(LETTER, true);
    await open("/inbox");
    const item = (await main().findByText("Send an email to the printer")).closest("li")!;
    expect(asked("approvals.payload")).toEqual([]);
    await userEvent.click(within(item).getByRole("button", { name: "Details" }));
    expect(await within(item).findByText("A stored sign-in was taken out here. Everything else is word for word.")).toBeInTheDocument();
  });

  it("leaves every other approval as it was", async () => {
    fake.request(wireApproval("ap-2", { title: "Send it", agent_id: "ada", external: { connector_id: "c", connector_name: "Gmail", tool: "send", exposed_name: "x", arguments_summary: "to: you", arguments_digest: "d" } }));
    await open("/approvals/ap-2");
    expect(await screen.findByTestId("external-arguments")).toHaveTextContent("to: you");
    expect(asked("approvals.payload")).toEqual([]);
  });
});

describe("the setting", () => {
  beforeEach(() => {
    fake.settings = { mode: "team", paused: true, pairs: [{ from_id: "ada", to_id: "bo" }], revision: 3, held: 2 };
  });

  it("sends the revision it was chosen from, and says how many results wait", async () => {
    await open("/company-settings");
    expect(await screen.findByText(/2 results wait for you to resume\./)).toBeInTheDocument();
    await userEvent.click(screen.getByRole("radio", { name: "Off" }));
    await waitFor(() => expect(asked("handoffs.configure")).toEqual([{ company_id: "comp-1", mode: "off", expected_revision: 3 }]));
    await userEvent.click(screen.getByRole("button", { name: "Resume" }));
    await waitFor(() => expect(asked("handoffs.configure")[1]).toEqual({ company_id: "comp-1", paused: false, expected_revision: 4 }));
  });

  it("shows what another device changed, and needs a new press", async () => {
    await open("/company-settings");
    await screen.findByRole("radio", { name: "Off" });
    // Changed there, and not heard of yet.
    Object.assign(fake.settings, { mode: "company", revision: 4 });
    await userEvent.click(screen.getByRole("radio", { name: "Off" }));
    expect(await screen.findByText(/^This was changed on another device\./)).toBeInTheDocument();
    await waitFor(() => expect(screen.getByRole("radio", { name: "Anyone in the company" })).toBeChecked());
    expect(fake.settings.mode).toBe("company");
    await userEvent.click(screen.getByRole("radio", { name: "Off" }));
    await waitFor(() => expect(fake.settings).toMatchObject({ mode: "off", revision: 5 }));
  });

  it("removes a pair after a question", async () => {
    await open("/company-settings");
    await userEvent.click(await screen.findByRole("button", { name: "Remove: Ada may ask Bo" }));
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(asked("handoffs.revoke")).toEqual([{ company_id: "comp-1", from_id: "ada", to_id: "bo", expected_revision: 3 }]));
    expect(await screen.findByText(/^Nobody yet\./)).toBeInTheDocument();
  });

  it("is not there on an older computer", async () => {
    const { calls } = await open("/company-settings", { level: 77 });
    expect(screen.queryByText("Agents that ask each other")).toBeNull();
    expect(calls.some(({ method }) => method.startsWith("handoffs."))).toBe(false);
  });
});

describe("a task another agent asked for", () => {
  it("says who asked, with the way to the chat", async () => {
    await open("/tasks/task-h1");
    expect(await screen.findByTestId("task-asked")).toHaveTextContent("Ada asked Bo for this. Open the chat with Ada");
    expect(screen.getByRole("link", { name: "Open the chat with Ada" })).toHaveAttribute("href", "/chats/ada");
  });
  it("says nothing of it on an older computer", async () => {
    await open("/tasks/task-h1", { level: 77 });
    await screen.findByRole("heading", { name: TASK.title });
    expect(screen.queryByTestId("task-asked")).toBeNull();
  });
});
