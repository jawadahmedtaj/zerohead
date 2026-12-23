import { QueryClient } from "@tanstack/react-query";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { applyStandaloneChatDelta, applyStandaloneChatUpdated, queryKeys } from "../api/events";
import { STANDALONE_CHAT_API_LEVEL } from "../api/serverInfo";
import type {
  StandaloneChatGetResult,
  StandaloneChatMessage,
  StandaloneChatSummary,
} from "../api/types";
import { NEVER_ANSWERED, renderInShell, RpcFailure, type RpcHandlers } from "../test/harness";
import { FirstCompanyPage } from "./FirstCompanyPage";
import { StandaloneChatPage } from "./StandaloneChatPage";

function makeChat(overrides: Partial<StandaloneChatSummary> = {}): StandaloneChatSummary {
  const now = Date.now();
  return {
    id: "sc-1",
    title: "Architecture brainstorm",
    adapter: "claude_code",
    model: "sonnet",
    effort: "medium",
    company_id: null,
    archived_at: null,
    created_at: now - 120_000,
    updated_at: now - 30_000,
    last_message_at: now - 30_000,
    last_preview: "Let's keep it simple.",
    is_running: false,
    company_name: null,
    ...overrides,
  };
}

function makeMessage(overrides: Partial<StandaloneChatMessage> = {}): StandaloneChatMessage {
  const now = Date.now();
  return {
    id: "msg-1",
    chat_id: "sc-1",
    role: "user",
    content: "How should we structure this?",
    status: "complete",
    error: null,
    adapter: null,
    model: null,
    effort: null,
    input_tokens: null,
    output_tokens: null,
    cost_e7: null,
    created_at: now - 60_000,
    finished_at: now - 60_000,
    ...overrides,
  };
}

const CONNECTED_HARNESSES = [
  {
    harness: "claude_code",
    label: "Claude Code",
    program: "claude",
    state: "connected",
    path: "/usr/bin/claude",
    version: "1.0.0",
    auth: null,
    checked_at: null,
    check: null,
    install: { can: true, command: null, hint: null, run: null },
  },
];

afterEach(() => {
  window.localStorage.clear();
  vi.restoreAllMocks();
});

