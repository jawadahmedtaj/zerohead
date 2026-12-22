import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type {
  Budget,
  Connector,
  InboxItem,
  ProposedAction,
  Routine,
  Run,
  StandaloneChatMessage,
  StandaloneChatSummary,
  StandaloneChatUiBlockRecord,
  Task,
  Team,
  UiBlockRecord,
} from "../../api/types";
import { ADA, COMPANY, renderInShell, type RpcHandlers } from "../../test/harness";
import { AssistantsPage } from "../../pages/AssistantsPage";
import { InboxPage } from "../../pages/InboxPage";
import { StandaloneChatPage } from "../../pages/StandaloneChatPage";
import { TaskDetailPage } from "../../pages/TaskDetailPage";
import { describeProposedAction } from "./format";
import { UiBlockStream } from "./UiBlockStream";

const NOW = 1_700_000_120_000;

const TASK: Task = {
  id: "task-1",
  number: 42,
  title: "Roll out staging cluster",
  description: "Prepare staging deployment.",
  status: "in_progress",
  priority: "high",
  kind: "work",
  assignee_agent_id: ADA.id,
  parent_task_id: null,
  project_id: null,
  blocked_by: [],
  created_by: "user",
  checkout_run_id: null,
  status_version: 1,
  created_at: NOW - 300_000,
  updated_at: NOW - 60_000,
};

const RUN: Run = {
  id: "run-1",
  agent_id: ADA.id,
  task_id: TASK.id,
  status: "succeeded",
  started_at: NOW - 240_000,
  finished_at: NOW - 120_000,
  exit_code: 0,
  error: null,
  session_id: null,
  result_text: "Ready for your decision.",
  input_tokens: 100,
  output_tokens: 50,
  cost_e7: 50_000,
  created_at: NOW - 240_000,
  updated_at: NOW - 120_000,
};

const TEAM: Team = {
  id: "team-qa",
  name: "QA",
  created_at: NOW - 500_000,
  updated_at: NOW - 500_000,
};

const ROUTINE: Routine = {
  id: "routine-1",
  title: "Nightly smoke check",
  instructions: "Run smoke suite.",
  agent_id: ADA.id,
  schedule: { kind: "daily", at: "09:00" },
  time_zone: "UTC",
  paused: false,
  notify: "only_when_needed",
  created_at: NOW - 500_000,
  updated_at: NOW - 500_000,
};

const CONNECTOR: Connector = {
  id: "conn-1",
  kind: "mcp",
  slug: "github",
  name: "GitHub",
  url: "https://example.test/mcp",
  auth: { type: "none" },
  headers: {},
  enabled: true,
  approval: { type: "never" },
  disabled_tools: ["delete_repo"],
  preset: null,
  credential_set: false,
  created_at: NOW - 500_000,
  updated_at: NOW - 500_000,
};

const BUDGET: Budget = {
  id: "budget-1",
  scope: "company",
  agent_id: null,
  limit_e7: 500_000_000, // $50.00
  warn_percent: 80,
  hard_stop: true,
  reservation_e7: 0,
  created_at: NOW - 500_000,
  updated_at: NOW - 500_000,
};

function decisionBlock(overrides: Partial<UiBlockRecord> = {}): UiBlockRecord {
  return {
    id: "blk-decision-1",
    company_id: COMPANY.id,
    run_id: RUN.id,
    task_id: TASK.id,
    comment_id: null,
    assistant_thread_id: null,
    assistant_message_id: null,
    agent_id: ADA.id,
    inbox_item_id: null,
    state_hash: null,
    kind: "decision_card",
    status: "active",
    payload: {
      kind: "decision_card",
      title: "Choose deployment target",
      summary: "Pick region and rollout flags.",
      fields: [
        {
          input: "single_choice",
          key: "region",
          label: "Region",
          options: [
            { value: "us", label: "US East", hint: "Lowest latency" },
            { value: "eu", label: "EU Central", hint: null },
          ],
          default_value: null,
          required: true,
        },
        {
          input: "multi_choice",
          key: "checks",
          label: "Pre-flight checks",
          options: [
            { value: "smoke", label: "Smoke tests", hint: null },
            { value: "migrations", label: "DB migrations", hint: "Verify dry run" },
          ],
          required: true,
        },
        {
          input: "text",
          key: "note",
          label: "Release note",
          placeholder: "Short note",
          multiline: false,
          max_len: 40,
          required: true,
        },
        {
          input: "toggle",
          key: "canary",
          label: "Enable 10% canary",
          default_value: true,
        },
      ],
      submit_label: "Confirm rollout",
    },
    resolution: null,
    created_at: NOW - 60_000,
    resolved_at: null,
    ...overrides,
  };
}

