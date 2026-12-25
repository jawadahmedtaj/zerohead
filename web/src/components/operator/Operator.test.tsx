import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { createMemoryRouter, MemoryRouter, Route, RouterProvider, Routes } from "react-router";
import { afterEach, describe, expect, it, vi } from "vitest";
import { appRoutes } from "../../App";
import { ApiProvider } from "../../api/provider";
import { CHAT_PARITY_API_LEVEL, OPERATOR_API_LEVEL } from "../../api/serverInfo";
import { classifyOperatorIntent } from "../../lib/operator";
import type {
  Company,
  Connector,
  MemoryPageInfo,
  OperatorAdapterInfo,
  OperatorConfigView,
  Routine,
  StandaloneChatSummary,
  Task,
  UiBlockRecord,
} from "../../api/types";
import { ZeroheadClient } from "../../api/ws";
import { HomePage } from "../../pages/HomePage";
import { FakeWebSocket, SAMPLE_DEVICE } from "../../test/fakeSocket";
import {
  ADA,
  COMPANY,
  NEVER_ANSWERED,
  renderInShell,
  RpcFailure,
} from "../../test/harness";
import { ThemeCard } from "../ThemeCard";
import { useUnsavedGuard } from "../UnsavedGuard";
import { WorkspaceBar } from "../WorkspaceBar";

const ADAPTERS: OperatorAdapterInfo[] = [
  {
    adapter: "pi",
    eligible: true,
    reason: "Requires connected Pi 1.7.0, an OpenRouter key and openrouter/vendor/model.",
  },
  {
    adapter: "claude_code",
    eligible: false,
    reason: "Strict MCP configuration still permits plugins and hooks.",
  },
];

const ENABLED_CONFIG: OperatorConfigView = {
  config: {
    enabled: true,
    adapter: "pi",
    model: "openrouter/anthropic/claude-sonnet-4-5",
    effort: "medium",
    max_turns_per_hour: 30,
  },
  adapters: ADAPTERS,
  turns_last_hour: 2,
};

const DISABLED_CONFIG: OperatorConfigView = {
  config: {
    enabled: false,
    adapter: null,
    model: null,
    effort: null,
    max_turns_per_hour: 30,
  },
  adapters: ADAPTERS,
  turns_last_hour: 0,
};

const ROUTINES: Routine[] = [
  {
    id: "rt-1",
    agent_id: ADA.id,
    title: "Daily release check",
    instructions: "Check release",
    schedule: { kind: "daily", at: "09:00" },
    time_zone: "UTC",
    paused: false,
    notify: "only_when_needed",
    next_due_at: 1_770_000_000_000,
    created_at: 1,
    updated_at: 1,
  },
  {
    id: "rt-2",
    agent_id: ADA.id,
    title: "Weekly digest",
    instructions: "Write digest",
    schedule: { kind: "daily", at: "10:00" },
    time_zone: "UTC",
    paused: true,
    notify: "never",
    created_at: 1,
    updated_at: 1,
  },
];

const CONNECTORS: Connector[] = [
  {
    id: "conn-1",
    slug: "github-main",
    name: "GitHub Main",
    kind: "mcp",
    url: "https://mcp.example.test",
    auth: { type: "none" },
    headers: {},
    enabled: true,
    approval: { type: "never" },
    disabled_tools: [],
    preset: null,
    credential_set: false,
    created_at: 1,
    updated_at: 1,
  },
];

const MEMORY_PAGES: MemoryPageInfo[] = [
  {
    path: "knowledge/architecture.md",
    title: "Architecture Handbook",
    changed_at: 100,
    changed_by: null,
  },
];

function makeProposalBlock(id = "plan-1", status: UiBlockRecord["status"] = "active"): UiBlockRecord {
  return {
    id,
    company_id: COMPANY.id,
    run_id: "turn-1",
    task_id: null,
    comment_id: null,
    assistant_thread_id: null,
    assistant_message_id: null,
    agent_id: "operator",
    inbox_item_id: null,
    kind: "action_proposal",
    status,
    payload: {
      kind: "action_proposal",
      title: "Set budget and create QA team",
      rationale: "Keep launch spend bounded.",
      operations: [
        { op: "set_budget", scope: "company", target_id: null, monthly_limit_cents: 1500 },
        { op: "create_team", name: "QA", parent_team_id: null, manager_agent_id: null },
      ],
      impact_notes: ["Sets monthly company budget to $15.00."],
    },
    resolution:
      status === "resolved"
        ? {
            action: "apply",
            result: {
              steps: [
                {
                  index: 0,
                  status: "succeeded",
                  message: "Set company budget to $15.00",
                  entity: { kind: "budget", id: "b-1" },
                  approval_id: null,
                },
                {
                  index: 1,
                  status: "skipped",
                  message: null,
                  entity: null,
                  approval_id: null,
                },
              ],
            },
          }
        : null,
    state_hash: "a".repeat(64),
    created_at: 1000,
    resolved_at: status === "resolved" ? 2000 : null,
  };
}

function makeSnapshotBlock(id = "snap-1"): UiBlockRecord {
  return {
    id,
    company_id: COMPANY.id,
    run_id: "turn-1",
    task_id: null,
    comment_id: null,
    assistant_thread_id: null,
    assistant_message_id: null,
    agent_id: "operator",
    inbox_item_id: null,
    kind: "entity_snapshot",
    status: "active",
    payload: {
      kind: "entity_snapshot",
      title: "Active agents",
      refs: [{ kind: "agent", id: ADA.id }],
    },
    resolution: null,
    state_hash: null,
    created_at: 990,
    resolved_at: null,
  };
}

function makeMetricBlock(id = "metric-1"): UiBlockRecord {
  return {
    id,
    company_id: COMPANY.id,
    run_id: "turn-1",
    task_id: null,
    comment_id: null,
    assistant_thread_id: null,
    assistant_message_id: null,
    agent_id: "operator",
    inbox_item_id: null,
    kind: "metric_table",
    status: "active",
    payload: {
      kind: "metric_table",
      title: "Spend breakdown",
      columns: ["Agent", "Spent"],
      rows: [["Ada", "$4.20"]],
      footnote: "UTC month",
    },
    resolution: null,
    state_hash: null,
    created_at: 995,
    resolved_at: null,
  };
}

const ROUTES = [
  { path: "/", element: <HomePage /> },
  { path: "/chat", element: <p>Standalone Chat root</p> },
  { path: "/chat/:chatId", element: <p>Promoted Chat Screen</p> },
  { path: "/settings/tools", element: <p>Tools Settings Screen</p> },
  { path: "/routines/:routineId", element: <p>Routine Screen</p> },
  { path: "/connectors/:connectorId", element: <p>Connector Screen</p> },
  { path: "/memory/page/*", element: <p>Memory Page Screen</p> },
  { path: "/agents/:agentId", element: <p>Agent Detail Screen</p> },
  { path: "/tasks/:taskId", element: <p>Task Detail Screen</p> },
  { path: "/budgets", element: <p>Spending Screen</p> },
];

afterEach(() => {
  window.localStorage.clear();
  document.documentElement.removeAttribute("data-theme");
  document.documentElement.removeAttribute("data-design");
  vi.restoreAllMocks();
});

