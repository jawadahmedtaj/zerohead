import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter, Route, Routes } from "react-router";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiProvider } from "../../api/provider";
import { OPERATOR_API_LEVEL } from "../../api/serverInfo";
import type {
  Company,
  Connector,
  MemoryPageInfo,
  OperatorAdapterInfo,
  OperatorConfigView,
  Routine,
  StandaloneChatSummary,
  UiBlockRecord,
} from "../../api/types";
import { ZeroheadClient } from "../../api/ws";
import { HomePage } from "../../pages/HomePage";
import { FakeWebSocket } from "../../test/fakeSocket";
import {
  ADA,
  COMPANY,
  NEVER_ANSWERED,
  renderInShell,
  RpcFailure,
} from "../../test/harness";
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
    await user.type(input, "xyztypo{Enter}");
    expect(screen.queryByTestId("operator-panel")).toBeNull();
    expect(calls.filter((c) => c.method === "operator.ask")).toHaveLength(0);

    // 2. IME composition and key repeat never trigger Operator even for a question.
    await user.clear(input);
    await user.type(input, "Why is Ada paused?");
    fireEvent.keyDown(input, { key: "Enter", keyCode: 229 });
    fireEvent.keyDown(input, { key: "Enter", repeat: true });
    expect(screen.queryByTestId("operator-panel")).toBeNull();
    expect(calls.filter((c) => c.method === "operator.ask")).toHaveLength(0);

    // 3. Failed routines.list shows error instead of reporting "All routines are already paused."
    await user.clear(input);
    await user.type(input, "Pause all routines{Enter}");
    expect(within(dialog).getByTestId("workspace-command-status")).toHaveTextContent(
      /routines database busy/i,
    );
    expect(within(dialog).queryByText(/All routines are already paused/)).toBeNull();

    // 4. Exact raw multi-word task title (without #7 prefix) navigates locally without inference.
    await user.clear(input);
    await user.type(input, "Ship quarterly billing migration{Enter}");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(await screen.findByText("Task Detail Screen")).toBeInTheDocument();
    expect(calls.filter((c) => c.method === "operator.ask")).toHaveLength(0);

    // 5. Exact memory page title navigates locally without inference.
    fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    const dialog2 = await screen.findByRole("dialog", { name: "Search workspace" });
    const input2 = within(dialog2).getByRole("searchbox");
    await user.type(input2, "Architecture Handbook{Enter}");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(await screen.findByText("Memory Page Screen")).toBeInTheDocument();
    expect(calls.filter((c) => c.method === "operator.ask")).toHaveLength(0);

    // 6. Exact Notes & People recall hit navigates locally without inference.
    fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    const dialog3 = await screen.findByRole("dialog", { name: "Search workspace" });
    const input3 = within(dialog3).getByRole("searchbox");
    await user.type(input3, "Q4 Launch Plan");
    await within(dialog3).findByRole("link", { name: /Q4 Launch Plan/ });
    await user.keyboard("{Enter}");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(calls.filter((c) => c.method === "operator.ask")).toHaveLength(0);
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

    // Natural-language Enter opens Operator mode inside the same drawer.
    await user.type(input, "Why are agents paused right now?{Enter}");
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
});