function proposalBlock(overrides: Partial<UiBlockRecord> = {}): UiBlockRecord {
  return {
    id: "blk-proposal-1",
    company_id: COMPANY.id,
    run_id: RUN.id,
    task_id: TASK.id,
    comment_id: null,
    assistant_thread_id: null,
    assistant_message_id: null,
    agent_id: ADA.id,
    inbox_item_id: null,
    state_hash: "hash-1",
    kind: "action_proposal",
    status: "active",
    payload: {
      kind: "action_proposal",
      title: "Spin up QA team",
      rationale: "Dedicated QA coverage before launch.",
      operations: [
        {
          op: "create_team",
          name: "QA",
          parent_team_id: null,
          manager_agent_id: ADA.id,
        },
        {
          op: "set_budget",
          scope: "company",
          target_id: null,
          monthly_limit_cents: 3000,
        },
      ],
      impact_notes: ["Sets company budget to $30/mo"],
    },
    resolution: null,
    created_at: NOW - 50_000,
    resolved_at: null,
    ...overrides,
  };
}

function snapshotBlock(overrides: Partial<UiBlockRecord> = {}): UiBlockRecord {
  return {
    id: "blk-snapshot-1",
    company_id: COMPANY.id,
    run_id: RUN.id,
    task_id: TASK.id,
    comment_id: null,
    assistant_thread_id: null,
    assistant_message_id: null,
    agent_id: ADA.id,
    inbox_item_id: null,
    state_hash: null,
    kind: "entity_snapshot",
    status: "active",
    payload: {
      kind: "entity_snapshot",
      title: "Current company state",
      refs: [
        { kind: "agent", id: ADA.id },
        { kind: "task", id: TASK.id },
        { kind: "team", id: TEAM.id },
        { kind: "routine", id: ROUTINE.id },
        { kind: "connector", id: CONNECTOR.id },
        { kind: "budget", id: BUDGET.id },
      ],
    },
    resolution: null,
    created_at: NOW - 40_000,
    resolved_at: null,
    ...overrides,
  };
}

function metricBlock(overrides: Partial<UiBlockRecord> = {}): UiBlockRecord {
  return {
    id: "blk-metric-1",
    company_id: COMPANY.id,
    run_id: RUN.id,
    task_id: TASK.id,
    comment_id: null,
    assistant_thread_id: null,
    assistant_message_id: null,
    agent_id: ADA.id,
    inbox_item_id: null,
    state_hash: null,
    kind: "metric_table",
    status: "active",
    payload: {
      kind: "metric_table",
      title: "Weekly spend comparison",
      columns: ["Agent", "Runs", "Cost"],
      rows: [
        ["Ada", "14", "$4.20"],
        ["Sam", "6", "$1.80"],
      ],
      footnote: "Includes priced runs only.",
    },
    resolution: null,
    created_at: NOW - 30_000,
    resolved_at: null,
    ...overrides,
  };
}

function checklistBlock(
  interactive: boolean,
  overrides: Partial<UiBlockRecord> = {},
): UiBlockRecord {
  return {
    id: interactive ? "blk-check-interactive" : "blk-check-readonly",
    company_id: COMPANY.id,
    run_id: RUN.id,
    task_id: TASK.id,
    comment_id: null,
    assistant_thread_id: null,
    assistant_message_id: null,
    agent_id: ADA.id,
    inbox_item_id: null,
    state_hash: null,
    kind: "checklist_card",
    status: "active",
    payload: {
      kind: "checklist_card",
      title: interactive ? "Release checklist" : "Completed checks",
      items: [
        { label: "Tag release", checked: false, note: "v1.0.0" },
        { label: "Run smoke suite", checked: true, note: null },
      ],
      interactive,
    },
    resolution: null,
    created_at: NOW - 20_000,
    resolved_at: null,
    ...overrides,
  };
}

function mountTask(blocks: UiBlockRecord[], handlers: RpcHandlers = {}, level = 64) {
  return renderInShell({
    entry: `/tasks/${TASK.id}`,
    routes: [{ path: "/tasks/:taskId", element: <TaskDetailPage /> }],
    handlers: {
      "companies.list": () => ({ companies: [COMPANY] }),
      "agents.list": () => ({ agents: [{ ...ADA, status: "active", team_id: TEAM.id }] }),
      "tasks.list": () => ({ tasks: [TASK] }),
      "tasks.get": () => ({ task: TASK }),
      "tasks.comments": () => ({ comments: [] }),
      "runs.list": () => ({ runs: [RUN] }),
      "runs.log": () => ({ entries: [] }),
      "teams.list": () => ({ teams: [TEAM] }),
      "routines.list": () => ({ routines: [ROUTINE] }),
      "connectors.list": () => ({ connectors: [CONNECTOR] }),
      "budgets.list": () => ({ budgets: [BUDGET] }),
      "costs.summary": () => ({
        rows: [
          {
            agent_id: ADA.id,
            day: null,
            cost_e7: 125_000_000,
            estimated_cost_e7: 0,
            unpriced_input_tokens: 0,
            unpriced_output_tokens: 0,
          },
        ],
      }),
      "ui_blocks.list": () => blocks,
      ...handlers,
    },
    serverApiLevel: level,
  });
}

afterEach(() => {
  window.localStorage.clear();
  vi.restoreAllMocks();
});