describe("StandaloneChatPage", () => {
  it("hides Chat nav and makes zero standalone_chat.* calls below STANDALONE_CHAT_API_LEVEL", async () => {
    const calls: string[] = [];
    await renderInShell({
      entry: "/chat",
      routes: [
        { path: "chat", element: <StandaloneChatPage /> },
        { path: "chat/:chatId", element: <StandaloneChatPage /> },
      ],
      serverApiLevel: STANDALONE_CHAT_API_LEVEL - 1,
      handlers: {
        "standalone_chat.list": () => {
          calls.push("standalone_chat.list");
          return { chats: [] };
        },
      },
    });
    expect(await screen.findByText(/API level 42/i)).toBeInTheDocument();
    expect(
      screen.queryByRole("navigation", { name: "Computer navigation" }),
    ).not.toBeInTheDocument();
    expect(calls).toEqual([]);
  });

  it("shows top-level Chat in computer nav and phone tabs at API level 42", async () => {
    await renderInShell({
      entry: "/chat",
      routes: [
        { path: "chat", element: <StandaloneChatPage /> },
        { path: "chat/:chatId", element: <StandaloneChatPage /> },
      ],
      serverApiLevel: STANDALONE_CHAT_API_LEVEL,
      handlers: {
        "harness.list": () => ({ harnesses: CONNECTED_HARNESSES }),
        "standalone_chat.list": () => ({ chats: [makeChat()] }),
      },
    });

    const computerNav = await screen.findByRole("navigation", { name: "Computer navigation" });
    expect(within(computerNav).getByRole("link", { name: /Chat/i })).toBeInTheDocument();

    const phoneTabs = screen.getByRole("navigation", { name: "Primary navigation" });
    expect(within(phoneTabs).getByRole("link", { name: /Chat/i })).toBeInTheDocument();
    expect(within(phoneTabs).queryByRole("link", { name: /Assistants/i })).not.toBeInTheDocument();
  });

  it("sends a follow-up on Enter and stops an active reply", async () => {
    const user = userEvent.setup();
    const sent: Array<Record<string, unknown>> = [];
    const cancelled: Array<Record<string, unknown>> = [];
    let currentChat = makeChat();
    const messages: StandaloneChatMessage[] = [
      makeMessage(),
      makeMessage({
        id: "msg-2",
        role: "assistant",
        content: "Keep it **clean** and modular.",
        adapter: "claude_code",
        model: "sonnet",
        input_tokens: 800,
        output_tokens: 400,
        cost_e7: 100_000,
      }),
    ];

    await renderInShell({
      entry: "/chat/sc-1",
      routes: [
        { path: "chat", element: <StandaloneChatPage /> },
        { path: "chat/:chatId", element: <StandaloneChatPage /> },
      ],
      serverApiLevel: STANDALONE_CHAT_API_LEVEL,
      handlers: {
        "harness.list": () => ({ harnesses: CONNECTED_HARNESSES }),
        "standalone_chat.list": () => ({ chats: [currentChat] }),
        "standalone_chat.get": () => ({
          chat: currentChat,
          messages: [...messages],
          has_more: false,
        }),
        "standalone_chat.send": (params) => {
          sent.push(params as Record<string, unknown>);
          currentChat = { ...currentChat, is_running: true };
          const userMsg = makeMessage({
            id: "msg-3",
            role: "user",
            content: String((params as { content: string }).content),
          });
          const asstMsg = makeMessage({
            id: "msg-4",
            role: "assistant",
            content: "Working on it",
            status: "running",
          });
          messages.push(userMsg, asstMsg);
          return { user_message: userMsg, assistant_message: asstMsg };
        },
        "standalone_chat.cancel": (params) => {
          cancelled.push(params as Record<string, unknown>);
          return { cancelled: true };
        },
      },
    });

    expect(await screen.findByText(/How should we structure this\?/i)).toBeInTheDocument();
    expect(screen.getByText(/1\.2k tokens/i)).toBeInTheDocument();

    const composer = screen.getByLabelText("Chat message");
    await user.type(composer, "Draft the rollout plan{Enter}");

    await waitFor(() => {
      expect(sent).toEqual([{ chat_id: "sc-1", content: "Draft the rollout plan" }]);
    });

    const stopBtn = await screen.findByRole("button", { name: /Stop/i });
    await user.click(stopBtn);
    await waitFor(() => {
      expect(cancelled).toEqual([{ chat_id: "sc-1" }]);
    });
  });

  it("connects to a company and disconnects back to Independent with a fresh-session notice", async () => {
    const user = userEvent.setup();
    const updates: Array<Record<string, unknown>> = [];
    let currentChat = makeChat();

    await renderInShell({
      entry: "/chat/sc-1",
      routes: [
        { path: "chat", element: <StandaloneChatPage /> },
        { path: "chat/:chatId", element: <StandaloneChatPage /> },
      ],
      serverApiLevel: STANDALONE_CHAT_API_LEVEL,
      handlers: {
        "companies.list": () => ({
          companies: [{ id: "company-1", name: "Acme", created_at: 1, updated_at: 1 }],
        }),
        "harness.list": () => ({ harnesses: CONNECTED_HARNESSES }),
        "standalone_chat.list": () => ({ chats: [currentChat] }),
        "standalone_chat.get": () => ({ chat: currentChat, messages: [], has_more: false }),
        "standalone_chat.update": (params) => {
          const p = params as Record<string, unknown>;
          updates.push(p);
          if (p.company_id === null) {
            currentChat = { ...currentChat, company_id: null, company_name: null };
          } else if (typeof p.company_id === "string") {
            currentChat = { ...currentChat, company_id: p.company_id, company_name: "Acme" };
          }
          return { chat: currentChat };
        },
      },
    });

    await screen.findByRole("button", { name: "Architecture brainstorm" });
    const pill = screen.getByTestId("company-context-pill");
    expect(pill).toHaveTextContent("Independent");

    await user.click(pill);
    await user.click(await screen.findByRole("menuitem", { name: /Acme/i }));
    await waitFor(() => {
      expect(updates).toContainEqual({ chat_id: "sc-1", company_id: "company-1" });
    });

    await waitFor(() => {
      expect(screen.getByTestId("company-context-pill")).toHaveTextContent(/Acme.*Memory · Read-only/);
      expect(screen.getByTestId("context-notice")).toHaveTextContent(
        "Connected to Acme with read-only access to company memory. Next message starts a fresh session.",
      );
    });

    await user.click(screen.getByTestId("company-context-pill"));
    await user.click(await screen.findByRole("menuitem", { name: /Disconnect/i }));

    await waitFor(() => {
      expect(updates).toContainEqual({ chat_id: "sc-1", company_id: null });
    });
    await waitFor(() => expect(screen.getByTestId("company-context-pill")).toHaveTextContent("Independent"));
    expect(screen.getByTestId("company-context-pill")).not.toHaveTextContent("Read-only");
    expect(await screen.findByTestId("context-notice")).toHaveTextContent(
      /Disconnected from Acme\. Next message starts a fresh independent session\./i,
    );
  });

  it("assembles live deltas and does not let stale running updates overwrite deltas or completed turns", () => {
    const qc = new QueryClient();
    const chat = makeChat({ is_running: true });
    const runningMsg = makeMessage({
      id: "msg-stream",
      role: "assistant",
      content: "",
      status: "running",
    });
    qc.setQueryData<StandaloneChatGetResult>(queryKeys.standaloneChat(chat.id), {
      chat,
      messages: [runningMsg],
      has_more: false,
    });

    applyStandaloneChatDelta(qc, {
      chat_id: chat.id,
      message_id: runningMsg.id,
      seq: 1,
      delta: "Hello ",
    });
    applyStandaloneChatDelta(qc, {
      chat_id: chat.id,
      message_id: runningMsg.id,
      seq: 2,
      delta: "world!",
    });

    const afterDeltas = qc.getQueryData<StandaloneChatGetResult>(queryKeys.standaloneChat(chat.id));
    expect(afterDeltas?.messages[0]?.content).toBe("Hello world!");

    // Stale running placeholder must not clobber streamed deltas.
    applyStandaloneChatUpdated(qc, chat, { ...runningMsg, content: "" });
    const afterStaleRunning = qc.getQueryData<StandaloneChatGetResult>(
      queryKeys.standaloneChat(chat.id),
    );
    expect(afterStaleRunning?.messages[0]?.content).toBe("Hello world!");

    // Completed turn must not be reverted to running.
    const completed = { ...runningMsg, content: "Hello world!", status: "complete" as const };
    applyStandaloneChatUpdated(qc, { ...chat, is_running: false }, completed);
    applyStandaloneChatUpdated(qc, chat, { ...runningMsg, content: "" });
    const afterCompleted = qc.getQueryData<StandaloneChatGetResult>(
      queryKeys.standaloneChat(chat.id),
    );
    expect(afterCompleted?.messages[0]?.status).toBe("complete");
    expect(afterCompleted?.messages[0]?.content).toBe("Hello world!");
  });

  it("navigates from FirstCompanyPage to /chat with zero companies", async () => {
    const user = userEvent.setup();
    await renderInShell({
      entry: "/",
      routes: [
        { index: true, element: <FirstCompanyPage /> },
        { path: "chat", element: <StandaloneChatPage /> },
        { path: "chat/:chatId", element: <StandaloneChatPage /> },
      ],
      serverApiLevel: STANDALONE_CHAT_API_LEVEL,
      handlers: {
        "companies.list": () => ({ companies: [] }),
        "harness.list": () => ({ harnesses: CONNECTED_HARNESSES }),
        "standalone_chat.list": () => ({ chats: [] }),
      },
    });

    const computerNav = await screen.findByRole("navigation", { name: "Computer navigation" });
    await user.click(within(computerNav).getByRole("link", { name: /Chat/i }));
    expect(await screen.findByText(/Start an independent chat/i)).toBeInTheDocument();
  });

  it("switches mobile pane to conversation on + New chat and back to list on Back", async () => {
    const user = userEvent.setup();
    await renderInShell({
      entry: "/chat",
      routes: [
        { path: "chat", element: <StandaloneChatPage /> },
        { path: "chat/:chatId", element: <StandaloneChatPage /> },
      ],
      serverApiLevel: STANDALONE_CHAT_API_LEVEL,
      handlers: {
        "harness.list": () => ({ harnesses: CONNECTED_HARNESSES }),
        "standalone_chat.list": () => ({ chats: [makeChat()] }),
      },
    });

    const listRail = await screen.findByRole("complementary", { name: "Chats" });
    const conversation = screen.getByRole("region", { name: "Conversation" });
    expect(listRail.className).toContain("flex");
    expect(conversation.className).toContain("hidden");

    await user.click(within(listRail).getByRole("button", { name: /New chat/i }));
    expect(conversation.className).not.toContain("hidden");
    expect(listRail.className).toContain("hidden");

    await user.click(within(conversation).getByRole("button", { name: "Back to chats" }));
    expect(listRail.className).not.toContain("hidden");
    expect(conversation.className).toContain("hidden");
  });

  it("renders loading and 404 states for /chat/:chatId without rendering a New chat composer", async () => {
    await renderInShell({
      entry: "/chat/missing-id",
      routes: [
        { path: "chat", element: <StandaloneChatPage /> },
        { path: "chat/:chatId", element: <StandaloneChatPage /> },
      ],
      serverApiLevel: STANDALONE_CHAT_API_LEVEL,
      handlers: {
        "harness.list": () => ({ harnesses: CONNECTED_HARNESSES }),
        "standalone_chat.list": () => ({ chats: [] }),
        "standalone_chat.get": () => {
          throw new Error("not found");
        },
      },
    });

    expect(await screen.findByRole("heading", { name: /Chat not found/i })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /Start a new chat/i })).toBeInTheDocument();
    expect(screen.queryByLabelText("Chat message")).not.toBeInTheDocument();
  });

  it("loads earlier messages when clicking Load earlier messages", async () => {
    const user = userEvent.setup();
    const getCalls: Array<Record<string, unknown>> = [];
    const chat = makeChat();
    const olderMsg = makeMessage({ id: "msg-0", content: "Earlier question" });
    const newerMsg = makeMessage({ id: "msg-1", content: "Latest question" });

    await renderInShell({
      entry: "/chat/sc-1",
      routes: [
        { path: "chat", element: <StandaloneChatPage /> },
        { path: "chat/:chatId", element: <StandaloneChatPage /> },
      ],
      serverApiLevel: STANDALONE_CHAT_API_LEVEL,
      handlers: {
        "harness.list": () => ({ harnesses: CONNECTED_HARNESSES }),
        "standalone_chat.list": () => ({ chats: [chat] }),
        "standalone_chat.get": (params) => {
          const p = params as Record<string, unknown>;
          getCalls.push(p);
          if (p.before_message_id === "msg-1") {
            return { chat, messages: [olderMsg], has_more: false };
          }
          return { chat, messages: [newerMsg], has_more: true };
        },
      },
    });

    expect(await screen.findByText("Latest question")).toBeInTheDocument();
    const loadBtn = await screen.findByRole("button", { name: /Load earlier messages/i });
    await user.click(loadBtn);

    expect(await screen.findByText("Earlier question")).toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: /Load earlier messages/i }),
    ).not.toBeInTheDocument();
    expect(getCalls).toContainEqual({
      chat_id: "sc-1",
      limit: 100,
      before_message_id: "msg-1",
    });
  });

  it("switches harness, model, and effort via the unified selector and drills back from the effort chip", async () => {
    const user = userEvent.setup();
    const updates: Array<Record<string, unknown>> = [];
    let currentChat = makeChat({ adapter: "claude_code", model: "sonnet", effort: "medium" });
    const twoHarnesses = [
      ...CONNECTED_HARNESSES,
      {
        ...CONNECTED_HARNESSES[0]!,
        harness: "codex",
        label: "Codex",
        program: "codex",
        path: "/usr/bin/codex",
      },
    ];

    await renderInShell({
      entry: "/chat/sc-1",
      routes: [
        { path: "chat", element: <StandaloneChatPage /> },
        { path: "chat/:chatId", element: <StandaloneChatPage /> },
      ],
      serverApiLevel: STANDALONE_CHAT_API_LEVEL,
      handlers: {
        "harness.list": () => ({ harnesses: twoHarnesses }),
        "standalone_chat.list": () => ({ chats: [currentChat] }),
        "standalone_chat.get": () => ({ chat: currentChat, messages: [], has_more: false }),
        "standalone_chat.update": (params) => {
          const p = params as Record<string, unknown>;
          updates.push(p);
          currentChat = {
            ...currentChat,
            ...(p.adapter !== undefined ? { adapter: p.adapter as StandaloneChatSummary["adapter"] } : {}),
            ...(p.model !== undefined ? { model: p.model as string | null } : {}),
            ...(p.effort !== undefined ? { effort: p.effort as StandaloneChatSummary["effort"] } : {}),
          };
          return { chat: currentChat };
        },
      },
    });

    // Split-Cap Trigger right segment displays humanized label ("Medium", not raw "medium") and opens Compact Tuning Mode.
    const effortChip = await screen.findByRole("button", { name: "Reasoning effort: Medium" });
    await user.click(effortChip);
    const effortDialog = await screen.findByRole("dialog", { name: "Reasoning effort" });
    await user.click(within(effortDialog).getByRole("button", { name: "High" }));
    await waitFor(() => {
      expect(updates).toContainEqual({ chat_id: "sc-1", effort: "high" });
    });

    // Click Switch model › inside Compact Tuning Mode to expand in place into the full Model Sheet.
    await user.click(within(effortDialog).getByRole("button", { name: /Switch model/ }));
    const rail = await screen.findByRole("tablist", { name: "Agent tools" });
    await user.click(within(rail).getByRole("tab", { name: "Codex" }));
    const listbox = screen.getByRole("listbox", { name: "Model" });
    await user.hover(within(listbox).getByRole("option", { name: /^GPT-6 Luna/ }));
    const effortPane = screen.getByRole("region", { name: "Reasoning effort" });
    await user.click(within(effortPane).getByRole("button", { name: /^Extra high/ }));

    await waitFor(() => {
      expect(updates).toContainEqual({
        chat_id: "sc-1",
        adapter: "codex",
        model: "gpt-6-luna",
        effort: "xhigh",
      });
    });
  });
});