describe("Command bar local flows and API level gating", () => {
  it("hides Operator UI and makes zero operator RPCs below API level 65", async () => {
    const { calls } = await renderInShell({
      entry: "/",
      routes: ROUTES,
      serverApiLevel: OPERATOR_API_LEVEL - 1,
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [ADA] }),
      },
    });

    expect(screen.queryByTestId("home-ask-plan-toggle")).toBeNull();
    fireEvent.click(await screen.findByRole("button", { name: "Search workspace" }));
    const dialog = await screen.findByRole("dialog", { name: "Search workspace" });
    expect(within(dialog).queryByTestId("command-bar-ask-plan")).toBeNull();
    expect(within(dialog).queryByTestId("workspace-operator-disabled")).toBeNull();
    expect(calls.filter((c) => c.method.startsWith("operator."))).toHaveLength(0);
  });

  it("keeps all local features when Operator is disabled and shows the one quiet Settings link", async () => {
    const user = userEvent.setup();
    const { calls } = await renderInShell({
      entry: "/",
      routes: ROUTES,
      serverApiLevel: OPERATOR_API_LEVEL,
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [ADA] }),
        "operator.config_get": () => DISABLED_CONFIG,
        "routines.list": () => ({ routines: ROUTINES }),
        "connectors.list": () => ({ connectors: CONNECTORS }),
        "memory.list": () => ({ pages: MEMORY_PAGES }),
      },
    });

    // Routines and operator config are not loaded before opening the palette.
    expect(calls.filter((c) => c.method === "routines.list")).toHaveLength(0);
    expect(calls.filter((c) => c.method === "operator.config_get")).toHaveLength(0);

    fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    const dialog = await screen.findByRole("dialog", { name: "Search workspace" });

    // Disabled operator link points straight to /settings/tools#operator.
    const disabledFooter = await within(dialog).findByTestId("workspace-operator-disabled");
    const settingsLink = within(disabledFooter).getByRole("link", {
      name: /Connect an operator model in Settings → Tools & integrations to ask questions or plan changes/,
    });
    expect(settingsLink).toHaveAttribute("href", "/settings/tools#operator");

    // Routines, connectors, and memory jumps appear once open.
    expect(await within(dialog).findByRole("link", { name: /Daily release check/ })).toHaveAttribute(
      "href",
      "/routines/rt-1",
    );
    expect(within(dialog).getByRole("link", { name: /GitHub Main/ })).toHaveAttribute(
      "href",
      "/connectors/conn-1",
    );
    expect(within(dialog).getByRole("link", { name: /Architecture Handbook/ })).toHaveAttribute(
      "href",
      "/memory/page/knowledge/architecture.md",
    );

    // Clicking the Settings link closes the palette and routes to /settings/tools.
    await user.click(settingsLink);
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.getByText("Tools Settings Screen")).toBeInTheDocument();
  });

  it("supports fuzzy search, Arrow keyboard navigation across links AND buttons, deterministic commands, and Pause all routines confirmation with zero LLM calls", async () => {
    const user = userEvent.setup();
    const secondCompany: Company = { id: "comp-2", name: "Beta Labs", created_at: 2, updated_at: 2 };
    const { calls } = await renderInShell({
      entry: "/",
      routes: ROUTES,
      serverApiLevel: OPERATOR_API_LEVEL,
      companies: [COMPANY, secondCompany],
      handlers: {
        "companies.list": () => ({ companies: [COMPANY, secondCompany] }),
        "agents.list": () => ({ agents: [ADA] }),
        "operator.config_get": () => ENABLED_CONFIG,
        "routines.list": () => ({ routines: ROUTINES }),
        "routines.pause": ({ routine_id }) => ({
          routine: { ...ROUTINES[0]!, id: String(routine_id), paused: true },
        }),
        "connectors.list": () => ({ connectors: CONNECTORS }),
        "memory.list": () => ({ pages: MEMORY_PAGES }),
      },
    });

    const searchBtn = await screen.findByRole("button", { name: "Search workspace" });
    searchBtn.focus();
    await user.click(searchBtn);
    const dialog = await screen.findByRole("dialog", { name: "Search workspace" });
    const input = within(dialog).getByRole("searchbox");

    // Fuzzy query matches Settings / Tools & integrations without calling operator.ask.
    await user.type(input, "st tools");
    expect(within(dialog).getByRole("link", { name: /Settings \/ Tools & integrations/ })).toBeInTheDocument();
    expect(calls.filter((c) => c.method === "operator.ask")).toHaveLength(0);

    // Keyboard navigation selects BOTH links and command buttons.
    await user.clear(input);
    await user.type(input, "switch theme");
    const themeBtn = within(dialog).getByRole("button", { name: /Switch theme/ });
    input.focus();
    fireEvent.keyDown(input, { key: "ArrowDown" });
    expect(document.activeElement).toBe(themeBtn);
    await user.keyboard("{Enter}");
    expect(within(dialog).getByTestId("workspace-command-status")).toHaveTextContent(
      /Switched to (light|dark) theme\./,
    );
    expect(calls.filter((c) => c.method === "operator.ask")).toHaveLength(0);

    // Pause all routines requires explicit confirmation (focus starts on Cancel, never pauses before confirm).
    await user.clear(input);
    await user.type(input, "pause all routines");
    await user.keyboard("{Enter}");
    const confirmBox = await within(dialog).findByTestId("pause-routines-confirm");
    expect(confirmBox).toHaveTextContent("Pause 1 active routine?");
    expect(document.activeElement).toBe(within(confirmBox).getByRole("button", { name: "Cancel" }));
    expect(calls.filter((c) => c.method === "routines.pause")).toHaveLength(0);

    // Escape closes the confirmation first without closing the palette or pausing.
    fireEvent.keyDown(dialog, { key: "Escape" });
    expect(within(dialog).queryByTestId("pause-routines-confirm")).toBeNull();
    expect(screen.getByRole("dialog", { name: "Search workspace" })).toBeInTheDocument();
    expect(calls.filter((c) => c.method === "routines.pause")).toHaveLength(0);

    // Re-open confirmation and explicitly confirm pausing.
    await user.click(within(dialog).getByRole("button", { name: /Pause all routines/ }));
    const confirmBox2 = await within(dialog).findByTestId("pause-routines-confirm");
    await user.click(within(confirmBox2).getByRole("button", { name: "Pause 1 routine" }));
    await waitFor(() =>
      expect(calls.filter((c) => c.method === "routines.pause")).toHaveLength(1),
    );
    expect(calls.find((c) => c.method === "routines.pause")?.params).toMatchObject({
      company_id: COMPANY.id,
      routine_id: "rt-1",
    });
    expect(within(dialog).getByTestId("workspace-command-status")).toHaveTextContent(
      "Paused 1 routine.",
    );

    // Open Chat deterministic action navigates to /chat without calling operator.ask.
    await user.clear(input);
    await user.type(input, "Open Chat");
    await user.keyboard("{Enter}");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.getByText("Standalone Chat root")).toBeInTheDocument();
    expect(calls.filter((c) => c.method === "operator.ask")).toHaveLength(0);
  });

  it("keeps lone unmatched typos, IME/repeat Enter, raw task titles, memory pages, and notes recall strictly local without invoking operator", async () => {
    const user = userEvent.setup();
    const { calls } = await renderInShell({
      entry: "/",
      routes: ROUTES,
      serverApiLevel: OPERATOR_API_LEVEL,
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [ADA] }),
        "operator.config_get": () => ENABLED_CONFIG,
        "tasks.list": () => ({
          tasks: [
            {
              id: "task-7",
              company_id: COMPANY.id,
              number: 7,
              title: "Ship quarterly billing migration",
              description: "",
              status: "todo",
              priority: "medium",
              kind: "work",
              assignee_agent_id: ADA.id,
              assignee_team_id: null,
              asked_agent_id: null,
              project_id: null,
              parent_task_id: null,
              routine_id: null,
              routine_slot_at: null,
              created_at: 1,
              updated_at: 1,
            },
          ],
        }),
        "memory.list": () => ({ pages: MEMORY_PAGES }),
        "memory.search": ({ folder }) => ({
          hits:
            folder === "notes"
              ? [
                  {
                    path: "notes/2026-12-20-q4.md",
                    title: "Q4 Launch Plan",
                    snippet: [{ text: "Q4 Launch Plan", matched: true }],
                    score: 0.9,
                    captured_at: 1_766_100_000_000,
                  },
                ]
              : [],
        }),
        "routines.list": () => {
          throw new RpcFailure("internal", "routines database busy");
        },
      },
    });

    fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    const dialog = await screen.findByRole("dialog", { name: "Search workspace" });
    const input = within(dialog).getByRole("searchbox");

    // 1. Single-word unmatched typo stays strictly local (no inference).
    fireEvent.change(input, { target: { value: "xyztypo" } });
    input.focus();
    fireEvent.keyDown(input, { key: "Enter" });
    expect(screen.queryByTestId("operator-panel")).toBeNull();
    expect(calls.filter((c) => c.method === "operator.ask")).toHaveLength(0);

    // 2. IME composition and key repeat never trigger Operator even for a question.
    fireEvent.change(input, { target: { value: "Why is Ada paused?" } });
    fireEvent.keyDown(input, { key: "Enter", keyCode: 229 });
    fireEvent.keyDown(input, { key: "Enter", repeat: true });
    expect(screen.queryByTestId("operator-panel")).toBeNull();
    expect(calls.filter((c) => c.method === "operator.ask")).toHaveLength(0);

    // 3. Failed routines.list shows error instead of reporting "All routines are already paused."
    fireEvent.change(input, { target: { value: "Pause all routines" } });
    fireEvent.keyDown(input, { key: "Enter" });
    expect(within(dialog).getByTestId("workspace-command-status")).toHaveTextContent(
      /routines database busy/i,
    );
    expect(within(dialog).queryByText(/All routines are already paused/)).toBeNull();

    // 4. Exact raw multi-word task title (without #7 prefix) navigates locally without inference.
    fireEvent.change(input, { target: { value: "Ship quarterly billing migration" } });
    fireEvent.keyDown(input, { key: "Enter" });
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(await screen.findByText("Task Detail Screen")).toBeInTheDocument();
    expect(calls.filter((c) => c.method === "operator.ask")).toHaveLength(0);

    // 5. Exact memory page title navigates locally without inference.
    fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    const dialog2 = await screen.findByRole("dialog", { name: "Search workspace" });
    const input2 = within(dialog2).getByRole("searchbox");
    fireEvent.change(input2, { target: { value: "Architecture Handbook" } });
    input2.focus();
    fireEvent.keyDown(input2, { key: "Enter" });
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(await screen.findByText("Memory Page Screen")).toBeInTheDocument();
    expect(calls.filter((c) => c.method === "operator.ask")).toHaveLength(0);

    // 6. Exact Notes & People recall hit navigates locally without inference.
    fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    const dialog3 = await screen.findByRole("dialog", { name: "Search workspace" });
    const input3 = within(dialog3).getByRole("searchbox");
    fireEvent.change(input3, { target: { value: "Q4 Launch Plan" } });
    await within(dialog3).findByRole("link", { name: /Q4 Launch Plan/ });
    input3.focus();
    fireEvent.keyDown(input3, { key: "Enter" });
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(calls.filter((c) => c.method === "operator.ask")).toHaveLength(0);
    void user;
  });

  it("never triggers external inference on ambiguous multiword queries, pending debounced recall, or fuzzy matches, and clearly indicates when Enter submits to Operator", async () => {
    // Unit-level classification guardrails (no word-count-only trigger).
    expect(classifyOperatorIntent("Q4 Launch Plan")).toBeNull();
    expect(classifyOperatorIntent("quarterly payroll archive")).toBeNull();
    expect(classifyOperatorIntent("Plan Q4 launch")).toBeNull();
    expect(classifyOperatorIntent("Spin up docs checklist")).toBeNull();
    expect(classifyOperatorIntent("Spin up Q4 launch")).toBeNull();
    expect(classifyOperatorIntent("billing migration checklist")).toBeNull();
    expect(classifyOperatorIntent("xyztypo")).toBeNull();
    expect(classifyOperatorIntent("why?")).toBeNull();
    expect(classifyOperatorIntent("Why is Ada paused?")).toBe("question");
    expect(classifyOperatorIntent("What's running?")).toBe("question");
    expect(classifyOperatorIntent("Explain why Ada is paused")).toBe("instruction");
    expect(classifyOperatorIntent("Draft a $15 monthly budget")).toBe("instruction");
    expect(
      classifyOperatorIntent(
        "Spin up a Docs team under Maya with a $25/mo budget and a Friday changelog routine",
      ),
    ).toBe("instruction");

    const pendingRecall: Array<{ id: string; query: string; folder: string }> = [];
    const { sockets, calls, emitInstall } = await renderInShell({
      entry: "/",
      routes: ROUTES,
      serverApiLevel: OPERATOR_API_LEVEL,
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [ADA] }),
        "operator.config_get": () => ENABLED_CONFIG,
        "routines.list": () => ({ routines: ROUTINES }),
        "memory.list": () => ({ pages: MEMORY_PAGES }),
        "memory.search": () => NEVER_ANSWERED,
        "operator.ask": () => ({ session_id: "sess-nl", turn_id: "turn-nl-1" }),
      },
    });

    const ws = sockets[0]!;
    const orig = ws.onSend;
    ws.onSend = (frame, socket) => {
      if (frame.method === "memory.search") {
        const params = (frame.params ?? {}) as Record<string, unknown>;
        pendingRecall.push({
          id: frame.id,
          query: String(params.query ?? ""),
          folder: String(params.folder ?? ""),
        });
        calls.push({ method: frame.method, params });
        return;
      }
      orig?.(frame, socket);
    };

    fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    const dialog = await screen.findByRole("dialog", { name: "Search workspace" });
    const input = within(dialog).getByRole("searchbox");
    vi.useFakeTimers();

    // 1. Pending 180ms debounced recall on "Q4 Launch Plan" + immediate Enter stays local (zero inference).
    fireEvent.change(input, { target: { value: "Q4 Launch Plan" } });
    expect(within(dialog).getByTestId("workspace-local-empty")).toHaveTextContent(
      "Searching notes and people…",
    );
    expect(within(dialog).queryByTestId("operator-enter-hint")).toBeNull();
    expect(within(dialog).getByTestId("ask-operator-action")).not.toHaveAttribute(
      "data-enter-default",
    );
    fireEvent.keyDown(input, { key: "Enter" });
    expect(screen.queryByTestId("operator-panel")).toBeNull();
    expect(calls.filter((c) => c.method === "operator.ask")).toHaveLength(0);

    // Once recall settles with a matching note, Enter opens the note locally.
    await act(async () => {
      await vi.advanceTimersByTimeAsync(200);
    });
    const q4Reqs = pendingRecall.filter((r) => r.query === "Q4 Launch Plan");
    expect(q4Reqs).toHaveLength(2);
    await act(async () => {
      for (const req of q4Reqs) {
        ws.replyOk(req.id, {
          hits:
            req.folder === "notes"
              ? [
                  {
                    path: "notes/2026-12-20-q4.md",
                    title: "Q4 Launch Plan",
                    snippet: [{ text: "Q4 Launch Plan", matched: true }],
                    score: 0.9,
                    captured_at: 1_766_100_000_000,
                  },
                ]
              : [],
        });
      }
      await Promise.resolve();
    });
    expect(within(dialog).getByRole("link", { name: /Q4 Launch Plan/ })).toBeInTheDocument();
    expect(within(dialog).queryByTestId("operator-enter-hint")).toBeNull();

    // 2. Unmatched multi-word phrase ("quarterly payroll archive") even AFTER recall returns empty
    //    never submits to Operator on Enter and shows no Enter hint.
    fireEvent.change(input, { target: { value: "quarterly payroll archive" } });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(200);
    });
    const payrollReqs = pendingRecall.filter((r) => r.query === "quarterly payroll archive");
    await act(async () => {
      for (const req of payrollReqs) ws.replyOk(req.id, { hits: [] });
      await Promise.resolve();
    });
    expect(within(dialog).getByTestId("workspace-local-empty")).toHaveTextContent(
      "No local matches. Use Ask / Plan or select Ask Operator below.",
    );
    expect(within(dialog).queryByTestId("operator-enter-hint")).toBeNull();
    fireEvent.keyDown(input, { key: "Enter" });
    expect(screen.queryByTestId("operator-panel")).toBeNull();
    expect(calls.filter((c) => c.method === "operator.ask")).toHaveLength(0);

    // 3. Partial/fuzzy local match ("daily release") keeps Enter safe (no inference, no Enter hint).
    fireEvent.change(input, { target: { value: "daily release" } });
    expect(within(dialog).getByRole("link", { name: /Daily release check/ })).toBeInTheDocument();
    expect(within(dialog).queryByTestId("operator-enter-hint")).toBeNull();
    fireEvent.keyDown(input, { key: "Enter" });
    expect(screen.queryByTestId("operator-panel")).toBeNull();
    expect(calls.filter((c) => c.method === "operator.ask")).toHaveLength(0);

    // 4. Question AND instruction while recall is still pending do NOT auto-submit on Enter
    //    and never trigger deferred inference once a matching note arrives.
    fireEvent.change(input, { target: { value: "Why is Ada paused?" } });
    expect(within(dialog).queryByTestId("operator-enter-hint")).toBeNull();
    expect(within(dialog).getByTestId("workspace-local-empty")).toHaveTextContent(
      "Searching notes and people…",
    );
    fireEvent.keyDown(input, { key: "Enter" });
    expect(screen.queryByTestId("operator-panel")).toBeNull();
    expect(calls.filter((c) => c.method === "operator.ask")).toHaveLength(0);

    await act(async () => {
      await vi.advanceTimersByTimeAsync(200);
    });
    const adaQReqs = pendingRecall.filter((r) => r.query === "Why is Ada paused?");
    await act(async () => {
      for (const req of adaQReqs) {
        ws.replyOk(req.id, {
          hits:
            req.folder === "notes"
              ? [
                  {
                    path: "notes/2026-12-21-ada.md",
                    title: "Why is Ada paused?",
                    snippet: [{ text: "Why is Ada paused?", matched: true }],
                    score: 0.95,
                    captured_at: 1_766_200_000_000,
                  },
                ]
              : [],
        });
      }
      await Promise.resolve();
    });
    // No deferred automatic operator.ask fired when the delayed note resolved; hint stays absent.
    expect(calls.filter((c) => c.method === "operator.ask")).toHaveLength(0);
    expect(within(dialog).queryByTestId("operator-enter-hint")).toBeNull();
    expect(within(dialog).getByRole("link", { name: /Why is Ada paused\?/ })).toBeInTheDocument();

    // Instruction-shaped query ("Spin up a Docs team...") while recall is pending stays local;
    // once recall settles with zero local hits, Enter hint appears and Enter submits to Operator.
    const spinUpPrompt =
      "Spin up a Docs team under Maya with a $25/mo budget and a Friday changelog routine";
    fireEvent.change(input, { target: { value: spinUpPrompt } });
    expect(within(dialog).queryByTestId("operator-enter-hint")).toBeNull();
    fireEvent.keyDown(input, { key: "Enter" });
    expect(screen.queryByTestId("operator-panel")).toBeNull();
    expect(calls.filter((c) => c.method === "operator.ask")).toHaveLength(0);

    await act(async () => {
      await vi.advanceTimersByTimeAsync(200);
    });
    const spinUpReqs = pendingRecall.filter((r) => r.query === spinUpPrompt);
    await act(async () => {
      for (const req of spinUpReqs) ws.replyOk(req.id, { hits: [] });
      await Promise.resolve();
    });
    expect(within(dialog).getByTestId("operator-enter-hint")).toHaveTextContent("Enter");
    expect(within(dialog).getByTestId("ask-operator-action")).toHaveAttribute(
      "data-enter-default",
      "true",
    );
    expect(within(dialog).getByTestId("workspace-local-empty")).toHaveTextContent(
      "No local matches. Press Enter to ask Operator.",
    );
    fireEvent.keyDown(input, { key: "Enter" });
    expect(screen.getByTestId("operator-panel")).toBeInTheDocument();
    expect(calls.filter((c) => c.method === "operator.ask")).toHaveLength(1);
    expect(calls.find((c) => c.method === "operator.ask")?.params.prompt).toBe(spinUpPrompt);

    // 5. Complete turn 1, then confirm explicit Ask Operator row still works for ambiguous multiword terms.
    await emitInstall("operator.completed", {
      session_id: "sess-nl",
      turn_id: "turn-nl-1",
      company_id: COMPANY.id,
      text: "Ada is idle.",
      blocks: [],
    });
    vi.useRealTimers();
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: "Search" }));
    const searchInputAgain = within(
      await screen.findByRole("dialog", { name: "Search workspace" }),
    ).getByRole("searchbox");
    await user.type(searchInputAgain, "quarterly payroll archive");
    expect(screen.queryByTestId("operator-enter-hint")).toBeNull();
    await user.click(screen.getByTestId("ask-operator-action"));
    expect(await screen.findByTestId("operator-panel")).toBeInTheDocument();
    await waitFor(() =>
      expect(calls.filter((c) => c.method === "operator.ask")).toHaveLength(2),
    );
    expect(calls.filter((c) => c.method === "operator.ask")[1]?.params.prompt).toBe(
      "quarterly payroll archive",
    );
  });

  it("blocks instruction Enter while routines are delayed and never infers on multiword typos or routine/connector titles", async () => {
    const pendingLists: Array<{ id: string; method: string }> = [];
    const { sockets, calls } = await renderInShell({
      entry: "/",
      routes: ROUTES,
      serverApiLevel: OPERATOR_API_LEVEL,
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [ADA] }),
        "operator.config_get": () => ENABLED_CONFIG,
        "routines.list": () => NEVER_ANSWERED,
        "connectors.list": () => ({ connectors: CONNECTORS }),
        "memory.list": () => ({ pages: MEMORY_PAGES }),
        "memory.search": () => ({ hits: [] }),
        "operator.ask": () => ({ session_id: "sess-d", turn_id: "turn-d1" }),
      },
    });

    const ws = sockets[0]!;
    const orig = ws.onSend;
    ws.onSend = (frame, socket) => {
      if (frame.method === "routines.list") {
        pendingLists.push({ id: frame.id, method: frame.method });
        calls.push({ method: frame.method, params: (frame.params ?? {}) as Record<string, unknown> });
        return;
      }
      orig?.(frame, socket);
    };

    fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    const dialog = await screen.findByRole("dialog", { name: "Search workspace" });
    const input = within(dialog).getByRole("searchbox");
    vi.useFakeTimers();

    // Multiword typo stays strictly local (no Enter hint, no operator.ask).
    fireEvent.change(input, { target: { value: "rutines pauze all" } });
    fireEvent.keyDown(input, { key: "Enter" });
    expect(screen.queryByTestId("operator-panel")).toBeNull();
    expect(calls.filter((c) => c.method === "operator.ask")).toHaveLength(0);

    // Question AND instruction-shaped query while routines.list is still delayed stay local
    // (no misleading Enter hint, zero operator.ask).
    fireEvent.change(input, { target: { value: "Why are agents paused?" } });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(200);
    });
    expect(within(dialog).queryByTestId("operator-enter-hint")).toBeNull();
    fireEvent.keyDown(input, { key: "Enter" });
    expect(screen.queryByTestId("operator-panel")).toBeNull();
    expect(calls.filter((c) => c.method === "operator.ask")).toHaveLength(0);

    fireEvent.change(input, { target: { value: "Explain our release routine" } });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(200);
    });
    expect(within(dialog).queryByTestId("operator-enter-hint")).toBeNull();
    fireEvent.keyDown(input, { key: "Enter" });
    expect(screen.queryByTestId("operator-panel")).toBeNull();
    expect(calls.filter((c) => c.method === "operator.ask")).toHaveLength(0);

    // Resolve delayed routines, then verify exact routine and connector titles stay local.
    await act(async () => {
      for (const req of pendingLists) {
        if (req.method === "routines.list") ws.replyOk(req.id, { routines: ROUTINES });
      }
      await Promise.resolve();
    });
    vi.useRealTimers();

    fireEvent.change(input, { target: { value: "Daily release check" } });
    await within(dialog).findByRole("link", { name: /Daily release check/ });
    input.focus();
    fireEvent.keyDown(input, { key: "Enter" });
    expect(await screen.findByText("Routine Screen")).toBeInTheDocument();

    fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    const dialog2 = await screen.findByRole("dialog", { name: "Search workspace" });
    const input2 = within(dialog2).getByRole("searchbox");
    fireEvent.change(input2, { target: { value: "GitHub Main" } });
    await within(dialog2).findByRole("link", { name: /GitHub Main/ });
    input2.focus();
    fireEvent.keyDown(input2, { key: "Enter" });
    expect(await screen.findByText("Connector Screen")).toBeInTheDocument();
    expect(calls.filter((c) => c.method === "operator.ask")).toHaveLength(0);
  });

  it("guards company switching via WorkspaceBar (both click and exact Enter) with UnsavedGuard and redirects detail routes", async () => {
    const user = userEvent.setup();
    const secondCompany: Company = { id: "comp-2", name: "Beta Labs", created_at: 2, updated_at: 2 };

    function DirtyMemoryEditor() {
      const { setUnsavedGuard } = useUnsavedGuard();
      return (
        <div>
          <p>Dirty Memory Editor</p>
          <button type="button" onClick={() => setUnsavedGuard(true)}>
            Mark dirty
          </button>
        </div>
      );
    }

    await renderInShell({
      entry: "/memory/page/knowledge/architecture.md",
      routes: [
        ...ROUTES.filter((r) => r.path !== "/memory/page/*" && r.path !== "/tasks/:taskId"),
        { path: "/memory", element: <p>Memory List Screen</p> },
        { path: "/memory/page/*", element: <DirtyMemoryEditor /> },
        { path: "/tasks", element: <p>Tasks List Screen</p> },
        { path: "/tasks/:taskId", element: <p>Task Detail Screen</p> },
      ],
      serverApiLevel: OPERATOR_API_LEVEL,
      companies: [COMPANY, secondCompany],
      handlers: {
        "companies.list": () => ({ companies: [COMPANY, secondCompany] }),
        "agents.list": () => ({ agents: [ADA] }),
        "operator.config_get": () => ENABLED_CONFIG,
      },
    });

    // Mark the memory editor dirty.
    await user.click(await screen.findByRole("button", { name: "Mark dirty" }));

    // 1. Exact company Enter in WorkspaceBar opens Discard unsaved changes dialog; Keep editing preserves company.
    fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    const dialog1 = await screen.findByRole("dialog", { name: "Search workspace" });
    await user.type(within(dialog1).getByRole("searchbox"), "Beta Labs{Enter}");
    const guard1 = await screen.findByRole("dialog", { name: "Discard unsaved changes?" });
    expect(guard1).toHaveTextContent("Discard unsaved changes?");
    await user.click(within(guard1).getByRole("button", { name: "Keep editing" }));
    expect(screen.getByText("Dirty Memory Editor")).toBeInTheDocument();
    expect(window.localStorage.getItem("zerohead.active_company_id")).toBe(COMPANY.id);

    // 2. Clicking company button in WorkspaceBar also triggers UnsavedGuard; Discard changes switches and redirects detail route.
    fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    const dialog2 = await screen.findByRole("dialog", { name: "Search workspace" });
    await user.click(within(dialog2).getByRole("button", { name: /Beta Labs/ }));
    const guard2 = await screen.findByRole("dialog", { name: "Discard unsaved changes?" });
    await user.click(within(guard2).getByRole("button", { name: "Discard changes" }));
    expect(await screen.findByText("Memory List Screen")).toBeInTheDocument();
    expect(window.localStorage.getItem("zerohead.active_company_id")).toBe("comp-2");
  });

  it("redirects task detail routes to /tasks when switching companies via WorkspaceBar", async () => {
    const user = userEvent.setup();
    const secondCompany: Company = { id: "comp-2", name: "Beta Labs", created_at: 2, updated_at: 2 };
    await renderInShell({
      entry: "/tasks/task-7",
      routes: [
        ...ROUTES.filter((r) => r.path !== "/tasks/:taskId"),
        { path: "/tasks", element: <p>Tasks List Screen</p> },
        { path: "/tasks/:taskId", element: <p>Task Detail Screen</p> },
      ],
      serverApiLevel: OPERATOR_API_LEVEL,
      companies: [COMPANY, secondCompany],
      handlers: {
        "companies.list": () => ({ companies: [COMPANY, secondCompany] }),
        "agents.list": () => ({ agents: [ADA] }),
        "operator.config_get": () => ENABLED_CONFIG,
      },
    });
    expect(await screen.findByText("Task Detail Screen")).toBeInTheDocument();
    fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    const dialog3 = await screen.findByRole("dialog", { name: "Search workspace" });
    await user.type(within(dialog3).getByRole("searchbox"), "Beta Labs{Enter}");
    expect(await screen.findByText("Tasks List Screen")).toBeInTheDocument();
    expect(window.localStorage.getItem("zerohead.active_company_id")).toBe("comp-2");
  });

  it("clears Home Ask / Plan open request on consume so switching companies after dismiss, reset, or promote never replays draft", async () => {
    const user = userEvent.setup();
    const secondCompany: Company = { id: "comp-2", name: "Beta Labs", created_at: 2, updated_at: 2 };
    const promotedChat: StandaloneChatSummary = {
      id: "chat-p1",
      title: "Operator discussion",
      adapter: "pi",
      model: "openrouter/vendor/model",
      effort: "medium",
      company_id: COMPANY.id,
      company_name: COMPANY.name,
      last_preview: null,
      is_running: false,
      archived_at: null,
      last_message_at: 5000,
      created_at: 5000,
      updated_at: 5000,
    };

    const { calls, emitInstall } = await renderInShell({
      entry: "/",
      routes: ROUTES,
      serverApiLevel: OPERATOR_API_LEVEL,
      companies: [COMPANY, secondCompany],
      handlers: {
        "companies.list": () => ({ companies: [COMPANY, secondCompany] }),
        "agents.list": () => ({ agents: [ADA] }),
        "operator.config_get": () => ENABLED_CONFIG,
        "operator.ask": () => ({ session_id: "sess-a", turn_id: "turn-a1" }),
        "operator.promote": () => promotedChat,
      },
    });

    // 1. Open Home Ask / Plan with a draft in Acme -> Dismiss -> switch to Beta Labs -> no reopened drawer or leaked draft.
    const homeInput = await screen.findByLabelText("New task");
    await user.type(homeInput, "Acme secret draft");
    await user.click(screen.getByTestId("home-ask-plan-toggle"));
    const panel = await screen.findByTestId("operator-panel");
    expect(within(panel).getByRole("textbox")).toHaveValue("Acme secret draft");
    await user.click(within(panel).getByRole("button", { name: "Dismiss" }));
    expect(screen.queryByTestId("operator-panel")).toBeNull();

    // Switch to Beta Labs via WorkspaceBar.
    fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    const searchDlg = await screen.findByRole("dialog", { name: "Search workspace" });
    await user.type(within(searchDlg).getByRole("searchbox"), "Beta Labs{Enter}");
    expect(window.localStorage.getItem("zerohead.active_company_id")).toBe("comp-2");
    expect(screen.queryByTestId("operator-panel")).toBeNull();
    expect(calls.filter((c) => c.method === "operator.ask")).toHaveLength(0);

    // 2. Switch back to Acme, open from Home dock, ask, Reset, Dismiss, switch to Beta Labs -> no replay.
    fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    const searchDlg2 = await screen.findByRole("dialog", { name: "Search workspace" });
    await user.type(within(searchDlg2).getByRole("searchbox"), "Acme{Enter}");
    await user.click(await screen.findByTestId("home-ask-plan-toggle"));
    const panel2 = await screen.findByTestId("operator-panel");
    await user.type(within(panel2).getByRole("textbox"), "Check Acme{Enter}");
    await emitInstall("operator.completed", {
      session_id: "sess-a",
      turn_id: "turn-a1",
      company_id: COMPANY.id,
      text: "Done.",
      blocks: [],
    });
    await user.click(within(panel2).getByRole("button", { name: "Continue in Chat" }));
    expect(await screen.findByText("Promoted Chat Screen")).toBeInTheDocument();

    // Switching companies after promotion never replays the drawer or fires operator.ask for Beta Labs.
    fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    const searchDlg3 = await screen.findByRole("dialog", { name: "Search workspace" });
    await user.type(within(searchDlg3).getByRole("searchbox"), "Beta Labs{Enter}");
    expect(screen.queryByTestId("operator-panel")).toBeNull();
    expect(
      calls.filter((c) => c.method === "operator.ask" && c.params.company_id === "comp-2"),
    ).toHaveLength(0);
  });

  it("requires fresh online routines before Pause all routines confirmation and execution across cold cache, disconnect, and reconnect", async () => {
    const user = userEvent.setup();
    let routineCallCount = 0;
    const pendingRoutines: string[] = [];

    const { sockets, calls } = await renderInShell({
      entry: "/",
      routes: ROUTES,
      serverApiLevel: OPERATOR_API_LEVEL,
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [ADA] }),
        "operator.config_get": () => ENABLED_CONFIG,
        "routines.list": () => NEVER_ANSWERED,
        "routines.pause": ({ routine_id }) => ({
          routine: { ...ROUTINES[0]!, id: String(routine_id), paused: true },
        }),
      },
    });

    const attachRoutinesInterceptor = (ws: FakeWebSocket) => {
      const orig = ws.onSend;
      ws.onSend = (frame, socket) => {
        if (frame.method === "routines.list") {
          routineCallCount += 1;
          pendingRoutines.push(frame.id);
          calls.push({ method: frame.method, params: (frame.params ?? {}) as Record<string, unknown> });
          return;
        }
        orig?.(frame, socket);
      };
    };
    attachRoutinesInterceptor(sockets[0]!);

    // 1. Cold cache (routines.list still in flight): never reports all paused or opens confirmation.
    fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    const dialog = await screen.findByRole("dialog", { name: "Search workspace" });
    expect(pendingRoutines.length).toBeGreaterThanOrEqual(1);
    await user.click(within(dialog).getByRole("button", { name: /Pause all routines/ }));
    expect(within(dialog).getByTestId("workspace-command-status")).toHaveTextContent(
      /Loading current routines/i,
    );
    expect(within(dialog).queryByTestId("pause-routines-confirm")).toBeNull();

    // Resolve routines.list online -> confirmation now opens.
    await act(async () => {
      for (const id of pendingRoutines.splice(0)) {
        sockets[0]!.replyOk(id, { routines: ROUTINES });
      }
      await Promise.resolve();
    });
    await user.click(within(dialog).getByRole("button", { name: /Pause all routines/ }));
    expect(await within(dialog).findByTestId("pause-routines-confirm")).toBeInTheDocument();

    // 2. Populated cache + disconnect: open confirmation closes immediately and clicking Pause stays honest with zero queued writes.
    await act(async () => {
      sockets[0]!.triggerClose({ code: 1006, reason: "offline" });
    });
    expect(within(dialog).queryByTestId("pause-routines-confirm")).toBeNull();
    await user.click(within(dialog).getByRole("button", { name: /Pause all routines/ }));
    expect(within(dialog).getByTestId("workspace-command-status")).toHaveTextContent(
      /Offline\. Reconnect to load current routines/i,
    );
    expect(calls.filter((c) => c.method === "routines.pause")).toHaveLength(0);

    // 3. Reconnect with delayed routines refresh: stale cache cannot confirm until fresh routines.list resolves.
    await act(async () => {
      await new Promise((r) => setTimeout(r, 700));
    });
    const nextWs = sockets[sockets.length - 1];
    if (nextWs && nextWs !== sockets[0]) {
      attachRoutinesInterceptor(nextWs);
      await act(async () => {
        nextWs.triggerOpen();
      });
      await waitFor(() => expect(routineCallCount).toBeGreaterThanOrEqual(2));
      await user.click(within(dialog).getByRole("button", { name: /Pause all routines/ }));
      expect(within(dialog).queryByTestId("pause-routines-confirm")).toBeNull();
      expect(within(dialog).getByTestId("workspace-command-status")).toHaveTextContent(
        /Loading current routines/i,
      );

      // Once fresh post-reconnect routines.list resolves, Pause confirmation works again.
      await act(async () => {
        for (const id of pendingRoutines.splice(0)) {
          nextWs.replyOk(id, { routines: ROUTINES });
        }
        await Promise.resolve();
      });
      await user.click(within(dialog).getByRole("button", { name: /Pause all routines/ }));
      expect(await within(dialog).findByTestId("pause-routines-confirm")).toBeInTheDocument();
    }
  });

  it("mounts the same WorkspaceBar on real zero-company / onboarding route (FirstCompanyPage) via appRoutes", async () => {
    const user = userEvent.setup();
    window.localStorage.setItem("zerohead.device_token", "tok-zero");
    const sockets: FakeWebSocket[] = [];
    const client = new ZeroheadClient({
      createSocket: () => {
        const ws = new FakeWebSocket();
        ws.onSend = (frame, socket) => {
          if (frame.method === "auth.login") {
            socket.replyOk(frame.id, {
              device: SAMPLE_DEVICE,
              server: { version: "0.1.0", api_level: OPERATOR_API_LEVEL, min_app_level: 1 },
            });
            return;
          }
          if (frame.method === "companies.list") {
            socket.replyOk(frame.id, { companies: [] });
            return;
          }
          if (frame.method === "templates.list") {
            socket.replyOk(frame.id, { templates: [] });
            return;
          }
          if (frame.method === "operator.config_get") {
            socket.replyOk(frame.id, DISABLED_CONFIG);
            return;
          }
          if (frame.method === "standalone_chat.list") {
            socket.replyOk(frame.id, { chats: [] });
            return;
          }
          socket.replyOk(frame.id, {});
        };
        sockets.push(ws);
        return ws;
      },
    });
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const router = createMemoryRouter(appRoutes, { initialEntries: ["/"] });
    render(
      <QueryClientProvider client={queryClient}>
        <ApiProvider client={client}>
          <RouterProvider router={router} />
        </ApiProvider>
      </QueryClientProvider>,
    );
    await act(async () => {
      sockets[0]!.triggerOpen();
    });

    // Real zero-company onboarding screen renders at /, and Ctrl+K opens WorkspaceBar directly.
    expect(await screen.findByText("Create your first company")).toBeInTheDocument();
    fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    const dialog = await screen.findByRole("dialog", { name: "Search workspace" });
    expect(within(dialog).getByRole("link", { name: /Settings \/ General/ })).toBeInTheDocument();
    await user.click(within(dialog).getByRole("button", { name: /Switch theme/ }));
    expect(within(dialog).getByTestId("workspace-command-status")).toHaveTextContent(
      /Switched to (light|dark) theme\./,
    );
  });

  it("syncs a mounted ThemeCard (including Follow system checkbox and next toggle) when Switch theme runs in WorkspaceBar", async () => {
    const user = userEvent.setup();
    const originalMatchMedia = window.matchMedia;
    window.matchMedia = vi.fn().mockReturnValue({
      matches: true, // system prefers light
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
    });
    try {
      document.documentElement.removeAttribute("data-theme");
      window.localStorage.removeItem("zerohead.theme");

      await renderInShell({
        entry: "/settings/general",
        routes: [{ path: "/settings/general", element: <ThemeCard /> }],
        serverApiLevel: OPERATOR_API_LEVEL,
        handlers: {
          "companies.list": () => ({ companies: [COMPANY] }),
          "agents.list": () => ({ agents: [ADA] }),
          "operator.config_get": () => ENABLED_CONFIG,
        },
      });

      const followCheckbox = await screen.findByRole("checkbox", { name: "Follow system" });
      expect(followCheckbox).toBeChecked();
      expect(screen.getByRole("button", { name: "Use dark theme" })).toBeInTheDocument();

      // Run Switch theme via Ctrl+K (light -> dark).
      fireEvent.keyDown(window, { key: "k", ctrlKey: true });
      const dialog = await screen.findByRole("dialog", { name: "Search workspace" });
      await user.click(within(dialog).getByRole("button", { name: /Switch theme/ }));
      fireEvent.keyDown(dialog, { key: "Escape" });

      // Mounted ThemeCard immediately reflects dark mode and unchecks Follow system.
      expect(followCheckbox).not.toBeChecked();
      expect(document.documentElement.dataset.theme).toBe("dark");
      const nextToggle = screen.getByRole("button", { name: "Use light theme" });
      await user.click(nextToggle);
      expect(document.documentElement.dataset.theme).toBe("light");
    } finally {
      window.matchMedia = originalMatchMedia;
    }
  });

  it("works safely with zero companies and while offline", async () => {
    const user = userEvent.setup();
    const client = new ZeroheadClient({ createSocket: () => new FakeWebSocket() });
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(
      <QueryClientProvider client={queryClient}>
        <ApiProvider client={client}>
          <MemoryRouter initialEntries={["/settings/general"]}>
            <Routes>
              <Route
                path="*"
                element={
                  <WorkspaceBar
                    companyId={null}
                    companyName={undefined}
                    navigation={[]}
                    agents={[]}
                    tasks={[]}
                  />
                }
              />
            </Routes>
          </MemoryRouter>
        </ApiProvider>
      </QueryClientProvider>,
    );

    await user.click(screen.getByRole("button", { name: "Search workspace" }));
    const dialog = await screen.findByRole("dialog", { name: "Search workspace" });
    expect(within(dialog).getByRole("link", { name: /Settings \/ General/ })).toBeInTheDocument();
    await user.click(within(dialog).getByRole("button", { name: /Switch theme/ }));
    expect(within(dialog).getByTestId("workspace-command-status")).toHaveTextContent(
      /Switched to (light|dark) theme\./,
    );
  });
});

