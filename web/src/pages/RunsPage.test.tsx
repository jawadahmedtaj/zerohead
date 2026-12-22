import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { createMemoryRouter, RouterProvider } from "react-router";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiProvider } from "../api/provider";
import type { Agent, Approval, Run } from "../api/types";
import { ZeroheadClient } from "../api/ws";
import { AppShell } from "../components/AppShell";
import { FakeWebSocket } from "../test/fakeSocket";
import { ADA, COMPANY, NEVER_ANSWERED, RpcFailure, type RpcHandlers, renderInShell } from "../test/harness";
import { RunsPage } from "./RunsPage";

const MIN = 60_000;
const NOW = Date.now();
const BO: Agent = { ...ADA, id: "agent-2", name: "Bo", title: "Designer" };

function run(id: string, status: Run["status"], extra: Partial<Run> = {}): Run {
  const going = status === "running" || status === "queued";
  return {
    id,
    agent_id: ADA.id,
    task_id: "task-1",
    status,
    started_at: status === "queued" ? null : NOW - 5 * MIN,
    finished_at: going ? null : NOW - MIN,
    exit_code: null,
    error: null,
    session_id: null,
    result_text: null,
    input_tokens: null,
    output_tokens: null,
    cost_e7: null,
    created_at: NOW - 5 * MIN,
    updated_at: NOW - MIN,
    ...extra,
  };
}

const task = (id: string, number: number, title: string) => ({
  id,
  number,
  title,
  description: "",
  status: "in_progress",
  kind: "work",
  priority: "medium",
  project_id: null,
  assignee_agent_id: ADA.id,
  parent_task_id: null,
  created_by: "user",
  checkout_run_id: null,
  blocked_by: [],
  created_at: 1,
  updated_at: 1,
});

const ASKED = {
  id: "ap-1",
  agent_id: ADA.id,
  run_id: "run-asked",
  task_id: "task-1",
  kind: "action",
  title: "Run the migration",
  details: "",
  status: "pending",
  created_at: NOW - 2 * MIN,
  updated_at: NOW - 2 * MIN,
} as unknown as Approval;

const RUNS: Run[] = [
  run("run-going", "running", { agent_id: BO.id, task_id: "task-2" }),
  run("run-asked", "succeeded", { result_text: "I am asking first.", cost_e7: 2_941_000 }),
  run("run-done", "succeeded", { result_text: "Fixed.\nAll 14 tests pass.", cost_e7: 3_812_000 }),
  run("run-failed", "failed", { seen_at: null, error: "exited with code 1: error: no database\nerror: gave up" }),
  run("run-alone", "cancelled", { task_id: null }),
];

const FULL: RpcHandlers = {
  "agents.list": () => ({ agents: [ADA, BO] }),
  "tasks.list": () => ({ tasks: [task("task-1", 1, "Fix the login redirect"), task("task-2", 2, "Redesign the footer")] }),
  "runs.list": (p) => ({ runs: p.unseen_failed ? [RUNS[3]] : RUNS }),
  "approvals.list": () => ({ approvals: [ASKED] }),
  "runs.log": () => ({
    entries: [{ seq: 1, at: 1, event: { type: "tool_call", name: "Bash", summary: "npm run build" } }],
  }),
};

const ROUTES = [
  { path: "runs", element: <RunsPage /> },
  { path: "runs/:runId", element: <div>Run page</div> },
];

async function runs(handlers: RpcHandlers, entry = "/runs") {
  return renderInShell({ entry, routes: ROUTES, handlers });
}

const main = () => screen.getByRole("main");
const title = () => within(main()).getByRole("heading", { level: 1 });
const rows = () => Array.from(main().querySelectorAll<HTMLElement>("a.task-row"));
const rowOf = (href: string) => rows().find((r) => r.getAttribute("href") === href)!;

afterEach(() => window.localStorage.clear());