it("merges a control response and skill turn with live messages by id and keeps expanded instructions private", async () => {
  const chat = makeChat();
  const notice = makeMessage({
    id: "control",
    role: "assistant",
    message_kind: "command_notice",
    content: "No usage yet",
    invocation: {
      kind: "session_command",
      command: "/cost",
      label: "Cost",
      execution_mode: "control_plane",
    },
  });
  const user = makeMessage({
    id: "request",
    content: "Private instructions",
    invocation: {
      kind: "skill",
      command: "/review",
      label: "Review",
      execution_mode: "skill_expansion",
      args: "the budget",
    },
  });
  const reply = makeMessage({ id: "answer", role: "assistant", content: "All done" });
  const { calls, emitInstall } = await renderInShell({
    entry: "/chat/sc-1",
    routes: [{ path: "chat/:chatId", element: <StandaloneChatPage /> }],
    serverApiLevel: 59,
    handlers: {
      "companies.list": () => ({ companies: [] }),
      "harness.list": () => ({ harnesses: CONNECTED_HARNESSES }),
      "standalone_chat.list": () => ({ chats: [chat] }),
      "standalone_chat.get": () => ({ chat, messages: [], has_more: false }),
      "slash.catalog": () => ({ entries: [] }),
      "slash.execute": (p) => ({
        outcome:
          p.input === "/cost"
            ? {
                kind: "control_notice",
                notice: notice.content,
                updated_chat: chat,
                message: notice,
              }
            : {
                kind: "dispatch_ready",
                invocation: user.invocation,
                expanded_prompt_preview: "Private instructions",
              },
      }),
      "standalone_chat.send": (p) =>
        p.content === "/notice"
          ? { user_message: notice, assistant_message: notice }
          : { user_message: user, assistant_message: reply },
    },
  });
  const input = await screen.findByLabelText("Chat message");
  function send(value: string) {
    fireEvent.change(input, { target: { value } });
    fireEvent.keyDown(input, { key: "Enter" });
  }
  send("/cost");
  expect(await screen.findByText("No usage yet")).toHaveClass("slash-notice");
  expect(calls.some((c) => c.method === "standalone_chat.send")).toBe(false);
  send("/review the budget");
  await screen.findByText("All done");
  send("/notice");
  await waitFor(() =>
    expect(calls.filter((c) => c.method === "standalone_chat.send")).toHaveLength(2),
  );
  for (const message of [notice, user, reply])
    await emitInstall("standalone_chat.updated", { chat, message });
  expect(calls.find((c) => c.method === "standalone_chat.send")?.params.content).toBe(
    "/review the budget",
  );
  for (const text of ["No usage yet", "/review", "the budget", "All done"])
    expect(screen.getAllByText(text)).toHaveLength(1);
  expect(screen.queryByText("Private instructions")).toBeNull();
});

