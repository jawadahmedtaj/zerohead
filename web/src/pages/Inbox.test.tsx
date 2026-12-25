import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { InboxItem, Routine } from "../api/types";
import { INBOX_API_LEVEL, SKILLS_API_LEVEL, UI_BLOCKS_API_LEVEL } from "../api/serverInfo";
import { ADA, COMPANY, renderInShell } from "../test/harness";
import { InboxPage } from "./InboxPage";
import { RoutineDetailPage } from "./RoutineDetailPage";

function inboxItem(overrides: Partial<InboxItem> = {}): InboxItem {
  return {
    id: "in-1",
    kind: "review",
    source: "agent",
    title: "Check launch post",
    body: "Ready to publish.",
    options: [],
    agent_id: ADA.id,
    task_id: "task-1",
    created_at: Date.now() - 60_000,
    updated_at: Date.now() - 60_000,
    ...overrides,
  };
}

const ROUTINE: Routine = {
  id: "r-1",
  title: "Daily briefing",
  instructions: "Summarize signups.",
  agent_id: ADA.id,
  schedule: { kind: "daily", at: "09:00" },
  time_zone: "UTC",
  paused: false,
  notify: "each_time",
  next_due_at: Date.now() + 3_600_000,
  created_at: 1,
  updated_at: 1,
};

afterEach(() => {
  window.localStorage.clear();
  vi.restoreAllMocks();
});

