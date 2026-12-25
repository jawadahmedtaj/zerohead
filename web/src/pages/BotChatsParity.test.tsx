import { act, cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { StandaloneChatSummary } from "../api/types";
import { forgetStores } from "../lib/botChats/useStores";
import { botEntry, botRun, FakeBotChats, isFailure } from "../test/botChats";
import { ADA, NEVER_ANSWERED, renderInShell, RpcFailure, type RpcHandlers } from "../test/harness";
import { BotChatsPage } from "./BotChatsPage";
import { oldChats } from "./chats/OldChats";
import { paceOf } from "./chats/Live";

/* The rest of today's Chat in a bot's chat, from API level 77 (`plan/51` package G2). */

const METHODS = [
  "list", "open", "entries", "content", "send", "retry", "read", "star", "settings", "stop", "take_back", "start_fresh",
  "create_thread", "set_start", "set_model", "archived_threads", "bring", "search", "results", "looking",
  "options", "make_task", "clear", "live",
];
const CHAT = { company_id: "comp-1", task_id: "chat-ada" };
const connected = (harness: string) => ({ harness, state: "connected", install: {}, sign_in: { state: "unknown" } });

let fake: FakeBotChats;

async function open(entry = "/chats/agent-1", options: { level?: number; handlers?: RpcHandlers } = {}) {
  const shell = await renderInShell({
    entry,
    serverApiLevel: options.level ?? 77,
    handlers: {
      "agents.list": (params) => ({ agents: params.archived || params.deleted ? [] : [ADA] }),
      "runs.log": () => ({ entries: [] }),
      "companies.list": () => ({ companies: [{ id: "comp-1", name: "Acme", created_at: 1, updated_at: 1 }] }),
      "bot_files.get": () => ({ agent_id: ADA.id, revision: 1, company_read: false, files: [] }),
      "slash.catalog": () => ({ entries: [] }),
      "harness.list": () => ({ harnesses: [connected("claude_code"), connected("codex"), { ...connected("pi"), state: "found" }] }),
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
    },
    routes: [
      { path: "/chats/:agentId?/:taskId?", element: <BotChatsPage /> },
      { path: "*", element: <p>Somewhere else</p> },
    ],
  });
  const queue: [string, unknown][] = [];
  fake.onEvent = (event, data) => queue.push([event, data]);
  const news = async () => {
    for (let next = queue.shift(); next; next = queue.shift()) await shell.emit(...next);
  };
  await said("Hello Ada");
  return { ...shell, news, path: () => shell.router.state.location.pathname };
}

const box = () => screen.getByLabelText(/^(Message Ada|Write in this thread)$/);
const messages = () => within(document.querySelector<HTMLElement>(".bot-transcript")!);
const said = (words: string | RegExp) =>
  waitFor(() => {
    const found = messages().getAllByText(words);
    return found.find((el) => !el.classList.contains("sr-only")) ?? found[0]!;
  });
const send = async (text: string) => {
  await userEvent.click(box());
  await userEvent.paste(text);
  await userEvent.click(screen.getByRole("button", { name: "Send" }));
};
const menuOf = async (name: string | RegExp, item: string | RegExp) => {
  await userEvent.click(screen.getAllByRole("button", { name }).at(-1)!);
  await userEvent.click(await screen.findByRole("menuitem", { name: item }));
};
const asked = (method: string) => fake.calls.filter((call) => call.method === `bot_chats.${method}`).map((call) => call.params);
const picture = (name = "shop.png") => new File(["picture"], name, { type: "image/png" });
const uploads = (): RpcHandlers => {
  let made = 0;
  return {
    "attachments.upload_start": () => ({ upload_id: `up-${++made}`, chunk_size: 1000 }),
    "attachments.upload_chunk": (params) => ({ received_bytes: (params.offset as number) + atob(params.data_base64 as string).length }),
    "attachments.upload_abort": () => ({}),
    "attachments.read": () => ({ data_base64: "", eof: true, total_bytes: 0, offset: 0, mime_type: "image/png" }),
  };
};
const drop = (target: Element, ...files: File[]) => fireEvent.drop(target, { dataTransfer: { files, types: ["Files"], items: [] } });

beforeEach(() => {
  localStorage.clear();
  forgetStores();
  fake = new FakeBotChats();
  fake.bot(ADA, { task_id: "chat-ada", lead: true });
  fake.chat(ADA.id, "chat-ada", [
    botEntry(1, "owner", { text: "Hello Ada" }),
    botEntry(2, "reply", { text: "Hello. What shall I do?", run: botRun("run-a") }),
  ]);
});
afterEach(cleanup);

it("shows none of it on a computer below level 77", async () => {
  await open("/chats/agent-1", { level: 76 });
  expect(screen.queryByRole("button", { name: "Answer only" })).toBeNull();
  expect(screen.getByRole("button", { name: /^Model: .*Change$/ })).toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: "More for Ada" }));
  await screen.findByRole("menuitem", { name: /Start fresh/ });
  for (const item of [/Answer only/, /old chat/, /Delete the messages/]) expect(screen.queryByRole("menuitem", { name: item })).toBeNull();
  await userEvent.keyboard("{Escape}");
  fake.begin("chat-ada");
  expect(asked("live")).toEqual([]);
  fake.refuse.set("bot_chats.send", { code: "invalid", message: "No." });
  await send("Listen");
  expect(await screen.findByText("Not sent")).toBeInTheDocument();
});