it.each([
  ["/compact focus", 20],
  ["/compress", 10],
] as const)("orders the %s pair when the running row arrives first", async (input, time) => {
  const chat = makeChat();
  const user = makeMessage({
    id: "command",
    created_at: 10,
    content: input,
    invocation: {
      kind: "session_command",
      label: "Compact",
      command: input.split(" ")[0]!,
      execution_mode: "control_plane",
    },
  });
  const assistant = makeMessage({
    id: "progress",
    role: "assistant",
    status: "running",
    created_at: time,
    content: "",
  });
  const { calls, sockets, emitInstall, queryClient } = await renderInShell({
    entry: "/chat/sc-1",
    serverApiLevel: 59,
    routes: [{ path: "chat/:chatId", element: <StandaloneChatPage /> }],
    handlers: {
      "companies.list": () => ({ companies: [] }),
      "harness.list": () => ({ harnesses: CONNECTED_HARNESSES }),
      "standalone_chat.list": () => ({ chats: [chat] }),
      "standalone_chat.get": () => ({ chat, messages: [], has_more: false }),
      "standalone_chat.send": () => NEVER_ANSWERED,
      "slash.catalog": () => ({ entries: [] }),
    },
  });
  const composer = await screen.findByRole("combobox", { name: "Chat message" });
  fireEvent.change(composer, { target: { value: input } });
  fireEvent.keyDown(composer, { key: "Enter" });
  const socket = sockets[0]!;
  await waitFor(() =>
    expect(socket.sent.some((frame) => frame.method === "standalone_chat.send")).toBe(true),
  );
  const request = socket.sent.find((frame) => frame.method === "standalone_chat.send");
  expect(request?.params).toEqual({ chat_id: chat.id, content: input });
  expect(calls.some((c) => c.method === "slash.execute")).toBe(false);
  await emitInstall("standalone_chat.updated", {
    chat: { ...chat, is_running: true },
    message: assistant,
  });
  await act(async () =>
    socket.replyOk(request!.id, { user_message: user, assistant_message: assistant }),
  );
  await screen.findByText("Compacting earlier messages…");
  await emitInstall("standalone_chat.updated", {
    chat: { ...chat, is_running: true },
    message: user,
  });
  const cached = queryClient.getQueryData<StandaloneChatGetResult>(
    queryKeys.standaloneChat(chat.id),
  );
  expect(cached?.messages.map((m) => m.id)).toEqual(["command", "progress"]);
  await emitInstall("standalone_chat.updated", {
    chat,
    message: {
      ...assistant,
      status: "complete",
      message_kind: "command_notice",
      content: "Compaction finished",
    },
  });
  expect(await screen.findByText("Compaction finished")).toHaveClass("slash-notice");
  expect(screen.queryByText("Compacting earlier messages…")).toBeNull();
});

it.each(["/skills", "/help"])(
  "handles %s and queries before creating a chat, without a harness",
  async (command) => {
    const { calls, router } = await renderInShell({
      entry: "/chat",
      serverApiLevel: 59,
      companies: [],
      routes: [
        { path: "chat", element: <StandaloneChatPage /> },
        { path: "skills", element: <p>Skill workspace</p> },
      ],
      handlers: {
        "companies.list": () => ({ companies: [] }),
        "slash.catalog": () => ({ entries: [] }),
        "slash.execute": (p) => ({
          outcome: { kind: "control_notice", notice: "Result for " + p.input },
        }),
      },
    });
    await screen.findByText(/No agent tool is connected yet/);
    const input = screen.getByLabelText("Chat message");
    for (const text of ["/harness", command + " notes", command]) {
      fireEvent.change(input, { target: { value: text } });
      fireEvent.click(screen.getByRole("button", { name: "Send" }));
      if (text !== command) {
        await screen.findByText("Result for " + text);
        expect(router.state.location.pathname).toBe("/chat");
      }
    }
    await screen.findByText("Skill workspace");
    expect(calls.filter((c) => c.method === "slash.execute").map((c) => c.params)).toEqual([
      { surface: "chat", input: "/harness" },
      { surface: "chat", input: command + " notes" },
    ]);
    expect(calls.some((c) => c.method === "standalone_chat.create")).toBe(false);
  },
);

it("lets the server derive the company and keeps filtered results in a running chat", async () => {
  const chat = makeChat({ is_running: true, company_id: "another", company_name: "Another" });
  const { calls, router } = await renderInShell({
    entry: "/chat/sc-1",
    serverApiLevel: 59,
    routes: [{ path: "chat/:chatId", element: <StandaloneChatPage /> }],
    handlers: {
      "companies.list": () => ({ companies: [] }),
      "harness.list": () => ({ harnesses: CONNECTED_HARNESSES }),
      "standalone_chat.list": () => ({ chats: [chat] }),
      "standalone_chat.get": () => ({ chat, messages: [], has_more: false }),
      "slash.catalog": () => ({ entries: [] }),
      "slash.execute": (p) => ({
        outcome: { kind: "control_notice", notice: "Matches for " + p.input },
      }),
    },
  });
  const input = await screen.findByLabelText("Chat message");
  for (const command of ["/skills notes", "/help work"]) {
    fireEvent.change(input, { target: { value: command } });
    fireEvent.keyDown(input, { key: "Enter" });
    await screen.findByText("Matches for " + command);
    expect(router.state.location.pathname).toBe("/chat/sc-1");
  }
  const requests = calls.filter((c) => c.method === "slash.catalog");
  expect(requests.length).toBeGreaterThan(0);
  for (const { params } of requests) {
    expect(params.chat_id).toBe(chat.id);
    expect(params).not.toHaveProperty("company_id");
  }
  expect(calls.some((c) => c.method === "standalone_chat.send")).toBe(false);
});

