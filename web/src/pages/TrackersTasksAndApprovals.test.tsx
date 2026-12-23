import { QueryClient } from "@tanstack/react-query";
import { cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { applyEventToQueryCache, queryKeys } from "../api/events";
import { useTrackerLinks } from "../api/hooks";
import * as provider from "../api/provider";
import type { Approval, InboxItem, Task, TaskTrackerLinkSummary, TrackerWriteRequest } from "../api/types";
import { ADA, COMPANY, NEVER_ANSWERED, renderInShell, RpcFailure } from "../test/harness";
import { ApprovalDetailPage } from "./ApprovalDetailPage";
import { ApprovalsPage } from "./ApprovalsPage";
import { HomePage } from "./HomePage";
import { InboxPage } from "./InboxPage";
import { TaskDetailPage } from "./TaskDetailPage";
import { TasksPage } from "./TasksPage";

function workTask(overrides: Partial<Task> = {}): Task {
  return {
    id: "t-work",
    number: 14,
    title: "Fix OAuth callback redirect",
    description: "Ensure callback handles state.",
    kind: "work",
    status: "in_progress",
    priority: "high",
    project_id: null,
    assignee_agent_id: ADA.id,
    parent_task_id: null,
    blocked_by: [],
    created_by: "user",
    checkout_run_id: null,
    status_version: 0,
    created_at: 1_000,
    updated_at: 1_000,
    ...overrides,
  };
}

function personalTask(): Task {
  return workTask({
    id: "t-personal",
    number: 15,
    title: "Renew passport",
    kind: "personal",
    assignee_agent_id: null,
  });
}

function linearLink(overrides: Partial<TaskTrackerLinkSummary> = {}): TaskTrackerLinkSummary {
  return {
    integration_id: "tr-1",
    kind: "linear",
    integration_name: "Engineering Linear",
    external_id: "lin-1",
    external_key: "ENG-123",
    external_url: "https://linear.app/acme/issue/ENG-123",
    external_status: "In Progress",
    sync_state: "pending_approval",
    last_synced_at: Date.now() - 30_000,
    last_error: null,
    ...overrides,
  };
}

function trackerWriteApproval(overrides: Partial<Approval> = {}): Approval {
  const req: TrackerWriteRequest = {
    integration_id: "tr-1",
    integration_name: "Engineering Linear",
    kind: "linear",
    task_id: "t-work",
    task_number: 14,
    external_id: "lin-1",
    external_key: "ENG-123",
    external_url: "https://linear.app/acme/issue/ENG-123",
    action: {
      type: "update_status",
      from_status: "in_progress",
      to_status: "done",
      external_state_id: "st-done",
      external_state_name: "Done",
    },
    actor: "user",
  };
  return {
    id: "ap-tw-1",
    kind: "tracker_write",
    title: "Update ENG-123 status to Done",
    details: JSON.stringify(req),
    agent_id: "",
    run_id: "",
    task_id: "t-work",
    blocked_task: false,
    status: "pending",
    decided_by: null,
    decided_at: null,
    reason: null,
    created_at: Date.now() - 5_000,
    updated_at: Date.now() - 5_000,
    ...overrides,
  };
}

afterEach(() => {
  window.localStorage.clear();
  vi.restoreAllMocks();
});

describe("Tasks external tracker badges and deep links", () => {
  it("hydrates tracker links in one batched call on Tasks list & Board, without nested anchors or personal todo badges", async () => {
    const tasks = [workTask(), personalTask()];
    const unsafeLink = linearLink({
      external_id: "lin-bad",
      external_key: "BAD-1",
      external_url: "javascript:alert(1)",
      sync_state: "error",
      last_error: "Token expired",
    });

    const { calls } = await renderInShell({
      entry: "/tasks",
      routes: [{ path: "/tasks", element: <TasksPage /> }],
      serverApiLevel: 67,
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [ADA] }),
        "tasks.list": () => ({ tasks }),
        "projects.list": () => ({ projects: [] }),
        "teams.list": () => ({ teams: [] }),
        "runs.list": () => ({ runs: [] }),
        "approvals.list": () => ({ approvals: [] }),
        "costs.by_task": () => ({ rows: [] }),
        "trackers.links_list": () => ({
          links: {
            "t-work": [linearLink(), unsafeLink],
            "t-personal": [linearLink({ external_key: "SHOULD-HIDE" })],
          },
        }),
      },
    });

    const badge = await screen.findByRole("link", { name: /Linear ENG-123/i });
    expect(badge).toHaveAttribute("href", "https://linear.app/acme/issue/ENG-123");
    expect(badge).toHaveAttribute("target", "_blank");
    expect(badge).toHaveAttribute("rel", "noopener noreferrer");
    // Must not be nested inside another anchor!
    expect(badge.parentElement?.closest("a")).toBeNull();
    // Dangerous javascript: URL must render as non-anchor span.
    expect(screen.getByText(/Linear · BAD-1/)).toBeInTheDocument();
    expect(screen.queryByRole("link", { name: /BAD-1/ })).toBeNull();
    // Personal todos never show external tracker badges.
    expect(screen.queryByText(/SHOULD-HIDE/)).toBeNull();

    // Switch to Board view and confirm hairline badge is present & draggable=false.
    fireEvent.click(screen.getByRole("button", { name: /Board/i }));
    const boardBadge = await screen.findByRole("link", { name: /Linear ENG-123/i });
    expect(boardBadge).toHaveAttribute("draggable", "false");
    expect(boardBadge.parentElement?.closest("a")).toBeNull();

    const linkCalls = calls.filter((c) => c.method === "trackers.links_list");
    expect(linkCalls.length).toBe(1);
    expect(linkCalls[0]?.params?.task_ids).toEqual(["t-work"]);
  });

  it("batches >1000 eligible work task IDs into <=1000 chunks without unbounded company-wide calls", async () => {
    const manyIds = Array.from({ length: 2005 }, (_, i) => `t-work-${String(i).padStart(4, "0")}`);

    function BatchProbe() {
      const { activeCompanyId } = provider.useApi();
      const query = useTrackerLinks(activeCompanyId, manyIds, true);
      const first = query.data?.["t-work-0000"]?.[0]?.external_key ?? "none";
      const last = query.data?.["t-work-2004"]?.[0]?.external_key ?? "none";
      return (
        <div data-testid="batch-probe">
          {first}|{last}
        </div>
      );
    }

    const { calls } = await renderInShell({
      entry: "/probe",
      routes: [{ path: "/probe", element: <BatchProbe /> }],
      serverApiLevel: 67,
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "trackers.links_list": (params) => {
          const ids = (params.task_ids as string[] | undefined) ?? [];
          const links: Record<string, TaskTrackerLinkSummary[]> = {};
          if (ids.includes("t-work-0000")) {
            links["t-work-0000"] = [linearLink({ external_key: "ENG-0001" })];
          }
          if (ids.includes("t-work-2004")) {
            links["t-work-2004"] = [
              linearLink({
                external_id: "lin-2005",
                external_key: "ENG-2005",
                external_url: "https://linear.app/acme/issue/ENG-2005",
              }),
            ];
          }
          return { links };
        },
      },
    });

    await waitFor(() =>
      expect(screen.getByTestId("batch-probe")).toHaveTextContent("ENG-0001|ENG-2005"),
    );

    const linkCalls = calls.filter((c) => c.method === "trackers.links_list");
    expect(linkCalls.length).toBe(3);
    expect((linkCalls[0]?.params?.task_ids as string[]).length).toBe(1000);
    expect((linkCalls[1]?.params?.task_ids as string[]).length).toBe(1000);
    expect((linkCalls[2]?.params?.task_ids as string[]).length).toBe(5);
  });

  it("does not query trackers.links_list on TaskDetailPage for personal tasks and resolves actor names on TaskDetailPage + ApproveSheet", async () => {
    const pTask = personalTask();
    const { calls: personalCalls } = await renderInShell({
      entry: `/tasks/${pTask.id}`,
      routes: [{ path: "/tasks/:taskId", element: <TaskDetailPage /> }],
      serverApiLevel: 67,
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [ADA] }),
        "tasks.get": () => ({ task: pTask }),
        "tasks.list": () => ({ tasks: [pTask] }),
        "tasks.comments": () => ({ comments: [] }),
        "projects.list": () => ({ projects: [] }),
        "teams.list": () => ({ teams: [] }),
        "runs.list": () => ({ runs: [] }),
        "approvals.list": () => ({ approvals: [] }),
        "connectors.list": () => ({ connectors: [] }),
        "memory.list": () => ({ pages: [] }),
        "costs.by_task": () => ({ rows: [] }),
        "attachments.list": () => ({ attachments: [] }),
      },
    });
    await screen.findByText("Renew passport");
    expect(personalCalls.some((c) => c.method === "trackers.links_list")).toBe(false);
  });

  it("resolves user actor on TaskDetailPage pending card and agent actor inside ApproveSheet TrackerWriteCard", async () => {
    const task = workTask();
    const agentApproval = trackerWriteApproval({
      id: "ap-agent-tw",
      agent_id: ADA.id,
      details: JSON.stringify({
        integration_id: "tr-1",
        integration_name: "Engineering Linear",
        kind: "linear",
        task_id: task.id,
        task_number: task.number,
        external_id: "lin-1",
        external_key: "ENG-123",
        external_url: "https://linear.app/acme/issue/ENG-123",
        action: {
          type: "post_comment",
          body: "Implemented fix.",
          comment_id: "c-1",
        },
        actor: `agent:${ADA.id}`,
      }),
    });

    await renderInShell({
      entry: `/tasks/${task.id}`,
      routes: [{ path: "/tasks/:taskId", element: <TaskDetailPage /> }],
      serverApiLevel: 67,
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [ADA] }),
        "tasks.get": () => ({ task }),
        "tasks.list": () => ({ tasks: [task] }),
        "tasks.comments": () => ({ comments: [] }),
        "projects.list": () => ({ projects: [] }),
        "teams.list": () => ({ teams: [] }),
        "runs.list": () => ({ runs: [] }),
        "approvals.list": () => ({ approvals: [agentApproval] }),
        "approvals.get": () => ({ approval: agentApproval }),
        "connectors.list": () => ({ connectors: [] }),
        "memory.list": () => ({ pages: [] }),
        "costs.by_task": () => ({ rows: [] }),
        "attachments.list": () => ({ attachments: [] }),
        "trackers.links_list": () => ({ links: { [task.id]: [linearLink()] } }),
      },
    });

    fireEvent.click(await screen.findByRole("button", { name: /^Approve$/i }));
    const writeCard = await screen.findByTestId("tracker-write-card");
    expect(within(writeCard).getByText(ADA.name)).toBeInTheDocument();
  });

  it("matches TaskTrackerPanel approval links strictly by task_id, integration_id, and external_id with safe fallback", async () => {
    const task = workTask();
    const clickupLink = linearLink({
      integration_id: "tr-cu",
      kind: "clickup",
      integration_name: "Product ClickUp",
      external_id: "cu-99",
      external_key: "CU-99",
      external_url: "https://app.clickup.com/t/cu-99",
      sync_state: "pending_approval",
    });
    const unmatchedLink = linearLink({
      integration_id: "tr-other",
      external_id: "lin-other",
      external_key: "OTH-7",
      external_url: "https://linear.app/acme/issue/OTH-7",
      sync_state: "pending_approval",
    });
    const clickupApproval = trackerWriteApproval({
      id: "ap-cu-99",
      details: JSON.stringify({
        integration_id: "tr-cu",
        integration_name: "Product ClickUp",
        kind: "clickup",
        task_id: task.id,
        task_number: task.number,
        external_id: "cu-99",
        external_key: "CU-99",
        external_url: "https://app.clickup.com/t/cu-99",
        action: {
          type: "update_status",
          from_status: "in_progress",
          to_status: "done",
          external_state_id: "cu-done",
          external_state_name: "Closed",
        },
        actor: "user",
      }),
    });
    const linearApproval = trackerWriteApproval({ id: "ap-lin-123" });

    await renderInShell({
      entry: `/tasks/${task.id}`,
      routes: [{ path: "/tasks/:taskId", element: <TaskDetailPage /> }],
      serverApiLevel: 67,
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [ADA] }),
        "tasks.get": () => ({ task }),
        "tasks.list": () => ({ tasks: [task] }),
        "tasks.comments": () => ({ comments: [] }),
        "projects.list": () => ({ projects: [] }),
        "teams.list": () => ({ teams: [] }),
        "runs.list": () => ({ runs: [] }),
        // ClickUp approval comes FIRST so naive `.find()` would mis-link ENG-123!
        "approvals.list": () => ({ approvals: [clickupApproval, linearApproval] }),
        "connectors.list": () => ({ connectors: [] }),
        "memory.list": () => ({ pages: [] }),
        "costs.by_task": () => ({ rows: [] }),
        "attachments.list": () => ({ attachments: [] }),
        "trackers.links_list": () => ({
          links: {
            [task.id]: [linearLink(), clickupLink, unmatchedLink],
          },
        }),
      },
    });

    const panel = await screen.findByTestId("task-tracker-panel");
    const reviewLinks = within(panel).getAllByRole("link", { name: /Review in Approvals/i });
    expect(reviewLinks).toHaveLength(3);
    expect(reviewLinks[0]).toHaveAttribute("href", "/approvals/ap-lin-123");
    expect(reviewLinks[1]).toHaveAttribute("href", "/approvals/ap-cu-99");
    expect(reviewLinks[2]).toHaveAttribute("href", "/approvals");
  });

  it("shows TaskTrackerPanel on TaskDetailPage and disables Sync now over remote Connect", async () => {
    const task = workTask();
    const approval = trackerWriteApproval();
    const useApiOrig = provider.useApi;
    vi.spyOn(provider, "useApi").mockImplementation(() => ({
      ...useApiOrig(),
      isRemote: true,
    }));

    await renderInShell({
      entry: `/tasks/${task.id}`,
      routes: [{ path: "/tasks/:taskId", element: <TaskDetailPage /> }],
      serverApiLevel: 67,
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [ADA] }),
        "tasks.get": () => ({ task }),
        "tasks.list": () => ({ tasks: [task] }),
        "tasks.comments": () => ({ comments: [] }),
        "projects.list": () => ({ projects: [] }),
        "teams.list": () => ({ teams: [] }),
        "runs.list": () => ({ runs: [] }),
        "approvals.list": () => ({ approvals: [approval] }),
        "connectors.list": () => ({ connectors: [] }),
        "memory.list": () => ({ pages: [] }),
        "costs.by_task": () => ({ rows: [] }),
        "attachments.list": () => ({ attachments: [] }),
        "trackers.links_list": () => ({
          links: {
            [task.id]: [linearLink()],
          },
        }),
      },
    });

    const panel = await screen.findByTestId("task-tracker-panel");
    expect(within(panel).getByText(/Linear · Engineering Linear/)).toBeInTheDocument();
    expect(within(panel).getByRole("link", { name: /ENG-123/ })).toHaveAttribute(
      "href",
      "https://linear.app/acme/issue/ENG-123",
    );
    expect(within(panel).getByRole("link", { name: /Review in Approvals/ })).toHaveAttribute(
      "href",
      `/approvals/${approval.id}`,
    );
    expect(within(panel).getByRole("button", { name: /Sync now/i })).toBeDisabled();
    expect(within(panel).getByText(/Manual sync runs on this computer itself/i)).toBeInTheDocument();
  });
});

