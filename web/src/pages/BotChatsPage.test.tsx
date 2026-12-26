import { act, cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { Profiler } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Agent } from "../api/types";
import { forgetStores } from "../lib/botChats/useStores";
import { botEntry, botRun, FakeBotChats, isFailure } from "../test/botChats";
import { ADA, NEVER_ANSWERED, renderInShell, RpcFailure, type RpcHandlers } from "../test/harness";
import { BotChatsPage } from "./BotChatsPage";

const BO: Agent = { ...ADA, id: "agent-2", name: "Bo", title: "Designer" };
const METHODS = [
  "list", "open", "entries", "content", "send", "retry", "read", "star", "settings", "stop", "take_back", "start_fresh",
  "create_thread", "set_start", "set_model", "ask_summary", "rename", "archive", "restore", "delete", "archived_threads", "bring", "search", "results",
  "stop_work", "retry_work", "dismiss_result", "continue_as_work", "looking",
];
const source = { task_id: "t-email", number: 7, title: "Launch email", is_main: false };

let fake: FakeBotChats;
let drawn: string[];

async function open(entry = "/chats", options: { level?: number; handlers?: RpcHandlers } = {}) {
  const handlers: RpcHandlers = {
    "agents.list": (params) => ({ agents: params.archived || params.deleted ? [] : [ADA, BO] }),
    "runs.log": () => ({ entries: [] }),
    "companies.list": () => ({ companies: [{ id: "comp-1", name: "Acme", created_at: 1, updated_at: 1 }] }),
    "bot_files.get": () => ({ agent_id: ADA.id, revision: 1, company_read: false, files: [] }),
    "slash.catalog": () => ({ entries: [] }),
    ...Object.fromEntries(
      METHODS.map((method) => [
        `bot_chats.${method}`,
        (params: Record<string, unknown>) => {
          try {
            return fake.answer(`bot_chats.${method}`, params);
          } catch (error) {
            if (isFailure(error)) throw new RpcFailure(error.code, error.message);
            throw error;
          }
        },
      ]),
    ),
    ...options.handlers,
  };
  const page = (
    <Profiler id="page" onRender={(id) => drawn.push(id)}>
      <BotChatsPage />
    </Profiler>
  );
  const shell = await renderInShell({
    entry,
    serverApiLevel: options.level ?? 75,
    handlers,
    routes: [
      { path: "/chats/:agentId?/:taskId?", element: page },
      { path: "*", element: <p>Somewhere else</p> },
    ],
  });
  const queue: [string, unknown][] = [];
  fake.onEvent = (event, data) => queue.push([event, data]);
  const news = async () => {
    for (let next = queue.shift(); next; next = queue.shift()) await shell.emit(...next);
  };
  return { ...shell, news, path: () => shell.router.state.location.pathname + shell.router.state.location.search };
}

/** The field: a plain one, or with the menu of `/`. */
const box = () => screen.getByLabelText(/^(Message Ada|Write in this thread)$/);
/** What is said in the chat, and not in the list. */
const said = (words: string | RegExp) =>
  waitFor(() => {
    const found = within(document.querySelector<HTMLElement>(".bot-transcript")!).getAllByText(words);
    return found.find((el) => !el.classList.contains("sr-only")) ?? found[0]!;
  });
const write = async (text: string) => {
  await userEvent.click(box());
  await userEvent.paste(text);
};
const send = async (text: string) => {
  await write(text);
  await userEvent.click(screen.getByRole("button", { name: "Send" }));
};
const menuOf = async (name: string | RegExp, item: string | RegExp) => {
  await userEvent.click(screen.getByRole("button", { name }));
  await userEvent.click(await screen.findByRole("menuitem", { name: item }));
};
const asked = (method: string) => fake.calls.filter((call) => call.method === `bot_chats.${method}`).map((call) => call.params);

beforeEach(() => {
  localStorage.clear();
  forgetStores();
  drawn = [];
  fake = new FakeBotChats();
  fake.bot(ADA, { task_id: "chat-ada", lead: true });
  fake.chat(ADA.id, "chat-ada", [
    botEntry(1, "owner", { text: "Hello Ada" }),
    botEntry(2, "reply", { text: "Hello. What shall I do?", run: botRun("run-a") }),
  ]);
  fake.thread(ADA.id, "t-email", "Launch email", [
    botEntry(1, "owner", { text: "Write the email" }),
    botEntry(2, "reply", { text: "The email is ready.", run: botRun("run-b") }),
  ]);
  fake.bot(BO);
});
afterEach(cleanup);

describe("where it is", () => {
  it("shows the bots, then a chat, then a thread, without the sidebar of Workspace", async () => {
    const { path } = await open();
    const rail = await screen.findByRole("navigation", { name: "Chats" });
    expect(screen.queryByRole("complementary", { name: "Sidebar" })).toBeNull();
    expect(screen.queryByRole("navigation", { name: "Primary navigation" })).toBeNull();
    await userEvent.click(await within(rail).findByRole("link", { name: /^Ada, lead/ }));
    expect(path()).toBe("/chats/agent-1");
    expect(await said("Hello. What shall I do?")).toBeInTheDocument();
    await userEvent.click(within(rail).getByRole("link", { name: /Launch email/ }));
    expect(path()).toBe("/chats/agent-1/t-email");
    expect(await said("The email is ready.")).toBeInTheDocument();
    expect(within(document.querySelector<HTMLElement>(".bot-transcript")!).queryByText("Hello. What shall I do?")).toBeNull();
    // One request for the list, however many bots and threads there are.
    expect(asked("list")).toHaveLength(1);
  });

  it("gives the main chat the address of its bot", async () => {
    const { path } = await open("/chats/agent-1/chat-ada?at=2");
    expect(await said("Hello. What shall I do?")).toBeInTheDocument();
    expect(path()).toBe("/chats/agent-1?at=2");
  });

  it("leads to Assistants on an older computer", async () => {
    const { path } = await open("/chats/agent-1/t-email", { level: 72 });
    await waitFor(() => expect(path()).toBe("/assistants/agent-1/t-email"));
    expect(fake.calls).toEqual([]);
  });

  it.each([
    ["/chats/agent-9", "This bot is gone, or it can’t chat.", "All chats"],
    ["/chats/agent-1/t-9", "This thread is gone.", "Open the main chat"],
  ])("says that %s is gone", async (address, words, button) => {
    await open(address);
    expect(await screen.findByText(words)).toBeInTheDocument();
    await userEvent.click(screen.getByRole("link", { name: button }));
    expect(screen.queryByText(words)).toBeNull();
  });

  it("opens a chat that was never used, once, and starts nothing", async () => {
    const { news } = await open("/chats/agent-2");
    expect(await screen.findByText(/Say hello to Bo/)).toBeInTheDocument();
    await news();
    expect(asked("open")).toHaveLength(1);
    expect(asked("send")).toHaveLength(0);
  });

  it("says when chats are not prepared, when there are none, and when they can’t be loaded", async () => {
    fake.ready = false;
    await open();
    expect(await screen.findByText(/could not be prepared when zerohead started/)).toBeInTheDocument();
    cleanup();
    fake.ready = true;
    fake.bots.clear();
    await open();
    expect(await screen.findByText(/No bots yet/)).toBeInTheDocument();
    cleanup();
    fake.refuse.set("bot_chats.list", { code: "internal", message: "disk" });
    await open();
    await userEvent.click(await screen.findByRole("button", { name: "Try again" }));
    expect(await screen.findByText(/No bots yet/)).toBeInTheDocument();
  });
});