it.each(["pi", "opencode"] as const)(
  "preserves native vs OpenRouter identity for identical slugs on %s, persists openrouter/ prefix, and honors Ctrl+1..4",
  async (harness) => {
    const user = userEvent.setup();
    const sharedSlug = "anthropic/claude-sonnet-4-5";
    const updates: Array<Record<string, unknown>> = [];
    let currentChat = makeChat({ adapter: harness, model: sharedSlug, effort: null });

    await renderInShell({
      entry: "/chat/sc-1",
      serverApiLevel: STANDALONE_CHAT_API_LEVEL,
      routes: [
        { path: "chat", element: <StandaloneChatPage /> },
        { path: "chat/:chatId", element: <StandaloneChatPage /> },
      ],
      handlers: {
        "harness.list": () => ({
          harnesses: [
            {
              ...CONNECTED_HARNESSES[0]!,
              harness,
              label: harness === "pi" ? "Pi" : "OpenCode",
              program: harness,
            },
          ],
        }),
        "harness.models": () => ({
          catalogs: [
            {
              harness,
              source: "discovered",
              models: [
                {
                  id: sharedSlug,
                  label: "Claude Sonnet 4.5 (Native)",
                  description: "Native harness route",
                  effort_levels: ["low", "high"],
                  default_effort: "low",
                  effort_model_ids: {},
                  is_default: true,
                  secondary: false,
                  source: "discovered",
                },
              ],
            },
          ],
        }),
        "openrouter.models": () => ({
          source: "discovered",
          models: [
            {
              id: sharedSlug,
              label: "Claude Sonnet 4.5 (OpenRouter)",
              description: "OpenRouter route",
              effort_levels: ["low", "medium", "high", "max"],
              default_effort: "medium",
              effort_model_ids: {},
              is_default: false,
              secondary: false,
              source: "discovered",
            },
          ],
        }),
        "standalone_chat.list": () => ({ chats: [currentChat] }),
        "standalone_chat.get": () => ({ chat: currentChat, messages: [], has_more: false }),
        "standalone_chat.update": (params) => {
          const p = params as Record<string, unknown>;
          updates.push(p);
          currentChat = {
            ...currentChat,
            adapter: (p.adapter as typeof harness) ?? currentChat.adapter,
            model: "model" in p ? (p.model as string | null) : currentChat.model,
            effort: "effort" in p ? (p.effort as StandaloneChatSummary["effort"]) : currentChat.effort,
          };
          return { chat: currentChat };
        },
      },
    });

    const modelBtn = await screen.findByRole("button", { name: /Model: Claude Sonnet 4\.5 \(Native\)/ });
    await user.click(modelBtn);
    const listbox = await screen.findByRole("listbox", { name: "Model" });

    // Both native and OpenRouter entries exist with distinct descriptions.
    expect(within(listbox).getByText("Native harness route")).toBeInTheDocument();
    expect(within(listbox).getByText("OpenRouter route")).toBeInTheDocument();

    // Pin OpenRouter entry first (Ctrl+1), native entry second (Ctrl+2).
    await user.click(
      within(listbox).getByRole("button", {
        name: "Pin Claude Sonnet 4.5 (OpenRouter) (OpenRouter)",
      }),
    );
    await user.click(
      within(listbox).getByRole("button", { name: "Pin Claude Sonnet 4.5 (Native)" }),
    );

    // Selecting OpenRouter via Ctrl+1 persists openrouter/<slug>.
    fireEvent.keyDown(document, { key: "1", ctrlKey: true });
    await waitFor(() => {
      expect(updates[0]).toMatchObject({
        chat_id: "sc-1",
        model: `openrouter/${sharedSlug}`,
      });
    });

    // Reopen and pick native via Ctrl+2 -> persists raw <slug>.
    await user.click(await screen.findByRole("button", { name: /Model: Claude Sonnet 4\.5 \(OpenRouter\)/ }));
    fireEvent.keyDown(document, { key: "2", ctrlKey: true });
    await waitFor(() => {
      expect(updates[1]).toMatchObject({
        chat_id: "sc-1",
        model: sharedSlug,
      });
    });
  },
);

it("serializes delayed effort RPCs on fast Medium -> High -> Medium changes and closes popovers when running", async () => {
  const user = userEvent.setup();
  let currentChat = makeChat({ adapter: "claude_code", model: "sonnet", effort: "medium" });
  const updateRequests: Array<{ id: string; params: Record<string, unknown> | undefined }> = [];

  const { sockets, emitInstall } = await renderInShell({
    entry: "/chat/sc-1",
    serverApiLevel: STANDALONE_CHAT_API_LEVEL,
    routes: [
      { path: "chat", element: <StandaloneChatPage /> },
      { path: "chat/:chatId", element: <StandaloneChatPage /> },
    ],
    handlers: {
      "harness.list": () => ({ harnesses: CONNECTED_HARNESSES }),
      "standalone_chat.list": () => ({ chats: [currentChat] }),
      "standalone_chat.get": () => ({ chat: currentChat, messages: [], has_more: false }),
      "standalone_chat.update": () => NEVER_ANSWERED,
    },
  });

  const effortChip = await screen.findByRole("button", { name: "Reasoning effort: Medium" });
  await user.click(effortChip);
  const dialog = await screen.findByRole("dialog", { name: "Reasoning effort" });

  // Fast Medium -> High -> Medium while the first RPC is still pending.
  await user.click(within(dialog).getByRole("button", { name: "High" }));
  await user.click(within(dialog).getByRole("button", { name: "Medium" }));

  const socket = sockets[0]!;
  await waitFor(() => {
    const sentUpdates = socket.sent.filter((f) => f.method === "standalone_chat.update");
    expect(sentUpdates).toHaveLength(1);
    updateRequests.push({ id: sentUpdates[0]!.id, params: sentUpdates[0]!.params });
  });
  expect(updateRequests[0]!.params).toMatchObject({ chat_id: "sc-1", effort: "high" });

  // Resolve the first RPC -> the queued revert back to Medium must now dispatch.
  currentChat = { ...currentChat, effort: "high" };
  await act(async () => {
    socket.replyOk(updateRequests[0]!.id, { chat: currentChat });
  });

  await waitFor(() => {
    const sentUpdates = socket.sent.filter((f) => f.method === "standalone_chat.update");
    expect(sentUpdates).toHaveLength(2);
    expect(sentUpdates[1]!.params).toMatchObject({ chat_id: "sc-1", effort: "medium" });
  });

  // Resolve second RPC.
  const secondReq = socket.sent.filter((f) => f.method === "standalone_chat.update")[1]!;
  currentChat = { ...currentChat, effort: "medium" };
  await act(async () => {
    socket.replyOk(secondReq.id, { chat: currentChat });
  });

  // Popover is still open; when a run starts (`is_running: true`), it auto-closes immediately.
  expect(screen.getByRole("dialog", { name: "Reasoning effort" })).toBeInTheDocument();
  await emitInstall("standalone_chat.updated", {
    chat: { ...currentChat, is_running: true },
  });
  await waitFor(() => {
    expect(screen.queryByRole("dialog", { name: "Reasoning effort" })).toBeNull();
  });
});