describe("tool, model and thinking level", () => {
  const choose = async (tool: string, model: RegExp) => {
    await userEvent.click(within(document.querySelector<HTMLElement>(".chat-top")!).getByRole("button", { name: /^Model: / }));
    const sheet = await screen.findByRole("dialog", { name: "Model" });
    await userEvent.click(within(sheet).getByRole("tab", { name: tool }));
    await userEvent.click(within(sheet).getByRole("option", { name: model }));
  };

  it("offers the connected tools only, and says that it counts only here", async () => {
    await open();
    await userEvent.click(within(document.querySelector<HTMLElement>(".chat-top")!).getByRole("button", { name: /^Model: / }));
    const sheet = await screen.findByRole("dialog", { name: "Model" });
    expect(within(sheet).getAllByRole("tab").map((tab) => tab.textContent)).toEqual(["Pinned", "Claude", "Codex"]);
    expect(within(sheet).getByText("Only in this chat")).toBeInTheDocument();
    expect(within(sheet).getByRole("option", { name: /As Ada is set/ })).toHaveAttribute("aria-selected", "true");
    await userEvent.click(within(sheet).getByRole("tab", { name: "Codex" }));
    expect(within(sheet).queryByRole("option", { name: /As Ada is set/ })).toBeNull();
  });

  it("changes the tool first and then the model, and never the bot", async () => {
    const update = vi.fn();
    await open("/chats/agent-1", { handlers: { "agents.update": update } });
    await choose("Codex", /GPT-5\.6 Luna/);
    await waitFor(() => expect(asked("set_model")).toHaveLength(1));
    expect(asked("options")).toEqual([{ ...CHAT, adapter_override: "codex" }]);
    expect(asked("set_model")[0]).toMatchObject({ ...CHAT, effort: null, model: "gpt-5.6-luna" });
    expect(fake.calls.findIndex((call) => call.method === "bot_chats.options")).toBeLessThan(fake.calls.findIndex((call) => call.method === "bot_chats.set_model"));
    expect(await screen.findByText("Ada answers with Codex in this chat now.")).toBeInTheDocument();
    expect(update).not.toHaveBeenCalled();

    // And back to what the bot is set to.
    await menuOf("More for Ada", /own tool and model/);
    await waitFor(() => expect(asked("options")).toHaveLength(2));
    expect(asked("options")[1]).toEqual({ ...CHAT, adapter_override: null });
    expect(fake.of("chat-ada").conversation).toMatchObject({ model: { model_from: "bot", effort_from: "bot" } });
    expect(fake.of("chat-ada").conversation.adapter_override).toBeUndefined();
  });

  it("stays open while a level is saved, and keeps the last one of several quick steps", async () => {
    const waiting: (() => void)[] = [];
    const { sockets } = await open("/chats/agent-1", {
      handlers: {
        "bot_chats.set_model": (params) => {
          const answer = fake.answer("bot_chats.set_model", params);
          const id = sockets[0]!.sent.at(-1)!.id;
          waiting.push(() => sockets[0]!.replyOk(id, answer));
          return NEVER_ANSWERED;
        },
      },
    });
    const level = () => within(document.querySelector<HTMLElement>(".chat-top")!).getByRole("button", { name: /^Reasoning effort: / });
    await userEvent.click(level());
    const sheet = await screen.findByRole("dialog", { name: "Reasoning effort" });
    await userEvent.click(within(sheet).getByRole("button", { name: "Low" }));
    expect(level()).toHaveAccessibleName("Reasoning effort: Low");
    await userEvent.click(within(sheet).getByRole("button", { name: "Medium" }));
    await userEvent.click(within(sheet).getByRole("button", { name: "High" }));
    expect(level()).toHaveAccessibleName("Reasoning effort: High");
    expect(sheet).toBeInTheDocument();
    expect(asked("set_model")).toHaveLength(1);
    await act(async () => waiting[0]!());
    await waitFor(() => expect(waiting).toHaveLength(2));
    await act(async () => waiting[1]!());
    expect(asked("set_model").map((params) => params.effort)).toEqual(["low", "high"]);
    expect(level()).toHaveAccessibleName("Reasoning effort: High");
    expect(screen.getByRole("dialog", { name: "Reasoning effort" })).toBe(sheet);
    await userEvent.keyboard("{Escape}");
    expect(level()).toHaveFocus();
  });

  it("says that the model from before went with the old tool", async () => {
    fake.change("chat-ada", { model: { model: "opus", model_from: "chat", effort_from: "bot" } });
    await open();
    await choose("Codex", /^Default/);
    expect(await screen.findByText(/The model from before belongs to the other tool, so Codex uses its own/)).toBeInTheDocument();
    expect(asked("set_model")).toEqual([]);
  });

  it("says why it could not be changed, and what is changed all the same", async () => {
    await open();
    fake.refuse.set("bot_chats.options", { code: "conflict", message: "Stop the reply before changing these settings." });
    await choose("Codex", /GPT-5\.6 Luna/);
    expect(await screen.findByRole("alert")).toHaveTextContent("Stop the reply before changing these settings.");
    expect(asked("set_model")).toEqual([]);
    fake.refuse.set("bot_chats.set_model", { code: "invalid", message: "This model is gone." });
    await choose("Codex", /GPT-5\.6 Luna/);
    expect(await screen.findByRole("alert")).toHaveTextContent("The tool is changed, but the model is not. This model is gone.");
  });
});