describe("Runs", () => {
  it("says there are no runs yet, in a sentence", async () => {
    await runs({});
    await waitFor(() => expect(title()).toHaveTextContent("No runs yet."));
    expect(main()).toHaveTextContent("A run starts when an agent has a task, or when you press Run now.");
    expect(rows()).toHaveLength(0);
    // The title says it: no empty list (a line with nothing under it) is drawn.
    expect(main().querySelector(".task-list")).toBeNull();
  });

  it("says what is happening while it loads, and when it could not load", async () => {
    await runs({ "runs.list": () => NEVER_ANSWERED });
    expect(title()).toHaveTextContent("One moment.");
    expect(within(main()).getByText("Loading your runs.")).toBeInTheDocument();
    expect(main().querySelector(".task-list")).toBeNull();
    window.localStorage.clear();
  });

  it("shows the Runs heading and offline subtitle when disconnected", async () => {
    window.localStorage.setItem("zerohead.device_token", "tok-1");
    window.localStorage.setItem("zerohead.active_company_id", COMPANY.id);
    const client = new ZeroheadClient({ createSocket: () => new FakeWebSocket() });
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const router = createMemoryRouter(
      [{ element: <AppShell companies={[COMPANY]} />, children: ROUTES }],
      { initialEntries: ["/runs"] },
    );
    render(
      <QueryClientProvider client={queryClient}>
        <ApiProvider client={client}>
          <RouterProvider router={router} />
        </ApiProvider>
      </QueryClientProvider>,
    );
    expect(await within(main()).findByText("Offline — cannot load runs")).toBeInTheDocument();
    expect(title()).toHaveTextContent("Runs");
    expect(
      within(main()).getByText("Not connected to zerohead yet, so there is nothing to show."),
    ).toBeInTheDocument();
  });

  it("says that no run matches the filters, once, and not that there are no runs yet", async () => {
    await runs({ ...FULL, "runs.list": (p) => ({ runs: p.agent_id === BO.id ? [] : RUNS }) }, `/runs?agent=${BO.id}`);
    await waitFor(() => expect(title()).toHaveTextContent("No run matches these filters."));
    expect(main()).not.toHaveTextContent("No runs yet.");
    expect(main()).not.toHaveTextContent("A run starts when an agent has a task");
    expect(within(main()).getAllByText("No run matches these filters.")).toHaveLength(1);
    expect(main().querySelector(".task-list")).toBeNull();
    // The way out is on the screen, drawn as the Tasks list draws it.
    expect(within(main()).getByRole("button", { name: "Clear filters" })).toHaveClass("btn", "btn-plain");
  });

  it("says when it could not load", async () => {
    await runs({
      "runs.list": () => {
        throw new RpcFailure("internal", "the database is locked");
      },
    });
    expect(await within(main()).findByText("the database is locked")).toBeInTheDocument();
  });

  it("titles the list with the failure nobody opened, and each row is a link that says its run", async () => {
    const { calls } = await runs(FULL);
    await waitFor(() => expect(rows()).toHaveLength(5));
    expect(title()).toHaveTextContent("One run failed.");
    expect(title().querySelector("u")).toHaveTextContent("One run");
    // The run that ended by asking has not finished: its request waits.
    expect(main()).toHaveTextContent("One run is going. One finished today.");

    // Going: who on what, the live step, for how long, when it started.
    const going = rowOf("/runs/run-going");
    expect(going.querySelector(".task-title")).toHaveTextContent("Bo on Redesign the footer");
    await waitFor(() => expect(going.querySelector(".task-sub")).toHaveTextContent("Building the project."));
    expect(going.querySelector(".task-sub")).toHaveAttribute("title", "Building the project.");
    expect(going.querySelector(".task-state")).toHaveTextContent("Running, 5 min");
    expect(going.querySelector('.task-state .dot[data-tone="alive"]')).not.toBeNull();
    expect(going.querySelector(".task-at")!.textContent).toMatch(/^\d\d:\d\d$/);
    expect(going.querySelector(".task-cost")).toHaveTextContent("");
    expect(going.querySelector(".task-cost")).toHaveAttribute("aria-hidden", "true");

    // It ended by asking: the question, in place of its answer.
    const asked = rowOf("/runs/run-asked");
    expect(asked.querySelector(".task-sub")).toHaveTextContent("Asked you to approve: Run the migration.");
    expect(asked.querySelector(".task-state")).toHaveTextContent("Ended, 4 min");
    expect(asked.querySelector(".task-cost")).toHaveTextContent("$0.30");
    expect(asked.querySelector(".task-cost")).not.toHaveAttribute("aria-hidden");

    // Finished: the answer on one line.
    const done = rowOf("/runs/run-done");
    expect(done.querySelector(".task-sub")).toHaveTextContent("Fixed. All 14 tests pass.");
    expect(done.querySelector(".task-state")).toHaveTextContent("Finished, 4 min");

    // Failed and not opened: amber, with the first line of why. No price is made up.
    const failed = rowOf("/runs/run-failed");
    expect(failed.querySelector(".task-sub")).toHaveTextContent("error: no database");
    expect(failed.querySelector(".task-state")).toHaveTextContent("Failed, 4 min");
    expect(failed.querySelector(".task-state")).toHaveAttribute("data-tone", "you");
    expect(failed).not.toHaveTextContent("$");

    // A run with no task says so, and was stopped.
    const alone = rowOf("/runs/run-alone");
    expect(alone.querySelector(".task-title")).toHaveTextContent("Ada, with no task");
    expect(alone.querySelector(".task-state")).toHaveTextContent("Stopped, 4 min");

    // Only the run that is going has its log read; the list marks nothing seen and cancels nothing.
    expect(calls.filter((c) => c.method === "runs.log").map((c) => c.params.run_id)).toEqual(["run-going"]);
    expect(calls.some((c) => c.method === "runs.mark_seen" || c.method === "runs.cancel")).toBe(false);
    // No button on a row.
    expect(within(main()).queryByRole("button", { name: /Open|Watch|Cancel|Stop/ })).toBeNull();
  });

  it("keeps the filter in the address, with how many each holds", async () => {
    const user = userEvent.setup();
    const { router } = await runs(FULL, "/runs?show=failed");
    await waitFor(() => expect(rows()).toHaveLength(1));
    expect(rows()[0]).toHaveAttribute("href", "/runs/run-failed");
    const filters = within(main()).getByRole("navigation", { name: "Show runs" });
    expect(within(filters).getByRole("link", { name: "Failed 1" })).toHaveAttribute("aria-current", "true");
    expect(within(filters).getByRole("link", { name: "All 5" })).not.toHaveAttribute("aria-current");

    await user.click(within(filters).getByRole("link", { name: "Going 1" }));
    await waitFor(() => expect(rows()).toHaveLength(1));
    expect(router.state.location.search).toBe("?show=going");
    expect(rows()[0]).toHaveAttribute("href", "/runs/run-going");

    await user.click(within(filters).getByRole("link", { name: "All 5" }));
    await waitFor(() => expect(rows()).toHaveLength(5));
    expect(router.state.location.search).toBe("");
  });

  it("says when nothing is in a filter", async () => {
    await runs({ ...FULL, "runs.list": () => ({ runs: [RUNS[2]] }) }, "/runs?show=going");
    expect(await within(main()).findByText("No run is going.", { selector: ".home-note" })).toBeInTheDocument();
  });

  it("narrows by agent and task under More filters, asking the computer", async () => {
    const user = userEvent.setup();
    const { calls, router } = await runs(FULL);
    await waitFor(() => expect(rows()).toHaveLength(5));
    await user.click(within(main()).getByText("More filters"));
    await user.selectOptions(within(main()).getByLabelText("Filter by agent"), BO.id);
    await waitFor(() =>
      expect(calls.some((c) => c.method === "runs.list" && c.params.agent_id === BO.id && c.params.limit === 100)).toBe(true),
    );
    expect(router.state.location.search).toBe(`?agent=${BO.id}`);
    await user.selectOptions(within(main()).getByLabelText("Filter by task"), "task-2");
    await waitFor(() =>
      expect(calls.some((c) => c.method === "runs.list" && c.params.agent_id === BO.id && c.params.task_id === "task-2")).toBe(true),
    );
    await user.click(within(main()).getByRole("button", { name: "Clear filters" }));
    expect(router.state.location.search).toBe("");
  });

  it("is quiet about failures on a computer with no seen mark", async () => {
    await renderInShell({ entry: "/runs", routes: ROUTES, handlers: FULL, serverApiLevel: 1 });
    await waitFor(() => expect(rows()).toHaveLength(5));
    expect(title()).toHaveTextContent("One run is going.");
    expect(rowOf("/runs/run-failed").querySelector(".task-state")).not.toHaveAttribute("data-tone");
  });

  it("toggles data-wide-cost and data-wide-at independently and clears them when wide rows are filtered out", async () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(new Date(2026, 4, 15, 12, 0, 0));
    try {
      const user = userEvent.setup();
      const now = Date.now();
      const older = now - 3 * 24 * 60 * MIN;
      const estToday = run("run-est-today", "failed", {
        started_at: now - 10 * MIN,
        finished_at: now - 8 * MIN,
        created_at: now - 10 * MIN,
        updated_at: now - 8 * MIN,
        estimated_cost_e7: 1_234_500_000,
      });
      const pricedOlder = run("run-old-priced", "succeeded", {
        started_at: older,
        finished_at: older + 2 * MIN,
        created_at: older,
        updated_at: older + 2 * MIN,
        cost_e7: 400_000,
      });
      const plainGoing = run("run-plain-going", "running", {
        agent_id: BO.id,
        task_id: "task-2",
        started_at: now - 5 * MIN,
        created_at: now - 5 * MIN,
        updated_at: now - MIN,
      });

      // Only estimated cost (today): data-wide-cost without data-wide-at.
      await runs({
        ...FULL,
        "runs.list": () => ({ runs: [estToday, plainGoing] }),
      });
      await waitFor(() => expect(rows()).toHaveLength(2));
      expect(main().querySelector(".task-list")).toHaveAttribute("data-wide-cost", "true");
      expect(main().querySelector(".task-list")).not.toHaveAttribute("data-wide-at");
      expect(rowOf("/runs/run-est-today").querySelector(".task-cost")).toHaveTextContent("Estimated $123.45");

      // Filtering out the estimated row removes data-wide-cost.
      await user.click(within(main()).getByRole("link", { name: "Going 1" }));
      await waitFor(() => expect(rows()).toHaveLength(1));
      expect(main().querySelector(".task-list")).not.toHaveAttribute("data-wide-cost");
      expect(main().querySelector(".task-list")).not.toHaveAttribute("data-wide-at");
      cleanup();

      // Only older date (priced): data-wide-at without data-wide-cost.
      await runs({
        ...FULL,
        "runs.list": () => ({ runs: [pricedOlder, plainGoing] }),
      });
      await waitFor(() => expect(rows()).toHaveLength(2));
      expect(main().querySelector(".task-list")).toHaveAttribute("data-wide-at", "true");
      expect(main().querySelector(".task-list")).not.toHaveAttribute("data-wide-cost");

      // Filtering out the older row removes data-wide-at.
      await user.click(within(main()).getByRole("link", { name: "Going 1" }));
      await waitFor(() => expect(rows()).toHaveLength(1));
      expect(main().querySelector(".task-list")).not.toHaveAttribute("data-wide-at");
      expect(main().querySelector(".task-list")).not.toHaveAttribute("data-wide-cost");
    } finally {
      vi.useRealTimers();
    }
  });
});