it.each(["success", "failure"] as const)(
  "isolates per-chat save queues when switching from chat A to chat B while chat A settles late with %s",
  async (outcomeA) => {
    const user = userEvent.setup();
    const chatA = makeChat({ id: "sc-a", title: "Chat A", adapter: "claude_code", model: "sonnet", effort: "medium" });
    const chatB = makeChat({ id: "sc-b", title: "Chat B", adapter: "claude_code", model: "sonnet", effort: "low" });

    const { sockets } = await renderInShell({
      entry: "/chat/sc-a",
      serverApiLevel: STANDALONE_CHAT_API_LEVEL,
      routes: [
        { path: "chat", element: <StandaloneChatPage /> },
        { path: "chat/:chatId", element: <StandaloneChatPage /> },
      ],
      handlers: {
        "harness.list": () => ({ harnesses: CONNECTED_HARNESSES }),
        "standalone_chat.list": () => ({ chats: [chatA, chatB] }),
        "standalone_chat.get": (params) => {
          const id = (params as { chat_id: string }).chat_id;
          return { chat: id === "sc-b" ? chatB : chatA, messages: [], has_more: false };
        },
        "standalone_chat.update": () => NEVER_ANSWERED,
      },
    });

    // Start delayed effort save on Chat A (Medium -> High).
    await user.click(await screen.findByRole("button", { name: "Reasoning effort: Medium" }));
    const dialogA = await screen.findByRole("dialog", { name: "Reasoning effort" });
    await user.click(within(dialogA).getByRole("button", { name: "High" }));

    const socket = sockets[0]!;
    await waitFor(() => {
      expect(
        socket.sent.filter((f) => f.method === "standalone_chat.update" && f.params?.chat_id === "sc-a"),
      ).toHaveLength(1);
    });
    const reqA = socket.sent.find(
      (f) => f.method === "standalone_chat.update" && f.params?.chat_id === "sc-a",
    )!;

    // Navigate to Chat B while Chat A's RPC is still in flight.
    await user.click(screen.getByRole("link", { name: /Chat B/i }));
    const effortBtnB = await screen.findByRole("button", { name: "Reasoning effort: Low" });
    await user.click(effortBtnB);
    const dialogB = await screen.findByRole("dialog", { name: "Reasoning effort" });
    await user.click(within(dialogB).getByRole("button", { name: "Max" }));

    // Chat B must dispatch immediately without waiting on Chat A!
    await waitFor(() => {
      expect(
        socket.sent.filter((f) => f.method === "standalone_chat.update" && f.params?.chat_id === "sc-b"),
      ).toHaveLength(1);
    });
    const reqB = socket.sent.find(
      (f) => f.method === "standalone_chat.update" && f.params?.chat_id === "sc-b",
    )!;
    expect(reqB.params).toMatchObject({ chat_id: "sc-b", effort: "max" });

    // Chat A settles late (success or error) -> must NOT clobber Chat B's optimistic Max or show error on Chat B.
    await act(async () => {
      if (outcomeA === "success") {
        socket.replyOk(reqA.id, { chat: { ...chatA, effort: "high" } });
      } else {
        socket.replyError(reqA.id, "internal", "Chat A failed");
      }
    });
    expect(screen.getByRole("button", { name: "Reasoning effort: Max" })).toBeInTheDocument();
    expect(screen.queryByText(/Chat A failed/i)).toBeNull();

    // Resolve Chat B cleanly.
    await act(async () => {
      socket.replyOk(reqB.id, { chat: { ...chatB, effort: "max" } });
    });
    expect(screen.getByRole("button", { name: "Reasoning effort: Max" })).toBeInTheDocument();
  },
);

it("awaits pending model/effort save before sending a message and preserves draft if persistence fails", async () => {
  const user = userEvent.setup();
  let currentChat = makeChat({ adapter: "claude_code", model: "sonnet", effort: "low" });
  const { sockets } = await renderInShell({
    entry: "/chat/sc-1",
    serverApiLevel: STANDALONE_CHAT_API_LEVEL,
    routes: [
      { path: "chat", element: <StandaloneChatPage /> },
      { path: "chat/:chatId", element: <StandaloneChatPage /> },
    ],
    handlers: {
      "harness.list": () => ({ harnesses: CONNECTED_HARNESSES }),
      "standalone_chat.list": () => ({ chats: [currentChat] }),
      "standalone_chat.get": () => ({ chat: currentChat, messages: [], has_more: false }),
      "standalone_chat.update": () => NEVER_ANSWERED,
      "standalone_chat.send": () => ({
        user_message: makeMessage({ id: "u-1", content: "Hello" }),
        assistant_message: makeMessage({ id: "a-1", role: "assistant", content: "Hi" }),
      }),
    },
  });

  // Trigger an in-flight effort change (Low -> High).
  await user.click(await screen.findByRole("button", { name: "Reasoning effort: Low" }));
  const dialog = await screen.findByRole("dialog", { name: "Reasoning effort" });
  await user.click(within(dialog).getByRole("button", { name: "High" }));

  const socket = sockets[0]!;
  await waitFor(() =>
    expect(socket.sent.filter((f) => f.method === "standalone_chat.update")).toHaveLength(1),
  );
  const updateReq = socket.sent.find((f) => f.method === "standalone_chat.update")!;

  // Attempt to send a message while the settings update is still in flight.
  const composer = screen.getByLabelText("Chat message");
  fireEvent.change(composer, { target: { value: "Keep this draft safe" } });
  fireEvent.keyDown(composer, { key: "Enter" });

  // Send MUST NOT fire before the settings update settles.
  await new Promise((r) => setTimeout(r, 30));
  expect(socket.sent.filter((f) => f.method === "standalone_chat.send")).toHaveLength(0);

  // If persistence fails, send is aborted, error is shown, and draft is preserved untouched.
  await act(async () => {
    socket.replyError(updateReq.id, "conflict", "Could not persist settings");
  });
  expect(await screen.findByText(/Could not persist settings/i)).toBeInTheDocument();
  expect(socket.sent.filter((f) => f.method === "standalone_chat.send")).toHaveLength(0);
  expect(composer).toHaveValue("Keep this draft safe");

  // Retry after a succeeding settings update: send fires ONLY after update succeeds.
  await user.click(within(dialog).getByRole("button", { name: "High" }));
  await waitFor(() =>
    expect(socket.sent.filter((f) => f.method === "standalone_chat.update")).toHaveLength(2),
  );
  const updateReq2 = socket.sent.filter((f) => f.method === "standalone_chat.update")[1]!;

  fireEvent.keyDown(composer, { key: "Enter" });
  await new Promise((r) => setTimeout(r, 30));
  expect(socket.sent.filter((f) => f.method === "standalone_chat.send")).toHaveLength(0);

  currentChat = { ...currentChat, effort: "high" };
  await act(async () => {
    socket.replyOk(updateReq2.id, { chat: currentChat });
  });
  await waitFor(() =>
    expect(socket.sent.filter((f) => f.method === "standalone_chat.send")).toHaveLength(1),
  );
});

it("preserves an intentional effort reset to Default (null) when switching to another High-compatible model before reset settles", async () => {
  const user = userEvent.setup();
  const currentChat = makeChat({ adapter: "claude_code", model: "sonnet", effort: "high" });
  const { sockets } = await renderInShell({
    entry: "/chat/sc-1",
    serverApiLevel: STANDALONE_CHAT_API_LEVEL,
    routes: [
      { path: "chat", element: <StandaloneChatPage /> },
      { path: "chat/:chatId", element: <StandaloneChatPage /> },
    ],
    handlers: {
      "harness.list": () => ({ harnesses: CONNECTED_HARNESSES }),
      "standalone_chat.list": () => ({ chats: [currentChat] }),
      "standalone_chat.get": () => ({ chat: currentChat, messages: [], has_more: false }),
      "standalone_chat.update": () => NEVER_ANSWERED,
    },
  });

  // Reset High -> Default (null) while RPC stays in flight.
  await user.click(await screen.findByRole("button", { name: "Reasoning effort: High" }));
  const dialog = await screen.findByRole("dialog", { name: "Reasoning effort" });
  await user.click(within(dialog).getByRole("button", { name: "Reset effort to default" }));

  const socket = sockets[0]!;
  await waitFor(() =>
    expect(socket.sent.filter((f) => f.method === "standalone_chat.update")).toHaveLength(1),
  );
  const req1 = socket.sent.find((f) => f.method === "standalone_chat.update")!;
  expect(req1.params).toMatchObject({ chat_id: "sc-1", effort: null });

  // Before req1 settles, switch to Claude Opus (which also supports High).
  await user.click(within(dialog).getByRole("button", { name: /Switch model/ }));
  const listbox = await screen.findByRole("listbox", { name: "Model" });
  await user.click(within(listbox).getByRole("option", { name: /^Claude Opus\b/ }));

  // Resolve req1 -> req2 MUST keep effort: null (NOT restore "high").
  await act(async () => {
    socket.replyOk(req1.id, { chat: { ...currentChat, effort: null } });
  });
  await waitFor(() =>
    expect(socket.sent.filter((f) => f.method === "standalone_chat.update")).toHaveLength(2),
  );
  const req2 = socket.sent.filter((f) => f.method === "standalone_chat.update")[1]!;
  expect(req2.params).toMatchObject({ chat_id: "sc-1", model: "opus" });
  expect(req2.params?.effort).not.toBe("high");
});