describe("Operator streaming, cancel, multi-turn, promote, and proposal apply/drift", () => {
  it("streams plain deltas (including early events), ignores stale events, and cancels via operator.cancel", async () => {
    const user = userEvent.setup();
    const pendingAsks: Array<{ id: string; prompt: string }> = [];
    const { sockets, calls, emitInstall } = await renderInShell({
      entry: "/",
      routes: ROUTES,
      serverApiLevel: OPERATOR_API_LEVEL,
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [ADA] }),
        "operator.config_get": () => ENABLED_CONFIG,
        "operator.ask": () => NEVER_ANSWERED,
        "operator.cancel": () => ({}),
      },
    });

    const ws = sockets[0]!;
    const orig = ws.onSend;
    ws.onSend = (frame, socket) => {
      if (frame.method === "operator.ask") {
        const params = (frame.params ?? {}) as Record<string, unknown>;
        pendingAsks.push({ id: frame.id, prompt: String(params.prompt ?? "") });
        calls.push({ method: frame.method, params });
        return;
      }
      orig?.(frame, socket);
    };

    fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    const dialog = await screen.findByRole("dialog", { name: "Search workspace" });
    const input = within(dialog).getByRole("searchbox");

    // Natural-language question Enter opens Operator mode once local lookups settle.
    await user.type(input, "Why are agents paused right now?");
    await within(dialog).findByTestId("operator-enter-hint");
    await user.keyboard("{Enter}");
    expect(await screen.findByTestId("operator-panel")).toBeInTheDocument();
    expect(pendingAsks).toHaveLength(1);

    // Early delta arrives BEFORE operator.ask RPC resolves.
    await emitInstall("operator.delta", {
      session_id: "sess-1",
      turn_id: "turn-1",
      company_id: COMPANY.id,
      text: "Checking holds… ",
    });

    // Stale event for another company/turn must be ignored.
    await emitInstall("operator.delta", {
      session_id: "sess-other",
      turn_id: "turn-old",
      company_id: "comp-other",
      text: "LEAKED",
    });

    // Now operator.ask resolves — early delta replays immediately.
    await act(async () => {
      ws.replyOk(pendingAsks[0]!.id, { session_id: "sess-1", turn_id: "turn-1" });
      await Promise.resolve();
    });
    expect(await screen.findByTestId("operator-answer-text")).toHaveTextContent("Checking holds…");
    expect(screen.queryByText(/LEAKED/)).toBeNull();

    // Subsequent delta appends cleanly.
    await emitInstall("operator.delta", {
      session_id: "sess-1",
      turn_id: "turn-1",
      company_id: COMPANY.id,
      text: "Ada is idle.",
    });
    expect(screen.getByTestId("operator-answer-text")).toHaveTextContent(
      "Checking holds… Ada is idle.",
    );

    // Stale turn event with wrong turn_id is ignored.
    await emitInstall("operator.delta", {
      session_id: "sess-1",
      turn_id: "turn-stale",
      company_id: COMPANY.id,
      text: "WRONG TURN",
    });
    expect(screen.queryByText(/WRONG TURN/)).toBeNull();

    // Stop triggers operator.cancel and handles Cancelled failure cleanly.
    await user.click(screen.getByRole("button", { name: "Stop" }));
    await waitFor(() =>
      expect(calls.filter((c) => c.method === "operator.cancel")).toHaveLength(1),
    );
    expect(calls.find((c) => c.method === "operator.cancel")?.params).toEqual({
      session_id: "sess-1",
      turn_id: "turn-1",
    });

    await emitInstall("operator.failed", {
      session_id: "sess-1",
      turn_id: "turn-1",
      company_id: COMPANY.id,
      message: "Cancelled.",
    });
    expect(await screen.findByText("Stopped.")).toBeInTheDocument();
  });

  it("renders EntitySnapshot, MetricTable, and ActionProposal via UiBlockStream and wires operator.apply_plan with selection, drift override, receipt, and no double application", async () => {
    const user = userEvent.setup();
    let applyCount = 0;
    const { calls, emitInstall } = await renderInShell({
      entry: "/",
      routes: ROUTES,
      serverApiLevel: OPERATOR_API_LEVEL,
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [ADA] }),
        "operator.config_get": () => ENABLED_CONFIG,
        "operator.ask": () => ({ session_id: "sess-plan", turn_id: "turn-1" }),
        "operator.apply_plan": (params) => {
          applyCount += 1;
          if (!params.force_on_drift) {
            return {
              block: makeProposalBlock("plan-1", "active"),
              drifted: true,
              drift: { entries: [{ entity: "company budget", missing: false }] },
            };
          }
          return {
            block: makeProposalBlock("plan-1", "resolved"),
            drifted: false,
            drift: null,
          };
        },
      },
    });

    // Open Operator from Home dock's Ask / Plan toggle carrying draft text!
    const homeInput = await screen.findByLabelText("New task");
    await user.type(homeInput, "Draft a $15 budget and QA team");
    await user.click(screen.getByTestId("home-ask-plan-toggle"));

    const panel = await screen.findByTestId("operator-panel");
    const opInput = within(panel).getByLabelText("Ask or plan with operator");
    expect(opInput).toHaveValue("Draft a $15 budget and QA team");
    await user.click(within(panel).getByRole("button", { name: "Ask" }));

    await emitInstall("operator.completed", {
      session_id: "sess-plan",
      turn_id: "turn-1",
      company_id: COMPANY.id,
      text: "Prepared a reviewable proposal.",
      blocks: [makeSnapshotBlock(), makeMetricBlock(), makeProposalBlock("plan-1", "active")],
    });

    // All three Phase 1 block types render via shared UiBlockStream.
    expect(await within(panel).findByTestId("ui-block-stream")).toBeInTheDocument();
    expect(within(panel).getByText("Active agents")).toBeInTheDocument();
    expect(within(panel).getByText("Spend breakdown")).toBeInTheDocument();
    expect(within(panel).getByText("Set budget and create QA team")).toBeInTheDocument();

    // Uncheck operation 1 (Create team QA), leaving only index 0 selected.
    const proposalCard = within(panel).getByTestId("ui-block-plan-1");
    await user.click(within(proposalCard).getByLabelText(/Create team/));

    // First apply hits drift -> displays drift banner and asks explicit override.
    await user.click(within(proposalCard).getByRole("button", { name: "Apply 1 change" }));
    const driftBanner = await within(proposalCard).findByTestId("proposal-drift-banner");
    expect(driftBanner).toHaveTextContent("company budget was updated");

    // Explicit drift override sends force_on_drift: true and selected_op_indices: [0].
    await user.click(within(driftBanner).getByRole("button", { name: "Apply 1 change anyway" }));
    await waitFor(() => expect(proposalCard).toHaveAttribute("data-status", "resolved"));
    expect(applyCount).toBe(2);
    expect(calls.filter((c) => c.method === "ui_blocks.resolve")).toHaveLength(0);
    const applyCalls = calls.filter((c) => c.method === "operator.apply_plan");
    expect(applyCalls[0]!.params).toEqual({
      company_id: COMPANY.id,
      plan_id: "plan-1",
      selected_op_indices: [0],
    });
    expect(applyCalls[1]!.params).toEqual({
      company_id: COMPANY.id,
      plan_id: "plan-1",
      selected_op_indices: [0],
      force_on_drift: true,
    });

    // Applied receipt renders and no Apply button remains (no double application).
    expect(within(proposalCard).queryByRole("button", { name: /Apply/ })).toBeNull();
    expect(within(proposalCard).getByText(/Applied 1 change/i)).toBeInTheDocument();
  });

  it("supports up to 6 turns of refinement, Reset, and operator.promote into /chat/:id", async () => {
    const user = userEvent.setup();
    let turnNum = 0;
    const promotedChat: StandaloneChatSummary = {
      id: "chat-promoted-42",
      title: "Operator discussion",
      adapter: "pi",
      model: "openrouter/anthropic/claude-sonnet-4-5",
      effort: "medium",
      company_id: COMPANY.id,
      company_name: COMPANY.name,
      last_preview: null,
      is_running: false,
      archived_at: null,
      last_message_at: 5000,
      created_at: 5000,
      updated_at: 5000,
    };

    const { calls, emitInstall } = await renderInShell({
      entry: "/",
      routes: ROUTES,
      serverApiLevel: OPERATOR_API_LEVEL,
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [ADA] }),
        "operator.config_get": () => ENABLED_CONFIG,
        "operator.ask": () => {
          turnNum += 1;
          return { session_id: "sess-multi", turn_id: `turn-${turnNum}` };
        },
        "operator.promote": () => promotedChat,
      },
    });

    await user.click(await screen.findByTestId("home-ask-plan-toggle"));
    const panel = await screen.findByTestId("operator-panel");

    // Run all 6 ephemeral turns reusing the same session_id.
    for (let i = 1; i <= 6; i += 1) {
      const promptInput = within(panel).getByRole("textbox");
      await user.type(promptInput, `Question ${i}{Enter}`);
      await emitInstall("operator.completed", {
        session_id: "sess-multi",
        turn_id: `turn-${i}`,
        company_id: COMPANY.id,
        text: `Answer ${i}`,
        blocks: [],
      });
    }

    expect(within(panel).getByTestId("operator-turn-counter")).toHaveTextContent("6 / 6 turns");
    expect(within(panel).getByText(/Reached the 6-turn limit/)).toBeInTheDocument();
    expect(within(panel).getByRole("textbox")).toBeDisabled();

    const askCalls = calls.filter((c) => c.method === "operator.ask");
    expect(askCalls).toHaveLength(6);
    expect(askCalls[0]!.params.session_id).toBeUndefined();
    for (let i = 1; i < 6; i += 1) {
      expect(askCalls[i]!.params.session_id).toBe("sess-multi");
    }

    // Conversation summary and Continue in Chat promote into /chat/:id.
    const promoteBar = within(panel).getByTestId("operator-promote-bar");
    expect(promoteBar).toHaveTextContent("6 turns");
    expect(promoteBar).toHaveTextContent("Question 1");
    await user.click(within(promoteBar).getByRole("button", { name: "Continue in Chat" }));

    await waitFor(() => expect(screen.getByText("Promoted Chat Screen")).toBeInTheDocument());
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(calls.find((c) => c.method === "operator.promote")?.params).toEqual({
      session_id: "sess-multi",
      company_id: COMPANY.id,
    });
  });

  it("goes on in a thread with a bot from API level 76, and says why when it cannot", async () => {
    const user = userEvent.setup();
    let ready = false;
    const { calls, emitInstall, router } = await renderInShell({
      entry: "/",
      routes: [...ROUTES, { path: "/chats/:agentId/:taskId", element: <p>A thread with a bot</p> }],
      serverApiLevel: CHAT_PARITY_API_LEVEL,
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [ADA] }),
        "operator.config_get": () => ENABLED_CONFIG,
        "operator.ask": () => ({ session_id: "sess-bot", turn_id: "turn-1" }),
        "operator.promote": () => {
          if (!ready) throw new RpcFailure("conflict", "Choose or create a bot in Chats first.");
          return { chat: { task_id: "thread-7", agent_id: ADA.id, is_main: false } };
        },
      },
    });
    await user.click(await screen.findByTestId("home-ask-plan-toggle"));
    const panel = await screen.findByTestId("operator-panel");
    await user.type(within(panel).getByRole("textbox"), "What is late?{Enter}");
    await emitInstall("operator.completed", {
      session_id: "sess-bot", turn_id: "turn-1", company_id: COMPANY.id, text: "Nothing.", blocks: [],
    });
    const button = await within(panel).findByRole("button", { name: "Continue in Chats" });
    await user.click(button);
    expect(await within(panel).findByText("Choose or create a bot in Chats first.")).toBeInTheDocument();
    ready = true;
    await user.click(button);
    await screen.findByText("A thread with a bot");
    expect(router.state.location.pathname).toBe(`/chats/${ADA.id}/thread-7`);
    expect(calls.filter((c) => c.method === "operator.promote").at(-1)?.params).toEqual({
      session_id: "sess-bot", company_id: COMPANY.id, with_bot: true,
    });
  });

  it("handles operator.ask failure, Reset, and preserves Home task creation", async () => {
    const user = userEvent.setup();
    const { calls } = await renderInShell({
      entry: "/",
      routes: ROUTES,
      serverApiLevel: OPERATOR_API_LEVEL,
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [ADA] }),
        "operator.config_get": () => ENABLED_CONFIG,
        "operator.ask": () => {
          throw new RpcFailure("conflict", "Hourly operator limit reached.");
        },
        "tasks.create": (params) => ({
          task: {
            id: "task-99",
            company_id: COMPANY.id,
            number: 99,
            title: String(params.title),
            description: "",
            status: "todo",
            priority: "medium",
            kind: "work",
            assignee_agent_id: ADA.id,
            assignee_team_id: null,
            asked_agent_id: null,
            project_id: null,
            parent_task_id: null,
            routine_id: null,
            routine_slot_at: null,
            created_at: 1,
            updated_at: 1,
          },
        }),
      },
    });

    // Home quick-task dock still creates tasks directly as before.
    const taskInput = await screen.findByLabelText("New task");
    await user.type(taskInput, "Ship phase 2{Enter}");
    expect(await screen.findByText(/Task #99 given to Ada/)).toBeInTheDocument();
    expect(calls.filter((c) => c.method === "tasks.create")).toHaveLength(1);

    // Operator failure renders alert cleanly and Reset clears it.
    await user.click(screen.getByTestId("home-ask-plan-toggle"));
    const panel = await screen.findByTestId("operator-panel");
    await user.type(within(panel).getByRole("textbox"), "Check spend{Enter}");
    expect(await within(panel).findByRole("alert")).toHaveTextContent(
      "Hourly operator limit reached.",
    );
    await user.click(within(panel).getByRole("button", { name: "Reset" }));
    expect(within(panel).queryByRole("alert")).toBeNull();
    expect(within(panel).getByTestId("operator-turn-counter")).toHaveTextContent("0 / 6 turns");
  });

  it("expires active plans and resets turn count on disconnect, then starts a clean fresh session on reconnect", async () => {
    const user = userEvent.setup();
    let askNum = 0;
    const { sockets, calls, emitInstall } = await renderInShell({
      entry: "/",
      routes: ROUTES,
      serverApiLevel: OPERATOR_API_LEVEL,
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [ADA] }),
        "operator.config_get": () => ENABLED_CONFIG,
        "operator.ask": () => {
          askNum += 1;
          return {
            session_id: askNum === 1 ? "sess-old" : "sess-fresh",
            turn_id: `turn-${askNum}`,
          };
        },
      },
    });

    await user.click(await screen.findByTestId("home-ask-plan-toggle"));
    const panel = await screen.findByTestId("operator-panel");
    await user.type(within(panel).getByRole("textbox"), "Draft a plan{Enter}");
    await emitInstall("operator.completed", {
      session_id: "sess-old",
      turn_id: "turn-1",
      company_id: COMPANY.id,
      text: "Old answer before disconnect.",
      blocks: [makeProposalBlock("plan-old", "active")],
    });
    expect(within(panel).getByTestId("ui-block-plan-old")).toHaveAttribute("data-status", "active");
    expect(within(panel).getByTestId("operator-turn-counter")).toHaveTextContent("1 / 6 turns");

    // Dropping the WebSocket expires the old session, its unapplied plan, and resets turn count.
    await act(async () => {
      sockets[0]!.triggerClose({ code: 1006, reason: "network" });
    });

    expect(await within(panel).findByTestId("operator-session-expired")).toHaveTextContent(
      /previous operator session and any unapplied plans expired/i,
    );
    expect(within(panel).getByTestId("ui-block-plan-old")).toHaveAttribute("data-status", "expired");
    expect(within(panel).getByTestId("operator-turn-counter")).toHaveTextContent("0 / 6 turns");
    expect(within(panel).queryByTestId("operator-promote-bar")).toBeNull();

    // Simulate reconnect on a new socket and ask a fresh question -> omits stale session_id and clears old transcript.
    await act(async () => {
      await new Promise((r) => setTimeout(r, 700));
    });
    const reconnectedSocket = sockets[sockets.length - 1];
    if (reconnectedSocket && reconnectedSocket !== sockets[0]) {
      await act(async () => {
        reconnectedSocket.triggerOpen();
      });
      await waitFor(() => expect(within(panel).getByRole("textbox")).not.toBeDisabled());
      await user.type(within(panel).getByRole("textbox"), "Fresh question after reconnect{Enter}");
      const askCalls = calls.filter((c) => c.method === "operator.ask");
      expect(askCalls).toHaveLength(2);
      expect(askCalls[1]!.params.session_id).toBeUndefined();
      expect(within(panel).queryByText("Old answer before disconnect.")).toBeNull();
    }
  });

  it("supports Stop while operator.ask is still pending and prevents asking while promote is in flight", async () => {
    const user = userEvent.setup();
    const pendingAsks: Array<{ id: string }> = [];
    const pendingPromotes: Array<{ id: string }> = [];
    const { sockets, calls, emitInstall } = await renderInShell({
      entry: "/",
      routes: ROUTES,
      serverApiLevel: OPERATOR_API_LEVEL,
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [ADA] }),
        "operator.config_get": () => ENABLED_CONFIG,
        "operator.ask": () => NEVER_ANSWERED,
        "operator.cancel": () => ({}),
        "operator.promote": () => NEVER_ANSWERED,
      },
    });

    const ws = sockets[0]!;
    const orig = ws.onSend;
    ws.onSend = (frame, socket) => {
      if (frame.method === "operator.ask") {
        pendingAsks.push({ id: frame.id });
        calls.push({ method: frame.method, params: (frame.params ?? {}) as Record<string, unknown> });
        return;
      }
      if (frame.method === "operator.promote") {
        pendingPromotes.push({ id: frame.id });
        calls.push({ method: frame.method, params: (frame.params ?? {}) as Record<string, unknown> });
        return;
      }
      orig?.(frame, socket);
    };

    await user.click(await screen.findByTestId("home-ask-plan-toggle"));
    const panel = await screen.findByTestId("operator-panel");
    await user.type(within(panel).getByRole("textbox"), "Slow turn{Enter}");
    expect(pendingAsks).toHaveLength(1);

    // Click Stop BEFORE operator.ask even resolves.
    await user.click(within(panel).getByRole("button", { name: "Stop" }));
    await act(async () => {
      ws.replyOk(pendingAsks[0]!.id, { session_id: "sess-p", turn_id: "turn-p1" });
      await Promise.resolve();
    });
    await waitFor(() =>
      expect(calls.filter((c) => c.method === "operator.cancel")).toHaveLength(1),
    );
    await emitInstall("operator.failed", {
      session_id: "sess-p",
      turn_id: "turn-p1",
      company_id: COMPANY.id,
      message: "Cancelled.",
    });
    // Cancelled turn counts toward the 6-turn limit.
    expect(within(panel).getByTestId("operator-turn-counter")).toHaveTextContent("1 / 6 turns");

    // Second turn succeeds -> start promote and confirm ask is disabled while promoting.
    await user.type(within(panel).getByRole("textbox"), "Follow up{Enter}");
    await act(async () => {
      ws.replyOk(pendingAsks[1]!.id, { session_id: "sess-p", turn_id: "turn-p2" });
      await Promise.resolve();
    });
    await emitInstall("operator.completed", {
      session_id: "sess-p",
      turn_id: "turn-p2",
      company_id: COMPANY.id,
      text: "Done.",
      blocks: [],
    });

    await user.click(within(panel).getByRole("button", { name: "Continue in Chat" }));
    expect(pendingPromotes).toHaveLength(1);
    expect(within(panel).getByRole("textbox")).toBeDisabled();
  });

  it("retains uncertain-apply warning on real FakeWebSocket loss (rejectPendingOnLoss before React effect) and reconnect without expiring or auto-replaying", async () => {
    const user = userEvent.setup();
    const { sockets, calls, emitInstall } = await renderInShell({
      entry: "/",
      routes: ROUTES,
      serverApiLevel: OPERATOR_API_LEVEL,
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [ADA] }),
        "operator.config_get": () => ENABLED_CONFIG,
        "operator.ask": () => ({ session_id: "sess-unc", turn_id: "turn-unc-1" }),
        "operator.apply_plan": () => NEVER_ANSWERED,
      },
    });

    await user.click(await screen.findByTestId("home-ask-plan-toggle"));
    const panel = await screen.findByTestId("operator-panel");
    await user.type(within(panel).getByRole("textbox"), "Draft budget{Enter}");
    await emitInstall("operator.completed", {
      session_id: "sess-unc",
      turn_id: "turn-unc-1",
      company_id: COMPANY.id,
      text: "Ready.",
      blocks: [makeProposalBlock("plan-unc", "active")],
    });

    const card = within(panel).getByTestId("ui-block-plan-unc");
    await user.click(within(card).getByRole("button", { name: "Apply 2 changes" }));
    expect(calls.filter((c) => c.method === "operator.apply_plan")).toHaveLength(1);

    // Real FakeWebSocket close triggers ws.ts rejectPendingOnLoss BEFORE React's disconnect effect.
    await act(async () => {
      sockets[0]!.triggerClose({ code: 1006, reason: "dropped" });
      await Promise.resolve();
      await Promise.resolve();
    });

    const warning = await within(card).findByTestId("proposal-uncertain-outcome");
    expect(warning).toHaveTextContent(/changes may have been saved/i);
    expect(card).toHaveAttribute("data-status", "uncertain");
    expect(within(card).queryByText("Proposal expired")).toBeNull();
    expect(within(card).queryByRole("button", { name: /Apply/ })).toBeNull();
    for (const cb of within(card).getAllByRole("checkbox")) {
      expect(cb).toBeDisabled();
    }

    // Reconnect after socket loss: warning remains visible, card remains disabled, zero auto-replay.
    await act(async () => {
      await new Promise((r) => setTimeout(r, 700));
    });
    const nextWs = sockets[sockets.length - 1];
    if (nextWs && nextWs !== sockets[0]) {
      await act(async () => {
        nextWs.triggerOpen();
      });
    }
    expect(within(card).getByTestId("proposal-uncertain-outcome")).toBeInTheDocument();
    expect(within(card).queryByRole("button", { name: /Apply/ })).toBeNull();
    expect(calls.filter((c) => c.method === "operator.apply_plan")).toHaveLength(1);
  });

  it("marks a proposal visibly uncertain and disabled when apply rejects with a timeout or socket-loss ApiError before any disconnect effect", async () => {
    const user = userEvent.setup();
    const { calls, emitInstall } = await renderInShell({
      entry: "/",
      routes: ROUTES,
      serverApiLevel: OPERATOR_API_LEVEL,
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [ADA] }),
        "operator.config_get": () => ENABLED_CONFIG,
        "operator.ask": () => ({ session_id: "sess-to", turn_id: "turn-to-1" }),
        "operator.apply_plan": () => {
          throw new RpcFailure(
            "internal",
            "Request operator.apply_plan timed out. Your change may have been saved — check the latest state before retrying.",
          );
        },
      },
    });

    await user.click(await screen.findByTestId("home-ask-plan-toggle"));
    const panel = await screen.findByTestId("operator-panel");
    await user.type(within(panel).getByRole("textbox"), "Draft budget{Enter}");
    await emitInstall("operator.completed", {
      session_id: "sess-to",
      turn_id: "turn-to-1",
      company_id: COMPANY.id,
      text: "Ready.",
      blocks: [makeProposalBlock("plan-to", "active")],
    });

    const card = within(panel).getByTestId("ui-block-plan-to");
    await user.click(within(card).getByRole("button", { name: "Apply 2 changes" }));

    const warning = await within(card).findByTestId("proposal-uncertain-outcome");
    expect(warning).toHaveTextContent(/changes may have been saved/i);
    expect(card).toHaveAttribute("data-status", "uncertain");
    expect(within(card).queryByRole("button", { name: /Apply/ })).toBeNull();
    for (const cb of within(card).getAllByRole("checkbox")) {
      expect(cb).toBeDisabled();
    }
    expect(calls.filter((c) => c.method === "operator.apply_plan")).toHaveLength(1);
  });

  it("retains selected op indices, drift banner, and pending apply state across Search/back and close/reopen, clearing on reset", async () => {
    const user = userEvent.setup();
    let applyCount = 0;
    const pendingApplies: string[] = [];

    const { sockets, calls, emitInstall } = await renderInShell({
      entry: "/",
      routes: ROUTES,
      serverApiLevel: OPERATOR_API_LEVEL,
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [ADA] }),
        "operator.config_get": () => ENABLED_CONFIG,
        "operator.ask": () => ({ session_id: "sess-persist", turn_id: "turn-p1" }),
        "operator.apply_plan": (params) => {
          applyCount += 1;
          if (!params.force_on_drift) {
            return {
              block: makeProposalBlock("plan-persist", "active"),
              drifted: true,
              drift: { entries: [{ entity: "company budget", missing: false }] },
            };
          }
          return NEVER_ANSWERED;
        },
      },
    });

    const ws = sockets[0]!;
    const orig = ws.onSend;
    ws.onSend = (frame, socket) => {
      const params = (frame.params ?? {}) as Record<string, unknown>;
      if (frame.method === "operator.apply_plan" && params.force_on_drift) {
        pendingApplies.push(frame.id);
        calls.push({ method: frame.method, params });
        return;
      }
      orig?.(frame, socket);
    };

    await user.click(await screen.findByTestId("home-ask-plan-toggle"));
    const panel = await screen.findByTestId("operator-panel");
    await user.type(within(panel).getByRole("textbox"), "Draft plan{Enter}");
    await emitInstall("operator.completed", {
      session_id: "sess-persist",
      turn_id: "turn-p1",
      company_id: COMPANY.id,
      text: "Ready.",
      blocks: [makeProposalBlock("plan-persist", "active")],
    });

    // Deselect operation 1 and hit drift.
    const card1 = within(panel).getByTestId("ui-block-plan-persist");
    await user.click(within(card1).getByLabelText(/Create team/));
    await user.click(within(card1).getByRole("button", { name: "Apply 1 change" }));
    expect(await within(card1).findByTestId("proposal-drift-banner")).toBeInTheDocument();

    // Switch to Search and back to Ask / Plan -> selection and drift banner persist.
    await user.click(within(panel).getByRole("button", { name: "Search" }));
    await user.click(await screen.findByTestId("command-bar-ask-plan"));
    const card2 = await screen.findByTestId("ui-block-plan-persist");
    expect(within(card2).getByLabelText(/Create team/)).not.toBeChecked();
    expect(within(card2).getByTestId("proposal-drift-banner")).toBeInTheDocument();

    // Close the Sheet with Escape and reopen via Ctrl+K -> Ask / Plan -> still persisted.
    fireEvent.keyDown(card2, { key: "Escape" });
    expect(screen.queryByRole("dialog")).toBeNull();
    fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    await user.click(await screen.findByTestId("command-bar-ask-plan"));
    const card3 = await screen.findByTestId("ui-block-plan-persist");
    expect(within(card3).getByLabelText(/Create team/)).not.toBeChecked();
    expect(within(card3).getByTestId("proposal-drift-banner")).toBeInTheDocument();

    // Start pending apply_plan -> switch Search and back -> still Applying… and blocks second apply.
    await user.click(within(card3).getByRole("button", { name: "Apply 1 change anyway" }));
    expect(pendingApplies).toHaveLength(1);
    await user.click(screen.getByRole("button", { name: "Search" }));
    await user.click(await screen.findByTestId("command-bar-ask-plan"));
    const card4 = await screen.findByTestId("ui-block-plan-persist");
    expect(within(card4).getByRole("button", { name: "Applying…" })).toBeDisabled();
    expect(pendingApplies).toHaveLength(1);
    expect(applyCount).toBe(1);

    // Reset clears plan state cleanly.
    await user.click(screen.getByRole("button", { name: "Reset" }));
    expect(screen.queryByTestId("ui-block-plan-persist")).toBeNull();
  });

  it("handles server conflict 'Operator session or plan unavailable.' without socket reconnect and allows a fresh explicit question without manual Reset", async () => {
    const user = userEvent.setup();
    let askNum = 0;
    const { calls, emitInstall } = await renderInShell({
      entry: "/",
      routes: ROUTES,
      serverApiLevel: OPERATOR_API_LEVEL,
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [ADA] }),
        "operator.config_get": () => ENABLED_CONFIG,
        "operator.ask": (params) => {
          askNum += 1;
          if (askNum === 1) return { session_id: "sess-idle", turn_id: "turn-1" };
          if (askNum === 2 && params.session_id === "sess-idle") {
            throw new RpcFailure("conflict", "Operator session or plan unavailable.");
          }
          return { session_id: "sess-new", turn_id: "turn-fresh-1" };
        },
      },
    });

    await user.click(await screen.findByTestId("home-ask-plan-toggle"));
    const panel = await screen.findByTestId("operator-panel");
    await user.type(within(panel).getByRole("textbox"), "Initial plan{Enter}");
    await emitInstall("operator.completed", {
      session_id: "sess-idle",
      turn_id: "turn-1",
      company_id: COMPANY.id,
      text: "Prepared plan.",
      blocks: [makeProposalBlock("plan-idle", "active")],
    });
    expect(within(panel).getByTestId("ui-block-plan-idle")).toHaveAttribute("data-status", "active");

    // Follow-up hits idle/config-change conflict WITHOUT any socket disconnect.
    await user.type(within(panel).getByRole("textbox"), "Refine budget{Enter}");
    expect(await within(panel).findByTestId("operator-session-expired")).toHaveTextContent(
      /session expired or was reset/i,
    );
    expect(within(panel).getByTestId("ui-block-plan-idle")).toHaveAttribute("data-status", "expired");
    expect(within(panel).getByTestId("operator-turn-counter")).toHaveTextContent("0 / 6 turns");
    // No auto-retry occurred.
    expect(calls.filter((c) => c.method === "operator.ask")).toHaveLength(2);

    // User immediately submits a fresh explicit question without clicking Reset -> omits stale session_id.
    await user.type(within(panel).getByRole("textbox"), "Start fresh question{Enter}");
    const askCalls = calls.filter((c) => c.method === "operator.ask");
    expect(askCalls).toHaveLength(3);
    expect(askCalls[2]!.params.session_id).toBeUndefined();
    expect(within(panel).queryByTestId("ui-block-plan-idle")).toBeNull();
  });

  it("keeps Stop pinned outside the scrollable transcript, respects manual scroll-up, and announces completion accessibly", async () => {
    const user = userEvent.setup();
    const scrollIntoViewMock = vi.fn();
    Element.prototype.scrollIntoView = scrollIntoViewMock;

    const { emitInstall } = await renderInShell({
      entry: "/",
      routes: ROUTES,
      serverApiLevel: OPERATOR_API_LEVEL,
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [ADA] }),
        "operator.config_get": () => ENABLED_CONFIG,
        "operator.ask": () => ({ session_id: "sess-scroll", turn_id: "turn-s1" }),
      },
    });

    await user.click(await screen.findByTestId("home-ask-plan-toggle"));
    const panel = await screen.findByTestId("operator-panel");
    await user.type(within(panel).getByRole("textbox"), "Long inspection{Enter}");

    // Stop lives in pinned stream bar OUTSIDE the scrollable operator-transcript container.
    const transcript = within(panel).getByTestId("operator-transcript");
    const streamBar = within(panel).getByTestId("operator-stream-bar");
    expect(transcript.contains(streamBar)).toBe(false);
    expect(within(streamBar).getByRole("button", { name: "Stop" })).toBeVisible();

    // Simulate user manually scrolling up during a long stream -> subsequent delta does NOT yank scroll.
    Object.defineProperty(transcript, "scrollHeight", { value: 1200, configurable: true });
    Object.defineProperty(transcript, "clientHeight", { value: 300, configurable: true });
    Object.defineProperty(transcript, "scrollTop", { value: 100, writable: true, configurable: true });
    fireEvent.scroll(transcript);
    scrollIntoViewMock.mockClear();

    await emitInstall("operator.delta", {
      session_id: "sess-scroll",
      turn_id: "turn-s1",
      company_id: COMPANY.id,
      text: "More streamed lines…\n",
    });
    expect(scrollIntoViewMock).not.toHaveBeenCalled();

    // Completing the turn announces completion via polite screen-reader live region.
    await emitInstall("operator.completed", {
      session_id: "sess-scroll",
      turn_id: "turn-s1",
      company_id: COMPANY.id,
      text: "Complete.",
      blocks: [makeSnapshotBlock("snap-live")],
    });
    expect(within(panel).getByTestId("operator-live-announcement")).toHaveTextContent(
      "Operator response complete with 1 card.",
    );
  });

  it("preserves uncertain Apply warning and disabled controls if a follow-up hits 'Operator session or plan unavailable.' after an Apply timeout", async () => {
    const user = userEvent.setup();
    let askNum = 0;
    const { calls, emitInstall } = await renderInShell({
      entry: "/",
      routes: ROUTES,
      serverApiLevel: OPERATOR_API_LEVEL,
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [ADA] }),
        "operator.config_get": () => ENABLED_CONFIG,
        "operator.ask": (params) => {
          askNum += 1;
          if (askNum === 1) return { session_id: "sess-to-exp", turn_id: "turn-1" };
          if (params.session_id === "sess-to-exp") {
            throw new RpcFailure("conflict", "Operator session or plan unavailable.");
          }
          return { session_id: "sess-after", turn_id: "turn-2" };
        },
        "operator.apply_plan": () => {
          throw new RpcFailure(
            "internal",
            "Request operator.apply_plan timed out. Your change may have been saved — check the latest state before retrying.",
          );
        },
      },
    });

    await user.click(await screen.findByTestId("home-ask-plan-toggle"));
    const panel = await screen.findByTestId("operator-panel");
    await user.type(within(panel).getByRole("textbox"), "Draft budget{Enter}");
    await emitInstall("operator.completed", {
      session_id: "sess-to-exp",
      turn_id: "turn-1",
      company_id: COMPANY.id,
      text: "Ready.",
      blocks: [makeProposalBlock("plan-to-exp", "active")],
    });

    // 1. Apply times out -> card becomes visibly uncertain and disabled.
    const card = within(panel).getByTestId("ui-block-plan-to-exp");
    await user.click(within(card).getByRole("button", { name: "Apply 2 changes" }));
    expect(await within(card).findByTestId("proposal-uncertain-outcome")).toBeInTheDocument();
    expect(calls.filter((c) => c.method === "operator.apply_plan")).toHaveLength(1);

    // 2. Follow-up triggers session-unavailable conflict -> expireSession runs -> uncertain warning MUST persist.
    await user.type(within(panel).getByRole("textbox"), "Check status{Enter}");
    expect(await within(panel).findByTestId("operator-session-expired")).toBeInTheDocument();
    expect(within(card).getByTestId("proposal-uncertain-outcome")).toBeInTheDocument();
    expect(card).toHaveAttribute("data-status", "uncertain");
    expect(within(card).queryByText("Proposal expired")).toBeNull();
    expect(within(card).queryByRole("button", { name: /Apply/ })).toBeNull();
    for (const cb of within(card).getAllByRole("checkbox")) {
      expect(cb).toBeDisabled();
    }
    expect(calls.filter((c) => c.method === "operator.apply_plan")).toHaveLength(1);
  });

  it("blocks Enter inference while tasks, agents, or companies are delayed and on immediate company switch, while explicit Ask / Plan still works", async () => {
    const user = userEvent.setup();
    const secondCompany: Company = { id: "comp-2", name: "Beta Labs", created_at: 2, updated_at: 2 };
    const { calls } = await renderInShell({
      entry: "/",
      routes: ROUTES,
      serverApiLevel: OPERATOR_API_LEVEL,
      companies: [COMPANY, secondCompany],
      handlers: {
        "companies.list": () => ({ companies: [COMPANY, secondCompany] }),
        "agents.list": (params) =>
          params.company_id === "comp-2" ? NEVER_ANSWERED : { agents: [ADA] },
        "tasks.list": (params) =>
          params.company_id === "comp-2" ? NEVER_ANSWERED : { tasks: [] },
        "routines.list": () => ({ routines: [] }),
        "connectors.list": () => ({ connectors: [] }),
        "memory.list": () => ({ pages: [] }),
        "memory.search": () => ({ hits: [] }),
        "operator.config_get": () => ENABLED_CONFIG,
        "operator.ask": () => ({ session_id: "sess-sw", turn_id: "turn-sw-1" }),
      },
    });

    // Switch to Beta Labs where tasks.list & agents.list are delayed (pending).
    fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    const dialog1 = await screen.findByRole("dialog", { name: "Search workspace" });
    await user.type(within(dialog1).getByRole("searchbox"), "Beta Labs{Enter}");
    expect(window.localStorage.getItem("zerohead.active_company_id")).toBe("comp-2");

    // Immediately open Ctrl+K in Beta Labs and type a question matching a potential pending task title.
    fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    const dialog2 = await screen.findByRole("dialog", { name: "Search workspace" });
    const input2 = within(dialog2).getByRole("searchbox");
    await user.type(input2, "Why is billing blocked?");
    expect(within(dialog2).queryByTestId("operator-enter-hint")).toBeNull();
    expect(within(dialog2).getByTestId("workspace-local-empty")).toHaveTextContent(
      "Searching workspace…",
    );
    await user.keyboard("{Enter}");
    expect(screen.queryByTestId("operator-panel")).toBeNull();
    expect(calls.filter((c) => c.method === "operator.ask")).toHaveLength(0);

    // Explicit Ask / Plan button still works even while local lists are loading.
    await user.click(within(dialog2).getByTestId("command-bar-ask-plan"));
    expect(await screen.findByTestId("operator-panel")).toBeInTheDocument();
    await waitFor(() =>
      expect(calls.filter((c) => c.method === "operator.ask")).toHaveLength(1),
    );
  });

  it("withdraws unsent queued operator.ask under Connect backpressure (maxInFlight: 1) on Stop, Reset, and disconnect without leaking inference on either socket", async () => {
    async function mountBackpressureHarness() {
      window.localStorage.setItem("zerohead.device_token", "tok-bp");
      window.localStorage.setItem("zerohead.active_company_id", COMPANY.id);
      const sockets: FakeWebSocket[] = [];
      const sentOnSocket: Array<Array<{ id: string; method: string; params?: unknown }>> = [];
      const heldCapacity: Array<{ socket: FakeWebSocket; id: string }> = [];
      let blockNextNonAuth = false;

      const RELAY_DEVICE = "connect-device-1";
      const client = new ZeroheadClient({
        url: "https://connect.test",
        relay: { deviceId: RELAY_DEVICE, maxInFlight: 1 },
        baseReconnectMs: 20,
        maxReconnectMs: 50,
        jitterRatio: 0,
        createSocket: () => {
          const ws = new FakeWebSocket();
          const idx = sockets.length;
          sockets.push(ws);
          sentOnSocket.push([]);
          ws.onSend = (frame, socket) => {
            sentOnSocket[idx]!.push({
              id: frame.id,
              method: frame.method,
              params: frame.params,
            });
            if (frame.method === "connect.status") {
              socket.replyOk(frame.id, {
                status: { linked: true, relay: "online", devices: [] },
                server: { version: "0.1.0", api_level: OPERATOR_API_LEVEL, min_app_level: 1 },
              });
              return;
            }
            if (frame.method === "devices.list") {
              socket.replyOk(frame.id, {
                devices: [{ ...SAMPLE_DEVICE, connect_device_id: RELAY_DEVICE }],
              });
              return;
            }
            if (frame.method === "operator.config_get") {
              socket.replyOk(frame.id, ENABLED_CONFIG);
              return;
            }
            if (blockNextNonAuth && frame.method === "companies.list") {
              heldCapacity.push({ socket, id: frame.id });
              return;
            }
            if (frame.method === "companies.list") {
              socket.replyOk(frame.id, { companies: [COMPANY] });
              return;
            }
            socket.replyOk(frame.id, {});
          };
          return ws;
        },
      });

      const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
      const view = render(
        <QueryClientProvider client={queryClient}>
          <ApiProvider client={client} hosted>
            <MemoryRouter initialEntries={["/"]}>
              <Routes>
                <Route
                  path="*"
                  element={
                    <WorkspaceBar
                      companyId={COMPANY.id}
                      companyName={COMPANY.name}
                      navigation={[]}
                      agents={[ADA]}
                      tasks={[]}
                    />
                  }
                />
              </Routes>
            </MemoryRouter>
          </ApiProvider>
        </QueryClientProvider>,
      );

      await act(async () => {
        sockets[sockets.length - 1]!.triggerOpen();
        await Promise.resolve();
        await Promise.resolve();
      });

      const holdCapacity = () => {
        blockNextNonAuth = true;
        void client.rpc("companies.list").catch(() => {});
        expect(heldCapacity.length).toBeGreaterThanOrEqual(1);
      };
      const releaseCapacity = async () => {
        blockNextNonAuth = false;
        await act(async () => {
          for (const h of heldCapacity.splice(0)) {
            h.socket.replyOk(h.id, { companies: [COMPANY] });
          }
          await Promise.resolve();
          await Promise.resolve();
        });
      };

      return { view, client, sockets, sentOnSocket, holdCapacity, releaseCapacity };
    }

    const user = userEvent.setup();

    // Case A: Stop withdraws queued operator.ask before capacity frees -> zero asks sent, clean Stopped UI.
    {
      const h = await mountBackpressureHarness();
      fireEvent.keyDown(window, { key: "k", ctrlKey: true });
      await user.click(await screen.findByTestId("command-bar-ask-plan"));
      const panel = await screen.findByTestId("operator-panel");
      h.holdCapacity();

      await user.type(within(panel).getByRole("textbox"), "Queued question stop{Enter}");
      expect(within(panel).getByTestId("operator-turn-streaming")).toBeInTheDocument();
      await user.click(within(panel).getByRole("button", { name: "Stop" }));
      await h.releaseCapacity();

      expect(await within(panel).findByText("Stopped.")).toBeInTheDocument();
      expect(within(panel).getByTestId("operator-turn-counter")).toHaveTextContent("0 / 6 turns");
      expect(within(panel).getByRole("textbox")).not.toBeDisabled();
      expect(
        h.sentOnSocket.flat().filter((f) => f.method === "operator.ask"),
      ).toHaveLength(0);
      h.view.unmount();
    }

    // Case B: Reset withdraws queued operator.ask before capacity frees -> zero asks sent, clean reset UI.
    {
      const h = await mountBackpressureHarness();
      fireEvent.keyDown(window, { key: "k", ctrlKey: true });
      await user.click(await screen.findByTestId("command-bar-ask-plan"));
      const panel = await screen.findByTestId("operator-panel");
      h.holdCapacity();

      await user.type(within(panel).getByRole("textbox"), "Queued question reset{Enter}");
      expect(within(panel).getByTestId("operator-turn-streaming")).toBeInTheDocument();
      await user.click(within(panel).getByRole("button", { name: "Reset" }));
      await h.releaseCapacity();

      expect(within(panel).queryByTestId("operator-turn-streaming")).toBeNull();
      expect(within(panel).getByTestId("operator-turn-counter")).toHaveTextContent("0 / 6 turns");
      expect(within(panel).getByRole("textbox")).not.toBeDisabled();
      expect(
        h.sentOnSocket.flat().filter((f) => f.method === "operator.ask"),
      ).toHaveLength(0);
      h.view.unmount();
    }

    // Case C: Disconnect while operator.ask is queued -> reconnect on socket #2 -> zero asks sent on EITHER socket.
    {
      const h = await mountBackpressureHarness();
      fireEvent.keyDown(window, { key: "k", ctrlKey: true });
      await user.click(await screen.findByTestId("command-bar-ask-plan"));
      const panel = await screen.findByTestId("operator-panel");
      h.holdCapacity();

      await user.type(within(panel).getByRole("textbox"), "Queued question disconnect{Enter}");
      expect(within(panel).getByTestId("operator-turn-streaming")).toBeInTheDocument();

      await act(async () => {
        h.sockets[0]!.triggerClose({ code: 1006, reason: "network" });
        await new Promise((r) => setTimeout(r, 80));
      });
      expect(h.sockets.length).toBeGreaterThanOrEqual(2);
      await act(async () => {
        h.sockets[1]!.triggerOpen();
        await Promise.resolve();
        await Promise.resolve();
      });

      expect(within(panel).getByRole("alert")).toHaveTextContent(
        /Connection lost before request was sent\. Your request was not sent\./,
      );
      expect(within(panel).getByTestId("operator-turn-counter")).toHaveTextContent("0 / 6 turns");
      expect(within(panel).getByRole("textbox")).not.toBeDisabled();
      expect(
        h.sentOnSocket[0]!.filter((f) => f.method === "operator.ask"),
      ).toHaveLength(0);
      expect(
        h.sentOnSocket[1]!.filter((f) => f.method === "operator.ask"),
      ).toHaveLength(0);
      h.view.unmount();
    }
  });

  it("blocks implicit Enter during cached company switch background refetch even after recall settles, then navigates to the newly fetched local task title", async () => {
    const user = userEvent.setup();
    const secondCompany: Company = { id: "comp-2", name: "Beta Labs", created_at: 2, updated_at: 2 };
    const existingTask: Task = {
      id: "task-1",
      number: 1,
      title: "Fix deploy script",
      description: "",
      status: "todo",
      priority: "medium",
      assignee_agent_id: ADA.id,
      parent_task_id: null,
      project_id: null,
      kind: "work",
      created_by: "user",
      checkout_run_id: null,
      status_version: 1,
      blocked_by: [],
      created_at: 1,
      updated_at: 1,
    };
    const delayedBillingTask: Task = {
      ...existingTask,
      id: "task-billing",
      number: 42,
      title: "Why is billing blocked?",
    };
    let comp1TasksCalls = 0;
    let delayedTasksFrameId: string | null = null;

    const { calls, router, sockets } = await renderInShell({
      entry: "/",
      routes: ROUTES,
      serverApiLevel: OPERATOR_API_LEVEL,
      companies: [COMPANY, secondCompany],
      handlers: {
        "companies.list": () => ({ companies: [COMPANY, secondCompany] }),
        "agents.list": () => ({ agents: [ADA] }),
        "tasks.list": (params) => {
          if (params.company_id === COMPANY.id) {
            comp1TasksCalls += 1;
            return { tasks: [existingTask] };
          }
          return { tasks: [] };
        },
        "routines.list": () => ({ routines: [] }),
        "connectors.list": () => ({ connectors: [] }),
        "memory.list": () => ({ pages: [] }),
        "memory.search": () => ({ hits: [] }),
        "operator.config_get": () => ENABLED_CONFIG,
        "operator.ask": () => ({ session_id: "sess-refetch", turn_id: "turn-refetch-1" }),
      },
    });

    // Wait for initial Company A cache to populate.
    await waitFor(() => expect(comp1TasksCalls).toBe(1));

    // Intercept the next Company A tasks.list refetch so it stays in flight while cached data exists.
    const ws = sockets[0]!;
    const origOnSend = ws.onSend;
    ws.onSend = (frame, socket) => {
      const params = (frame.params ?? {}) as Record<string, unknown>;
      if (frame.method === "tasks.list" && params.company_id === COMPANY.id) {
        calls.push({ method: frame.method, params });
        delayedTasksFrameId = frame.id;
        return;
      }
      origOnSend?.(frame, socket);
    };

    // Switch A -> B.
    fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    const dialogA = await screen.findByRole("dialog", { name: "Search workspace" });
    await user.type(within(dialogA).getByRole("searchbox"), "Beta Labs{Enter}");
    expect(window.localStorage.getItem("zerohead.active_company_id")).toBe("comp-2");

    // Switch B -> cached A; ApiProvider invalidates Company A queries so tasks.list refetches
    // with cached existingTask still present (isPending === false, isFetching === true).
    fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    const dialogB = await screen.findByRole("dialog", { name: "Search workspace" });
    await user.type(within(dialogB).getByRole("searchbox"), `${COMPANY.name}{Enter}`);
    expect(window.localStorage.getItem("zerohead.active_company_id")).toBe(COMPANY.id);
    await waitFor(() => expect(delayedTasksFrameId).not.toBeNull());

    // Open Ctrl+K on cached A and type a question matching a newly-created task title.
    fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    const dialogA2 = await screen.findByRole("dialog", { name: "Search workspace" });
    const input = within(dialogA2).getByRole("searchbox");
    await user.type(input, "Why is billing blocked?");

    // Wait for debounced recall (notes + people) to actually fire and settle with zero hits
    // while tasks.list background refetch is STILL pending.
    await waitFor(() =>
      expect(
        calls.filter(
          (c) =>
            c.method === "memory.search" &&
            c.params.company_id === COMPANY.id &&
            c.params.query === "Why is billing blocked?",
        ).length,
      ).toBeGreaterThanOrEqual(2),
    );
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(within(dialogA2).queryByTestId("operator-enter-hint")).toBeNull();
    expect(within(dialogA2).getByTestId("workspace-local-empty")).toHaveTextContent(
      "Searching workspace…",
    );

    // Pressing Enter while the background refetch is in flight must NOT call operator.ask.
    await user.keyboard("{Enter}");
    expect(screen.queryByTestId("operator-panel")).toBeNull();
    expect(calls.filter((c) => c.method === "operator.ask")).toHaveLength(0);

    // Resolve the delayed refetch with the new task; no deferred automatic inference fires,
    // and Enter now navigates straight to the matching local task.
    await act(async () => {
      ws.replyOk(delayedTasksFrameId!, { tasks: [existingTask, delayedBillingTask] });
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(
      await within(dialogA2).findByRole("link", { name: /#42 Why is billing blocked\?/ }),
    ).toBeInTheDocument();
    expect(calls.filter((c) => c.method === "operator.ask")).toHaveLength(0);

    await user.keyboard("{Enter}");
    await waitFor(() => expect(router.state.location.pathname).toBe("/tasks/task-billing"));
    expect(calls.filter((c) => c.method === "operator.ask")).toHaveLength(0);
  });

  it("blocks implicit Enter when a local searchable source fails while keeping local navigation and explicit Ask / Plan available", async () => {
    const user = userEvent.setup();
    const { calls, router } = await renderInShell({
      entry: "/",
      routes: ROUTES,
      serverApiLevel: OPERATOR_API_LEVEL,
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [ADA] }),
        "tasks.list": () => ({ tasks: [] }),
        "routines.list": () => {
          throw new RpcFailure("internal", "Routines unavailable");
        },
        "connectors.list": () => ({ connectors: [] }),
        "memory.list": () => ({ pages: [] }),
        "memory.search": () => ({ hits: [] }),
        "operator.config_get": () => ENABLED_CONFIG,
        "operator.ask": () => ({ session_id: "sess-err", turn_id: "turn-err-1" }),
      },
    });

    fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    const dialog = await screen.findByRole("dialog", { name: "Search workspace" });
    const input = within(dialog).getByRole("searchbox");
    await user.type(input, "Why is billing blocked?");

    await waitFor(() =>
      expect(within(dialog).getByTestId("workspace-local-empty")).toHaveTextContent(
        "Some workspace results could not be refreshed. Use Ask / Plan or select Ask Operator below.",
      ),
    );
    expect(within(dialog).queryByTestId("operator-enter-hint")).toBeNull();

    // Implicit Enter does NOT trigger inference when a local source failed.
    await user.keyboard("{Enter}");
    expect(screen.queryByTestId("operator-panel")).toBeNull();
    expect(calls.filter((c) => c.method === "operator.ask")).toHaveLength(0);

    // Ordinary local navigation still works despite the failed routines query.
    await user.clear(input);
    await user.type(input, "Ada{Enter}");
    await waitFor(() => expect(router.state.location.pathname).toBe(`/agents/${ADA.id}`));
    expect(calls.filter((c) => c.method === "operator.ask")).toHaveLength(0);

    // Explicit Ask / Plan still works when the user explicitly opts in.
    fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    const dialog2 = await screen.findByRole("dialog", { name: "Search workspace" });
    await user.type(within(dialog2).getByRole("searchbox"), "Why is billing blocked?");
    await user.click(within(dialog2).getByTestId("command-bar-ask-plan"));
    expect(await screen.findByTestId("operator-panel")).toBeInTheDocument();
    await waitFor(() =>
      expect(calls.filter((c) => c.method === "operator.ask")).toHaveLength(1),
    );
  });

  it("ends an overlapping streaming follow-up cleanly when Apply returns session unavailable, ignores stale events, and recovers for a fresh ask", async () => {
    const user = userEvent.setup();
    let askCount = 0;
    const planBlock = makeProposalBlock("plan-overlap", "active");

    const { calls, emitInstall } = await renderInShell({
      entry: "/",
      routes: ROUTES,
      serverApiLevel: OPERATOR_API_LEVEL,
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [ADA] }),
        "tasks.list": () => ({ tasks: [] }),
        "routines.list": () => ({ routines: [] }),
        "connectors.list": () => ({ connectors: [] }),
        "memory.list": () => ({ pages: [] }),
        "memory.search": () => ({ hits: [] }),
        "operator.config_get": () => ENABLED_CONFIG,
        "operator.ask": () => {
          askCount += 1;
          if (askCount === 1) return { session_id: "sess-overlap", turn_id: "turn-o-1" };
          if (askCount === 2) return { session_id: "sess-overlap", turn_id: "turn-o-2" };
          return { session_id: "sess-fresh-after-overlap", turn_id: "turn-f-1" };
        },
        "operator.cancel": () => ({ cancelled: true }),
        "operator.apply_plan": () => {
          throw new RpcFailure("conflict", "Operator session or plan unavailable.");
        },
      },
    });

    fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    await user.click(await screen.findByTestId("command-bar-ask-plan"));
    const panel = await screen.findByTestId("operator-panel");

    // Turn 1 completes with an active proposal.
    await user.type(within(panel).getByRole("textbox"), "Plan a billing check{Enter}");
    await waitFor(() => expect(askCount).toBe(1));
    await emitInstall("operator.completed", {
      company_id: COMPANY.id,
      session_id: "sess-overlap",
      turn_id: "turn-o-1",
      text: "Proposed a billing check task.",
      blocks: [planBlock],
    });
    expect(await within(panel).findByTestId(`ui-block-${planBlock.id}`)).toBeInTheDocument();

    // Start follow-up Turn 2 and receive an initial streaming delta (Stop is visible, composer disabled).
    await user.type(within(panel).getByRole("textbox"), "Also check overdue invoices{Enter}");
    await waitFor(() => expect(askCount).toBe(2));
    await emitInstall("operator.delta", {
      company_id: COMPANY.id,
      session_id: "sess-overlap",
      turn_id: "turn-o-2",
      text: "Checking overdue invoices… ",
    });
    expect(within(panel).getByRole("button", { name: "Stop" })).toBeInTheDocument();
    expect(within(panel).getByRole("textbox")).toBeDisabled();

    // Click Apply on Turn 1's proposal while Turn 2 is still streaming -> server returns conflict.
    await user.click(within(panel).getByRole("button", { name: /^Apply / }));

    // Streaming ends immediately: Stop disappears, best-effort cancel was sent, composer recovers.
    await waitFor(() =>
      expect(within(panel).queryByRole("button", { name: "Stop" })).toBeNull(),
    );
    expect(within(panel).queryByTestId("operator-turn-streaming")).toBeNull();
    expect(within(panel).getByRole("textbox")).not.toBeDisabled();
    expect(within(panel).getByTestId("operator-session-expired")).toBeInTheDocument();
    expect(within(panel).getByTestId(`ui-block-${planBlock.id}`)).toHaveTextContent(
      /Proposal expired/,
    );
    expect(calls.filter((c) => c.method === "operator.cancel")).toEqual([
      {
        method: "operator.cancel",
        params: { session_id: "sess-overlap", turn_id: "turn-o-2" },
      },
    ]);

    // Stale completion/delta events from the expired turn must be ignored.
    await emitInstall("operator.delta", {
      company_id: COMPANY.id,
      session_id: "sess-overlap",
      turn_id: "turn-o-2",
      text: "STALE_DELTA_SHOULD_NOT_APPEAR",
    });
    await emitInstall("operator.completed", {
      company_id: COMPANY.id,
      session_id: "sess-overlap",
      turn_id: "turn-o-2",
      text: "STALE_COMPLETION_SHOULD_NOT_APPEAR",
      blocks: [],
    });
    expect(panel).not.toHaveTextContent("STALE_DELTA_SHOULD_NOT_APPEAR");
    expect(panel).not.toHaveTextContent("STALE_COMPLETION_SHOULD_NOT_APPEAR");

    // A fresh ask succeeds in a new session (without session_id).
    await user.type(within(panel).getByRole("textbox"), "What is blocked now?{Enter}");
    await waitFor(() => expect(askCount).toBe(3));
    const freshAsk = calls.filter((c) => c.method === "operator.ask")[2]!;
    expect(freshAsk.params.session_id).toBeUndefined();
    await emitInstall("operator.completed", {
      company_id: COMPANY.id,
      session_id: "sess-fresh-after-overlap",
      turn_id: "turn-f-1",
      text: "Fresh answer succeeded.",
      blocks: [],
    });
    expect(await within(panel).findByText("Fresh answer succeeded.")).toBeInTheDocument();
  });

  it("recovers composer and preserves prior uncertain apply warning when Apply conflicts during a pending follow-up ask", async () => {
    const user = userEvent.setup();
    let askCount = 0;
    let pendingFollowUpAskFrameId: string | null = null;
    const plan1 = makeProposalBlock("plan-uncertain-overlap", "active");
    const plan2 = makeProposalBlock("plan-conflict-overlap", "active");

    const { calls, emitInstall, sockets } = await renderInShell({
      entry: "/",
      routes: ROUTES,
      serverApiLevel: OPERATOR_API_LEVEL,
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [ADA] }),
        "tasks.list": () => ({ tasks: [] }),
        "routines.list": () => ({ routines: [] }),
        "connectors.list": () => ({ connectors: [] }),
        "memory.list": () => ({ pages: [] }),
        "memory.search": () => ({ hits: [] }),
        "operator.config_get": () => ENABLED_CONFIG,
        "operator.ask": () => {
          askCount += 1;
          if (askCount === 1) return { session_id: "sess-pend", turn_id: "turn-p-1" };
          return { session_id: "sess-pend-fresh", turn_id: "turn-pf-1" };
        },
        "operator.cancel": () => ({ cancelled: true }),
        "operator.apply_plan": (params) => {
          if (params.plan_id === plan1.id) {
            throw new RpcFailure(
              "internal",
              "Request timed out after 30s. Your change may have been saved.",
            );
          }
          throw new RpcFailure("conflict", "Operator session or plan unavailable.");
        },
      },
    });

    // Hold the 2nd operator.ask on the wire until after Apply conflicts.
    const ws = sockets[0]!;
    const origOnSend = ws.onSend;
    ws.onSend = (frame, socket) => {
      const params = (frame.params ?? {}) as Record<string, unknown>;
      if (frame.method === "operator.ask" && askCount === 1 && !pendingFollowUpAskFrameId) {
        askCount += 1;
        calls.push({ method: frame.method, params });
        pendingFollowUpAskFrameId = frame.id;
        return;
      }
      origOnSend?.(frame, socket);
    };

    fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    await user.click(await screen.findByTestId("command-bar-ask-plan"));
    const panel = await screen.findByTestId("operator-panel");

    await user.type(within(panel).getByRole("textbox"), "Propose two plans{Enter}");
    await waitFor(() => expect(askCount).toBe(1));
    await emitInstall("operator.completed", {
      company_id: COMPANY.id,
      session_id: "sess-pend",
      turn_id: "turn-p-1",
      text: "Two plans ready.",
      blocks: [plan1, plan2],
    });

    // Apply plan 1 -> times out with uncertain outcome warning.
    const card1 = await within(panel).findByTestId(`ui-block-${plan1.id}`);
    await user.click(within(card1).getByRole("button", { name: /^Apply / }));
    expect(
      await within(card1).findByTestId("proposal-uncertain-outcome"),
    ).toBeInTheDocument();

    // Start follow-up Turn 2 whose operator.ask stays pending on the wire.
    await user.type(within(panel).getByRole("textbox"), "Follow-up pending ask{Enter}");
    await waitFor(() => expect(pendingFollowUpAskFrameId).not.toBeNull());
    expect(within(panel).getByRole("button", { name: "Stop" })).toBeInTheDocument();
    expect(within(panel).getByRole("textbox")).toBeDisabled();

    // Click Apply on plan 2 -> returns session unavailable conflict.
    const card2 = within(panel).getByTestId(`ui-block-${plan2.id}`);
    await user.click(within(card2).getByRole("button", { name: /^Apply / }));

    // Stop disappears, composer recovers, plan 1 keeps its uncertain warning, plan 2 expires.
    await waitFor(() =>
      expect(within(panel).queryByRole("button", { name: "Stop" })).toBeNull(),
    );
    expect(within(panel).queryByTestId("operator-turn-streaming")).toBeNull();
    expect(within(panel).getByRole("textbox")).not.toBeDisabled();
    expect(
      within(within(panel).getByTestId(`ui-block-${plan1.id}`)).getByTestId(
        "proposal-uncertain-outcome",
      ),
    ).toBeInTheDocument();
    expect(within(panel).getByTestId(`ui-block-${plan2.id}`)).toHaveTextContent(
      /Proposal expired/,
    );

    // When the stale pending follow-up ask finally resolves, it is cancelled best-effort and ignored.
    await act(async () => {
      ws.replyOk(pendingFollowUpAskFrameId!, { session_id: "sess-pend", turn_id: "turn-p-2" });
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(calls.filter((c) => c.method === "operator.cancel")).toEqual([
      {
        method: "operator.cancel",
        params: { session_id: "sess-pend", turn_id: "turn-p-2" },
      },
    ]);
    expect(within(panel).queryByRole("button", { name: "Stop" })).toBeNull();
    expect(within(panel).getByRole("textbox")).not.toBeDisabled();

    // A fresh question works cleanly in a new session.
    await user.type(within(panel).getByRole("textbox"), "Fresh start?{Enter}");
    await waitFor(() => expect(askCount).toBe(3));
    await emitInstall("operator.completed", {
      company_id: COMPANY.id,
      session_id: "sess-pend-fresh",
      turn_id: "turn-pf-1",
      text: "Recovered cleanly.",
      blocks: [],
    });
    expect(await within(panel).findByText("Recovered cleanly.")).toBeInTheDocument();
  });

  it("invalidates completed recall across A -> B -> A within debounce, blocks Enter during renewed debounce, outstanding and partially settled RPCs, and re-enables explicit Enter once healthy zero matches settle", async () => {
    const user = userEvent.setup();
    let holdNextRecall = false;
    const heldRecall: Array<{ id: string; folder: string; query: string }> = [];

    const { calls, sockets } = await renderInShell({
      entry: "/",
      routes: ROUTES,
      serverApiLevel: OPERATOR_API_LEVEL,
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [ADA] }),
        "tasks.list": () => ({ tasks: [] }),
        "routines.list": () => ({ routines: [] }),
        "connectors.list": () => ({ connectors: [] }),
        "memory.list": () => ({ pages: [] }),
        "memory.search": () => ({ hits: [] }),
        "operator.config_get": () => ENABLED_CONFIG,
        "operator.ask": () => ({ session_id: "sess-aba-ok", turn_id: "turn-aba-1" }),
      },
    });

    const ws = sockets[0]!;
    const origOnSend = ws.onSend;
    ws.onSend = (frame, socket) => {
      const params = (frame.params ?? {}) as Record<string, unknown>;
      if (frame.method === "memory.search" && holdNextRecall) {
        calls.push({ method: frame.method, params });
        heldRecall.push({
          id: frame.id,
          folder: String(params.folder ?? ""),
          query: String(params.query ?? ""),
        });
        return;
      }
      origOnSend?.(frame, socket);
    };

    fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    const dialog = await screen.findByRole("dialog", { name: "Search workspace" });
    const input = within(dialog).getByRole("searchbox");

    // 1. Initial query A settles cleanly with empty notes/people -> Enter hint appears.
    await user.type(input, "Why is billing blocked?");
    expect(await within(dialog).findByTestId("operator-enter-hint")).toBeInTheDocument();
    expect(within(dialog).getByTestId("workspace-local-empty")).toHaveTextContent(
      "No local matches. Press Enter to ask Operator.",
    );

    // 2. Append a character (A -> B) and immediately remove it (B -> A) within the debounce window.
    holdNextRecall = true;
    fireEvent.change(input, { target: { value: "Why is billing blocked?x" } });
    fireEvent.change(input, { target: { value: "Why is billing blocked?" } });

    // During renewed debounce: hint is gone, status shows Searching notes and people…, Enter does NOT infer.
    expect(within(dialog).queryByTestId("operator-enter-hint")).toBeNull();
    expect(within(dialog).getByTestId("workspace-local-empty")).toHaveTextContent(
      "Searching notes and people…",
    );
    await user.keyboard("{Enter}");
    expect(screen.queryByTestId("operator-panel")).toBeNull();
    expect(calls.filter((c) => c.method === "operator.ask")).toHaveLength(0);

    // 3. Renewed debounce fires -> BOTH notes and people RPCs are outstanding.
    await waitFor(() => expect(heldRecall).toHaveLength(2));
    expect(heldRecall.every((r) => r.query === "Why is billing blocked?")).toBe(true);
    expect(within(dialog).queryByTestId("operator-enter-hint")).toBeNull();
    await user.keyboard("{Enter}");
    expect(screen.queryByTestId("operator-panel")).toBeNull();
    expect(calls.filter((c) => c.method === "operator.ask")).toHaveLength(0);

    // 4. Partially settled (only notes answered, people still outstanding) -> Enter STILL blocked.
    const notesReq = heldRecall.find((r) => r.folder === "notes")!;
    const peopleReq = heldRecall.find((r) => r.folder === "people")!;
    await act(async () => {
      ws.replyOk(notesReq.id, { hits: [] });
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(within(dialog).queryByTestId("operator-enter-hint")).toBeNull();
    expect(within(dialog).getByTestId("workspace-local-empty")).toHaveTextContent(
      "Searching notes and people…",
    );
    await user.keyboard("{Enter}");
    expect(screen.queryByTestId("operator-panel")).toBeNull();
    expect(calls.filter((c) => c.method === "operator.ask")).toHaveLength(0);

    // 5. Both settle cleanly with zero matches -> no deferred auto-inference, hint returns, explicit Enter works.
    await act(async () => {
      ws.replyOk(peopleReq.id, { hits: [] });
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(await within(dialog).findByTestId("operator-enter-hint")).toBeInTheDocument();
    expect(calls.filter((c) => c.method === "operator.ask")).toHaveLength(0);

    await user.keyboard("{Enter}");
    expect(await screen.findByTestId("operator-panel")).toBeInTheDocument();
    await waitFor(() =>
      expect(calls.filter((c) => c.method === "operator.ask")).toHaveLength(1),
    );
  });

  it("blocks Enter when renewed recall after A -> B -> A fails, while keeping local navigation and explicit Ask / Plan working", async () => {
    const user = userEvent.setup();
    let failNextRecall = false;

    const { calls, router } = await renderInShell({
      entry: "/",
      routes: ROUTES,
      serverApiLevel: OPERATOR_API_LEVEL,
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [ADA] }),
        "tasks.list": () => ({ tasks: [] }),
        "routines.list": () => ({ routines: [] }),
        "connectors.list": () => ({ connectors: [] }),
        "memory.list": () => ({ pages: [] }),
        "memory.search": (params) => {
          if (failNextRecall && params.folder === "notes") {
            throw new RpcFailure("internal", "Memory search temporarily unavailable");
          }
          return { hits: [] };
        },
        "operator.config_get": () => ENABLED_CONFIG,
        "operator.ask": () => ({ session_id: "sess-aba-fail", turn_id: "turn-abaf-1" }),
      },
    });

    fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    const dialog = await screen.findByRole("dialog", { name: "Search workspace" });
    const input = within(dialog).getByRole("searchbox");

    // Settle initial query A with healthy zero matches.
    await user.type(input, "Why is billing blocked?");
    expect(await within(dialog).findByTestId("operator-enter-hint")).toBeInTheDocument();

    // Trigger A -> B -> A where the renewed recall fails on notes.
    failNextRecall = true;
    await user.type(input, "x{Backspace}");
    expect(within(dialog).queryByTestId("operator-enter-hint")).toBeNull();

    await waitFor(() =>
      expect(within(dialog).getByTestId("workspace-local-empty")).toHaveTextContent(
        "Some workspace results could not be refreshed. Use Ask / Plan or select Ask Operator below.",
      ),
    );
    expect(within(dialog).queryByTestId("operator-enter-hint")).toBeNull();

    // Implicit Enter stays blocked.
    await user.keyboard("{Enter}");
    expect(screen.queryByTestId("operator-panel")).toBeNull();
    expect(calls.filter((c) => c.method === "operator.ask")).toHaveLength(0);

    // Local navigation still works.
    await user.clear(input);
    await user.type(input, "Ada{Enter}");
    await waitFor(() => expect(router.state.location.pathname).toBe(`/agents/${ADA.id}`));
    expect(calls.filter((c) => c.method === "operator.ask")).toHaveLength(0);

    // Explicit Ask / Plan still works.
    fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    const dialog2 = await screen.findByRole("dialog", { name: "Search workspace" });
    await user.type(within(dialog2).getByRole("searchbox"), "Why is billing blocked?");
    await user.click(within(dialog2).getByTestId("command-bar-ask-plan"));
    expect(await screen.findByTestId("operator-panel")).toBeInTheDocument();
    await waitFor(() =>
      expect(calls.filter((c) => c.method === "operator.ask")).toHaveLength(1),
    );
  });

  it("navigates locally when renewed recall after A -> B -> A returns a matching note and rejects stale earlier recall replies", async () => {
    const user = userEvent.setup();
    let mode: "initial" | "stale_hold" | "renewed_note" = "initial";
    const staleFrames: Array<{ id: string; folder: string }> = [];

    const { calls, router, sockets } = await renderInShell({
      entry: "/",
      routes: ROUTES,
      serverApiLevel: OPERATOR_API_LEVEL,
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [ADA] }),
        "tasks.list": () => ({ tasks: [] }),
        "routines.list": () => ({ routines: [] }),
        "connectors.list": () => ({ connectors: [] }),
        "memory.list": () => ({ pages: [] }),
        "memory.search": (params) => {
          if (mode === "renewed_note" && params.folder === "notes") {
            return {
              hits: [
                {
                  path: "notes/billing-blocked.md",
                  title: "Why is billing blocked?",
                  snippet: "Card expired on Friday",
                  score: 10,
                  captured_at: 2_000,
                },
              ],
            };
          }
          return { hits: [] };
        },
        "operator.config_get": () => ENABLED_CONFIG,
        "operator.ask": () => ({ session_id: "sess-aba-note", turn_id: "turn-aban-1" }),
      },
    });

    const ws = sockets[0]!;
    const origOnSend = ws.onSend;
    ws.onSend = (frame, socket) => {
      const params = (frame.params ?? {}) as Record<string, unknown>;
      if (frame.method === "memory.search" && mode === "stale_hold") {
        calls.push({ method: frame.method, params });
        staleFrames.push({ id: frame.id, folder: String(params.folder ?? "") });
        return;
      }
      origOnSend?.(frame, socket);
    };

    fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    const dialog = await screen.findByRole("dialog", { name: "Search workspace" });
    const input = within(dialog).getByRole("searchbox");

    // 1. Initial query A settles empty.
    await user.type(input, "Why is billing blocked?");
    expect(await within(dialog).findByTestId("operator-enter-hint")).toBeInTheDocument();

    // 2. Edit to B and let B's recall go in-flight (held), then paste/reset back to A.
    mode = "stale_hold";
    fireEvent.change(input, { target: { value: "Why is billing blocked?x" } });
    await waitFor(() => expect(staleFrames).toHaveLength(2));

    mode = "renewed_note";
    fireEvent.change(input, { target: { value: "Why is billing blocked?" } });
    expect(within(dialog).queryByTestId("operator-enter-hint")).toBeNull();

    // 3. Stale replies from B arrive while renewed A is debouncing -> MUST be rejected (cannot enable Enter).
    await act(async () => {
      for (const stale of staleFrames) {
        ws.replyOk(stale.id, { hits: [] });
      }
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(within(dialog).queryByTestId("operator-enter-hint")).toBeNull();
    await user.keyboard("{Enter}");
    expect(screen.queryByTestId("operator-panel")).toBeNull();
    expect(calls.filter((c) => c.method === "operator.ask")).toHaveLength(0);

    // 4. Renewed recall for A resolves with the matching note -> Enter navigates locally, zero inference.
    expect(
      await within(dialog).findByRole("link", { name: /Why is billing blocked\?/ }),
    ).toBeInTheDocument();
    expect(within(dialog).queryByTestId("operator-enter-hint")).toBeNull();
    expect(calls.filter((c) => c.method === "operator.ask")).toHaveLength(0);

    await user.keyboard("{Enter}");
    await waitFor(() =>
      expect(router.state.location.pathname).toBe("/memory/page/notes/billing-blocked.md"),
    );
    expect(calls.filter((c) => c.method === "operator.ask")).toHaveLength(0);
  });
});