describe("writing", () => {
  it("shows a message at once, once, and answers live", async () => {
    let answered: (() => void) | undefined;
    const { news, sockets, emit } = await open("/chats/agent-1", {
      handlers: {
        "bot_chats.send": (params) => {
          const answer = fake.answer("bot_chats.send", params);
          const id = sockets[0]!.sent.at(-1)!.id;
          answered = () => sockets[0]!.replyOk(id, answer);
          return NEVER_ANSWERED;
        },
      },
    });
    await said("Hello Ada");
    await send("Are our prices right?");
    expect(box()).toHaveValue("");
    expect(await said("Are our prices right?")).toBeInTheDocument();
    expect(screen.getByText("Sending")).toBeInTheDocument();
    act(() => answered!());
    await news();
    await waitFor(() => expect(screen.queryByText("Sending")).toBeNull());
    expect(document.querySelectorAll(".chat-mine")).toHaveLength(2);

    const run = fake.begin("chat-ada");
    await news();
    expect(await screen.findByText(/Ada is answering/)).toBeInTheDocument();
    await emit("run.event", { run_id: run, entry: { seq: 1, at: 1, event: { type: "text", text: "I look at them now." } } });
    expect(await screen.findByText("I look at them now.")).toBeInTheDocument();
    expect(screen.getByText("Writing…")).toBeInTheDocument();
    fake.end("chat-ada", "They are right.");
    await news();
    expect(await said("They are right.")).toBeInTheDocument();
    await waitFor(() => expect(screen.queryByText("Writing…")).toBeNull());
  });

  it("sends it again with the same key after a lost answer, and writes it once", async () => {
    let lost = true;
    const { news, sockets, client } = await open("/chats/agent-1", {
      handlers: {
        "bot_chats.send": (params) => {
          const answer = fake.answer("bot_chats.send", params);
          if (!lost) return answer;
          lost = false;
          setTimeout(() => act(() => sockets[0]!.triggerClose()), 0);
          return NEVER_ANSWERED;
        },
      },
    });
    await said("Hello Ada");
    await send("Only once");
    expect(await screen.findByText("Waiting for the connection")).toBeInTheDocument();
    act(() => client.reconnectNow());
    await waitFor(() => expect(sockets.length).toBeGreaterThan(1));
    await act(async () => sockets.at(-1)!.triggerOpen());
    await waitFor(() => expect(asked("send")).toHaveLength(2));
    await news();
    const [first, second] = asked("send");
    expect(second!.key).toBe(first!.key);
    await waitFor(() => expect(screen.queryByText("Waiting for the connection")).toBeNull());
    expect(document.querySelectorAll(".chat-mine")).toHaveLength(2);
    expect(fake.of("chat-ada").entries.filter((entry) => entry.text === "Only once")).toHaveLength(1);
  });

  it("keeps a message that was refused, with the reason", async () => {
    await open("/chats/agent-1");
    await said("Hello Ada");
    fake.refuse.set("bot_chats.send", { code: "conflict", message: "This chat started fresh." });
    await send("Listen");
    expect(await screen.findByText("This chat started fresh.")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Edit" }));
    expect(box()).toHaveValue("Listen");
    expect(screen.queryByText("Not sent")).toBeNull();
  });

  it("keeps a draft for each chat, also through a reload", async () => {
    const { router } = await open("/chats/agent-1");
    await said("Hello Ada");
    await write("Half a thought");
    await act(async () => router.navigate("/chats/agent-1/t-email"));
    await said("The email is ready.");
    expect(box()).toHaveValue("");
    await write("Another one");
    fireEvent(window, new Event("pagehide"));
    cleanup();
    forgetStores();
    await open("/chats/agent-1");
    await said("Hello Ada");
    expect(box()).toHaveValue("Half a thought");
  });

  it("draws neither the list nor the messages for a press of a key", async () => {
    await open("/chats/agent-1");
    await said("Hello Ada");
    await write("a");
    const rail = screen.getByRole("navigation", { name: "Chats" });
    const pane = screen.getByRole("region", { name: "Messages with Ada" });
    const changed = vi.fn();
    const watch = new MutationObserver(changed);
    watch.observe(rail, { subtree: true, childList: true, characterData: true, attributes: true });
    watch.observe(pane, { subtree: true, childList: true, characterData: true, attributes: true });
    const { transcriptRenders, railRenders } = await countRenders(async () => {
      await userEvent.type(box(), "bcdefgh");
    });
    watch.disconnect();
    expect(box()).toHaveValue("abcdefgh");
    expect(changed).not.toHaveBeenCalled();
    expect({ transcriptRenders, railRenders }).toEqual({ transcriptRenders: 0, railRenders: 0 });
  });

  it("replies to a message with a quote", async () => {
    await open("/chats/agent-1");
    await said("Hello Ada");
    await menuOf("More for this message", "Reply");
    expect(box()).toHaveFocus();
    await send("The email");
    expect(asked("send")[0]).toMatchObject({ reply_to_seq: 2, generation: 1 });
  });

  it("takes a message back that no answer has used", async () => {
    const { news } = await open("/chats/agent-1");
    await said("Hello Ada");
    await send("Wrong chat");
    await news();
    await screen.findByText(/Waiting ·/);
    const menus = screen.getAllByRole("button", { name: "More for your message" });
    await userEvent.click(menus.at(-1)!);
    await userEvent.click(await screen.findByRole("menuitem", { name: /Take back/ }));
    await news();
    expect(await screen.findByText("You took a message back.")).toBeInTheDocument();
    expect(box()).toHaveValue("Wrong chat");
  });
});

/** How often the two big parts are drawn while something is done. */
async function countRenders(during: () => Promise<void>) {
  const { counts } = renders;
  counts.transcript = 0;
  counts.rail = 0;
  await during();
  return { transcriptRenders: counts.transcript, railRenders: counts.rail };
}
const renders = vi.hoisted(() => ({ counts: { transcript: 0, rail: 0 } }));
vi.mock("../components/bots/BotTranscript", async (load) => {
  const real = await load<typeof import("../components/bots/BotTranscript")>();
  return {
    ...real,
    BotTranscript: (props: Parameters<typeof real.BotTranscript>[0]) => {
      renders.counts.transcript++;
      return real.BotTranscript(props);
    },
  };
});
vi.mock("../components/bots/BotRail", async (load) => {
  const real = await load<typeof import("../components/bots/BotRail")>();
  return {
    ...real,
    BotRail: (props: Parameters<typeof real.BotRail>[0]) => {
      renders.counts.rail++;
      return real.BotRail(props);
    },
  };
});

describe("what waits and what stops", () => {
  it.each([
    [{ why: "budget_reached", budget_id: "b", scope: "agent" }, /monthly budget is used up/, "Raise budget", "/budgets"],
    [{ why: "not_connected", adapter: "claude_code" }, /Claude Code is not connected/, "Open Agent tools", "/settings/agent-tools"],
    [{ why: "key_missing" }, /OpenRouter is not set up/, "Set it up", "/settings/tools"],
    [{ why: "spend_fault" }, /could not be recorded/, "Open Spending", "/budgets"],
    [{ why: "computer_full", max_runs: 2 }, /as much at once as you allow/, "Change the limit", "/settings/general"],
  ] as const)("says it and leads on: %o", async (wait, words, button, to) => {
    const { router } = await open("/chats/agent-1");
    await said("Hello Ada");
    fake.wait("chat-ada", wait as never);
    cleanup();
    await open("/chats/agent-1").then(({ router: next }) => Object.assign(router, { next }));
    expect(await screen.findByText(words)).toBeInTheDocument();
    await userEvent.click(screen.getByText(button));
    expect((router as unknown as { next: typeof router }).next.state.location.pathname).toBe(to);
  });

  it("goes on at the limit, once for each press", async () => {
    const root = { id: "root-1", kind: "owner", used: 12, allowed: 12, bounded: true, held: true, revision: 4 };
    fake.wait("chat-ada", { why: "run_limit", root } as never);
    const go = vi.fn(() => ({ root }));
    await open("/chats/agent-1", { handlers: { "roots.continue": go } });
    await userEvent.click(await screen.findByRole("button", { name: "Continue" }));
    expect(go).toHaveBeenCalledExactlyOnceWith({ company_id: "comp-1", root_id: "root-1", expected_revision: 4, request_id: "continue:4" });
  });

  it("asks whether to stop the reply or everything", async () => {
    const cancel = vi.fn(() => ({}));
    fake.begin("chat-ada", "run-1");
    const { news } = await open("/chats/agent-1", { handlers: { "runs.cancel": cancel } });
    await userEvent.click(await screen.findByRole("button", { name: "Stop" }));
    await userEvent.click(await screen.findByRole("button", { name: "Stop the reply" }));
    expect(cancel).toHaveBeenCalledWith({ company_id: "comp-1", run_id: "run-1" });
    expect(asked("stop")).toHaveLength(0);
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await userEvent.click(screen.getByRole("button", { name: "Stop" }));
    await userEvent.click(await screen.findByRole("button", { name: "Stop everything" }));
    await news();
    expect(asked("stop")).toEqual([{ company_id: "comp-1", task_id: "chat-ada" }]);
    expect(await screen.findByText("This reply was stopped.")).toBeInTheDocument();
  });

  it("tries a failed reply again, and only the last one", async () => {
    fake.end("chat-ada", "", { status: "failed", error: "The connection broke" });
    fake.add("chat-ada", "owner", { text: "Again?" });
    fake.end("chat-ada", "", { status: "failed", error: "It broke again" });
    const { news } = await open("/chats/agent-1");
    expect(await screen.findByText(/It broke again/)).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(asked("retry")).toMatchObject([{ task_id: "chat-ada", seq: 5, key: expect.any(String) }]);
    await news();
    await waitFor(() => expect(screen.queryByRole("button", { name: "Retry" })).toBeNull());
  });

  it.each([
    ["archived", /Ada is archived/],
    ["sandbox", /only in a sandbox/],
    ["program", /runs a program or a web service/],
  ] as const)("can only be read when it is closed: %s", async (closed, words) => {
    fake.bots.get(ADA.id)!.closed = closed;
    fake.change("chat-ada", { closed });
    await open("/chats/agent-1");
    expect(await screen.findByText(words)).toBeInTheDocument();
    expect(box()).toBeDisabled();
    expect(screen.queryByRole("button", { name: "New thread" })).toBeNull();
  });

  it("resumes a paused bot", async () => {
    fake.bots.get(ADA.id)!.state = "paused";
    const update = vi.fn(() => ({ agent: ADA }));
    await open("/chats/agent-1", { handlers: { "agents.update": update } });
    await userEvent.click(await screen.findByRole("button", { name: "Resume" }));
    expect(update).toHaveBeenCalledWith({ company_id: "comp-1", agent_id: "agent-1", status: "active" });
  });
});

describe("what it asks", () => {
  it("answers a question with a press", async () => {
    fake.ask("chat-ada", { id: "ask-1", kind: "decision", title: "Blue or green?", options: ["Blue", "Green"], run_id: "run-a" });
    const answer = vi.fn(() => {
      fake.change("chat-ada", { asks: [] });
      return { item: {} };
    });
    await open("/chats/agent-1", { handlers: { "inbox.answer": answer } });
    await userEvent.click(await screen.findByRole("button", { name: "Green" }));
    expect(answer).toHaveBeenCalledWith({ company_id: "comp-1", item_id: "ask-1", choice: "Green" });
    await waitFor(() => expect(screen.queryByText("Blue or green?")).toBeNull());
  });

  it("approves only after today’s confirmation", async () => {
    const approval = {
      id: "ap-1", kind: "general", title: "Send the email", details: "To 40 people", agent_id: ADA.id, run_id: "run-a", task_id: "chat-ada",
      blocked_task: false, status: "pending" as const, decided_by: null, decided_at: null, reason: null, created_at: 1, updated_at: 1,
    };
    fake.add("chat-ada", "request", { approval_id: "ap-1", approval });
    const decide = vi.fn(() => ({ approval: { ...approval, status: "approved" } }));
    await open("/chats/agent-1", { handlers: { "approvals.decide": decide } });
    await userEvent.click(await screen.findByRole("button", { name: "Approve" }));
    const sheet = await screen.findByRole("dialog");
    expect(within(sheet).getByText("To 40 people")).toBeInTheDocument();
    expect(decide).not.toHaveBeenCalled();
    await userEvent.click(within(sheet).getByRole("button", { name: "Confirm approval" }));
    expect(decide).toHaveBeenCalledTimes(1);
  });

  it("shows a change to a file as a card, with the exact text before it is used", async () => {
    const files = (proposal?: object) => ({
      agent_id: ADA.id, revision: 3, company_read: false,
      files: [
        { path: "soul.md", approved: "Be kind.\n", state: "saved", ...(proposal ? { proposal } : {}) },
        { path: "memory.md", approved: "", state: "saved" },
      ],
    });
    const proposal = { review_id: "rev-1", text: "Be kind.\nSign with my name.\n", message: "You said always.", run_id: "run-a", created_at: 5 };
    let now = files(proposal);
    const resolve = vi.fn(() => (now = files()));
    await open("/chats/agent-1", { handlers: { "bot_files.get": () => now, "bot_files.resolve": resolve } });
    const card = await screen.findByRole("region", { name: "Ada wants to change soul.md" });
    expect(within(card).getByText("Sign with my name.")).toBeInTheDocument();
    await userEvent.click(within(card).getByRole("button", { name: "Use it" }));
    await userEvent.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Use it" }));
    expect(resolve).toHaveBeenCalledWith(expect.objectContaining({ review_id: "rev-1", expected_revision: 3, decision: "use" }));
    await waitFor(() => expect(screen.queryByRole("region", { name: "Ada wants to change soul.md" })).toBeNull());
  });
});

describe("messages", () => {
  it("loads the whole of a long one on a press", async () => {
    fake.of("chat-ada").whole.set(2, "Hello. What shall I do? And much more.");
    await open("/chats/agent-1");
    await userEvent.click(await screen.findByRole("button", { name: "Show the whole message" }));
    expect(await screen.findByText(/And much more/)).toBeInTheDocument();
    expect(asked("content")).toEqual([{ company_id: "comp-1", task_id: "chat-ada", seq: 2 }]);
  });

  it("stars, copies and turns one into a task", async () => {
    const copied = vi.fn(async () => {});
    Object.defineProperty(navigator, "clipboard", { value: { writeText: copied }, configurable: true });
    const promote = vi.fn(() => ({ task: { id: "task-9", number: 9, title: "x" } }));
    const { news } = await open("/chats/agent-1", {
      handlers: { "assistants.promote_to_task": promote, "teams.list": () => ({ teams: [] }) },
    });
    await said("Hello Ada");
    await menuOf("More for this message", /^StarStarred|^Star Starred/);
    await news();
    expect(await screen.findByText("Starred")).toBeInTheDocument();
    await menuOf("More for this message", "Copy");
    expect(copied).toHaveBeenCalledWith("Hello. What shall I do?");
    await menuOf("More for this message", "Turn into a task");
    const sheet = await screen.findByRole("dialog");
    expect(within(sheet).getByRole("textbox", { name: "Title" })).toHaveValue("Hello. What shall I do?");
    await userEvent.click(within(sheet).getByRole("button", { name: "Make the task" }));
    expect(promote).toHaveBeenCalledWith({ company_id: "comp-1", thread_id: "chat-ada", title: "Hello. What shall I do?", description: "Hello. What shall I do?" });
    expect(await screen.findByText("Task 9 is made.")).toBeInTheDocument();
  });

  it("reads what a reply did only when it is asked for", async () => {
    const log = vi.fn(() => ({ entries: [{ seq: 1, at: 1, event: { type: "tool_call", name: "Read", summary: "prices.md" } }, { seq: 2, at: 2, event: { type: "tool_result", name: "Read", ok: true, summary: "" } }] }));
    await open("/chats/agent-1", { handlers: { "runs.log": log } });
    const fold = (await screen.findByText(/What Ada did/)).closest("details")!;
    expect(log).not.toHaveBeenCalled();
    fold.open = true;
    fireEvent(fold, new Event("toggle"));
    expect(await within(fold).findByText(/prices\.md/)).toBeInTheDocument();
  });

  it("never shows $0 for a price that is not known", async () => {
    fake.end("chat-ada", "Free?", { cost_e7: undefined });
    await open("/chats/agent-1");
    expect(await screen.findByText(/Price not known/)).toBeInTheDocument();
    expect(screen.queryByText(/\$0\.00/)).toBeNull();
  });
});

describe("threads", () => {
  it("starts one from the bot's row in the list", async () => {
    const { path, news } = await open("/chats/agent-1");
    await said("Hello Ada");
    const rail = screen.getByRole("navigation", { name: "Chats" });
    await userEvent.click(within(rail).getByRole("button", { name: "New thread with Ada" }));
    await news();
    expect(path()).toBe("/chats/agent-1/thread-1");
    await waitFor(() => expect(box()).toHaveFocus());
  });

  it("starts one, shows what it starts from, and leaves nothing behind when nothing is written", async () => {
    const { path, news, router } = await open("/chats/agent-1");
    await said("Hello Ada");
    await userEvent.click(within(document.querySelector<HTMLElement>(".chat-top")!).getByRole("button", { name: "New thread" }));
    await news();
    expect(path()).toBe("/chats/agent-1/thread-1");
    expect(await screen.findByText(/Ada starts with a short summary of the main chat/)).toBeInTheDocument();
    await waitFor(() => expect(box()).toHaveFocus());
    const rail = screen.getByRole("navigation", { name: "Chats" });
    expect(within(rail).getByRole("link", { name: /New thread/ })).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Start without it" }));
    await news();
    expect(await screen.findByText(/with its files only/)).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Use the summary" }));
    await news();
    await act(async () => router.navigate("/chats/agent-1"));
    await waitFor(() => expect(within(rail).queryByRole("link", { name: /New thread/ })).toBeNull());
    await act(async () => router.navigate("/chats/agent-1/thread-1"));
    await write("A draft");
    await act(async () => router.navigate("/chats/agent-1"));
    expect(within(rail).getByRole("link", { name: /New thread.*Not sent/ })).toBeInTheDocument();
  });

  it("starts one from a message", async () => {
    await open("/chats/agent-1");
    await said("Hello Ada");
    await menuOf("More for this message", /Start a thread here/);
    expect(asked("create_thread")[0]).toMatchObject({ agent_id: "agent-1", from: { at: "entry", seq: 2 } });
  });

  it("changes what it starts from, and tries a summary again", async () => {
    const start = { source: "summary" as const, source_task_id: "chat-ada", through_seq: 2, up_to: 1, can_return: false };
    fake.change("t-email", { start: { ...start, summary: { id: 5, kind: "start", state: "failed", problem: "timed_out", through_seq: 2, at: 1 } } });
    const { news } = await open("/chats/agent-1/t-email");
    expect(await screen.findByText(/took longer than ten minutes/)).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(asked("ask_summary")).toEqual([{ company_id: "comp-1", task_id: "t-email", summary_id: 5 }]);
    await news();
    expect(await screen.findByText(/Summing up Ada’s chat/)).toBeInTheDocument();
    fake.change("t-email", { start: { ...start, text: "- The launch is on Friday" } });
    await news();
    await userEvent.click(await screen.findByRole("button", { name: /1 point/ }));
    await userEvent.click(screen.getByRole("button", { name: "Edit" }));
    const points = await screen.findByRole("textbox", { name: "Points" });
    await userEvent.clear(points);
    await userEvent.type(points, "It is on Monday");
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    await news();
    expect(asked("set_start")).toEqual([{ company_id: "comp-1", task_id: "t-email", start: { to: "text", text: "It is on Monday" } }]);
    expect(await screen.findByText(/It counts from your next message/)).toBeInTheDocument();
  });

  it("brings over the exact text, once", async () => {
    const { news } = await open("/chats/agent-1/t-email");
    await userEvent.click(await screen.findByRole("button", { name: "Bring over" }));
    const text = await screen.findByRole("textbox", { name: "Text" });
    expect(text).toHaveValue("The email is ready.");
    await userEvent.type(text, " Friday.");
    await userEvent.click(screen.getByRole("checkbox", { name: /memory\.md/ }));
    await userEvent.dblClick(within(screen.getByRole("dialog")).getByRole("button", { name: "Bring over" }));
    await news();
    expect(asked("bring")).toEqual([
      { company_id: "comp-1", task_id: "t-email", text: "The email is ready. Friday.", key: expect.any(String), to_memory: true, expected_last_seq: 2 },
    ]);
    await userEvent.click(await screen.findByRole("link", { name: "Open the main chat" }));
    expect(await screen.findByText(/You brought this from the thread/)).toBeInTheDocument();
    expect(await said("The email is ready. Friday.")).toBeInTheDocument();
  });

  it("brings the last answer over from the card in the main chat", async () => {
    fake.add("chat-ada", "work", { source });
    await open("/chats/agent-1");
    await userEvent.click(await screen.findByRole("button", { name: "Bring over the result of Launch email" }));
    expect(await screen.findByRole("textbox", { name: "Text" })).toHaveValue("The email is ready.");
  });

  it("asks before it archives one with something open, then finds, restores and deletes it", async () => {
    fake.open = { running: 1, waiting: 0, asks: 2 };
    const { news, path } = await open("/chats/agent-1/t-email");
    await said("The email is ready.");
    await menuOf("More for this thread", /Archive thread/);
    expect(await screen.findByText(/1 answer or piece of work going and 2 questions for you/)).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Stop and archive" }));
    await news();
    await waitFor(() => expect(path()).toBe("/chats/agent-1"));
    expect(asked("archive").map((params) => params.confirm)).toEqual([undefined, true]);
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await menuOf("More for Ada", /Archived threads/);
    expect(path()).toBe("/chats/agent-1?view=archived");
    await userEvent.click(await screen.findByRole("button", { name: "Restore Launch email" }));
    await news();
    await waitFor(() => expect(path()).toBe("/chats/agent-1/t-email"));
    fake.open = { running: 0, waiting: 0, asks: 0 };
    await said("The email is ready.");
    await menuOf("More for this thread", /Archive thread/);
    await news();
    await waitFor(() => expect(path()).toBe("/chats/agent-1"));
    await menuOf("More for Ada", /Archived threads/);
    await userEvent.click(await screen.findByRole("button", { name: "Delete Launch email" }));
    await userEvent.click(await screen.findByRole("button", { name: "Delete thread" }));
    await news();
    expect(fake.chats.has("t-email")).toBe(false);
    expect(await screen.findByText(/None\. A thread is archived/)).toBeInTheDocument();
  });

  it("renames one, and starts the main chat fresh", async () => {
    const { news, router } = await open("/chats/agent-1/t-email");
    await said("The email is ready.");
    await menuOf("More for this thread", "Rename");
    const name = await screen.findByRole("textbox", { name: "Name" });
    await userEvent.clear(name);
    await userEvent.type(name, "Email for Friday{Enter}");
    await news();
    expect(await screen.findByRole("heading", { name: "Email for Friday", level: 1 })).toBeInTheDocument();
    await act(async () => router.navigate("/chats/agent-1"));
    await said("Hello Ada");
    await menuOf("More for Ada", /Start fresh/);
    await userEvent.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Start fresh" }));
    await news();
    expect(asked("start_fresh")).toMatchObject([{ task_id: "chat-ada", generation: 1 }]);
    expect(await screen.findByText(/Ada no longer uses the messages above/)).toBeInTheDocument();
    await send("New start");
    expect(asked("send")[0]).toMatchObject({ generation: 2 });
  });
});

describe("work a bot starts", () => {
  // The list of bots names its threads the same, so it is not asked by name.
  const card = () => waitFor(() => document.querySelector<HTMLElement>(".chat-fleet") ?? expect.fail("no card"));
  const result = "The posters cost $40.";

  it("shows what a thread does, and gives its result back once", async () => {
    fake.startThread(ADA.id, "t-print", "Find a printer", "Compare five printers.", { step: "browsing" });
    const { news } = await open("/chats/agent-1");
    expect(await within(await card()).findByText("Using the browser")).toBeInTheDocument();
    fake.setWork("t-print-task", { state: "done", held: true, answer: "ready", step: undefined, cost_e7: 400_000 });
    fake.add("t-print", "result", { text: result, run: botRun("run-p"), task: fake.works.get("t-print-task")!.work.task });
    await news();
    expect(await within(await card()).findByText("Done. Nothing brought over yet · $0.04")).toBeInTheDocument();
    await userEvent.click(within(await card()).getByRole("button", { name: "Bring over the result of Find a printer" }));
    const sheet = await screen.findByRole("dialog");
    expect(within(sheet).getByRole("textbox", { name: "Text" })).toHaveValue(result);
    expect(within(sheet).getByText(/Ada waits for it and answers once/)).toBeInTheDocument();
    await userEvent.click(within(sheet).getByRole("checkbox", { name: /Always do this/ }));
    await userEvent.dblClick(within(sheet).getByRole("button", { name: "Bring over" }));
    await news();
    expect(asked("bring")).toMatchObject([{ task_id: "t-print", text: result, result_id: "t-print-task:1" }]);
    expect(asked("settings")).toMatchObject([{ threads_return: "always" }]);
    expect(await screen.findByText(/Ada is answering/)).toBeInTheDocument();
    expect(within(await card()).queryByRole("button", { name: /Bring over|Dismiss/ })).toBeNull();
  });

  it("stops waiting for a result when it is dismissed, and he can still bring it over", async () => {
    fake.startThread(ADA.id, "t-print", "Find a printer", "Compare.", { state: "done", held: true, answer: "ready" });
    fake.add("t-print", "result", { text: result, run: botRun("run-p"), task: fake.works.get("t-print-task")!.work.task });
    const { news } = await open("/chats/agent-1");
    await userEvent.click(await screen.findByRole("button", { name: "Dismiss the result of Find a printer" }));
    await news();
    expect(asked("dismiss_result")).toEqual([{ company_id: "comp-1", work_id: "t-print-task:1" }]);
    expect(await screen.findByText(/You kept the result in the thread/)).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Bring over the result of Find a printer" }));
    const sheet = await screen.findByRole("dialog");
    expect(within(sheet).getByText(/Nothing runs now/)).toBeInTheDocument();
    await userEvent.click(within(sheet).getByRole("button", { name: "Bring over" }));
    expect(asked("bring")[0]).not.toHaveProperty("result_id");
  });

  it("takes the words and the result from the thread, and not from what the chat has under the same number", async () => {
    fake.startThread(ADA.id, "t-print", "Find a printer", "Compare.");
    fake.add("t-print", "result", { text: result, run: botRun("run-p"), task: fake.works.get("t-print-task")!.work.task });
    fake.of("chat-ada").whole.set(2, "Hello. What shall I do? And much more.");
    const { news } = await open("/chats/agent-1");
    await userEvent.click(await screen.findByRole("button", { name: "Show the whole message" }));
    expect(await screen.findByText(/And much more/)).toBeInTheDocument();
    fake.setWork("t-print-task", { state: "done", held: true, answer: "ready" });
    await news();
    // It was opened again and is done once more, and the list does not know that yet.
    Object.assign(fake.works.get("t-print-task")!.work, { id: "t-print-task:2" });
    await userEvent.click(await screen.findByRole("button", { name: "Bring over the result of Find a printer" }));
    const sheet = await screen.findByRole("dialog");
    expect(within(sheet).getByRole("textbox", { name: "Text" })).toHaveValue(result);
    await userEvent.click(within(sheet).getByRole("button", { name: "Bring over" }));
    expect(asked("bring")).toMatchObject([{ text: result, result_id: "t-print-task:2" }]);
  });

  it("fills in nothing that was said before the thread started fresh", async () => {
    fake.startThread(ADA.id, "t-print", "Find a printer", "Compare.", { state: "done", held: true, answer: "ready" });
    fake.add("t-print", "reply", { text: "An old answer", run: botRun("run-o") });
    fake.change("t-print", { generation: 2 });
    await open("/chats/agent-1");
    await userEvent.click(await screen.findByRole("button", { name: "Bring over the result of Find a printer" }));
    expect(within(await screen.findByRole("dialog")).getByRole("textbox", { name: "Text" })).toHaveValue("");
  });

  it("tries work again that failed, and says why it did", async () => {
    fake.startThread(ADA.id, "t-print", "Find a printer", "Compare.", {
      state: "failed", held: true, can_retry: true, failed: botRun("run-p", { status: "failed", error: "The connection broke" }),
    });
    const { news } = await open("/chats/agent-1");
    expect(await screen.findByText("Failed: The connection broke.")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Try Find a printer again" }));
    await news();
    expect(asked("retry_work")).toEqual([{ company_id: "comp-1", work_id: "t-print-task:1", key: expect.any(String) }]);
    expect(asked("retry")).toEqual([]);
    expect(await within(await card()).findByText("Working")).toBeInTheDocument();
  });

  it("begins a thread of the bot with its request and its task, and stops only that task", async () => {
    fake.startThread(ADA.id, "t-print", "Find a printer", "Compare five printers.");
    const { news } = await open("/chats/agent-1/t-print");
    await userEvent.click(await screen.findByRole("button", { name: "Ada started this thread · Task 70 · The request" }));
    expect(screen.getByText("Compare five printers.")).toBeVisible();
    await userEvent.click(screen.getByRole("button", { name: "Stop Find a printer" }));
    await userEvent.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Stop" }));
    await news();
    expect(asked("stop_work")).toEqual([{ company_id: "comp-1", work_id: "t-print-task:1" }]);
    expect(asked("stop")).toEqual([]);
    expect(await screen.findByRole("button", { name: "Try Find a printer again" })).toBeInTheDocument();
  });

  it("says that a final answer goes over by itself, unless it waits for him", async () => {
    fake.startThread(ADA.id, "t-print", "Find a printer", "Compare.", { state: "done", held: true, answer: "too_long" });
    fake.add("t-print", "result", { text: result, run: botRun("run-p"), task: fake.works.get("t-print-task")!.work.task });
    fake.change("t-print", { returns_by_itself: true });
    const { news } = await open("/chats/agent-1/t-print");
    expect(await screen.findByText("This stays in the thread.")).toBeInTheDocument();
    fake.setWork("t-print-task", { held: false, answer: "brought" });
    await news();
    expect(await screen.findByText("The final answer goes to the main chat by itself.")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Turn off" }));
    expect(asked("settings")).toEqual([{ company_id: "comp-1", agent_id: "agent-1", threads_return: "ask" }]);
  });

  it("goes on as work after ten minutes, once", async () => {
    fake.end("chat-ada", "I have half of it.", { status: "timed_out", ended_by_time: 600_000 });
    fake.of("chat-ada").entries.at(-1)!.as_work = true;
    const { news } = await open("/chats/agent-1");
    expect(await screen.findByText(/reached 10 minutes/)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Continue as work" }));
    await news();
    expect(asked("continue_as_work")).toEqual([{ company_id: "comp-1", task_id: "chat-ada", seq: 3 }]);
    expect(await screen.findByRole("list", { name: "Work of Ada" })).toBeInTheDocument();
    await waitFor(() => expect(screen.queryByRole("button", { name: "Continue as work" })).toBeNull());
  });

  it("tells the computer which chat is looked at, and when none is", async () => {
    const { router } = await open("/chats/agent-1");
    await said("Hello Ada");
    expect(asked("looking")).toEqual([{ company_id: "comp-1", task_id: "chat-ada" }]);
    await act(async () => router.navigate("/chats/agent-1/t-email"));
    await said("The email is ready.");
    expect(asked("looking").at(-1)).toEqual({ company_id: "comp-1", task_id: "t-email" });
    const hidden = vi.spyOn(document, "visibilityState", "get").mockReturnValue("hidden");
    fireEvent(document, new Event("visibilitychange"));
    expect(asked("looking").at(-1)).toEqual({ company_id: "comp-1" });
    hidden.mockRestore();
    cleanup();
    fake.calls = [];
    await open("/chats/agent-1", { level: 73 });
    await said("Hello Ada");
    expect(asked("looking")).toEqual([]);
  });
});

describe("search, results and the panel", () => {
  it("finds messages in every chat and opens the place", async () => {
    const { path, router } = await open();
    await userEvent.type(await screen.findByRole("searchbox"), "email");
    const hits = await screen.findByRole("region", { name: "Messages found" });
    expect(path()).toBe("/chats?q=email");
    await userEvent.click(within(hits).getByRole("link", { name: /The email is ready|is ready/ }));
    expect(path()).toBe("/chats/agent-1/t-email?at=2&q=email");
    await waitFor(() => expect(document.querySelector('[data-seq="2"][data-marked]')).not.toBeNull());
    await act(async () => router.navigate(-1));
    expect(path()).toBe("/chats?q=email");
    expect(screen.getByRole("searchbox")).toHaveValue("email");
  });

  it("lists the results, and Back closes them", async () => {
    fake.results = [{ kind: "star", at: 1, title: "The email is ready.", task_id: "t-email", thread: "Launch email", seq: 2 }];
    const { path } = await open("/chats/agent-1");
    await said("Hello Ada");
    await write("Still here");
    await menuOf("More for Ada", /^Results/);
    expect(path()).toBe("/chats/agent-1?view=results");
    const results = await screen.findByRole("region", { name: "Results of Ada" });
    expect(await within(results).findByText("Starred messages")).toBeInTheDocument();
    await userEvent.click(within(document.querySelector<HTMLElement>(".chats-over")!).getByRole("button", { name: "Back to the chat" }));
    await waitFor(() => expect(path()).toBe("/chats/agent-1"));
    expect(box()).toHaveValue("Still here");
  });

  it("shows the bot’s work, files and settings, and saves a setting", async () => {
    const task = { id: "task-1", number: 1, title: "Check the prices", kind: "work", status: "in_progress", assignee_agent_id: ADA.id, updated_at: 1 };
    const { path } = await open("/chats/agent-1", {
      handlers: {
        "tasks.list": () => ({ tasks: [task, { ...task, id: "c", title: "A chat", kind: "chat" }, { ...task, id: "b", title: "Of Bo", assignee_agent_id: BO.id }] }),
        "costs.summary": () => ({ rows: [{ agent_id: ADA.id, cost_e7: 32_000_000, estimated_cost_e7: 0, unpriced_input_tokens: 0, unpriced_output_tokens: 0 }] }),
      },
    });
    const panel = await screen.findByRole("complementary", { name: "Ada’s work and files" });
    expect(await within(panel).findByText("Check the prices")).toBeInTheDocument();
    expect(within(panel).queryByText("A chat")).toBeNull();
    expect(within(panel).queryByText("Of Bo")).toBeNull();
    expect(await within(panel).findByText("$3.20")).toBeInTheDocument();
    await userEvent.click(within(panel).getByRole("button", { name: /^Files and memory/ }));
    expect(within(panel).getByText("soul.md")).toBeInTheDocument();
    await userEvent.click(within(panel).getByRole("button", { name: /^Settings/ }));
    await userEvent.click(within(panel).getByRole("button", { name: /^Muted/ }));
    expect(asked("settings")).toEqual([{ company_id: "comp-1", agent_id: "agent-1", muted: true }]);
    await waitFor(() => expect(within(panel).getByRole("button", { name: /^Muted/ })).toHaveTextContent("On"));
    await userEvent.click(within(panel).getByRole("button", { name: /messages an hour/ }));
    const limit = await screen.findByRole("textbox", { name: "Answered in one hour" });
    await userEvent.clear(limit);
    await userEvent.type(limit, "700{Enter}");
    expect(await screen.findByText("Use a number from 0 to 600.")).toBeInTheDocument();
    await userEvent.clear(limit);
    await userEvent.type(limit, "30{Enter}");
    await waitFor(() => expect(asked("settings").at(-1)).toMatchObject({ owner_per_hour: 30 }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await userEvent.click(within(panel).getByRole("button", { name: "Close" }));
    expect(screen.queryByRole("complementary", { name: "Ada’s work and files" })).toBeNull();
    expect(path()).toBe("/chats/agent-1");
    expect(localStorage.getItem("zerohead.bot_panel")).toBe("closed");
  });

  it("changes how a bot looks and talks", async () => {
    await open("/chats/agent-1", { level: 79 });
    const panel = await screen.findByRole("complementary", { name: "Ada’s work and files" });
    await userEvent.click(within(panel).getByRole("button", { name: /^Look and voice/ }));
    const sheet = await screen.findByRole("dialog", { name: "Look and voice of Ada" });
    await userEvent.click(within(sheet).getByRole("radio", { name: "Bunny" }));
    await userEvent.click(within(sheet).getByRole("radio", { name: "Sky" }));
    await userEvent.selectOptions(within(sheet).getByLabelText("How it talks"), "dry");
    expect(within(sheet).getByText(/A bold strategy/)).toBeInTheDocument();
    await userEvent.type(within(sheet).getByLabelText("In your own words"), " Call me boss. ");
    await userEvent.click(within(sheet).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(asked("settings")).toEqual([
      { company_id: "comp-1", agent_id: "agent-1", look: { shape: "bunny", color: "sky" }, voice: { tone: "dry", words: "Call me boss." } },
    ]);
    expect(within(panel).getByRole("button", { name: /^Look and voice/ })).toHaveTextContent("Dry humour");
  });

  it("makes a bot and opens its chat", async () => {
    const cy: Agent = { ...ADA, id: "agent-3", name: "Cy" };
    const create = vi.fn(() => {
      fake.bot(cy);
      return { agent: cy };
    });
    const harness = { harness: "claude_code", state: "connected", install: {}, sign_in: { state: "unknown" } };
    const { path } = await open("/chats", { handlers: { "agents.create": create, "harness.list": () => ({ harnesses: [harness] }) } });
    await userEvent.click(await screen.findByRole("button", { name: "New bot" }));
    await userEvent.type(await screen.findByRole("textbox", { name: "Name" }), "Cy");
    await userEvent.type(screen.getByRole("textbox", { name: "What should it do?" }), "Answers customers");
    await userEvent.click(screen.getByRole("button", { name: "Create bot" }));
    expect(create).toHaveBeenCalledWith({ company_id: "comp-1", name: "Cy", title: "Answers customers", adapter: "claude_code", introduce: true });
    await waitFor(() => expect(path()).toBe("/chats/agent-3"));
  });

  it("changes the model of one chat, and goes back to the bot's own", async () => {
    const update = vi.fn();
    await open("/chats/agent-1", { handlers: { "agents.update": update } });
    await said("Hello Ada");
    await userEvent.click(screen.getByRole("button", { name: /^Model: / }));
    let sheet = await screen.findByRole("dialog", { name: "How Ada answers in this chat" });
    expect(within(sheet).getByText(/and only here/)).toBeInTheDocument();
    expect(within(sheet).getByLabelText("Thinking")).toHaveDisplayValue("As Ada is set (Default)");
    await userEvent.selectOptions(within(sheet).getByLabelText("Thinking"), "high");
    await userEvent.click(within(sheet).getByRole("button", { name: "Save" }));
    expect(asked("set_model")).toEqual([{ company_id: "comp-1", task_id: "chat-ada", model: null, effort: "high" }]);
    await userEvent.click(await screen.findByRole("button", { name: /^Model: .*High/ }));
    sheet = await screen.findByRole("dialog", { name: "How Ada answers in this chat" });
    await userEvent.selectOptions(within(sheet).getByLabelText("Thinking"), "");
    await userEvent.click(within(sheet).getByRole("button", { name: "Save" }));
    expect(asked("set_model")[1]).toEqual({ company_id: "comp-1", task_id: "chat-ada", model: null, effort: null });
    expect(update).not.toHaveBeenCalled();
  });

  it("asks for a bot alone when some of its threads did not fit into the list, and not again and again", async () => {
    fake.bots.get(ADA.id)!.more_threads = 3;
    await open("/chats/agent-1");
    await said("Hello Ada");
    await waitFor(() => expect(asked("list")).toHaveLength(2));
    expect(asked("list")[1]).toEqual({ company_id: "comp-1", agent_ids: ["agent-1"] });
    await act(() => new Promise((done) => setTimeout(done, 50)));
    expect(asked("list")).toHaveLength(2);
  });

  it("changes the model of the bot from its panel, and says that its tasks use it too", async () => {
    const update = vi.fn((params: Record<string, unknown>) => ({ agent: { ...ADA, adapter_config: params.adapter_config as never } }));
    await open("/chats/agent-1", { handlers: { "agents.update": update } });
    await said("Hello Ada");
    await userEvent.click(within(screen.getByRole("complementary", { name: /Ada/ })).getByRole("button", { name: /^Settings/ }));
    await userEvent.click(within(screen.getByRole("complementary", { name: /Ada/ })).getByRole("button", { name: /^Model/ }));
    const sheet = await screen.findByRole("dialog", { name: "How Ada answers" });
    expect(within(sheet).getByText(/in every task of Ada/)).toBeInTheDocument();
    await userEvent.selectOptions(within(sheet).getByLabelText("Thinking"), "high");
    await userEvent.click(within(sheet).getByRole("button", { name: "Save" }));
    expect(update).toHaveBeenCalledWith({ company_id: "comp-1", agent_id: "agent-1", adapter_config: { effort: "high" } });
  });
});