it("suppresses superseded chat save failures and clears error when a newer queued selection succeeds", async () => {
  const user = userEvent.setup();
  const currentChat = makeChat({ adapter: "claude_code", model: "sonnet", effort: "low" });
  const { sockets } = await renderInShell({
    entry: "/chat/sc-1",
    serverApiLevel: STANDALONE_CHAT_API_LEVEL,
    routes: [
      { path: "chat", element: <StandaloneChatPage /> },
      { path: "chat/:chatId", element: <StandaloneChatPage /> },
    ],
    handlers: {
      "harness.list": () => ({ harnesses: CONNECTED_HARNESSES }),
      "standalone_chat.list": () => ({ chats: [currentChat] }),
      "standalone_chat.get": () => ({ chat: currentChat, messages: [], has_more: false }),
      "standalone_chat.update": () => NEVER_ANSWERED,
    },
  });

  await user.click(await screen.findByRole("button", { name: "Reasoning effort: Low" }));
  const dialog = await screen.findByRole("dialog", { name: "Reasoning effort" });
  await user.click(within(dialog).getByRole("button", { name: "High" }));
  await user.click(within(dialog).getByRole("button", { name: "Max" }));

  const socket = sockets[0]!;
  await waitFor(() =>
    expect(socket.sent.filter((f) => f.method === "standalone_chat.update")).toHaveLength(1),
  );
  const req1 = socket.sent.find((f) => f.method === "standalone_chat.update")!;

  // Fail superseded req1 -> error must NOT be shown because Max is queued next.
  await act(async () => {
    socket.replyError(req1.id, "internal", "Superseded failure");
  });
  expect(screen.queryByText(/Superseded failure/i)).toBeNull();

  await waitFor(() =>
    expect(socket.sent.filter((f) => f.method === "standalone_chat.update")).toHaveLength(2),
  );
  const req2 = socket.sent.filter((f) => f.method === "standalone_chat.update")[1]!;
  await act(async () => {
    socket.replyOk(req2.id, { chat: { ...currentChat, effort: "max" } });
  });
  expect(screen.queryByText(/Superseded failure/i)).toBeNull();
  expect(screen.getByRole("button", { name: "Reasoning effort: Max" })).toBeInTheDocument();
});

it("supports Other model… custom ID entry for the active tool in Standalone Chat", async () => {
  const user = userEvent.setup();
  const updates: Array<Record<string, unknown>> = [];
  let currentChat = makeChat({ adapter: "claude_code", model: "sonnet", effort: null });

  await renderInShell({
    entry: "/chat/sc-1",
    serverApiLevel: STANDALONE_CHAT_API_LEVEL,
    routes: [
      { path: "chat", element: <StandaloneChatPage /> },
      { path: "chat/:chatId", element: <StandaloneChatPage /> },
    ],
    handlers: {
      "harness.list": () => ({ harnesses: CONNECTED_HARNESSES }),
      "standalone_chat.list": () => ({ chats: [currentChat] }),
      "standalone_chat.get": () => ({ chat: currentChat, messages: [], has_more: false }),
      "standalone_chat.update": (params) => {
        const p = params as Record<string, unknown>;
        updates.push(p);
        currentChat = { ...currentChat, model: (p.model as string | null) ?? currentChat.model };
        return { chat: currentChat };
      },
    },
  });

  await user.click(await screen.findByRole("button", { name: /Model: Claude Sonnet/ }));
  const listbox = await screen.findByRole("listbox", { name: "Model" });
  await user.click(within(listbox).getByRole("option", { name: /^Other model…/ }));

  const customInput = await screen.findByLabelText("Other model");
  await user.clear(customInput);
  await user.type(customInput, "claude-custom-preview{Enter}");

  await waitFor(() => {
    expect(updates).toContainEqual({
      chat_id: "sc-1",
      model: "claude-custom-preview",
    });
  });
});

it("serializes OpenRouter catalog slug openrouter/auto as openrouter/openrouter/auto in Standalone Chat and round-trips it", async () => {
  const user = userEvent.setup();
  const updates: Array<Record<string, unknown>> = [];
  let currentChat = makeChat({ adapter: "pi", model: null, effort: null });

  await renderInShell({
    entry: "/chat/sc-1",
    serverApiLevel: STANDALONE_CHAT_API_LEVEL,
    routes: [
      { path: "chat", element: <StandaloneChatPage /> },
      { path: "chat/:chatId", element: <StandaloneChatPage /> },
    ],
    handlers: {
      "harness.list": () => ({
        harnesses: [
          {
            ...CONNECTED_HARNESSES[0]!,
            harness: "pi",
            label: "Pi",
            program: "pi",
          },
        ],
      }),
      "openrouter.models": () => ({
        source: "discovered",
        models: [
          {
            id: "openrouter/auto",
            label: "OpenRouter: Auto",
            description: "Automatic routing across OpenRouter models",
            effort_levels: ["low", "medium", "high"],
            default_effort: "medium",
            effort_model_ids: {},
            is_default: false,
            secondary: false,
            source: "discovered",
          },
        ],
      }),
      "standalone_chat.list": () => ({ chats: [currentChat] }),
      "standalone_chat.get": () => ({ chat: currentChat, messages: [], has_more: false }),
      "standalone_chat.update": (params) => {
        const p = params as Record<string, unknown>;
        updates.push(p);
        currentChat = { ...currentChat, model: (p.model as string | null) ?? currentChat.model };
        return { chat: currentChat };
      },
    },
  });

  await user.click(await screen.findByRole("button", { name: /^Model:/ }));
  const listbox = await screen.findByRole("listbox", { name: "Model" });
  await user.click(within(listbox).getByRole("option", { name: /^OpenRouter: Auto/ }));

  await waitFor(() => {
    expect(updates[0]).toMatchObject({
      chat_id: "sc-1",
      model: "openrouter/openrouter/auto",
    });
  });
  expect(
    await screen.findByRole("button", { name: /Model: OpenRouter: Auto \(OpenRouter\)/ }),
  ).toBeInTheDocument();
});