describe("Answer only", () => {
  it("is one press, stays visible while it is on, and is one press to turn off", async () => {
    const { news } = await open();
    await userEvent.click(screen.getByRole("button", { name: "Answer only" }));
    await news();
    expect(await screen.findByText(/changes nothing/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Answer only" })).toHaveAttribute("aria-pressed", "true");
    await userEvent.click(screen.getByRole("button", { name: "Turn off" }));
    await news();
    await waitFor(() => expect(screen.queryByText(/changes nothing/)).toBeNull());
    expect(asked("options")).toEqual([{ ...CHAT, answer_only: true }, { ...CHAT, answer_only: false }]);
  });

  it("shows the words of a tool that cannot promise it, and stays off", async () => {
    fake.noAnswerOnly = ["claude_code"];
    await open();
    await userEvent.click(screen.getByRole("button", { name: "Answer only" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Choose another tool for Answer only.");
    expect(screen.getByRole("button", { name: "Answer only" })).toHaveAttribute("aria-pressed", "false");
  });

  it("sends nothing while it is being saved, so no answer comes with the old rule", async () => {
    let done: (() => void) | undefined;
    const { sockets } = await open("/chats/agent-1", {
      handlers: {
        "bot_chats.options": (params) => {
          const answer = fake.answer("bot_chats.options", params);
          const id = sockets[0]!.sent.at(-1)!.id;
          done = () => sockets[0]!.replyOk(id, answer);
          return NEVER_ANSWERED;
        },
      },
    });
    await userEvent.click(box());
    await userEvent.paste("Look at it");
    await userEvent.click(screen.getByRole("button", { name: "Answer only" }));
    expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
    await act(async () => done!());
    await waitFor(() => expect(screen.getByRole("button", { name: "Send" })).toBeEnabled());
    expect(box()).toHaveValue("Look at it");
  });
});

describe("the reply as it is written", () => {
  it("draws the words as they come, and the finished entry takes their place", async () => {
    const { news } = await open();
    const run = fake.begin("chat-ada");
    await news();
    fake.write("chat-ada", "The prices ");
    await news();
    expect(await said(/The prices/)).toBeInTheDocument();
    fake.write("chat-ada", "are right.");
    await news();
    expect(await said(/The prices are right\./)).toBeInTheDocument();
    // Nothing is read aloud in pieces.
    expect(messages().queryByText("Ada: The prices are right.")).toBeNull();
    fake.end("chat-ada", "The prices are right.");
    await news();
    await waitFor(() => expect(screen.queryByText("Writing…")).toBeNull());
    expect(messages().getAllByText("The prices are right.")).toHaveLength(1);
    expect(messages().getByText("Ada: The prices are right.")).toBeInTheDocument();
    expect(asked("live")[0]).toEqual({ ...CHAT, run_id: run, offset: 0 });
  });

  it("asks for what it missed, once it is opened in the middle", async () => {
    fake.begin("chat-ada", "run-9");
    fake.write("chat-ada", "Half of it");
    await open();
    expect(await said("Half of it")).toBeInTheDocument();
  });

  it("tells the computer that it wants the words", async () => {
    await open();
    expect(asked("looking")[0]).toEqual({ ...CHAT, live: true });
  });

  it("is drawn less often the longer it is", () => {
    expect(paceOf(0)).toBeLessThan(120);
    expect(paceOf(10_000)).toBeGreaterThan(paceOf(1_000));
    expect(paceOf(1_000_000)).toBe(600);
  });
});

describe("files and long messages", () => {
  it("takes files that are dropped anywhere on the chat, and sends them without a word", async () => {
    const { news } = await open("/chats/agent-1", { handlers: uploads() });
    drop(document.querySelector(".bot-transcript")!, picture());
    expect(await screen.findByText(/^shop\.png · /)).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Send" }));
    await waitFor(() => expect(asked("send")).toHaveLength(1));
    expect(asked("send")[0]).toMatchObject({ body: "", staged_upload_ids: ["up-1"] });
    await news();
  });

  it("adds a file that is dropped on the box once", async () => {
    await open("/chats/agent-1", { handlers: uploads() });
    drop(box(), picture());
    await screen.findByText(/^shop\.png · /);
    expect(screen.getAllByRole("button", { name: "Remove shop.png" })).toHaveLength(1);
  });

  it("puts a refused message back into the box, with its files, its quote and the reason", async () => {
    await open("/chats/agent-1", { handlers: uploads() });
    await menuOf("More for this message", "Reply");
    drop(document.querySelector(".bot-transcript")!, picture());
    await screen.findByText(/^shop\.png · /);
    fake.refuse.set("bot_chats.send", { code: "invalid", message: "This is too long for Claude Code." });
    await send("A very long message");
    expect(await screen.findByRole("alert")).toHaveTextContent("This is too long for Claude Code.");
    expect(box()).toHaveValue("A very long message");
    expect(screen.getByText(/^shop\.png · /)).toBeInTheDocument();
    expect(screen.getByText(/^Reply to Ada:/)).toBeInTheDocument();
    expect(screen.queryByText("Not sent")).toBeNull();
    // It goes out when he presses again, with a key of its own.
    await userEvent.click(screen.getByRole("button", { name: "Send" }));
    await waitFor(() => expect(asked("send")).toHaveLength(2));
    expect(asked("send")[1]!.key).not.toBe(asked("send")[0]!.key);
    expect(asked("send")[1]).toMatchObject({ body: "A very long message", reply_to_seq: 2, staged_upload_ids: ["up-2"] });
  });

  it("leaves it in the chat when he has begun another one", async () => {
    let refuse: (() => void) | undefined;
    const { sockets } = await open("/chats/agent-1", {
      handlers: {
        "bot_chats.send": () => {
          const id = sockets[0]!.sent.at(-1)!.id;
          refuse = () => sockets[0]!.replyError(id, "invalid", "No.");
          return NEVER_ANSWERED;
        },
      },
    });
    await send("The first");
    await userEvent.click(box());
    await userEvent.paste("The second");
    await act(async () => refuse!());
    expect(await screen.findByText("Not sent")).toBeInTheDocument();
    expect(box()).toHaveValue("The second");
    // It does not jump into the box later, when that is empty again.
    await userEvent.clear(box());
    expect(box()).toHaveValue("");
    expect(screen.getByText("Not sent")).toBeInTheDocument();
  });

  it("says that the files of a message he takes back are gone", async () => {
    const { news } = await open();
    fake.add("chat-ada", "owner", { text: "Look", waiting: true, attachments: [{ id: "a-1", task_id: "chat-ada", kind: "link", title: "Shop", url: "https://example.com", created_at: 1 }] });
    await news();
    await said("Look");
    await menuOf("More for your message", /Take back/);
    expect(await screen.findByText(/The files of this message are gone/)).toBeInTheDocument();
    expect(box()).toHaveValue("Look");
  });
});

describe("a task from a message", () => {
  it("is made with one press, once, and shown as a link", async () => {
    const { path } = await open();
    await menuOf("More for this message", "Turn into a task");
    await userEvent.click(await screen.findByRole("link", { name: "Task 43" }));
    expect(asked("make_task")).toEqual([{ ...CHAT, seq: 2, key: expect.any(String) }]);
    expect(path()).toBe("/tasks/made-43");
  });

  it("uses the key again after a lost answer, and a new one for a new press", async () => {
    let lost = true;
    await open("/chats/agent-1", {
      handlers: {
        "bot_chats.make_task": (params) => {
          const answer = fake.answer("bot_chats.make_task", params);
          if (!lost) return answer;
          lost = false;
          throw new RpcFailure("internal", "Connection lost while sending your request.");
        },
      },
    });
    for (let i = 0; i < 3; i++) {
      await menuOf("More for this message", "Turn into a task");
      await waitFor(() => expect(asked("make_task")).toHaveLength(i + 1));
    }
    const [first, second, third] = asked("make_task").map((params) => params.key);
    expect(second).toBe(first);
    expect(third).not.toBe(first);
  });
});

describe("deleting the messages", () => {
  it("asks first, says what goes and what stays, and leaves an empty chat", async () => {
    const { news } = await open();
    await menuOf("More for this message", "Reply");
    await menuOf("More for Ada", /Delete the messages/);
    const sheet = await screen.findByRole("dialog", { name: "Delete the messages?" });
    expect(sheet).toHaveTextContent(/every file sent here is gone for good/);
    expect(sheet).toHaveTextContent(/What it cost stays in Spending/);
    expect(asked("clear")).toEqual([]);
    await userEvent.click(within(sheet).getByRole("button", { name: "Delete the messages" }));
    await news();
    expect(asked("clear")).toEqual([{ ...CHAT, generation: 1, confirm: true }]);
    expect(await said("This chat starts here.")).toBeInTheDocument();
    expect(messages().queryByText("Hello Ada")).toBeNull();
    expect(screen.queryByText(/^Reply to Ada:/)).toBeNull();
    // Now there is nothing left to delete, and he writes on.
    await userEvent.click(screen.getByRole("button", { name: "More for Ada" }));
    await screen.findByRole("menuitem", { name: /Start fresh/ });
    expect(screen.queryByRole("menuitem", { name: /Delete the messages/ })).toBeNull();
    await userEvent.keyboard("{Escape}");
    await send("/clear");
    expect(await screen.findByText("There are no messages to delete.")).toBeInTheDocument();
    expect(asked("send")).toEqual([]);
    expect(asked("clear")).toHaveLength(1);
    await send("Again");
    expect(asked("send")[0]).toMatchObject({ body: "Again", generation: 2 });
  });

  it("asks for /clear too, and sends the other commands", async () => {
    await open();
    await send("/clear");
    const sheet = await screen.findByRole("dialog", { name: "Delete the messages?" });
    expect(asked("send")).toEqual([]);
    await userEvent.click(within(sheet).getByRole("button", { name: "Go back" }));
    expect(box()).toHaveValue("");
    for (const command of ["/compact", "/new", "/model opus", "/effort high", "/cost"]) await send(command);
    await waitFor(() => expect(asked("send").map((params) => params.body)).toEqual(["/compact", "/new", "/model opus", "/effort high", "/cost"]));
    expect(asked("clear")).toEqual([]);
  });

  it("deletes nothing when the chat was started fresh meanwhile, and says so", async () => {
    const { news } = await open();
    await menuOf("More for Ada", /Delete the messages/);
    const sheet = await screen.findByRole("dialog", { name: "Delete the messages?" });
    fake.answer("bot_chats.start_fresh", { ...CHAT, generation: 1, key: "k" });
    await news();
    await userEvent.click(within(sheet).getByRole("button", { name: "Delete the messages" }));
    expect(await within(sheet).findByRole("alert")).toHaveTextContent("This chat changed. Check it again first.");
    expect(asked("clear")[0]).toMatchObject({ generation: 1 });
    expect(fake.of("chat-ada").entries.length).toBeGreaterThan(1);
  });
});

describe("a thread from an old chat", () => {
  const old = (id: string, title: string, extra: Partial<StandaloneChatSummary> = {}): StandaloneChatSummary => ({
    id, title, adapter: "claude_code", model: null, effort: null, company_id: "comp-1", company_name: "Acme", archived_at: null,
    created_at: 1, updated_at: 1, last_message_at: 1, last_preview: null, is_running: false, ...extra,
  });
  const CHATS = [
    old("o-1", "Launch plan", { last_message_at: 5 }),
    old("o-2", "Holiday", { company_id: null, company_name: null, last_message_at: 9 }),
    old("o-3", "Other company", { company_id: "comp-2" }),
    old("o-4", "Posters", { archived_at: 3, last_preview: "The printer in town" }),
  ];

  it("lists those of this company and the independent ones, newest first", () => {
    expect(oldChats(CHATS, "comp-1", "").map((chat) => chat.id)).toEqual(["o-2", "o-1", "o-4"]);
    expect(oldChats(CHATS, "comp-1", " PRINTER town").map((chat) => chat.id)).toEqual(["o-4"]);
  });

  it("starts from the one he chooses, and says first when it belongs to no company", async () => {
    const list = vi.fn(() => ({ chats: CHATS }));
    const { path } = await open("/chats/agent-1", { handlers: { "standalone_chat.list": list } });
    await menuOf("More for Ada", "New thread from an old chat");
    const sheet = await screen.findByRole("dialog", { name: "New thread from an old chat" });
    expect(within(sheet).getByRole("button", { name: "Start thread" })).toBeDisabled();
    await userEvent.click(await within(sheet).findByRole("radio", { name: /Launch plan/ }));
    expect(within(sheet).queryByText(/will be shown to Ada/)).toBeNull();
    await userEvent.type(within(sheet).getByRole("searchbox", { name: "Search" }), "holi");
    await userEvent.click(within(sheet).getByRole("radio", { name: /Holiday.*Independent/ }));
    expect(within(sheet).getByText(/Its words will be shown to Ada/)).toBeInTheDocument();
    expect(asked("create_thread")).toEqual([]);
    await userEvent.click(within(sheet).getByRole("button", { name: "Start thread" }));
    await waitFor(() => expect(path()).toMatch(/^\/chats\/agent-1\/thread-/));
    expect(asked("create_thread")).toEqual([
      { company_id: "comp-1", agent_id: "agent-1", key: expect.any(String), from: { at: "old_chat", chat_id: "o-2" } },
    ]);
    expect(await screen.findByText(/starts with a short summary of your old chat/)).toBeInTheDocument();
  });

  it("uses the key again when it did not work, and says when there is none", async () => {
    await open("/chats/agent-1", { handlers: { "standalone_chat.list": () => ({ chats: CHATS }) } });
    await menuOf("More for Ada", "New thread from an old chat");
    const sheet = await screen.findByRole("dialog", { name: "New thread from an old chat" });
    await userEvent.click(await within(sheet).findByRole("radio", { name: /Posters/ }));
    fake.refuse.set("bot_chats.create_thread", { code: "conflict", message: "This chat is empty." });
    await userEvent.click(within(sheet).getByRole("button", { name: "Start thread" }));
    expect(await within(sheet).findByRole("alert")).toHaveTextContent("This chat is empty.");
    await userEvent.click(within(sheet).getByRole("button", { name: "Start thread" }));
    await waitFor(() => expect(asked("create_thread")).toHaveLength(2));
    expect(asked("create_thread")[1]!.key).toBe(asked("create_thread")[0]!.key);
    cleanup();
    await open();
    await menuOf("More for Ada", "New thread from an old chat");
    expect(await screen.findByText("There is no old chat to start from.")).toBeInTheDocument();
  });
});

it("says the tool, the model and the cost of a reply, and never $0 for a price that is not known", async () => {
  const { news } = await open();
  fake.end("chat-ada", "Done.", { adapter: "codex", model: "gpt-5.6-luna", cost_e7: undefined });
  await news();
  await said("Done.");
  expect(messages().getByText(/^Claude Code · .*\$0\.02/)).toBeInTheDocument();
  expect(messages().getByText(/^Codex · .*Price not known/)).toBeInTheDocument();
  expect(screen.queryByText(/\$0\.00/)).toBeNull();
});