describe("tracker_write approvals and Inbox rendering", () => {
  it("renders status transition clearly in ApprovalDetailPage with empty agent_id/run_id and approves cleanly", async () => {
    const approval = trackerWriteApproval();
    const task = workTask();
    const { calls } = await renderInShell({
      entry: `/approvals/${approval.id}`,
      routes: [{ path: "/approvals/:approvalId", element: <ApprovalDetailPage /> }],
      serverApiLevel: 67,
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [ADA] }),
        "tasks.get": () => ({ task }),
        "memory.list": () => ({ pages: [] }),
        "projects.list": () => ({ projects: [] }),
        "approvals.get": () => ({ approval }),
        "approvals.decide": () => ({
          approval: { ...approval, status: "approved", decided_by: "user", decided_at: Date.now() },
        }),
      },
    });

    const card = await screen.findByTestId("tracker-write-card");
    expect(screen.getByText("Tracker update")).toBeInTheDocument();
    expect(screen.queryByText("tracker_write")).toBeNull();
    expect(within(card).getByText(/This will update Linear/)).toBeInTheDocument();
    expect(within(card).getByRole("link", { name: /ENG-123/ })).toHaveAttribute(
      "href",
      "https://linear.app/acme/issue/ENG-123",
    );
    expect(within(card).getByText("In progress")).toBeInTheDocument();
    expect(within(card).getAllByText("Done").length).toBe(2);
    expect(within(card).getByText("You")).toBeInTheDocument();
    // Raw JSON must never be shown as markdown details, and empty run_id must not link.
    expect(screen.queryByText(/integration_id/)).toBeNull();
    expect(screen.queryByText(/The run that asked/)).toBeNull();
    expect(calls.some((c) => c.method === "agents.get")).toBe(false);

    fireEvent.click(screen.getByRole("button", { name: /^Approve$/i }));
    fireEvent.click(screen.getByRole("button", { name: /Confirm approval/i }));
    await waitFor(() =>
      expect(calls.some((c) => c.method === "approvals.decide")).toBe(true),
    );
    expect(await screen.findByText(/Sent the update to Linear \(ENG-123\)/)).toBeInTheDocument();
  });

  it("renders Tracker update label, concise summaries, and expandable exact details on ApprovalsPage (pending and decided)", async () => {
    const exactComment = "  First line with leading spaces\n\n    Indented second line  ";
    const pendingCommentApproval = trackerWriteApproval({
      id: "ap-tw-comment",
      title: "Write to Engineering Linear · ENG-123",
      details: JSON.stringify({
        integration_id: "tr-1",
        integration_name: "Engineering Linear",
        kind: "linear",
        task_id: "t-work",
        task_number: 14,
        external_id: "lin-1",
        external_key: "ENG-123",
        external_url: "https://linear.app/acme/issue/ENG-123",
        action: {
          type: "post_comment",
          body: exactComment,
          comment_id: "c-1",
        },
        actor: "user",
      } satisfies TrackerWriteRequest),
    });
    const decidedStatusApproval = trackerWriteApproval({
      id: "ap-tw-decided",
      status: "approved",
      decided_by: "user",
      decided_at: 2_500,
    });
    const normalApproval: Approval = {
      id: "ap-normal-1",
      kind: "general",
      title: "Run database migration",
      details: "Apply schema update.",
      agent_id: ADA.id,
      run_id: "run-1",
      task_id: "t-work",
      blocked_task: true,
      status: "pending",
      decided_by: null,
      decided_at: null,
      reason: null,
      created_at: 2_000,
      updated_at: 2_000,
    };

    await renderInShell({
      entry: "/approvals",
      routes: [
        { path: "/approvals", element: <ApprovalsPage /> },
        { path: "/approvals/:approvalId", element: <ApprovalDetailPage /> },
      ],
      serverApiLevel: 67,
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [ADA] }),
        "tasks.list": () => ({ tasks: [workTask()] }),
        "memory.list": () => ({ pages: [] }),
        "approvals.list": (params) => ({
          approvals:
            params.status === "pending"
              ? [pendingCommentApproval, normalApproval]
              : [pendingCommentApproval, normalApproval, decidedStatusApproval],
        }),
      },
    });

    // Pending & decided tracker rows show plain "Tracker update" instead of raw "tracker_write".
    expect(await screen.findByText("Tracker update")).toBeInTheDocument();
    expect(screen.getByText(/You · Tracker update/)).toBeInTheDocument();
    expect(screen.queryByText("tracker_write")).toBeNull();
    // Non-tracker approval stays untouched.
    expect(screen.getByText("general")).toBeInTheDocument();
    expect(screen.getByText("Run database migration")).toBeInTheDocument();

    const summaries = screen.getAllByTestId("tracker-write-summary");
    expect(summaries).toHaveLength(2);
    const pendingSummary = summaries[0]!;
    expect(within(pendingSummary).getByText(/Linear · Engineering Linear/)).toBeInTheDocument();
    expect(within(pendingSummary).getByText(/by You/)).toBeInTheDocument();
    expect(within(pendingSummary).getByTestId("tracker-write-ticket-link")).toHaveAttribute(
      "href",
      "https://linear.app/acme/issue/ENG-123",
    );
    expect(within(pendingSummary).getByTestId("tracker-write-task-link")).toHaveAttribute(
      "href",
      "/tasks/t-work",
    );

    // Expanding details reveals exact comment text including leading/trailing/multiline whitespace.
    const detailButtons = screen.getAllByRole("button", { name: /^Details$/i });
    fireEvent.click(detailButtons[0]!);
    const commentPre = await screen.findByTestId("tracker-write-comment");
    expect(commentPre.textContent).toBe(exactComment);

    // Open approval link navigates to the approval detail route.
    const openLinks = screen.getAllByRole("link", { name: /^Open approval$/i });
    expect(openLinks[0]).toHaveAttribute("href", "/approvals/ap-tw-comment");
  });

  it("opens /inbox and renders verified tracker_write comment requests with safe links, exact whitespace details, and approval navigation without guessing from arbitrary text", async () => {
    const exactComment = "  Shipped fix.\n\n    Verified edge case  ";
    const validCommentPayload: TrackerWriteRequest = {
      integration_id: "tr-1",
      integration_name: "Engineering Linear",
      kind: "linear",
      task_id: "t-work",
      task_number: 14,
      external_id: "lin-1",
      external_key: "ENG-123",
      external_url: "https://linear.app/acme/issue/ENG-123",
      action: {
        type: "post_comment",
        body: exactComment,
        comment_id: "c-1",
      },
      actor: "user",
    };
    const trackerApproval = trackerWriteApproval({
      id: "ap-inbox-tw",
      title: "Write to Engineering Linear · ENG-123",
      details: JSON.stringify(validCommentPayload),
    });
    // A non-tracker approval whose body happens to contain valid-looking TrackerWriteRequest JSON.
    const spoofedApproval: Approval = {
      id: "ap-spoof",
      kind: "general",
      title: "Review arbitrary JSON output",
      details: JSON.stringify(validCommentPayload),
      agent_id: ADA.id,
      run_id: "run-1",
      task_id: "t-work",
      blocked_task: true,
      status: "pending",
      decided_by: null,
      decided_at: null,
      reason: null,
      created_at: 2_000,
      updated_at: 2_000,
    };
    const inboxItems: InboxItem[] = [
      {
        id: "in-1",
        kind: "approval",
        source: "system",
        title: trackerApproval.title,
        body: trackerApproval.details,
        options: [],
        task_id: "t-work",
        approval_id: trackerApproval.id,
        created_at: 2_000,
        updated_at: 2_000,
      },
      {
        id: "in-spoof",
        kind: "approval",
        source: "system",
        title: spoofedApproval.title,
        body: spoofedApproval.details,
        options: [],
        agent_id: ADA.id,
        task_id: "t-work",
        approval_id: spoofedApproval.id,
        created_at: 1_900,
        updated_at: 1_900,
      },
    ];

    const { router } = await renderInShell({
      entry: "/inbox",
      routes: [
        { path: "/inbox", element: <InboxPage /> },
        { path: "/approvals/:approvalId", element: <ApprovalDetailPage /> },
      ],
      serverApiLevel: 67,
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [ADA] }),
        "tasks.get": () => ({ task: workTask() }),
        "memory.list": () => ({ pages: [] }),
        "projects.list": () => ({ projects: [] }),
        "inbox.list": () => ({ items: inboxItems, unread_count: 2, needs_count: 2 }),
        "inbox.mark_read": () => ({ items: [] }),
        "approvals.list": () => ({ approvals: [trackerApproval, spoofedApproval] }),
        "approvals.get": () => ({ approval: trackerApproval }),
      },
    });

    // Only the verified tracker_write approval gets TrackerWriteSummary; the spoofed general approval does not.
    const summaries = await screen.findAllByTestId("tracker-write-summary");
    expect(summaries).toHaveLength(1);
    const summary = summaries[0]!;
    expect(within(summary).getByText(/Linear · Engineering Linear/)).toBeInTheDocument();
    expect(within(summary).getByText(/by You/)).toBeInTheDocument();
    expect(within(summary).getByTestId("tracker-write-ticket-link")).toHaveAttribute(
      "href",
      "https://linear.app/acme/issue/ENG-123",
    );
    expect(within(summary).getByTestId("tracker-write-task-link")).toHaveAttribute(
      "href",
      "/tasks/t-work",
    );

    // Expanding Details renders TrackerWriteCard with exact comment whitespace preserved.
    const trackerLi = summary.closest("li")!;
    fireEvent.click(within(trackerLi).getByRole("button", { name: /^Details$/i }));
    const commentPre = await within(trackerLi).findByTestId("tracker-write-comment");
    expect(commentPre.textContent).toBe(exactComment);

    // Standard "Open approval" navigates to /approvals/ap-inbox-tw.
    fireEvent.click(within(trackerLi).getByRole("button", { name: /^Open approval$/i }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/approvals/ap-inbox-tw"));

    // Below API level 67, InboxPage never queries unfiltered approvals or renders TrackerWriteSummary.
    cleanup();
    const { calls: legacyCalls } = await renderInShell({
      entry: "/inbox",
      routes: [{ path: "/inbox", element: <InboxPage /> }],
      serverApiLevel: 66,
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [ADA] }),
        "approvals.list": () => ({ approvals: [trackerApproval] }),
        "inbox.list": () => ({ items: [inboxItems[0]!], unread_count: 1, needs_count: 1 }),
      },
    });
    await screen.findByText(trackerApproval.title);
    expect(
      legacyCalls.some((c) => c.method === "approvals.list" && c.params?.status === undefined),
    ).toBe(false);
    expect(screen.queryByTestId("tracker-write-summary")).toBeNull();
  });

  it("uses 'You asked' for owner tracker writes on TaskRow and HomePage while preserving 'Ada asks' for agents", async () => {
    const task1 = workTask({ id: "t-owner", number: 14, title: "Owner tracked task" });
    const task2 = workTask({ id: "t-agent", number: 15, title: "Agent normal task" });
    const ownerTrackerApproval = trackerWriteApproval({
      id: "ap-owner-tw",
      task_id: task1.id,
      title: "Update ENG-123 status to Done",
    });
    const agentApproval: Approval = {
      id: "ap-agent-gen",
      kind: "general",
      title: "Run production deploy",
      details: "Ready to ship.",
      agent_id: ADA.id,
      run_id: "run-1",
      task_id: task2.id,
      blocked_task: true,
      status: "pending",
      decided_by: null,
      decided_at: null,
      reason: null,
      created_at: 2_000,
      updated_at: 2_000,
    };

    await renderInShell({
      entry: "/tasks",
      routes: [
        { path: "/tasks", element: <TasksPage /> },
        { path: "/", element: <HomePage /> },
      ],
      serverApiLevel: 67,
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [ADA] }),
        "tasks.list": () => ({ tasks: [task1, task2] }),
        "projects.list": () => ({ projects: [] }),
        "teams.list": () => ({ teams: [] }),
        "runs.list": () => ({ runs: [] }),
        "approvals.list": () => ({ approvals: [ownerTrackerApproval, agentApproval] }),
        "memory.list": () => ({ pages: [] }),
        "memory.proposals": () => ({ proposals: [] }),
        "budgets.list": () => ({ budgets: [] }),
        "costs.by_task": () => ({ rows: [] }),
        "connectors.list": () => ({ connectors: [] }),
        "triggers.list": () => ({ triggers: [] }),
        "trackers.links_list": () => ({ links: { [task1.id]: [linearLink()] } }),
      },
    });

    expect(await screen.findByText(/You asked: Update ENG-123 status to Done\./)).toBeInTheDocument();
    expect(screen.getByText(/Ada asks: Run production deploy\./)).toBeInTheDocument();
    expect(screen.queryByText(/You asks:/)).toBeNull();

    // Check HomePage as well.
    cleanup();
    await renderInShell({
      entry: "/",
      routes: [{ path: "/", element: <HomePage /> }],
      serverApiLevel: 67,
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [ADA] }),
        "tasks.list": () => ({ tasks: [task1, task2] }),
        "projects.list": () => ({ projects: [] }),
        "teams.list": () => ({ teams: [] }),
        "runs.list": () => ({ runs: [] }),
        "approvals.list": () => ({ approvals: [ownerTrackerApproval, agentApproval] }),
        "memory.list": () => ({ pages: [] }),
        "memory.proposals": () => ({ proposals: [] }),
        "budgets.list": () => ({ budgets: [] }),
        "costs.by_task": () => ({ rows: [] }),
        "connectors.list": () => ({ connectors: [] }),
        "triggers.list": () => ({ triggers: [] }),
      },
    });

    expect(await screen.findByText(/asked: Update ENG-123 status to Done\./)).toBeInTheDocument();
    expect(screen.getByText(/asks: Run production deploy\./)).toBeInTheDocument();
    expect(screen.queryByText(/You asks:/)).toBeNull();
  });

  it("reports post-commit tracker delivery conflict distinctly without saying nothing changed and refreshes state", async () => {
    const approval = trackerWriteApproval();
    const task = workTask();
    let getCount = 0;
    await renderInShell({
      entry: `/approvals/${approval.id}`,
      routes: [{ path: "/approvals/:approvalId", element: <ApprovalDetailPage /> }],
      serverApiLevel: 67,
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [ADA] }),
        "tasks.get": () => ({ task }),
        "memory.list": () => ({ pages: [] }),
        "projects.list": () => ({ projects: [] }),
        "approvals.get": () => {
          getCount += 1;
          return {
            approval:
              getCount === 1
                ? approval
                : { ...approval, status: "approved", decided_by: "user", decided_at: Date.now() },
          };
        },
        "approvals.decide": () => {
          throw new RpcFailure("conflict", "Tracker write failed or is no longer applicable");
        },
      },
    });

    await screen.findByTestId("tracker-write-card");
    fireEvent.click(screen.getByRole("button", { name: /^Approve$/i }));
    fireEvent.click(screen.getByRole("button", { name: /Confirm approval/i }));

    const alert = await screen.findByText(/Your approval was recorded, but sending the update to the external tracker failed/i);
    expect(alert).toBeInTheDocument();
    expect(screen.queryByText(/Nothing was changed/i)).toBeNull();
    await waitFor(() => expect(getCount).toBeGreaterThanOrEqual(2));
  });

  it("invalidates individual approval caches on tracker.updated and tracker.deleted events", () => {
    const qc = new QueryClient();
    const key = queryKeys.approval(COMPANY.id, "ap-tw-1");
    qc.setQueryData(key, trackerWriteApproval());
    expect(qc.getQueryState(key)?.isInvalidated).toBe(false);

    applyEventToQueryCache(qc, {
      seq: 1,
      event: "tracker.updated",
      company_id: COMPANY.id,
      data: { integration_id: "tr-1" },
    });
    expect(qc.getQueryState(key)?.isInvalidated).toBe(true);

    qc.setQueryData(key, trackerWriteApproval());
    expect(qc.getQueryState(key)?.isInvalidated).toBe(false);
    applyEventToQueryCache(qc, {
      seq: 2,
      event: "tracker.deleted",
      company_id: COMPANY.id,
      data: { integration_id: "tr-1" },
    });
    expect(qc.getQueryState(key)?.isInvalidated).toBe(true);
  });

  it("subscribes live in ApproveSheet for tracker writes, hides confirmation when revoked while open, and keeps non-tracker flows untouched", async () => {
    const task = workTask();
    let liveApproval: Approval = trackerWriteApproval({ id: "ap-live-tw" });
    const { calls, sockets } = await renderInShell({
      entry: `/tasks/${task.id}`,
      routes: [{ path: "/tasks/:taskId", element: <TaskDetailPage /> }],
      serverApiLevel: 67,
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [ADA] }),
        "tasks.get": () => ({ task }),
        "tasks.list": () => ({ tasks: [task] }),
        "tasks.comments": () => ({ comments: [] }),
        "projects.list": () => ({ projects: [] }),
        "teams.list": () => ({ teams: [] }),
        "runs.list": () => ({ runs: [] }),
        "approvals.list": () => ({ approvals: [liveApproval] }),
        "approvals.get": () => ({ approval: liveApproval }),
        "connectors.list": () => ({ connectors: [] }),
        "memory.list": () => ({ pages: [] }),
        "costs.by_task": () => ({ rows: [] }),
        "attachments.list": () => ({ attachments: [] }),
        "trackers.links_list": () => ({ links: { [task.id]: [linearLink()] } }),
      },
    });

    fireEvent.click(await screen.findByRole("button", { name: /^Approve$/i }));
    await screen.findByTestId("tracker-write-card");
    expect(await screen.findByRole("button", { name: /Confirm approval/i })).toBeEnabled();
    expect(
      calls.filter(
        (c) => c.method === "approvals.get" && c.params?.approval_id === "ap-live-tw",
      ).length,
    ).toBeGreaterThanOrEqual(1);

    // Server revokes the approval while the sheet stays open on its initial snapshot.
    liveApproval = {
      ...liveApproval,
      status: "rejected",
      decided_by: "system",
      decided_at: Date.now(),
      reason: "Tracker link removed",
    };
    sockets[0]!.triggerMessage({
      seq: 10,
      event: "task.updated",
      company_id: COMPANY.id,
      data: { task: { ...task, kind: "personal" } },
    });

    expect(
      await screen.findByText(/This request is no longer pending \(Rejected: Tracker link removed\)\./i),
    ).toBeInTheDocument();
    expect(screen.queryByText(/Nothing was changed/i)).toBeNull();
    expect(screen.queryByRole("button", { name: /Confirm approval/i })).toBeNull();
    expect(calls.some((c) => c.method === "approvals.decide")).toBe(false);

    // When a live tracker approval is already Approved elsewhere, use neutral status wording
    // without claiming "Nothing was changed" or falsely claiming delivery succeeded.
    cleanup();
    let approvedLive: Approval = trackerWriteApproval({ id: "ap-live-approved" });
    const { sockets: approvedSockets } = await renderInShell({
      entry: `/tasks/${task.id}`,
      routes: [{ path: "/tasks/:taskId", element: <TaskDetailPage /> }],
      serverApiLevel: 67,
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [ADA] }),
        "tasks.get": () => ({ task }),
        "tasks.list": () => ({ tasks: [task] }),
        "tasks.comments": () => ({ comments: [] }),
        "projects.list": () => ({ projects: [] }),
        "teams.list": () => ({ teams: [] }),
        "runs.list": () => ({ runs: [] }),
        "approvals.list": () => ({ approvals: [approvedLive] }),
        "approvals.get": () => ({ approval: approvedLive }),
        "connectors.list": () => ({ connectors: [] }),
        "memory.list": () => ({ pages: [] }),
        "costs.by_task": () => ({ rows: [] }),
        "attachments.list": () => ({ attachments: [] }),
        "trackers.links_list": () => ({ links: { [task.id]: [linearLink()] } }),
      },
    });
    fireEvent.click(await screen.findByRole("button", { name: /^Approve$/i }));
    expect(await screen.findByRole("button", { name: /Confirm approval/i })).toBeEnabled();
    approvedLive = {
      ...approvedLive,
      status: "approved",
      decided_by: "user",
      decided_at: Date.now(),
    };
    approvedSockets[0]!.triggerMessage({
      seq: 11,
      event: "tracker.updated",
      company_id: COMPANY.id,
      data: { integration_id: "tr-1" },
    });
    expect(
      await screen.findByText(
        /This request is already approved\. Check the task or Settings → Project trackers for delivery status\./i,
      ),
    ).toBeInTheDocument();
    expect(screen.queryByText(/Nothing was changed/i)).toBeNull();
    expect(screen.queryByRole("button", { name: /Confirm approval/i })).toBeNull();
  });

  it("handles live approval fetch errors in ApproveSheet for tracker writes and never calls approvals.get for non-tracker approvals", async () => {
    const task = workTask();
    const twApproval = trackerWriteApproval({ id: "ap-err-tw" });
    let shouldFail = true;
    await renderInShell({
      entry: `/tasks/${task.id}`,
      routes: [{ path: "/tasks/:taskId", element: <TaskDetailPage /> }],
      serverApiLevel: 67,
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [ADA] }),
        "tasks.get": () => ({ task }),
        "tasks.list": () => ({ tasks: [task] }),
        "tasks.comments": () => ({ comments: [] }),
        "projects.list": () => ({ projects: [] }),
        "teams.list": () => ({ teams: [] }),
        "runs.list": () => ({ runs: [] }),
        "approvals.list": () => ({ approvals: [twApproval] }),
        "approvals.get": () => {
          if (shouldFail) {
            throw new RpcFailure("internal", "Temporary error");
          }
          return { approval: twApproval };
        },
        "connectors.list": () => ({ connectors: [] }),
        "memory.list": () => ({ pages: [] }),
        "costs.by_task": () => ({ rows: [] }),
        "attachments.list": () => ({ attachments: [] }),
        "trackers.links_list": () => ({ links: { [task.id]: [linearLink()] } }),
      },
    });

    fireEvent.click(await screen.findByRole("button", { name: /^Approve$/i }));
    expect(
      await screen.findByText(/Could not verify the current approval status/i),
    ).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /Confirm approval/i })).toBeNull();

    // Retrying recovers cleanly once the server answers.
    shouldFail = false;
    fireEvent.click(screen.getByRole("button", { name: /Try again/i }));
    expect(await screen.findByRole("button", { name: /Confirm approval/i })).toBeEnabled();

    // Non-tracker approvals preserve the standard flow without calling approvals.get.
    const normalApproval: Approval = {
      id: "ap-normal-1",
      kind: "general",
      title: "Run database migration",
      details: "Apply schema update.",
      agent_id: ADA.id,
      run_id: "run-1",
      task_id: task.id,
      blocked_task: true,
      status: "pending",
      decided_by: null,
      decided_at: null,
      reason: null,
      created_at: 2_000,
      updated_at: 2_000,
    };
    const { calls: normalCalls } = await renderInShell({
      entry: `/tasks/${task.id}`,
      routes: [{ path: "/tasks/:taskId", element: <TaskDetailPage /> }],
      serverApiLevel: 67,
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [ADA] }),
        "tasks.get": () => ({ task }),
        "tasks.list": () => ({ tasks: [task] }),
        "tasks.comments": () => ({ comments: [] }),
        "projects.list": () => ({ projects: [] }),
        "teams.list": () => ({ teams: [] }),
        "runs.list": () => ({ runs: [] }),
        "approvals.list": () => ({ approvals: [normalApproval] }),
        "connectors.list": () => ({ connectors: [] }),
        "memory.list": () => ({ pages: [] }),
        "costs.by_task": () => ({ rows: [] }),
        "attachments.list": () => ({ attachments: [] }),
        "trackers.links_list": () => ({ links: {} }),
      },
    });

    fireEvent.click(await screen.findByRole("button", { name: /^Approve$/i }));
    expect(await screen.findByRole("button", { name: /Confirm approval/i })).toBeEnabled();
    expect(normalCalls.some((c) => c.method === "approvals.get")).toBe(false);
  });

  it("scrubs tracker links and invalidates approvals, approval detail, trackers, and inbox on work-to-Personal task.updated without churning on already-personal edits", () => {
    const qc = new QueryClient();
    const task = workTask();
    const linksKey = queryKeys.trackerLinks(COMPANY.id, task.id);
    const trackersKey = queryKeys.trackers(COMPANY.id);
    const trackerKey = queryKeys.tracker(COMPANY.id, "tr-1");
    const approvalsKey = queryKeys.approvals(COMPANY.id, "pending");
    const approvalKey = queryKeys.approval(COMPANY.id, "ap-tw-1");
    const inboxKey = queryKeys.inbox(COMPANY.id);

    qc.setQueryData(queryKeys.task(COMPANY.id, task.id), task);
    qc.setQueryData(linksKey, { [task.id]: [linearLink()], "t-other": [linearLink()] });
    qc.setQueryData(trackersKey, []);
    qc.setQueryData(trackerKey, { integration: { id: "tr-1" } });
    qc.setQueryData(approvalsKey, [trackerWriteApproval()]);
    qc.setQueryData(approvalKey, trackerWriteApproval());
    qc.setQueryData(inboxKey, { items: [], unread_count: 0, needs_count: 0 });

    const personalVersion: Task = { ...task, kind: "personal", updated_at: 3_000 };
    applyEventToQueryCache(qc, {
      seq: 3,
      event: "task.updated",
      company_id: COMPANY.id,
      data: { task: personalVersion },
    });

    // Cached tracker link for the converted task is removed immediately while other links stay.
    const cachedLinks = qc.getQueryData<Record<string, TaskTrackerLinkSummary[]>>(linksKey);
    expect(cachedLinks?.[task.id]).toBeUndefined();
    expect(cachedLinks?.["t-other"]).toHaveLength(1);
    expect(qc.getQueryState(linksKey)?.isInvalidated).toBe(true);
    expect(qc.getQueryState(trackersKey)?.isInvalidated).toBe(true);
    expect(qc.getQueryState(trackerKey)?.isInvalidated).toBe(true);
    expect(qc.getQueryState(approvalsKey)?.isInvalidated).toBe(true);
    expect(qc.getQueryState(approvalKey)?.isInvalidated).toBe(true);
    expect(qc.getQueryState(inboxKey)?.isInvalidated).toBe(true);

    // Subsequent edit on an already-Personal task does not churn trackers or approvals.
    qc.setQueryData(trackersKey, []);
    qc.setQueryData(approvalsKey, []);
    qc.setQueryData(approvalKey, trackerWriteApproval());
    applyEventToQueryCache(qc, {
      seq: 4,
      event: "task.updated",
      company_id: COMPANY.id,
      data: { task: { ...personalVersion, title: "Updated personal title", updated_at: 4_000 } },
    });
    expect(qc.getQueryState(trackersKey)?.isInvalidated).toBe(false);
    expect(qc.getQueryState(approvalsKey)?.isInvalidated).toBe(false);
    expect(qc.getQueryState(approvalKey)?.isInvalidated).toBe(false);
  });

  it("hides raw serialized tracker JSON on InboxPage while approvals load or omit older items, fetches only on expand, and never trusts spoofed non-tracker payloads", async () => {
    const validPayload: TrackerWriteRequest = {
      integration_id: "tr-1",
      integration_name: "Engineering Linear",
      kind: "linear",
      task_id: "t-work",
      task_number: 14,
      external_id: "lin-1",
      external_key: "ENG-123",
      external_url: "https://linear.app/acme/issue/ENG-123",
      action: {
        type: "update_status",
        from_status: "in_progress",
        to_status: "done",
        external_state_id: "st-done",
        external_state_name: "Done",
      },
      actor: "user",
    };
    const serialized = JSON.stringify(validPayload);
    const omittedTrackerItem: InboxItem = {
      id: "in-omitted-tw",
      kind: "approval",
      source: "system",
      title: "Write to Engineering Linear · ENG-123",
      body: serialized,
      options: [],
      task_id: "t-work",
      approval_id: "ap-older-tw",
      created_at: 1_000,
      updated_at: 1_000,
    };
    const omittedSpoofItem: InboxItem = {
      id: "in-omitted-spoof",
      kind: "approval",
      source: "system",
      title: "Review older JSON log",
      body: serialized,
      options: [],
      agent_id: ADA.id,
      task_id: "t-work",
      approval_id: "ap-older-spoof",
      created_at: 900,
      updated_at: 900,
    };
    const omittedFailItem: InboxItem = {
      id: "in-omitted-fail",
      kind: "approval",
      source: "system",
      title: "Write to Engineering Linear · ENG-404",
      body: serialized,
      options: [],
      task_id: "t-work",
      approval_id: "ap-older-fail",
      created_at: 800,
      updated_at: 800,
    };

    // 1. While approvals.list is still loading, raw JSON is hidden, no summary/external link is
    // guessed from body, and zero approvals.get fanout occurs.
    const { calls: loadingCalls } = await renderInShell({
      entry: "/inbox",
      routes: [{ path: "/inbox", element: <InboxPage /> }],
      serverApiLevel: 67,
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [ADA] }),
        "inbox.list": () => ({ items: [omittedTrackerItem], unread_count: 1, needs_count: 1 }),
        "approvals.list": () => NEVER_ANSWERED,
      },
    });
    expect(await screen.findByTestId("inbox-approval-fallback")).toHaveTextContent(
      /Loading approval details/i,
    );
    expect(screen.queryByText(/integration_id/)).toBeNull();
    expect(screen.queryByTestId("tracker-write-summary")).toBeNull();
    expect(screen.queryByRole("link", { name: /ENG-123/ })).toBeNull();
    expect(loadingCalls.some((c) => c.method === "approvals.get")).toBe(false);

    // 2. When approvals.list omits older items, collapsed rows hide raw JSON with zero fanout;
    // expanding fetches ONLY the clicked item via approvals.get.
    cleanup();
    const rejectedOlderApproval = trackerWriteApproval({
      id: "ap-older-tw",
      status: "rejected",
      decided_by: "system",
      decided_at: 1_500,
      reason: "Tracker link removed",
      details: serialized,
    });
    const spoofedOlderApproval: Approval = {
      id: "ap-older-spoof",
      kind: "general",
      title: "Review older JSON log",
      details: serialized,
      agent_id: ADA.id,
      run_id: "run-1",
      task_id: "t-work",
      blocked_task: false,
      status: "approved",
      decided_by: "user",
      decided_at: 1_400,
      reason: null,
      created_at: 900,
      updated_at: 1_400,
    };
    const { calls: omittedCalls } = await renderInShell({
      entry: "/inbox",
      routes: [{ path: "/inbox", element: <InboxPage /> }],
      serverApiLevel: 67,
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [ADA] }),
        "inbox.list": () => ({
          items: [omittedTrackerItem, omittedSpoofItem, omittedFailItem],
          unread_count: 3,
          needs_count: 3,
        }),
        "approvals.list": () => ({ approvals: [] }),
        "approvals.get": (params) => {
          if (params.approval_id === "ap-older-tw") return { approval: rejectedOlderApproval };
          if (params.approval_id === "ap-older-spoof") return { approval: spoofedOlderApproval };
          throw new RpcFailure("not_found", "Approval not found");
        },
      },
    });
    const fallbacks = await screen.findAllByTestId("inbox-approval-fallback");
    expect(fallbacks).toHaveLength(3);
    expect(fallbacks[0]).toHaveTextContent(/Open the approval to review details/i);
    expect(screen.queryByText(/integration_id/)).toBeNull();
    expect(screen.queryByTestId("tracker-write-summary")).toBeNull();
    // Zero per-row approvals.get fanout before user expands.
    expect(omittedCalls.some((c) => c.method === "approvals.get")).toBe(false);

    // Deliberately expand the omitted tracker write item -> resolves via approvals.get with rejected wording.
    const trackerRow = screen
      .getByText("Write to Engineering Linear · ENG-123")
      .closest("li")!;
    fireEvent.click(within(trackerRow).getByRole("button", { name: /^Details$/i }));
    const resolvedCard = await within(trackerRow).findByTestId("tracker-write-card");
    expect(resolvedCard).toHaveAttribute("data-status", "rejected");
    expect(within(resolvedCard).getByText(/Rejected update for Linear/i)).toBeInTheDocument();
    expect(within(resolvedCard).queryByText(/This will update/i)).toBeNull();
    expect(
      omittedCalls.filter((c) => c.method === "approvals.get").map((c) => c.params?.approval_id),
    ).toEqual(["ap-older-tw"]);

    // Expanding the spoofed general approval renders standard body, never TrackerWriteSummary or external link.
    const spoofRow = screen.getByText("Review older JSON log").closest("li")!;
    fireEvent.click(within(spoofRow).getByRole("button", { name: /^Details$/i }));
    await waitFor(() =>
      expect(
        omittedCalls.some(
          (c) => c.method === "approvals.get" && c.params?.approval_id === "ap-older-spoof",
        ),
      ).toBe(true),
    );
    expect(within(spoofRow).queryByTestId("tracker-write-summary")).toBeNull();
    expect(within(spoofRow).queryByTestId("tracker-write-card")).toBeNull();

    // Expanding a failing/missing item shows calm fallback and never dumps raw JSON.
    const failRow = screen
      .getByText("Write to Engineering Linear · ENG-404")
      .closest("li")!;
    fireEvent.click(within(failRow).getByRole("button", { name: /^Details$/i }));
    expect(await within(failRow).findByTestId("inbox-approval-error")).toHaveTextContent(
      /Could not load approval details/i,
    );
    expect(within(failRow).queryByText(/integration_id/)).toBeNull();
  });

  it("handles 4,000-character clipped, malformed, and sanitized tracker Inbox bodies safely and loads full comments from authoritative approval details", async () => {
    const tailMarker = "FULL-AUTHORITATIVE-COMMENT-END-4200";
    const longComment = `${"word ".repeat(850)}${tailMarker}`;
    expect(longComment.length).toBeGreaterThan(4000);
    const fullRequest: TrackerWriteRequest = {
      integration_id: "tr-1",
      integration_name: "Engineering Linear",
      kind: "linear",
      task_id: "t-work",
      task_number: 14,
      external_id: "lin-1",
      external_key: "ENG-123",
      external_url: "https://linear.app/acme/issue/ENG-123",
      action: {
        type: "post_comment",
        body: longComment,
        comment_id: "cm-long",
      },
      actor: "user",
    };
    const fullJson = JSON.stringify(fullRequest);
    // Real store clipping at INBOX_BODY_CHARS=4000 including Unicode ellipsis `…`.
    const clippedBody = `${fullJson.slice(0, 3999)}…`;
    expect(() => JSON.parse(clippedBody)).toThrow();
    const sanitizedMalformedBody =
      '{"integration_id":"[redacted]","task_id":"Task #14","action":{"type":"post_comment","body":"cut…';

    const clippedItem: InboxItem = {
      id: "in-clipped",
      kind: "approval",
      source: "system",
      title: "Post comment to ENG-123",
      body: clippedBody,
      options: [],
      task_id: "t-work",
      approval_id: "ap-clipped-tw",
      created_at: 2_000,
      updated_at: 2_000,
    };
    const malformedItem: InboxItem = {
      id: "in-sanitized",
      kind: "approval",
      source: "system",
      title: "Post comment to ENG-999",
      body: sanitizedMalformedBody,
      options: [],
      task_id: "t-work",
      approval_id: "ap-sanitized-tw",
      created_at: 1_900,
      updated_at: 1_900,
    };
    const ordinaryItem: InboxItem = {
      id: "in-ordinary",
      kind: "approval",
      source: "system",
      title: "Approve production deploy",
      body: "{urgent} Please approve deploying v2.4 to production.",
      options: [],
      task_id: "t-work",
      approval_id: "ap-ordinary-omitted",
      created_at: 1_800,
      updated_at: 1_800,
    };
    const spoofNoteItem: InboxItem = {
      id: "in-spoof-note",
      kind: "note",
      source: "agent",
      title: "Agent note with JSON",
      body: fullJson,
      options: [],
      agent_id: ADA.id,
      created_at: 1_700,
      updated_at: 1_700,
    };

    const authoritativeApproval = trackerWriteApproval({
      id: "ap-clipped-tw",
      title: "Post comment to ENG-123",
      details: fullJson,
      status: "approved",
      decided_by: "user",
      decided_at: 2_500,
    });
    const malformedVerifiedApproval = trackerWriteApproval({
      id: "ap-sanitized-tw",
      title: "Post comment to ENG-999",
      details: sanitizedMalformedBody,
      status: "pending",
    });

    // 1. While approvals.list fails (RPC error), clipped & sanitized tracker bodies show neutral
    // fallback (no raw JSON, no guessed summary/link, no fanout), while ordinary text stays visible.
    const { calls: errorCalls } = await renderInShell({
      entry: "/inbox",
      routes: [{ path: "/inbox", element: <InboxPage /> }],
      serverApiLevel: 67,
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [ADA] }),
        "inbox.list": () => ({
          items: [clippedItem, malformedItem, ordinaryItem, spoofNoteItem],
          unread_count: 4,
          needs_count: 3,
        }),
        "approvals.list": () => {
          throw new RpcFailure("internal", "Approvals temporarily unavailable");
        },
        "approvals.get": (params) => {
          if (params.approval_id === "ap-clipped-tw") return { approval: authoritativeApproval };
          if (params.approval_id === "ap-sanitized-tw") {
            return { approval: malformedVerifiedApproval };
          }
          throw new RpcFailure("not_found", "Missing");
        },
      },
    });
    const fallbacks = await screen.findAllByTestId("inbox-approval-fallback");
    expect(fallbacks).toHaveLength(2);
    expect(fallbacks[0]).toHaveTextContent(/Open the approval to review details/i);
    expect(
      screen.getByText(/\{urgent\} Please approve deploying v2\.4 to production\./),
    ).toBeInTheDocument();
    expect(screen.queryByTestId("tracker-write-summary")).toBeNull();
    expect(screen.queryByRole("link", { name: /ENG-123/ })).toBeNull();
    expect(errorCalls.some((c) => c.method === "approvals.get")).toBe(false);

    // Expanding the clipped item fetches authoritative approval.details and renders the FULL comment
    // (past 4,000 chars) with status-aware approved wording.
    const clippedRow = screen.getByText("Post comment to ENG-123").closest("li")!;
    fireEvent.click(within(clippedRow).getByRole("button", { name: /^Details$/i }));
    const commentPre = await within(clippedRow).findByTestId("tracker-write-comment");
    expect(commentPre.textContent).toBe(longComment);
    expect(commentPre.textContent).toContain(tailMarker);
    expect(within(clippedRow).getByTestId("tracker-write-card")).toHaveAttribute(
      "data-status",
      "approved",
    );
    expect(within(clippedRow).getByText(/Approved update for Linear/i)).toBeInTheDocument();
    expect(within(clippedRow).queryByText(/This will update/i)).toBeNull();

    // Expanding a verified tracker_write approval whose details are malformed never dumps raw JSON.
    const malformedRow = screen.getByText("Post comment to ENG-999").closest("li")!;
    fireEvent.click(within(malformedRow).getByRole("button", { name: /^Details$/i }));
    expect(await within(malformedRow).findByTestId("inbox-approval-error")).toHaveTextContent(
      /Could not read tracker update details/i,
    );
    expect(within(malformedRow).queryByText(/integration_id/)).toBeNull();

    // 2. When approvals.list succeeds with the authoritative record, the 4,000-char clipped
    // inbox body still renders the full comment on expand from approval.details without approvals.get.
    cleanup();
    const { calls: loadedCalls } = await renderInShell({
      entry: "/inbox",
      routes: [{ path: "/inbox", element: <InboxPage /> }],
      serverApiLevel: 67,
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [ADA] }),
        "inbox.list": () => ({
          items: [clippedItem, malformedItem],
          unread_count: 2,
          needs_count: 2,
        }),
        "approvals.list": () => ({ approvals: [authoritativeApproval, malformedVerifiedApproval] }),
      },
    });
    const loadedSummary = await screen.findByTestId("tracker-write-summary");
    const loadedRow = loadedSummary.closest("li")!;
    fireEvent.click(within(loadedRow).getByRole("button", { name: /^Details$/i }));
    expect((await within(loadedRow).findByTestId("tracker-write-comment")).textContent).toBe(
      longComment,
    );
    expect(loadedCalls.some((c) => c.method === "approvals.get")).toBe(false);
    // Malformed verified tracker approval from approvals.list shows neutral fallback, no raw JSON.
    const loadedMalformedRow = screen.getByText("Post comment to ENG-999").closest("li")!;
    expect(within(loadedMalformedRow).getByTestId("inbox-approval-fallback")).toHaveTextContent(
      /Open the approval to review details/i,
    );
    expect(within(loadedMalformedRow).queryByText(/integration_id/)).toBeNull();
  });

  it("renders status-aware TrackerWriteCard wording for approved and rejected historical approvals without pending guidance", async () => {
    const approvedApproval = trackerWriteApproval({
      id: "ap-hist-approved",
      status: "approved",
      decided_by: "user",
      decided_at: 3_000,
    });
    const rejectedApproval = trackerWriteApproval({
      id: "ap-hist-rejected",
      status: "rejected",
      decided_by: "system",
      decided_at: 3_100,
      reason: "Tracker link removed",
    });

    // Approved detail page
    await renderInShell({
      entry: `/approvals/${approvedApproval.id}`,
      routes: [{ path: "/approvals/:approvalId", element: <ApprovalDetailPage /> }],
      serverApiLevel: 67,
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [ADA] }),
        "tasks.get": () => ({ task: workTask() }),
        "memory.list": () => ({ pages: [] }),
        "projects.list": () => ({ projects: [] }),
        "approvals.get": () => ({ approval: approvedApproval }),
      },
    });
    const approvedCard = await screen.findByTestId("tracker-write-card");
    expect(approvedCard).toHaveAttribute("data-status", "approved");
    expect(within(approvedCard).getByText(/Approved update for Linear/i)).toBeInTheDocument();
    expect(within(approvedCard).getByText(/Approval was recorded for this Linear update/i)).toBeInTheDocument();
    expect(within(approvedCard).queryByText(/This will update/i)).toBeNull();
    expect(within(approvedCard).queryByText(/Approving sends/i)).toBeNull();
    expect(within(approvedCard).queryByText(/Proposed status change/i)).toBeNull();

    // Rejected detail page
    cleanup();
    await renderInShell({
      entry: `/approvals/${rejectedApproval.id}`,
      routes: [{ path: "/approvals/:approvalId", element: <ApprovalDetailPage /> }],
      serverApiLevel: 67,
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [ADA] }),
        "tasks.get": () => ({ task: workTask() }),
        "memory.list": () => ({ pages: [] }),
        "projects.list": () => ({ projects: [] }),
        "approvals.get": () => ({ approval: rejectedApproval }),
      },
    });
    const rejectedCard = await screen.findByTestId("tracker-write-card");
    expect(rejectedCard).toHaveAttribute("data-status", "rejected");
    expect(within(rejectedCard).getByText(/Rejected update for Linear/i)).toBeInTheDocument();
    expect(
      within(rejectedCard).getByText(/This Linear update was rejected and was not sent to ENG-123/i),
    ).toBeInTheDocument();
    expect(within(rejectedCard).queryByText(/This will update/i)).toBeNull();
    expect(within(rejectedCard).queryByText(/Approving sends/i)).toBeNull();
    expect(within(rejectedCard).queryByText(/Proposed status change/i)).toBeNull();
  });
});