it("preserves newer composer edits made while send awaits a pending settings save", async () => {
  const user = userEvent.setup();
  let currentChat = makeChat({ adapter: "claude_code", model: "sonnet", effort: "low" });
  const { sockets } = await renderInShell({
    entry: "/chat/sc-1",
    serverApiLevel: STANDALONE_CHAT_API_LEVEL,
    routes: [
      { path: "chat", element: <StandaloneChatPage /> },
      { path: "chat/:chatId", element: <StandaloneChatPage /> },
    ],
    handlers: {
      "harness.list": () => ({ harnesses: CONNECTED_HARNESSES }),
      "standalone_chat.list": () => ({ chats: [currentChat] }),
      "standalone_chat.get": () => ({ chat: currentChat, messages: [], has_more: false }),
      "standalone_chat.update": () => NEVER_ANSWERED,
      "standalone_chat.send": () => NEVER_ANSWERED,
    },
  });

  // Start delayed effort save (Low -> High).
  await user.click(await screen.findByRole("button", { name: "Reasoning effort: Low" }));
  const dialog = await screen.findByRole("dialog", { name: "Reasoning effort" });
  await user.click(within(dialog).getByRole("button", { name: "High" }));

  const socket = sockets[0]!;
  await waitFor(() =>
    expect(socket.sent.filter((f) => f.method === "standalone_chat.update")).toHaveLength(1),
  );
  const updateReq = socket.sent.find((f) => f.method === "standalone_chat.update")!;

  // Submit "First message" while settings save is in flight, then edit composer to "Newer draft".
  const composer = screen.getByLabelText("Chat message");
  fireEvent.change(composer, { target: { value: "First message" } });
  fireEvent.keyDown(composer, { key: "Enter" });
  fireEvent.change(composer, { target: { value: "Newer draft" } });

  // Settings save resolves -> send dispatches "First message", and "Newer draft" is NOT wiped.
  currentChat = { ...currentChat, effort: "high" };
  await act(async () => {
    socket.replyOk(updateReq.id, { chat: currentChat });
  });
  await waitFor(() =>
    expect(socket.sent.filter((f) => f.method === "standalone_chat.send")).toHaveLength(1),
  );
  const sendReq = socket.sent.find((f) => f.method === "standalone_chat.send")!;
  expect(sendReq.params).toMatchObject({ content: "First message" });
  expect(composer).toHaveValue("Newer draft");

  // Even if send fails, error recovery must NOT overwrite "Newer draft" with "First message".
  await act(async () => {
    socket.replyError(sendReq.id, "internal", "Send failed");
  });
  expect(await screen.findByText(/Send failed/i)).toBeInTheDocument();
  expect(composer).toHaveValue("Newer draft");
});

describe("Chat media", () => {
  async function setup(entry: string, overrides: RpcHandlers = {}, serverApiLevel = 68) {
    const result = await renderInShell({
      entry, serverApiLevel,
      routes: [
        { path: "chat", element: <StandaloneChatPage /> },
        { path: "chat/:chatId", element: <StandaloneChatPage /> },
      ],
      handlers: {
        "harness.list": () => ({ harnesses: CONNECTED_HARNESSES }),
        "standalone_chat.list": () => ({ chats: [makeChat()] }),
        "standalone_chat.get": ({ chat_id }) => ({
          chat: makeChat({ id: String(chat_id) }), messages: [], has_more: false,
        }),
        "standalone_chat.create": () => ({ chat: makeChat() }),
        "attachments.upload_start": ({ file_name }) => ({ upload_id: file_name, chunk_size: 4 }),
        "attachments.upload_chunk": () => ({ received_bytes: 1 }),
        "attachments.upload_abort": () => ({ aborted: true }),
        "standalone_chat.send": ({ content }) => ({
          user_message: makeMessage({ content: String(content) }),
          assistant_message: makeMessage({ id: "reply", role: "assistant" }),
        }),
        ...overrides,
      },
    });
    const input = await screen.findByLabelText("Chat message");
    return { ...result, input };
  }

  const recording = new File(["x"], "speech.wav", { type: "audio/wav" });

  it("creates an empty chat before staging a media-only first turn", async () => {
    const { input, calls, router } = await setup("/chat");
    fireEvent.paste(input, { clipboardData: { files: [recording] } });
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/chat/sc-1"));
    const relevant = calls.filter(({ method }) => ["standalone_chat.create", "attachments.upload_start",
      "attachments.upload_chunk", "standalone_chat.send"].includes(method));
    expect(relevant).toEqual([
      { method: "standalone_chat.create", params: { adapter: "claude_code" } },
      { method: "attachments.upload_start", params: { chat_id: "sc-1", kind: "audio", file_name: "speech.wav", total_bytes: 1 } },
      { method: "attachments.upload_chunk", params: { upload_id: "speech.wav", offset: 0, data_base64: "eA==" } },
      { method: "standalone_chat.send", params: { chat_id: "sc-1", content: "", staged_upload_ids: ["speech.wav"] } },
    ]);
    expect(screen.queryByLabelText("Remove speech.wav")).toBeNull();
  });

  it("combines picker, drop and paste, and rolls back all remaining files on rejection", async () => {
    const { input, calls } = await setup("/chat/sc-1", {
      "standalone_chat.send": () => { throw new RpcFailure("invalid", "Message rejected"); },
    });
    fireEvent.change(screen.getByLabelText("Attach media"), { target: { files: [recording] } });
    fireEvent.drop(input, { dataTransfer: { files: [new File(["a"], "film.mp4")] } });
    fireEvent.paste(input, { clipboardData: { files: [new File(["b"], "screen.png")] } });
    fireEvent.click(screen.getByLabelText("Remove film.mp4"));
    fireEvent.change(input, { target: { value: "Review" } });
    fireEvent.keyDown(input, { key: "Enter" });
    await screen.findByText("Message rejected");
    expect(input).toHaveValue("Review");
    expect(calls).toContainEqual({ method: "standalone_chat.send", params: {
      chat_id: "sc-1", content: "Review", staged_upload_ids: ["speech.wav", "screen.png"],
    } });
    expect(calls.filter(({ method }) => method === "attachments.upload_abort").map(({ params }) => params.upload_id))
      .toEqual(["speech.wav", "screen.png"]);
    expect(screen.getByLabelText("Remove speech.wav")).toBeEnabled();
  });

  it.each(["cancel", "switch"])("aborts late chunk acknowledgements on %s", async (action) => {
    const { input, calls, sockets, router } = await setup("/chat/sc-1", {
      "attachments.upload_chunk": () => NEVER_ANSWERED,
    });
    fireEvent.paste(input, { clipboardData: { files: [recording] } });
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    const socket = sockets[0]!;
    await waitFor(() => expect(socket.sent.some((f) => f.method === "attachments.upload_chunk")).toBe(true));
    const chunk = socket.sent.find((f) => f.method === "attachments.upload_chunk")!;
    if (action === "switch") await act(async () => { await router.navigate("/chat/sc-2"); });
    else fireEvent.click(screen.getByRole("button", { name: "Cancel upload" }));
    await act(async () => socket.replyOk(chunk.id, { received_bytes: 1 }));
    await waitFor(() => expect(calls).toContainEqual({
      method: "attachments.upload_abort", params: { upload_id: "speech.wav" },
    }));
    expect(calls.some(({ method }) => method === "standalone_chat.send")).toBe(false);
    if (action === "switch") {
      expect(screen.queryByLabelText("Remove speech.wav")).toBeNull();
      expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
      expect(screen.queryByText("Upload cancelled.")).toBeNull();
    } else {
      expect(await screen.findByText("Upload cancelled.")).toBeInTheDocument();
    }
  });

  it("keeps paste native and the picker hidden before API 68", async () => {
    const { input } = await setup("/chat/sc-1", {}, 67);
    expect(screen.queryByLabelText("Attach media")).toBeNull();
    expect(fireEvent.paste(input, { clipboardData: { files: [recording] } })).toBe(true);
  });
});