describe("Inbox screen and routine Tell me", () => {
  it.each([70, 71])("gates Run limit and retries a lost Continue reply at level %i", async (serverApiLevel) => {
    const user = userEvent.setup();
    const press = vi.fn().mockRejectedValueOnce(new Error("Lost reply")).mockResolvedValue({ allowed: 24 });
    const limit = inboxItem({ kind: "run_limit", source: "system", root_id: "start", root_revision: 14, title: "Paused after 12 runs", read_at: 10 });
    await renderInShell({
      entry: "/inbox", routes: [{ path: "inbox", element: <InboxPage /> }], serverApiLevel,
      handlers: {
        "inbox.list": () => ({ items: [limit], unread_count: 0, needs_count: 1 }),
        "roots.continue": press,
      },
    });
    await screen.findByLabelText("Filter inbox by kind");
    if (serverApiLevel === 70) {
      expect(screen.queryByRole("option", { name: "Run limit" })).toBeNull();
      expect(screen.queryByRole("button", { name: "Continue" })).toBeNull();
      return;
    }
    const button = within(await screen.findByTestId("inbox-needs-list")).getByRole("button", { name: "Continue" });
    await user.click(button);
    await waitFor(() => expect(button).toBeEnabled());
    await user.click(button);
    expect(press).toHaveBeenCalledTimes(2);
    expect(press.mock.calls[0]![0]).toMatchObject({ company_id: COMPANY.id, root_id: "start", expected_revision: 14 });
    expect(press.mock.calls[1]![0]).toEqual(press.mock.calls[0]![0]);
  });

  it("asks nothing of a computer below INBOX_API_LEVEL", async () => {
    const calls: string[] = [];
    await renderInShell({
      entry: "/inbox",
      routes: [{ path: "inbox", element: <InboxPage /> }],
      serverApiLevel: INBOX_API_LEVEL - 1,
      handlers: {
        "inbox.list": () => {
          calls.push("inbox.list");
          return { items: [], unread_count: 0, needs_count: 0 };
        },
      },
    });
    expect(await screen.findByText(/Update zerohead on this computer/i)).toBeInTheDocument();
    expect(calls).toEqual([]);
  });

  it("splits Needs you, To read, and Earlier, answers decisions, and marks all read", async () => {
    const user = userEvent.setup();
    const answered: Array<Record<string, unknown>> = [];
    let markedAll = false;
    let items: InboxItem[] = [
      inboxItem({
        id: "dec-1",
        kind: "decision",
        title: "Pricing tier",
        body: "Pick a starting price.",
        options: ["$29", "$49"],
      }),
      inboxItem({
        id: "rev-1",
        kind: "routine_result",
        source: "system",
        title: "Daily briefing",
        body: "3 new signups, 1 refund",
      }),
      inboxItem({
        id: "old-1",
        kind: "note",
        title: "Earlier note",
        read_at: Date.now() - 1000,
        done_at: Date.now() - 1000,
      }),
    ];

    await renderInShell({
      entry: "/inbox",
      routes: [{ path: "inbox", element: <InboxPage /> }],
      serverApiLevel: SKILLS_API_LEVEL,
      handlers: {
        "agents.list": () => ({ agents: [ADA] }),
        "inbox.list": () => ({
          items,
          unread_count: items.filter((i) => i.read_at == null && i.done_at == null).length,
          needs_count: items.filter(
            (i) => i.done_at == null && (i.kind === "decision" || i.kind === "question"),
          ).length,
        }),
        "inbox.answer": (params) => {
          answered.push(params);
          items = items.map((i) =>
            i.id === params.item_id ? { ...i, read_at: Date.now(), done_at: Date.now() } : i,
          );
          return { item: items.find((i) => i.id === params.item_id) };
        },
        "inbox.mark_all_read": () => {
          markedAll = true;
          items = items.map((i) => ({ ...i, read_at: Date.now(), done_at: Date.now() }));
          return { marked: 1 };
        },
      },
    });

    const needsList = await screen.findByTestId("inbox-needs-list");
    expect(within(needsList).getByText("Pricing tier")).toBeInTheDocument();

    const toReadList = screen.getByTestId("inbox-toread-list");
    expect(within(toReadList).getByText("Daily briefing")).toBeInTheDocument();

    const earlier = screen.getByTestId("inbox-earlier");
    expect(within(earlier).getByText(/Earlier \(1\)/)).toBeInTheDocument();

    // Press decision option button -> calls inbox.answer with choice "$49"
    await user.click(within(needsList).getByRole("button", { name: "$49" }));
    await waitFor(() => {
      expect(answered).toHaveLength(1);
      expect(answered[0]).toMatchObject({ item_id: "dec-1", choice: "$49" });
    });

    // Press Mark all read
    await user.click(screen.getByRole("button", { name: "Mark all read" }));
    await waitFor(() => expect(markedAll).toBe(true));
  });

  it("filters by trimmed search and kind together, can reset both, and surfaces Earlier matches directly", async () => {
    const user = userEvent.setup();
    await renderInShell({
      entry: "/inbox",
      routes: [{ path: "inbox", element: <InboxPage /> }],
      serverApiLevel: SKILLS_API_LEVEL,
      handlers: {
        "agents.list": () => ({ agents: [ADA] }),
        "inbox.list": () => ({
          items: [
            inboxItem({
              id: "need-1",
              kind: "question",
              title: "Need quick owner input",
              body: "Should this ship now?",
            }),
            inboxItem({
              id: "read-1",
              kind: "review",
              title: "Release notes ready",
              body: "Please read when you can.",
            }),
            inboxItem({
              id: "earlier-1",
              kind: "note",
              title: "Release cleanup",
              body: "Done and archived.",
              read_at: Date.now() - 10_000,
              done_at: Date.now() - 9_000,
            }),
          ],
          unread_count: 2,
          needs_count: 1,
        }),
      },
    });

    const search = await screen.findByRole("searchbox", { name: "Search inbox items" });
    const kind = screen.getByRole("combobox", { name: "Filter inbox by kind" });

    await user.type(search, "  release ");
    expect(await screen.findByText("Showing 2 of 3 items.")).toBeInTheDocument();
    expect(screen.getByTestId("inbox-needs-list")).not.toBeVisible();
    const earlierActive = screen.getByTestId("inbox-earlier-active");
    expect(within(earlierActive).getByText("Release cleanup")).toBeInTheDocument();
    expect(screen.queryByTestId("inbox-earlier")).toBeNull();

    await user.selectOptions(kind, "review");
    expect(await screen.findByText("Showing 1 of 3 items.")).toBeInTheDocument();
    const toRead = screen.getByTestId("inbox-toread-list");
    expect(within(toRead).getByText("Release notes ready")).toBeInTheDocument();
    expect(screen.getByText("Release cleanup")).not.toBeVisible();

    await user.click(screen.getByRole("button", { name: "Reset filters" }));
    expect(await screen.findByText("1 needs you, 1 to read.")).toBeInTheDocument();
    expect(search).toHaveValue("");
    expect(kind).toHaveValue("all");
    expect(screen.getByTestId("inbox-earlier")).toBeInTheDocument();
  });

  it("shows a distinct no-matches state and keeps mark-all hidden while filtering", async () => {
    const user = userEvent.setup();
    const { calls } = await renderInShell({
      entry: "/inbox",
      routes: [{ path: "inbox", element: <InboxPage /> }],
      serverApiLevel: SKILLS_API_LEVEL,
      handlers: {
        "agents.list": () => ({ agents: [ADA] }),
        "inbox.list": () => ({
          items: [
            inboxItem({ id: "read-1", kind: "review", title: "Release notes" }),
            inboxItem({ id: "old-1", kind: "note", title: "Earlier note", read_at: 1, done_at: 1 }),
          ],
          unread_count: 1,
          needs_count: 0,
        }),
      },
    });

    const search = await screen.findByRole("searchbox", { name: "Search inbox items" });
    await user.type(search, "zzzz-no-match");
    expect(await screen.findByText("Showing 0 of 2 items.")).toBeInTheDocument();
    expect(await screen.findByTestId("inbox-no-matches")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Mark all read" })).toBeNull();
    expect(screen.queryByTestId("inbox-empty")).toBeNull();

    await user.click(screen.getByRole("button", { name: "Reset filters" }));
    expect(await screen.findByRole("button", { name: "Mark all read" })).toBeInTheDocument();
    expect(calls.filter((c) => c.method === "inbox.mark_all_read")).toHaveLength(0);
  });

  it("keeps caught-up messaging off when filters hide pending items and only Earlier matches", async () => {
    const user = userEvent.setup();
    await renderInShell({
      entry: "/inbox",
      routes: [{ path: "inbox", element: <InboxPage /> }],
      serverApiLevel: SKILLS_API_LEVEL,
      handlers: {
        "agents.list": () => ({ agents: [ADA] }),
        "inbox.list": () => ({
          items: [
            inboxItem({ id: "need-1", kind: "question", title: "Need owner input", body: "Ship now?" }),
            inboxItem({
              id: "old-1",
              kind: "note",
              title: "Release cleanup",
              body: "Archived",
              read_at: Date.now() - 3_000,
              done_at: Date.now() - 2_000,
            }),
          ],
          unread_count: 1,
          needs_count: 1,
        }),
      },
    });

    const search = await screen.findByRole("searchbox", { name: "Search inbox items" });
    await user.type(search, "release");
    expect(await screen.findByText("Showing 1 of 2 items.")).toBeInTheDocument();
    expect(screen.queryByText("You are all caught up.")).toBeNull();
    expect(screen.queryByTestId("inbox-empty")).toBeNull();
    expect(screen.getByTestId("inbox-needs-list")).not.toBeVisible();
    const earlier = screen.getByTestId("inbox-earlier-active");
    expect(screen.getByRole("heading", { level: 2, name: "Earlier" })).toBeVisible();
    expect(within(earlier).getByText("Release cleanup")).toBeInTheDocument();
  });

  it("does not index serialized tracker approval payload internals", async () => {
    const user = userEvent.setup();
    const serialized =
      '{"integration_id":"int-1","external_key":"ENG-5","external_id":"5","external_url":"https://tracker.local/ENG-5","integration_name":"Linear","task_id":"task-1","task_number":5,"kind":"linear","action":{"type":"post_comment","body":"token zebra","comment_id":"cid-1"},"actor":"agent:agent-1"}';

    await renderInShell({
      entry: "/inbox",
      routes: [{ path: "inbox", element: <InboxPage /> }],
      serverApiLevel: SKILLS_API_LEVEL,
      handlers: {
        "agents.list": () => ({ agents: [ADA] }),
        "inbox.list": () => ({
          items: [
            inboxItem({
              id: "appr-1",
              kind: "approval",
              approval_id: "approval-1",
              title: "Tracker update pending",
              body: serialized,
            }),
          ],
          unread_count: 1,
          needs_count: 1,
        }),
      },
    });

    const search = await screen.findByRole("searchbox", { name: "Search inbox items" });
    await user.type(search, "zebra");
    expect(await screen.findByTestId("inbox-no-matches")).toBeInTheDocument();

    await user.clear(search);
    await user.type(search, "tracker update pending");
    const needs = await screen.findByTestId("inbox-needs-list");
    expect(within(needs).getByText("Tracker update pending")).toBeInTheDocument();
  });

  it("does not index approval bodies when approval details are missing or incomplete", async () => {
    const user = userEvent.setup();
    await renderInShell({
      entry: "/inbox",
      routes: [{ path: "inbox", element: <InboxPage /> }],
      serverApiLevel: SKILLS_API_LEVEL,
      handlers: {
        "agents.list": () => ({ agents: [ADA] }),
        "inbox.list": () => ({
          items: [
            inboxItem({
              id: "appr-1",
              kind: "approval",
              approval_id: "approval-1",
              title: "Tracker comment pending",
              body: '{"kind":"tracker_write","action":{"body":"zebra token"}',
            }),
            inboxItem({
              id: "appr-2",
              kind: "approval",
              approval_id: "approval-2",
              title: "Deployment approval",
              body: "please approve urgent zebra rollout",
            }),
          ],
          unread_count: 2,
          needs_count: 2,
        }),
        "approvals.list": ({ status }: { status?: string }) => ({
          approvals:
            status === "all"
              ? [
                  {
                    id: "approval-2",
                    company_id: COMPANY.id,
                    kind: "task_status",
                    title: "Deployment approval",
                    status: "pending",
                    by: "owner",
                    requested_at: Date.now() - 5_000,
                    decided_at: undefined,
                    details: "",
                    task: undefined,
                    hire: undefined,
                    delete: undefined,
                  },
                ]
              : [],
        }),
      },
    });

    const search = await screen.findByRole("searchbox", { name: "Search inbox items" });
    await user.type(search, "zebra");
    expect(await screen.findByTestId("inbox-no-matches")).toBeInTheDocument();

    await user.clear(search);
    await user.type(search, "deployment approval");
    const needs = await screen.findByTestId("inbox-needs-list");
    expect(within(needs).getByText("Deployment approval")).toBeInTheDocument();
  });

  it("keeps reply drafts and details expansion when an item is hidden then shown again by filters", async () => {
    const user = userEvent.setup();
    await renderInShell({
      entry: "/inbox",
      routes: [{ path: "inbox", element: <InboxPage /> }],
      serverApiLevel: SKILLS_API_LEVEL,
      handlers: {
        "agents.list": () => ({ agents: [ADA] }),
        "skills.run_context": () => ({ used: [], recent_feedback: [] }),
        "inbox.list": () => ({
          items: [
            inboxItem({
              id: "q-1",
              kind: "question",
              title: "API key needed",
              body: "Can you provide the staging key?",
            }),
            inboxItem({
              id: "run-1",
              kind: "note",
              run_id: "run-1",
              title: "Release checklist",
              body: "Release checklist",
            }),
          ],
          unread_count: 2,
          needs_count: 1,
        }),
      },
    });

    const needs = await screen.findByTestId("inbox-needs-list");
    const reply = within(needs).getByRole("textbox", { name: "Answer API key needed" });
    await user.type(reply, "Use the staging token.");

    const toRead = screen.getByTestId("inbox-toread-list");
    await user.click(within(toRead).getByRole("button", { name: "Details" }));
    expect(await within(toRead).findByTestId("run-feedback-bar")).toBeInTheDocument();

    const search = screen.getByRole("searchbox", { name: "Search inbox items" });
    await user.type(search, "release");
    expect(screen.queryByRole("textbox", { name: "Answer API key needed" })).toBeNull();
    expect(await screen.findByTestId("inbox-toread-list")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Reset filters" }));
    const needsAgain = await screen.findByTestId("inbox-needs-list");
    expect(within(needsAgain).getByRole("textbox", { name: "Answer API key needed" })).toHaveValue(
      "Use the staging token.",
    );
    const toReadAgain = screen.getByTestId("inbox-toread-list");
    expect(within(toReadAgain).getByRole("button", { name: "Hide details" })).toBeInTheDocument();
    expect(within(toReadAgain).getByTestId("run-feedback-bar")).toBeInTheDocument();
  });

  it("resets inbox filters after switching to another company", async () => {
    const user = userEvent.setup();
    const beta = { ...COMPANY, id: "comp-2", name: "Beta", created_at: 2, updated_at: 2 };

    await renderInShell({
      entry: "/inbox",
      routes: [{ path: "inbox", element: <InboxPage /> }],
      serverApiLevel: SKILLS_API_LEVEL,
      companies: [COMPANY, beta],
      handlers: {
        "agents.list": () => ({ agents: [ADA] }),
        "inbox.list": (params) => {
          if (params.company_id === beta.id) {
            return {
              items: [
                inboxItem({ id: "beta-1", kind: "review", title: "Beta launch summary", body: "Ready" }),
              ],
              unread_count: 1,
              needs_count: 0,
            };
          }
          return {
            items: [
              inboxItem({ id: "acme-1", kind: "review", title: "Acme release note", body: "Ready" }),
            ],
            unread_count: 1,
            needs_count: 0,
          };
        },
      },
    });

    const search = await screen.findByRole("searchbox", { name: "Search inbox items" });
    const kind = screen.getByRole("combobox", { name: "Filter inbox by kind" });
    await user.type(search, "acme");
    await user.selectOptions(kind, "review");
    expect(await screen.findByText("Showing 1 of 1 items.")).toBeInTheDocument();

    await user.click(screen.getAllByRole("button", { name: "Switch company" })[0]!);
    await user.click(await screen.findByRole("menuitem", { name: "Beta" }));
    await waitFor(() => {
      expect(screen.getAllByRole("button", { name: "Switch company" })[0]).toHaveTextContent("Beta");
    });
    const searchAfter = await screen.findByRole("searchbox", { name: "Search inbox items" });
    const kindAfter = screen.getByRole("combobox", { name: "Filter inbox by kind" });
    expect(searchAfter).toHaveValue("");
    expect(kindAfter).toHaveValue("all");
    expect(await screen.findByText("Beta launch summary")).toBeInTheDocument();
  });

  it("supports keyboard-only filtering and leaves item actions working", async () => {
    const user = userEvent.setup();
    const marked: string[] = [];
    await renderInShell({
      entry: "/inbox",
      routes: [{ path: "inbox", element: <InboxPage /> }],
      serverApiLevel: SKILLS_API_LEVEL,
      handlers: {
        "agents.list": () => ({ agents: [ADA] }),
        "inbox.list": () => ({
          items: [
            inboxItem({ id: "rev-1", kind: "review", title: "Release notes", body: "Ready" }),
            inboxItem({
              id: "run-1",
              kind: "failed_run",
              title: "Compile failed",
              run_id: "run-12",
              task_id: undefined,
            }),
          ],
          unread_count: 2,
          needs_count: 0,
        }),
        "inbox.mark_read": (params) => {
          marked.push(String(params.item_id));
          return { marked: 1 };
        },
      },
    });

    const search = screen.getByRole("searchbox", { name: "Search inbox items" });
    search.focus();
    expect(search).toHaveFocus();
    await user.keyboard("release");
    expect(await screen.findByText("Showing 1 of 2 items.")).toBeInTheDocument();
    await user.keyboard("{Tab}");
    expect(screen.getByRole("combobox", { name: "Filter inbox by kind" })).toHaveFocus();
    await user.keyboard("{Tab}");
    expect(screen.getByRole("button", { name: "Reset filters" })).toHaveFocus();
    await user.keyboard("{Enter}");
    expect(await screen.findByText("2 to read.")).toBeInTheDocument();

    const list = await screen.findByTestId("inbox-toread-list");
    const failed = within(list).getByRole("heading", { name: "Compile failed" }).closest("li");
    expect(failed).not.toBeNull();
    await user.click(within(failed!).getByRole("button", { name: "Mark read" }));
    await waitFor(() => expect(marked).toContain("run-1"));
  });

  it("keeps filtered actions scoped to visible items with correct IDs and deep links", async () => {
    const user = userEvent.setup();
    const answered: string[] = [];
    const marked: string[] = [];
    await renderInShell({
      entry: "/inbox",
      routes: [{ path: "inbox", element: <InboxPage /> }],
      serverApiLevel: SKILLS_API_LEVEL,
      handlers: {
        "agents.list": () => ({ agents: [ADA] }),
        "inbox.list": () => ({
          items: [
            inboxItem({
              id: "q-visible",
              kind: "question",
              title: "Release owner",
              body: "Who should own release?",
            }),
            inboxItem({
              id: "q-hidden",
              kind: "question",
              title: "Budget owner",
              body: "Who should own budget?",
            }),
            inboxItem({
              id: "a-visible",
              kind: "approval",
              approval_id: "ap-release",
              title: "Release exception approval",
              read_at: 1,
            }),
            inboxItem({
              id: "r-visible",
              kind: "review",
              title: "Release task",
              task_id: "task-release",
              read_at: 1,
            }),
            inboxItem({
              id: "m-visible",
              kind: "review",
              title: "Release checklist",
              task_id: undefined,
            }),
            inboxItem({
              id: "r-hidden",
              kind: "review",
              title: "Budget task",
              task_id: "task-budget",
            }),
          ],
          unread_count: 5,
          needs_count: 3,
        }),
        "inbox.answer": (params) => {
          answered.push(String(params.item_id));
          return { item: inboxItem({ id: String(params.item_id), done_at: Date.now() }) };
        },
        "inbox.mark_read": (params) => {
          marked.push(String(params.item_id));
          return { marked: 1 };
        },
      },
    });

    const search = await screen.findByRole("searchbox", { name: "Search inbox items" });
    await user.type(search, "release");
    expect(await screen.findByText("Showing 4 of 6 items.")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Mark all read" })).toBeNull();

    const needs = screen.getByTestId("inbox-needs-list");
    const approvalLink = within(needs).getByRole("link", { name: "Open approval" });
    expect(approvalLink).toHaveAttribute("href", "/approvals/ap-release");
    await user.type(within(needs).getByRole("textbox", { name: "Answer Release owner" }), "Ada");
    await user.click(within(needs).getByRole("button", { name: "Send" }));
    await waitFor(() => expect(answered).toEqual(["q-visible"]));

    const earlier = screen.getByTestId("inbox-earlier-active");
    const taskLink = within(earlier).getByRole("link", { name: "Open task" });
    expect(taskLink).toHaveAttribute("href", "/tasks/task-release");

    const toRead = screen.getByTestId("inbox-toread-list");
    await user.click(within(toRead).getByRole("button", { name: "Mark read" }));
    await waitFor(() => expect(marked).toEqual(["m-visible"]));
    expect(screen.getByText("Budget task")).not.toBeVisible();
  });

  it("preserves DecisionCard and RunFeedbackBar drafts across filtering while hiding nonmatches", async () => {
    const user = userEvent.setup();
    await renderInShell({
      entry: "/inbox",
      routes: [{ path: "inbox", element: <InboxPage /> }],
      serverApiLevel: UI_BLOCKS_API_LEVEL,
      handlers: {
        "agents.list": () => ({ agents: [ADA] }),
        "skills.run_context": () => ({
          used_skills: [
            {
              id: "use-1",
              skill_path: "skills/release-checklist.md",
              run_id: "run-1",
              task_id: "task-1",
              agent_id: ADA.id,
              created_at: Date.now() - 10_000,
            },
          ],
          recent_feedback: [],
        }),
        "inbox.list": () => ({
          items: [
            inboxItem({
              id: "dec-1",
              kind: "decision",
              title: "Release target",
              body: "Pick rollout settings.",
              options: [],
            }),
            inboxItem({
              id: "run-1",
              kind: "review",
              title: "Release run",
              body: "Run complete.",
              run_id: "run-1",
              task_id: "task-1",
            }),
            inboxItem({
              id: "other-1",
              kind: "note",
              title: "Budget update",
              body: "Finance review pending.",
            }),
          ],
          unread_count: 3,
          needs_count: 1,
        }),
        "ui_blocks.list": () => [
          {
            id: "blk-dec-1",
            company_id: COMPANY.id,
            run_id: "run-1",
            task_id: "task-1",
            comment_id: null,
            assistant_thread_id: null,
            assistant_message_id: null,
            agent_id: ADA.id,
            inbox_item_id: "dec-1",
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
                  max_len: 80,
                  required: true,
                },
              ],
              submit_label: "Confirm rollout",
            },
            resolution: null,
            created_at: Date.now() - 60_000,
            resolved_at: null,
          },
        ],
      },
    });

    const needs = await screen.findByTestId("inbox-needs-list");
    await user.click(within(needs).getByRole("radio", { name: /US East/i }));
    await user.click(within(needs).getByRole("checkbox", { name: "Smoke tests" }));
    await user.type(within(needs).getByRole("textbox", { name: /Release note/i }), "ship with canary");

    const toRead = screen.getByTestId("inbox-toread-list");
    await user.click(within(toRead).getByRole("button", { name: "Details" }));
    const feedback = await within(toRead).findByTestId("run-feedback-bar");
    await user.click(within(feedback).getByRole("button", { name: "Save as skill" }));
    await user.clear(within(feedback).getByLabelText("Name"));
    await user.type(within(feedback).getByLabelText("Name"), "Release runbook");
    await user.click(within(feedback).getByRole("button", { name: /Fix skill/i }));
    await user.type(within(feedback).getByLabelText("Correction note"), "Use smaller canary first");

    const search = screen.getByRole("searchbox", { name: "Search inbox items" });
    const kind = screen.getByRole("combobox", { name: "Filter inbox by kind" });
    await user.type(search, "budget");
    expect(await screen.findByText(/Showing \d+ of 3 items\./)).toBeInTheDocument();
    expect(screen.getByTestId("inbox-needs-list")).not.toBeVisible();
    expect(screen.getByTestId("inbox-toread-list")).toBeVisible();
    expect(screen.queryByLabelText("Release note")).toBeNull();
    expect(screen.queryByRole("button", { name: "Mark all read" })).toBeNull();

    await user.selectOptions(kind, "review");
    expect(await screen.findByText(/Showing \d+ of 3 items\./)).toBeInTheDocument();
    expect(screen.getByTestId("inbox-needs-list")).not.toBeVisible();

    await user.click(screen.getByRole("button", { name: "Reset filters" }));
    expect(await screen.findByText("1 needs you, 2 to read.")).toBeInTheDocument();
    expect(within(screen.getByTestId("inbox-needs-list")).getByRole("radio", { name: /US East/i })).toBeChecked();
    expect(within(screen.getByTestId("inbox-needs-list")).getByRole("checkbox", { name: "Smoke tests" })).toBeChecked();
    expect(within(screen.getByTestId("inbox-needs-list")).getByRole("textbox", { name: /Release note/i })).toHaveValue(
      "ship with canary",
    );

    const feedbackAfter = within(screen.getByTestId("inbox-toread-list")).getByTestId("run-feedback-bar");
    expect(within(feedbackAfter).getByLabelText("Correction note")).toHaveValue(
      "Use smaller canary first",
    );
  });

  it("strips internal UUIDs and collapses long verbose items behind Details", async () => {
    const user = userEvent.setup();
    const uuid = "01a26593-a2bb-76c1-a163-b9a4dd632a28";
    const teamUuid = "01a25e26-15df-73c0-8dac-3032b140c834";
    const adaWithUuid = { ...ADA, id: uuid };
    const verboseBody = [
      `**Updated ${ADA.name} (\`${uuid}\`) in Staff (\`${teamUuid}\`).**`,
      "",
      "### Details",
      `- Assigned directly to \`${uuid}\`.`,
      "",
      "```diff",
      "diff --git a/README.md b/README.md",
      "+Full patch line",
      "```",
    ].join("\n");

    await renderInShell({
      entry: "/inbox",
      routes: [{ path: "inbox", element: <InboxPage /> }],
      serverApiLevel: SKILLS_API_LEVEL,
      handlers: {
        "agents.list": () => ({ agents: [adaWithUuid] }),
        "inbox.list": () => ({
          items: [
            inboxItem({
              id: "rev-long",
              kind: "in_review",
              source: "system",
              agent_id: uuid,
              title: `Review for ${ADA.name} (${uuid})`,
              body: verboseBody,
            }),
          ],
          unread_count: 1,
          needs_count: 0,
        }),
      },
    });

    const list = await screen.findByTestId("inbox-toread-list");
    expect(within(list).getByText(`Review for ${ADA.name}`)).toBeInTheDocument();
    expect(within(list).getByText(`Updated ${ADA.name} in Staff.`)).toBeInTheDocument();
    expect(list.textContent).not.toContain(uuid);
    expect(list.textContent).not.toContain(teamUuid);
    expect(list.textContent).not.toContain("Full patch line");

    await user.click(within(list).getByRole("button", { name: "Details" }));
    expect(within(list).getByText(/Full patch line/)).toBeInTheDocument();
    expect(within(list).getByText(`Assigned directly to ${ADA.name}.`)).toBeInTheDocument();
    expect(list.textContent).not.toContain(uuid);

    await user.click(within(list).getByRole("button", { name: "Hide details" }));
    expect(list.textContent).not.toContain("Full patch line");
  });

  it("tucks RunFeedbackBar and duplicate body inside Details on To read and Needs you cards", async () => {
    const user = userEvent.setup();

    await renderInShell({
      entry: "/inbox",
      routes: [{ path: "inbox", element: <InboxPage /> }],
      serverApiLevel: SKILLS_API_LEVEL,
      handlers: {
        "agents.list": () => ({ agents: [ADA] }),
        "skills.run_context": () => ({ used: [], recent_feedback: [] }),
        "inbox.list": () => ({
          items: [
            inboxItem({
              id: "dup-run",
              kind: "in_review",
              source: "system",
              run_id: "run-1",
              title: "Launch checklist",
              body: "Launch checklist",
            }),
            inboxItem({
              id: "short-run",
              kind: "note",
              source: "agent",
              run_id: "run-2",
              title: "DNS updated",
              body: "Propagation finished cleanly.",
            }),
            inboxItem({
              id: "needs-dec",
              kind: "decision",
              source: "agent",
              run_id: "run-3",
              title: "Pick a tier",
              body: "Starter or Pro?",
              options: ["Starter", "Pro"],
            }),
          ],
          unread_count: 3,
          needs_count: 1,
        }),
      },
    });

    const toRead = await screen.findByTestId("inbox-toread-list");
    const needs = await screen.findByTestId("inbox-needs-list");

    // Collapsed cards never render RunFeedbackBar inline.
    expect(within(toRead).queryByTestId("run-feedback-bar")).toBeNull();
    expect(within(needs).queryByTestId("run-feedback-bar")).toBeNull();

    // Duplicate body is omitted when it repeats the title.
    expect(within(toRead).getAllByText("Launch checklist")).toHaveLength(1);

    // Inline decision buttons stay visible without expanding.
    expect(within(needs).getByRole("button", { name: "Starter" })).toBeInTheDocument();
    expect(within(needs).getByRole("button", { name: "Pro" })).toBeInTheDocument();

    // Even a short item with a run_id exposes Details to access RunFeedbackBar.
    const detailButtons = within(toRead).getAllByRole("button", { name: "Details" });
    expect(detailButtons).toHaveLength(2);
    await user.click(detailButtons[0]!);
    expect(await within(toRead).findByTestId("run-feedback-bar")).toBeInTheDocument();
    expect(within(toRead).getByRole("button", { name: "Thumbs up" })).toBeInTheDocument();

    await user.click(within(toRead).getByRole("button", { name: "Hide details" }));
    expect(within(toRead).queryByTestId("run-feedback-bar")).toBeNull();
  });

  it("cleans UUIDs from displayed decision option buttons while submitting the raw choice", async () => {
    const user = userEvent.setup();
    const uuid = "01a26593-a2bb-76c1-a163-b9a4dd632a28";
    const rawOption = `Assign ${ADA.name} (${uuid})`;
    const adaWithUuid = { ...ADA, id: uuid };
    const answered: Array<Record<string, unknown>> = [];

    await renderInShell({
      entry: "/inbox",
      routes: [{ path: "inbox", element: <InboxPage /> }],
      serverApiLevel: SKILLS_API_LEVEL,
      handlers: {
        "agents.list": () => ({ agents: [adaWithUuid] }),
        "inbox.list": () => ({
          items: [
            inboxItem({
              id: "dec-uuid",
              kind: "decision",
              title: "Who should take this?",
              body: "Pick an owner.",
              options: [rawOption, "Skip"],
            }),
          ],
          unread_count: 1,
          needs_count: 1,
        }),
        "inbox.answer": (params) => {
          answered.push(params);
          return { item: inboxItem({ id: "dec-uuid", done_at: Date.now() }) };
        },
      },
    });

    const needsList = await screen.findByTestId("inbox-needs-list");
    expect(needsList.textContent).not.toContain(uuid);
    await user.click(within(needsList).getByRole("button", { name: `Assign ${ADA.name}` }));
    await waitFor(() => {
      expect(answered).toHaveLength(1);
      expect(answered[0]).toMatchObject({ item_id: "dec-uuid", choice: rawOption });
    });
  });

  it("saves the routine Tell me setting in place", async () => {
    const user = userEvent.setup();
    let routine = { ...ROUTINE };
    const updates: Array<Record<string, unknown>> = [];

    await renderInShell({
      entry: "/routines/r-1",
      routes: [{ path: "routines/:routineId", element: <RoutineDetailPage /> }],
      serverApiLevel: INBOX_API_LEVEL,
      handlers: {
        "agents.list": () => ({ agents: [ADA] }),
        "routines.list": () => ({ routines: [routine] }),
        "routines.update": (params) => {
          updates.push(params);
          routine = { ...routine, notify: (params.notify as Routine["notify"]) ?? routine.notify };
          return { routine };
        },
      },
    });

    const main = screen.getByRole("main");
    const lineBtn = await within(main).findByRole("button", { name: /^Tell me/ });
    expect(lineBtn).toHaveTextContent("Each time");
    await user.click(lineBtn);

    const select = within(main).getByRole("combobox", { name: "Tell me" });
    await user.selectOptions(select, "only_when_needed");
    await user.click(within(main).getByRole("button", { name: "Save" }));

    await waitFor(() => {
      expect(updates).toHaveLength(1);
      expect(updates[0]).toMatchObject({ routine_id: "r-1", notify: "only_when_needed" });
    });
  });

  it("expands on card click, keeps expanded panel interactive without collapsing, and respects aria-controls", async () => {
    const user = userEvent.setup();
    const marked: string[] = [];

    await renderInShell({
      entry: "/inbox",
      routes: [{ path: "inbox", element: <InboxPage /> }],
      serverApiLevel: SKILLS_API_LEVEL,
      handlers: {
        "agents.list": () => ({ agents: [ADA] }),
        "skills.run_context": () => ({ used: [], recent_feedback: [] }),
        "inbox.mark_read": (params) => {
          marked.push(String(params.item_id));
          return { marked: 1 };
        },
        "inbox.list": () => ({
          items: [
            inboxItem({
              id: "expand-1",
              kind: "note",
              source: "agent",
              run_id: "run-10",
              title: "Release notes",
              body: "Check [PR #42](https://example.com/42) with **qa\\_bot**.",
            }),
          ],
          unread_count: 1,
          needs_count: 0,
        }),
      },
    });

    const list = await screen.findByTestId("inbox-toread-list");
    const card = list.querySelector("li.inbox-item")!;
    expect(card).toHaveAttribute("data-expandable", "true");
    expect(card).toHaveAttribute("data-has-details", "true");

    // Collapsed preview strips Markdown and backslash escapes cleanly.
    expect(within(list).getByText("Check PR #42 with qa_bot.")).toBeInTheDocument();
    expect(list.textContent).not.toContain("\\_");

    const detailsBtn = within(list).getByRole("button", { name: "Details" });
    expect(detailsBtn).toHaveAttribute("aria-expanded", "false");
    expect(detailsBtn).toHaveAttribute("aria-controls", "inbox-details-expand-1");

    // Clicking Mark read button does NOT expand the card.
    await user.click(within(list).getByRole("button", { name: "Mark read" }));
    expect(marked).toEqual(["expand-1"]);
    expect(within(list).queryByTestId("run-feedback-bar")).toBeNull();

    // Clicking the card title expands it.
    await user.click(within(list).getByText("Release notes"));
    expect(card).not.toHaveAttribute("data-expandable");
    const expandedPanel = document.getElementById("inbox-details-expand-1");
    expect(expandedPanel).not.toBeNull();
    expect(await within(list).findByTestId("run-feedback-bar")).toBeInTheDocument();

    // Clicking inside the expanded panel does NOT collapse the card.
    await user.click(expandedPanel!);
    expect(within(list).getByTestId("run-feedback-bar")).toBeInTheDocument();

    // Clicking Hide details collapses it.
    await user.click(within(list).getByRole("button", { name: "Hide details" }));
    expect(within(list).queryByTestId("run-feedback-bar")).toBeNull();
  });

  it("hides Details on older servers without skills support and supports inline skill_proposal Approve/Reject", async () => {
    const user = userEvent.setup();
    const approved: string[] = [];
    const rejected: string[] = [];

    await renderInShell({
      entry: "/inbox",
      routes: [{ path: "inbox", element: <InboxPage /> }],
      serverApiLevel: INBOX_API_LEVEL,
      handlers: {
        "agents.list": () => ({ agents: [ADA] }),
        "memory.approve": (params) => {
          approved.push(String(params.proposal_id));
          return { proposal: { id: params.proposal_id } };
        },
        "memory.reject": (params) => {
          rejected.push(String(params.proposal_id));
          return { proposal: { id: params.proposal_id } };
        },
        "inbox.list": () => ({
          items: [
            inboxItem({
              id: "old-srv-run",
              kind: "note",
              source: "system",
              run_id: "run-99",
              title: "Launch checklist",
              body: "Launch checklist",
            }),
            inboxItem({
              id: "prop-1",
              kind: "skill_proposal",
              source: "system",
              proposal_id: "p-1",
              title: "Update skills/deploy.md",
              body: "Add rollback note.",
            }),
            inboxItem({
              id: "prop-2",
              kind: "skill_proposal",
              source: "system",
              proposal_id: "p-2",
              title: "Update skills/test.md",
              body: "Add smoke test.",
            }),
          ],
          unread_count: 1,
          needs_count: 2,
        }),
      },
    });

    const toRead = await screen.findByTestId("inbox-toread-list");
    expect(within(toRead).queryByRole("button", { name: "Details" })).toBeNull();

    const needs = await screen.findByTestId("inbox-needs-list");
    const approveButtons = within(needs).getAllByRole("button", { name: "Approve" });
    const rejectButtons = within(needs).getAllByRole("button", { name: "Reject" });
    await user.click(approveButtons[0]!);
    await user.click(rejectButtons[1]!);

    await waitFor(() => {
      expect(approved).toEqual(["p-1"]);
      expect(rejected).toEqual(["p-2"]);
    });

    // At most one main button on screen even with multiple skill proposals.
    expect(document.querySelectorAll(".btn-main")).toHaveLength(1);
  });

  it("renders flat cards only for Needs you, rows for To read/Earlier, and never tags non-questions as Question", async () => {
    await renderInShell({
      entry: "/inbox",
      routes: [{ path: "inbox", element: <InboxPage /> }],
      serverApiLevel: SKILLS_API_LEVEL,
      handlers: {
        "agents.list": () => ({ agents: [ADA] }),
        "inbox.list": () => ({
          items: [
            inboxItem({
              id: "dec-1",
              kind: "decision",
              title: "Launch tier",
              body: "Pick one.",
              options: ["Starter", "Pro"],
            }),
            inboxItem({
              id: "rev-1",
              kind: "review",
              title: "Check release draft",
              body: "Ready to check.",
            }),
            inboxItem({
              id: "note-1",
              kind: "note",
              source: "system",
              title: "Webhook deploy",
              body: "Blocked on upstream 503.",
            }),
            inboxItem({
              id: "old-1",
              kind: "in_review",
              source: "system",
              title: "Past PR",
              body: "Merged.",
              read_at: Date.now() - 1000,
              done_at: Date.now() - 1000,
            }),
          ],
          unread_count: 3,
          needs_count: 1,
        }),
      },
    });

    const needsList = await screen.findByTestId("inbox-needs-list");
    const toReadList = screen.getByTestId("inbox-toread-list");
    const earlier = screen.getByTestId("inbox-earlier");

    expect(needsList).toHaveAttribute("data-kind", "needs");
    expect(toReadList).toHaveAttribute("data-kind", "rows");
    expect(earlier.querySelector("ul.inbox-list")).toHaveAttribute("data-kind", "rows");

    // No false "Question" label anywhere when no item has kind === "question".
    expect(within(needsList).queryByText("Question")).toBeNull();
    expect(within(toReadList).queryByText("Question")).toBeNull();
    expect(within(needsList).getByText("Decision")).toBeInTheDocument();
    expect(within(toReadList).getByText("Review")).toBeInTheDocument();
    expect(within(toReadList).getByText("Note")).toBeInTheDocument();
    expect(screen.getByText("1 needs you, 2 to read.")).toBeInTheDocument();
  });

  it("renders action_needed under Needs you with Action needed label and inline reply", async () => {
    const user = userEvent.setup();
    const answered: Array<Record<string, unknown>> = [];
    let items: InboxItem[] = [
      inboxItem({
        id: "act-1",
        kind: "action_needed",
        source: "system",
        title: "Start local Postgres",
        body: "Docker Postgres is stopped on port 5432.",
      }),
    ];

    await renderInShell({
      entry: "/inbox",
      routes: [{ path: "inbox", element: <InboxPage /> }],
      serverApiLevel: SKILLS_API_LEVEL,
      handlers: {
        "agents.list": () => ({ agents: [ADA] }),
        "inbox.list": () => ({
          items,
          unread_count: items.filter((i) => i.read_at == null && i.done_at == null).length,
          needs_count: items.filter((i) => i.done_at == null && i.kind === "action_needed").length,
        }),
        "inbox.answer": (params) => {
          answered.push(params);
          items = items.map((i) =>
            i.id === params.item_id ? { ...i, read_at: Date.now(), done_at: Date.now() } : i,
          );
          return { item: items[0] };
        },
      },
    });

    const needsList = await screen.findByTestId("inbox-needs-list");
    expect(within(needsList).getByText("Action needed")).toBeInTheDocument();
    expect(within(needsList).queryByText("Question")).toBeNull();
    expect(within(needsList).getByText("Start local Postgres")).toBeInTheDocument();

    const input = within(needsList).getByRole("textbox", { name: "Reply to Start local Postgres" });
    await user.type(input, "Started Postgres on 5432.");
    await user.click(within(needsList).getByRole("button", { name: "Send" }));

    await waitFor(() => {
      expect(answered).toHaveLength(1);
      expect(answered[0]).toMatchObject({
        item_id: "act-1",
        body: "Started Postgres on 5432.",
      });
    });
  });

  it("renders bot_file under Needs you without inline reply and opens the agent page at that file", async () => {
    const user = userEvent.setup();
    const marked: Array<Record<string, unknown>> = [];
    const fileItem = inboxItem({
      id: "bf-1",
      kind: "bot_file",
      source: "system",
      title: "Ada's instructions were changed outside zerohead",
      body: "Ada keeps using the text saved in zerohead until you decide.",
      task_id: undefined,
      bot_file_path: "soul.md",
    });

    const { router } = await renderInShell({
      entry: "/inbox",
      routes: [
        { path: "inbox", element: <InboxPage /> },
        { path: "agents/:agentId", element: <div>Agent target</div> },
      ],
      serverApiLevel: 72,
      handlers: {
        "agents.list": () => ({ agents: [ADA] }),
        "inbox.list": () => ({ items: [fileItem], unread_count: 1, needs_count: 1 }),
        "inbox.mark_read": (params) => {
          marked.push(params);
          return { items: [{ ...fileItem, read_at: Date.now() }] };
        },
      },
    });

    const needsList = await screen.findByTestId("inbox-needs-list");
    expect(within(needsList).getByText("Agent file")).toBeInTheDocument();
    expect(
      within(needsList).getByText("Ada's instructions were changed outside zerohead"),
    ).toBeInTheDocument();
    expect(within(needsList).queryByRole("textbox")).toBeNull();
    expect(screen.getByRole("option", { name: "Agent file" })).toBeInTheDocument();

    await user.click(within(needsList).getByRole("button", { name: "Look at it" }));
    await waitFor(() => {
      expect(marked).toHaveLength(1);
      expect(router.state.location.pathname).toBe(`/agents/${ADA.id}`);
      expect(router.state.location.search).toBe("?file=soul.md");
    });
  });
});