describe("describeProposedAction", () => {
  it("formats every ProposedAction variant cleanly", () => {
    const ops: ProposedAction[] = [
      { op: "create_team", name: "QA", parent_team_id: null, manager_agent_id: ADA.id },
      {
        op: "create_agent",
        name: "Tessa",
        role: "QA Lead",
        adapter: "claude_code",
        model: "sonnet",
        effort: "medium",
        manager_agent_id: ADA.id,
        team_id: TEAM.id,
        instructions: "Test releases",
        paused: true,
      },
      { op: "update_agent", agent_id: ADA.id, patch: { paused: true, model: "opus" } },
      {
        op: "create_task",
        title: "Check logs",
        description: null,
        assignee_agent_id: ADA.id,
        assignee_team_id: null,
        project_id: null,
        priority: "high",
      },
      {
        op: "update_task",
        task_id: TASK.id,
        status: "done",
        assignee_agent_id: null,
        assignee_team_id: TEAM.id,
      },
      {
        op: "create_routine",
        name: "Daily triage",
        schedule: { kind: "weekdays", days: ["mon", "fri"], at: "10:00" },
        prompt: "Triage inbox",
        assignee_agent_id: ADA.id,
        notify: "only_when_needed",
      },
      { op: "toggle_routine", routine_id: ROUTINE.id, paused: true },
      { op: "set_budget", scope: "agent", target_id: ADA.id, monthly_limit_cents: 2550 },
      { op: "toggle_connector_tool", connector_id: CONNECTOR.id, tool_name: "delete_repo", disabled: true },
      { op: "update_company_policy", field: "granular_connector_access", enabled: true },
      {
        op: "save_lens", title: "Support", description: "Morning checks",
        sections: [
          { kind: "filtered_tasks", status: ["blocked"], team_id: TEAM.id, limit: 3 },
          { kind: "team_budget_summary", team_ids: [TEAM.id] },
          { kind: "agent_roster", filter: "held" },
          { kind: "routine_schedule", include_paused: true },
        ],
      },
    ];
    const lookup = {
      agentsById: new Map([[ADA.id, ADA]]),
      teamsById: new Map([[TEAM.id, TEAM]]),
      tasksById: new Map([[TASK.id, TASK]]),
      routinesById: new Map([[ROUTINE.id, ROUTINE]]),
      connectorsById: new Map([[CONNECTOR.id, CONNECTOR]]),
    };
    const summaries = ops.map((op) => describeProposedAction(op, lookup).summary);
    expect(summaries).toEqual([
      "Create team QA",
      "Hire agent Tessa",
      `Update agent ${ADA.name}`,
      "Create task: Check logs",
      `Update task #${TASK.number} ${TASK.title}`,
      "Create routine Daily triage",
      `Pause routine ${ROUTINE.title}`,
      `Set ${ADA.name} budget to $25.50/mo`,
      "Disable tool delete_repo on GitHub",
      "Enable granular connector access",
      "Save view “Support”",
    ]);
    const preview = describeProposedAction(ops.at(-1)!, lookup);
    expect(preview.detail).toBe("Morning checks");
    expect(preview.textFields?.map((field) => field.value)).toEqual([
      `Up to 3 tasks · Blocked · ${TEAM.name}`,
      `Team budgets · ${TEAM.name}`,
      "Agent roster · held",
      "All routines",
    ]);
  });
});

describe("UiBlockStream and 5 card renderers", () => {
  it("gates ui_blocks.list below API level 64", async () => {
    const { calls } = await mountTask([decisionBlock()], {}, 63);
    await screen.findByRole("heading", { name: TASK.title });
    expect(calls.some((c) => c.method === "ui_blocks.list")).toBe(false);
    expect(screen.queryByTestId("ui-block-blk-decision-1")).toBeNull();
  });

  it("renders DecisionCard with validation, char count, submit, dismiss, and one-colour amber rule", async () => {
    let resolvedPayload: unknown = null;
    const active = decisionBlock();
    const { calls, emit } = await mountTask([active], {
      "ui_blocks.resolve": (params) => {
        resolvedPayload = params;
        return {
          block: {
            ...active,
            status: "resolved",
            resolution: {
              action: "submit",
              answers: {
                region: "us",
                checks: ["smoke"],
                note: "Go live",
                canary: true,
              },
            },
            resolved_at: NOW - 10_000,
          },
          drifted: false,
          drift: null,
        };
      },
    });

    const card = await screen.findByTestId("ui-block-blk-decision-1");
    expect(card).toHaveAttribute("data-waiting", "true");

    // Validation blocks empty required fields
    fireEvent.click(within(card).getByRole("button", { name: "Confirm rollout" }));
    expect(await within(card).findByRole("alert")).toHaveTextContent(/Choose an option/);
    expect(calls.some((c) => c.method === "ui_blocks.resolve")).toBe(false);

    // Fill all fields & check live character counter
    fireEvent.click(within(card).getByLabelText(/US East/));
    fireEvent.click(within(card).getByLabelText(/Smoke tests/));
    const textInput = within(card).getByLabelText(/Release note/);
    fireEvent.change(textInput, { target: { value: "Go live" } });
    expect(within(card).getByText("7 / 40")).toBeInTheDocument();

    fireEvent.click(within(card).getByRole("button", { name: "Confirm rollout" }));
    await waitFor(() => {
      expect(resolvedPayload).toEqual({
        company_id: COMPANY.id,
        block_id: active.id,
        action: "submit",
        answers: {
          region: "us",
          checks: ["smoke"],
          note: "Go live",
          canary: true,
        },
      });
    });

    // Resolved card collapses and loses amber waiting attribute
    await waitFor(() => {
      const collapsed = screen.getByTestId("ui-block-blk-decision-1");
      expect(collapsed).toHaveAttribute("data-status", "resolved");
      expect(collapsed).not.toHaveAttribute("data-waiting");
      expect(collapsed).toHaveTextContent(/Answered:/);
    });

    // Live WS ui_block.created injects a new block immediately
    const liveBlock = metricBlock();
    await emit("ui_block.created", { block: liveBlock });
    const tableCard = await screen.findByTestId("ui-block-blk-metric-1");
    expect(tableCard).not.toHaveAttribute("data-waiting");
    expect(within(tableCard).getByText("Weekly spend comparison")).toBeInTheDocument();
    expect(within(tableCard).getByText("$4.20")).toBeInTheDocument();
  });

  it("handles ActionProposal selection, drift warning + confirm-override flow, and resolved receipt links", async () => {
    const active = proposalBlock();
    let callCount = 0;
    const seenParams: unknown[] = [];

    await mountTask([active], {
      "ui_blocks.resolve": (params) => {
        seenParams.push(params);
        callCount += 1;
        if (callCount === 1) {
          return {
            block: active,
            drifted: true,
            drift: {
              entries: [{ entity: `agent:${ADA.id}`, missing: false }],
            },
          };
        }
        return {
          block: {
            ...active,
            status: "resolved",
            resolution: {
              action: "apply",
              result: {
                steps: [
                  {
                    index: 0,
                    status: "succeeded",
                    entity: { kind: "team", id: TEAM.id },
                    approval_id: null,
                    message: null,
                  },
                  {
                    index: 1,
                    status: "succeeded",
                    entity: null,
                    approval_id: "appr-99",
                    message: "Waiting for owner approval",
                  },
                ],
              },
            },
            resolved_at: NOW - 5_000,
          },
          drifted: false,
          drift: null,
        };
      },
    });

    const card = await screen.findByTestId("ui-block-blk-proposal-1");
    expect(card).toHaveAttribute("data-waiting", "true");
    expect(within(card).getByText("Sets company budget to $30/mo")).toBeInTheDocument();

    // Deselecting all disables Apply button
    const checkboxes = within(card).getAllByRole("checkbox");
    fireEvent.click(checkboxes[0]!);
    fireEvent.click(checkboxes[1]!);
    expect(within(card).getByRole("button", { name: "Apply 0 changes" })).toBeDisabled();

    // Re-select both and trigger drift response
    fireEvent.click(checkboxes[0]!);
    fireEvent.click(checkboxes[1]!);
    fireEvent.click(within(card).getByRole("button", { name: "Apply 2 changes" }));

    const driftBanner = await within(card).findByTestId("proposal-drift-banner");
    expect(driftBanner).toHaveTextContent(`agent:${ADA.id} was updated`);

    // Confirm override with force_on_drift: true
    fireEvent.click(within(driftBanner).getByRole("button", { name: "Apply 2 changes anyway" }));

    await waitFor(() => {
      expect(seenParams).toHaveLength(2);
      expect(seenParams[1]).toEqual({
        company_id: COMPANY.id,
        block_id: active.id,
        action: "apply",
        selected_op_indices: [0, 1],
        force_on_drift: true,
      });
    });

    // Receipt collapses, loses amber waiting, and links created entity & approval
    await waitFor(() => {
      const receipt = screen.getByTestId("ui-block-blk-proposal-1");
      expect(receipt).not.toHaveAttribute("data-waiting");
      expect(receipt).toHaveTextContent(/Applied 1 change · 1 approval requested/);
      expect(within(receipt).getByRole("link", { name: "Team QA" })).toHaveAttribute(
        "href",
        "/agents",
      );
      expect(within(receipt).getByRole("link", { name: "Review approval" })).toHaveAttribute(
        "href",
        "/approvals/appr-99",
      );
    });
  });

  it("renders EntitySnapshotCard with live hydrated state, water dot for running agent, and zero amber", async () => {
    await mountTask([snapshotBlock()], {
      "runs.list": () => ({ runs: [{ ...RUN, status: "running", finished_at: null }] }),
    });
    const card = await screen.findByTestId("ui-block-blk-snapshot-1");
    expect(card).not.toHaveAttribute("data-waiting");
    expect(within(card).getByRole("link", { name: ADA.name })).toHaveAttribute(
      "href",
      `/agents/${ADA.id}`,
    );
    expect(within(card).getByText("Running")).toBeInTheDocument();
    expect(card.querySelector('.ui-block-dot[data-tone="water"]')).not.toBeNull();
    expect(within(card).getByText("1 agent")).toBeInTheDocument();
    expect(within(card).getByText(/\$12\.50 \/ \$50\.00/)).toBeInTheDocument();
    expect(within(card).getByText("Enabled · 1 tool off")).toBeInTheDocument();
  });

  it("renders interactive and read-only ChecklistCard and calls ui_blocks.toggle_check", async () => {
    const interactive = checklistBlock(true);
    const readonly = checklistBlock(false);
    const toggled: unknown[] = [];

    await mountTask([interactive, readonly], {
      "ui_blocks.toggle_check": (params) => {
        toggled.push(params);
        return {
          ...interactive,
          payload: {
            kind: "checklist_card",
            title: "Release checklist",
            interactive: true,
            items: [
              { label: "Tag release", checked: true, note: "v1.0.0" },
              { label: "Run smoke suite", checked: true, note: null },
            ],
          },
        };
      },
    });

    const interCard = await screen.findByTestId("ui-block-blk-check-interactive");
    expect(interCard).not.toHaveAttribute("data-waiting");
    expect(within(interCard).getByText("1 / 2")).toBeInTheDocument();
    fireEvent.click(within(interCard).getByLabelText(/Tag release/));

    await waitFor(() => {
      expect(toggled).toEqual([
        {
          company_id: COMPANY.id,
          block_id: interactive.id,
          item_index: 0,
          checked: true,
        },
      ]);
      expect(within(interCard).getByText("2 / 2")).toBeInTheDocument();
    });

    const roCard = screen.getByTestId("ui-block-blk-check-readonly");
    expect(within(roCard).queryByRole("checkbox")).toBeNull();
  });

  it("renders waiting DecisionCard inside InboxPage item expansion", async () => {
    const inboxItem: InboxItem = {
      id: "inbox-1",
      kind: "question",
      source: "agent",
      title: "Choose deployment target",
      body: "Which region should we deploy to?",
      options: [],
      task_id: TASK.id,
      agent_id: ADA.id,
      created_at: NOW - 60_000,
      updated_at: NOW - 60_000,
    };
    const inboxBlock = decisionBlock({
      id: "blk-inbox-1",
      inbox_item_id: inboxItem.id,
    });

    await renderInShell({
      entry: "/inbox",
      routes: [{ path: "/inbox", element: <InboxPage /> }],
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [ADA] }),
        "inbox.list": () => ({ items: [inboxItem], unread_count: 1 }),
        "ui_blocks.list": () => [inboxBlock],
      },
      serverApiLevel: 64,
    });

    const card = await screen.findByTestId("ui-block-blk-inbox-1");
    expect(card).toHaveAttribute("data-waiting", "true");
    expect(card.closest(".inbox-item-expanded")).not.toBeNull();
  });

  it("renders non-mutating blocks in StandaloneChatPage, toggles checklists, and updates live via WS", async () => {
    const chat: StandaloneChatSummary = {
      id: "chat-1",
      title: "Quick check",
      adapter: "claude_code",
      model: null,
      effort: null,
      company_id: null,
      company_name: null,
      is_running: false,
      last_message_at: NOW - 10_000,
      last_preview: "Here is your checklist:",
      archived_at: null,
      created_at: NOW - 100_000,
      updated_at: NOW - 10_000,
    };
    const turn: StandaloneChatMessage = {
      id: "msg-1",
      chat_id: chat.id,
      role: "assistant",
      content: "Here is your checklist:",
      status: "complete",
      adapter: "claude_code",
      model: null,
      effort: null,
      error: null,
      input_tokens: 10,
      output_tokens: 20,
      cost_e7: null,
      created_at: NOW - 10_000,
      finished_at: NOW - 9_000,
    };
    const chatChecklist: StandaloneChatUiBlockRecord = {
      id: "sc-blk-1",
      chat_id: chat.id,
      turn_id: turn.id,
      kind: "checklist_card",
      status: "active",
      payload: {
        kind: "checklist_card",
        title: "Local steps",
        items: [{ label: "Verify build", checked: false, note: null }],
        interactive: true,
      },
      resolution: null,
      created_at: NOW - 9_000,
      resolved_at: null,
    };
    const chatCalls: unknown[] = [];

    const { emitInstall } = await renderInShell({
      entry: `/chat/${chat.id}`,
      routes: [{ path: "/chat/:chatId", element: <StandaloneChatPage /> }],
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "standalone_chat.list": () => ({ chats: [chat] }),
        "standalone_chat.get": () => ({ chat, messages: [turn], has_more: false }),
        "standalone_chat.attachments": () => ({ attachments: [] }),
        "standalone_chat.ui_blocks": () => [chatChecklist],
        "standalone_chat.resolve_ui_block": (params) => {
          chatCalls.push(params);
          return {
            ...chatChecklist,
            payload: {
              kind: "checklist_card",
              title: "Local steps",
              items: [{ label: "Verify build", checked: true, note: null }],
              interactive: true,
            },
          };
        },
      },
      serverApiLevel: 64,
    });

    const card = await screen.findByTestId("ui-block-sc-blk-1");
    fireEvent.click(within(card).getByLabelText("Verify build"));
    await waitFor(() => {
      expect(chatCalls).toEqual([
        {
          chat_id: chat.id,
          block_id: chatChecklist.id,
          action: "toggle_check",
          item_index: 0,
          checked: true,
        },
      ]);
    });

    // Live install event adds a MetricTable card
    const liveMetric: StandaloneChatUiBlockRecord = {
      id: "sc-blk-2",
      chat_id: chat.id,
      turn_id: turn.id,
      kind: "metric_table",
      status: "active",
      payload: {
        kind: "metric_table",
        title: "Latency",
        columns: ["Endpoint", "p95"],
        rows: [["/health", "4ms"]],
        footnote: null,
      },
      resolution: null,
      created_at: NOW - 8_000,
      resolved_at: null,
    };
    await emitInstall("standalone_chat.ui_block_created", {
      chat_id: chat.id,
      block: liveMetric,
    });
    expect(await screen.findByTestId("ui-block-sc-blk-2")).toHaveTextContent("Latency");

    // Non-mutating guard: UiBlockStream skips ActionProposal under standalone_chat scope
    const forbidden = proposalBlock();
    await renderInShell({
      entry: "/chat",
      routes: [
        {
          path: "/chat",
          element: (
            <UiBlockStream
              blocks={[forbidden]}
              scope={{ kind: "standalone_chat", chatId: chat.id }}
              now={NOW}
            />
          ),
        },
      ],
      handlers: { "companies.list": () => ({ companies: [COMPANY] }) },
      serverApiLevel: 64,
    });
    expect(document.querySelector('[data-kind="action_proposal"]')).toBeNull();
  });

  it("renders UI blocks under assistant runs on AssistantsPage", async () => {
    const assistant = { ...ADA, independent: true };
    const threadTask: Task = {
      ...TASK,
      id: "thread-1",
      kind: "chat",
      title: "Morning planning",
    };
    const threadRun: Run = {
      ...RUN,
      id: "run-assist-1",
      task_id: threadTask.id,
    };
    const assistBlock = metricBlock({
      id: "blk-assist-1",
      run_id: threadRun.id,
      task_id: null,
      assistant_thread_id: threadTask.id,
    });

    await renderInShell({
      entry: `/assistants/${assistant.id}/${threadTask.id}`,
      routes: [{ path: "/assistants/:agentId/:threadId", element: <AssistantsPage /> }],
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [assistant] }),
        "assistants.list_threads": () => ({
          threads: [
            {
              id: threadTask.id,
              agent_id: assistant.id,
              title: threadTask.title,
              status: "in_progress",
              last_message_at: NOW - 5_000,
              last_preview: "Summary",
              has_running_run: false,
              pending_approvals: 0,
              unseen_failed: false,
              created_at: NOW - 100_000,
              updated_at: NOW - 5_000,
            },
          ],
        }),
        "tasks.get": () => ({ task: threadTask }),
        "tasks.comments": () => ({ comments: [] }),
        "runs.list": () => ({ runs: [threadRun] }),
        "runs.log": () => ({ entries: [] }),
        "ui_blocks.list": () => [assistBlock],
      },
      serverApiLevel: 64,
    });

    expect(await screen.findByTestId("ui-block-blk-assist-1")).toHaveTextContent(
      "Weekly spend comparison",
    );
  });

  it("collapses an auto-expanded Inbox decision card on the first click of Hide details", async () => {
    const inboxItem: InboxItem = {
      id: "inbox-dec-toggle",
      kind: "decision",
      source: "agent",
      title: "Choose rollout region",
      body: "Pick where to deploy.",
      options: [],
      agent_id: ADA.id,
      task_id: TASK.id,
      run_id: RUN.id,
      created_at: NOW - 60_000,
      updated_at: NOW - 60_000,
    };
    const dec = decisionBlock({
      id: "blk-inbox-toggle",
      inbox_item_id: inboxItem.id,
    });

    await renderInShell({
      entry: "/inbox",
      routes: [{ path: "/inbox", element: <InboxPage /> }],
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [ADA] }),
        "agents.archived": () => ({ agents: [] }),
        "assistants.list_threads": () => ({ threads: [] }),
        "inbox.list": () => ({
          items: [inboxItem],
          unread_count: 1,
          needs_count: 1,
        }),
        "ui_blocks.list": () => [dec],
      },
      serverApiLevel: 64,
    });

    // Auto-expanded on initial render
    expect(await screen.findByTestId("ui-block-blk-inbox-toggle")).toBeInTheDocument();
    const toggleBtn = screen.getByRole("button", { name: "Hide details" });
    expect(toggleBtn).toHaveAttribute("aria-expanded", "true");

    // First click must collapse immediately (regression test for `!prev[item.id]` bug)
    fireEvent.click(toggleBtn);
    await waitFor(() => {
      expect(screen.queryByTestId("ui-block-blk-inbox-toggle")).toBeNull();
    });
    const reopenBtn = screen.getByRole("button", { name: "Details" });
    expect(reopenBtn).toHaveAttribute("aria-expanded", "false");

    // Clicking Details re-expands it
    fireEvent.click(reopenBtn);
    expect(await screen.findByTestId("ui-block-blk-inbox-toggle")).toBeInTheDocument();
  });

  it("shows full literal proposed fields (instructions, empty replacements, descriptions, routine prompts) before Apply", async () => {
    const richProposal = proposalBlock({
      id: "blk-prop-rich",
      payload: {
        kind: "action_proposal",
        title: "Update instructions and create routine",
        rationale: "Keep prompt transparent.",
        operations: [
          {
            op: "create_agent",
            name: "Sam",
            role: "QA",
            adapter: "claude_code",
            model: null,
            effort: null,
            manager_agent_id: ADA.id,
            team_id: TEAM.id,
            instructions: "Always run full regression tests before signing off.",
            paused: true,
          },
          {
            op: "update_agent",
            agent_id: ADA.id,
            patch: { instructions: "" },
          },
          {
            op: "create_task",
            title: "Audit metrics",
            description: "Check p99 latency across regions.",
            assignee_agent_id: ADA.id,
            assignee_team_id: null,
            project_id: null,
            priority: "high",
          },
          {
            op: "create_routine",
            name: "Daily digest",
            schedule: { kind: "daily", at: "08:00" },
            prompt: "Summarize open blockers in three bullet points.",
            assignee_agent_id: ADA.id,
            notify: "only_when_needed",
          },
        ],
        impact_notes: [],
      },
    });

    await mountTask([richProposal]);
    const card = await screen.findByTestId("ui-block-blk-prop-rich");
    expect(within(card).getByText("Always run full regression tests before signing off.")).toBeInTheDocument();
    expect(within(card).getByText("(empty — clears existing)")).toBeInTheDocument();
    expect(within(card).getByText("Check p99 latency across regions.")).toBeInTheDocument();
    expect(within(card).getByText("Summarize open blockers in three bullet points.")).toBeInTheDocument();
    expect(within(card).getByText(/notify only when needed/)).toBeInTheDocument();
    expect(card.textContent).not.toContain('"op"');
  });

  it("preserves opaque single_choice values, handles special keys safely, and uses Unicode char counts", async () => {
    let submitted: unknown = null;
    const tricky = decisionBlock({
      id: "blk-dec-tricky",
      payload: {
        kind: "decision_card",
        title: "Edge decision",
        summary: null,
        fields: [
          {
            input: "single_choice",
            key: "__proto__",
            label: "Opaque choice",
            options: [
              { value: " x", label: "Leading space X", hint: null },
              { value: "x", label: "Plain X", hint: null },
            ],
            default_value: null,
            required: true,
          },
          {
            input: "text",
            key: "constructor",
            label: "Emoji note",
            placeholder: null,
            multiline: false,
            max_len: 3,
            required: true,
          },
        ],
        submit_label: "Send",
      },
    });

    await mountTask([tricky], {
      "ui_blocks.resolve": (params) => {
        submitted = params;
        return {
          block: {
            ...tricky,
            status: "resolved",
            resolution: {
              action: "submit",
              answers: (params as { answers: Record<string, unknown> }).answers,
            },
            resolved_at: NOW,
          },
          drifted: false,
          drift: null,
        };
      },
    });

    const card = await screen.findByTestId("ui-block-blk-dec-tricky");
    fireEvent.click(within(card).getByLabelText("Leading space X"));

    // 3 emojis = 3 Unicode chars (6 UTF-16 code units) -> must pass Rust-aligned cap of 3!
    const input = within(card).getByLabelText(/Emoji note/);
    fireEvent.change(input, { target: { value: "🚀🔥✨" } });
    expect(within(card).getByText("3 / 3")).toBeInTheDocument();

    fireEvent.click(within(card).getByRole("button", { name: "Send" }));
    await waitFor(() => expect(submitted).not.toBeNull());
    const answers = (submitted as { answers: Record<string, unknown> }).answers;
    expect(Object.prototype.hasOwnProperty.call(answers, "__proto__")).toBe(true);
    expect(Object.getOwnPropertyDescriptor(answers, "__proto__")?.value).toBe(" x");
    expect(Object.getOwnPropertyDescriptor(answers, "constructor")?.value).toBe("🚀🔥✨");
  });

  it("computes EntitySnapshot team budgets via teamPeople including nested teams, renders native progress bar, and omits water dot for queued runs", async () => {
    const parentTeam: Team = { id: "team-root", name: "Engineering", created_at: 1, updated_at: 1 };
    const childTeam: Team = {
      id: "team-sub",
      name: "Backend",
      parent_team_id: parentTeam.id,
      created_at: 1,
      updated_at: 1,
    };
    const rootAgent = { ...ADA, id: "agent-root", name: "Ada", team_id: parentTeam.id };
    const subAgent = { ...ADA, id: "agent-sub", name: "Bo", team_id: childTeam.id };
    const archivedAgent = {
      ...ADA,
      id: "agent-arch",
      name: "Old",
      team_id: parentTeam.id,
      archived_at: NOW - 10_000,
    };
    const teamBudget: Budget = {
      ...BUDGET,
      id: "budget-team",
      scope: "team",
      team_id: parentTeam.id,
      limit_e7: 1_000_000_000, // $100.00
    };
    const snap = snapshotBlock({
      id: "blk-snap-team",
      payload: {
        kind: "entity_snapshot",
        title: "Team & queue state",
        refs: [
          { kind: "agent", id: rootAgent.id },
          { kind: "budget", id: teamBudget.id },
        ],
      },
    });

    await mountTask([snap], {
      "agents.list": () => ({ agents: [rootAgent, subAgent] }),
      "agents.archived": () => ({ agents: [archivedAgent] }),
      "teams.list": () => ({ teams: [parentTeam, childTeam] }),
      "runs.list": () => ({
        runs: [{ ...RUN, agent_id: rootAgent.id, status: "queued", finished_at: null }],
      }),
      "budgets.list": () => ({ budgets: [teamBudget], fault: null }),
      "costs.summary": () => ({
        rows: [
          { agent_id: rootAgent.id, cost_e7: 100_000_000, estimated_cost_e7: 0, input_tokens: 0, output_tokens: 0, cached_input_tokens: 0, unpriced_input_tokens: 0, unpriced_output_tokens: 0 },
          { agent_id: subAgent.id, cost_e7: 250_000_000, estimated_cost_e7: 0, input_tokens: 0, output_tokens: 0, cached_input_tokens: 0, unpriced_input_tokens: 0, unpriced_output_tokens: 0 },
          { agent_id: archivedAgent.id, cost_e7: 500_000_000, estimated_cost_e7: 0, input_tokens: 0, output_tokens: 0, cached_input_tokens: 0, unpriced_input_tokens: 0, unpriced_output_tokens: 0 },
        ],
      }),
    });

    const card = await screen.findByTestId("ui-block-blk-snap-team");
    // Queued agent must NOT show water dot!
    expect(within(card).getByText("Queued")).toBeInTheDocument();
    expect(card.querySelector('.ui-block-dot[data-tone="water"]')).toBeNull();
    // Team budget sums live root ($10) + nested child ($25) = $35, excluding archived ($50)
    expect(within(card).getByText(/\$35\.00 \/ \$100\.00/)).toBeInTheDocument();
    const bar = within(card).getByRole("progressbar");
    expect(bar.getAttribute("style")).toBeNull();
    expect(bar).toHaveAttribute("value", "350000000");
    expect(bar).toHaveAttribute("max", "1000000000");
  });

  it("renders existing routines in their persisted time_zone while new create_routine proposals remain UTC", async () => {
    const klRoutine: Routine = {
      ...ROUTINE,
      id: "routine-kl",
      title: "Morning digest",
      schedule: { kind: "daily", at: "09:00" },
      time_zone: "Asia/Kuala_Lumpur",
      paused: false,
    };
    const snap = snapshotBlock({
      id: "blk-snap-routine-tz",
      payload: {
        kind: "entity_snapshot",
        title: "Routines",
        refs: [{ kind: "routine", id: klRoutine.id }],
      },
    });
    const prop = proposalBlock({
      id: "blk-prop-routine-utc",
      payload: {
        kind: "action_proposal",
        title: "Add nightly routine",
        rationale: null,
        operations: [
          {
            op: "create_routine",
            name: "Nightly check",
            schedule: { kind: "daily", at: "22:00" },
            prompt: "Check logs.",
            assignee_agent_id: ADA.id,
            notify: null,
          },
        ],
        impact_notes: [],
      },
    });

    await mountTask([snap, prop], {
      "routines.list": () => ({ routines: [klRoutine] }),
    });

    const snapCard = await screen.findByTestId("ui-block-blk-snap-routine-tz");
    expect(within(snapCard).getByText(/daily at 09:00 Asia\/Kuala_Lumpur/)).toBeInTheDocument();
    expect(snapCard.textContent).not.toContain("UTC");

    const propCard = await screen.findByTestId("ui-block-blk-prop-routine-utc");
    expect(within(propCard).getByText(/daily at 22:00 UTC/)).toBeInTheDocument();
  });

  it("refreshes active UI block views on inbox.updated, inbox.bulk_read, and closing task.updated (live expiry)", async () => {
    const inboxItem: InboxItem = {
      id: "inbox-live-exp",
      kind: "decision",
      source: "agent",
      title: "Choose cluster",
      body: "Pick cluster.",
      options: [],
      agent_id: ADA.id,
      task_id: TASK.id,
      run_id: RUN.id,
      created_at: NOW - 60_000,
      updated_at: NOW - 60_000,
    };
    let blockState: UiBlockRecord = decisionBlock({
      id: "blk-live-exp",
      inbox_item_id: inboxItem.id,
    });
    let listCalls = 0;

    const { emit } = await mountTask([], {
      "ui_blocks.list": () => {
        listCalls += 1;
        return [blockState];
      },
    });

    const card = await screen.findByTestId("ui-block-blk-live-exp");
    expect(card).toHaveAttribute("data-waiting", "true");
    const callsAfterMount = listCalls;

    // 1. Ordinary inbox.updated triggers refetch and collapses the expired card without ui_block.updated!
    blockState = { ...blockState, status: "expired", resolved_at: NOW };
    await emit("inbox.updated", {
      item: { ...inboxItem, done_at: NOW, updated_at: NOW },
    });
    await waitFor(() => {
      expect(listCalls).toBeGreaterThan(callsAfterMount);
      expect(screen.getByTestId("ui-block-blk-live-exp")).toHaveAttribute("data-status", "expired");
    });

    // 2. inbox.bulk_read also refreshes ui_blocks.
    const callsBeforeBulk = listCalls;
    await emit("inbox.bulk_read", { count: 1 });
    await waitFor(() => {
      expect(listCalls).toBeGreaterThan(callsBeforeBulk);
    });

    // 3. Closing task.updated (done/cancelled) refreshes ui_blocks.
    const callsBeforeClose = listCalls;
    await emit("task.updated", {
      task: { ...TASK, status: "done", updated_at: NOW + 1_000 },
    });
    await waitFor(() => {
      expect(listCalls).toBeGreaterThan(callsBeforeClose);
    });
  });
});
