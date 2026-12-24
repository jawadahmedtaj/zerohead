import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it } from "vitest";
import type { Agent, Run, Task } from "../api/types";
import { ADA, renderInShell, type RpcHandlers } from "../test/harness";
import { AgentDetailPage } from "./AgentDetailPage";
import { AgentsPage } from "./AgentsPage";
import { HomePage } from "./HomePage";
import { RunsPage } from "./RunsPage";

// One agent with several runs at once (`plan/51` §4): it works on tasks and answers in its chat.
// The list of tasks never has the chat's task, as on a real computer; the run says what it is.

const NOW = Date.now();
const MIN = 60_000;
const BO: Agent = { ...ADA, id: "agent-2", name: "Bo", title: "Designer", created_at: 2 };

const task = (id: string, number: number, title: string): Task => ({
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
  status_version: 1,
  created_at: 1,
  updated_at: 1,
});

const run = (id: string, task_id: string | null, startedAgo: number, extra: Partial<Run> = {}): Run => ({
  id,
  agent_id: ADA.id,
  task_id,
  status: "running",
  started_at: NOW - startedAgo,
  finished_at: null,
  exit_code: null,
  error: null,
  session_id: null,
  result_text: null,
  input_tokens: null,
  output_tokens: null,
  cost_e7: null,
  created_at: NOW - startedAgo,
  updated_at: NOW - startedAgo,
  ...extra,
});

const TASKS = [task("t-login", 14, "Fix the login redirect"), task("t-prices", 15, "Check the prices")];
const LOGIN = run("run-1", "t-login", 20 * MIN);
const PRICES = run("run-2", "t-prices", 5 * MIN);
const REPLY = run("run-3", "t-chat", 2 * MIN, { purpose: "chat" });

const ROUTES = [
  { index: true, element: <HomePage /> },
  { path: "agents", element: <AgentsPage /> },
  { path: "agents/:agentId", element: <AgentDetailPage /> },
  { path: "runs", element: <RunsPage /> },
];

function open(entry: string, runs: Run[], handlers: RpcHandlers = {}) {
  return renderInShell({
    entry,
    routes: ROUTES,
    handlers: {
      "agents.list": () => ({ agents: [ADA, BO] }),
      "agents.get": () => ({ agent: ADA }),
      "tasks.list": () => ({ tasks: TASKS }),
      "runs.list": (p) => ({
        runs: p.unseen_failed ? [] : runs.filter((r) => !p.agent_id || r.agent_id === p.agent_id),
      }),
      ...handlers,
    },
  });
}

const main = () => within(screen.getByRole("main"));
const sidebar = () => within(screen.getByRole("complementary", { name: "Sidebar" }));

afterEach(() => {
  window.localStorage.clear();
  document.documentElement.removeAttribute("data-agents-state");
});

describe("an agent that answers while it works", () => {
  it("Home: one agent is at work, with a row for each run, the last to start first", async () => {
    await open("/", [LOGIN, REPLY, PRICES]);
    const running = within(await main().findByRole("region", { name: "Running now" }));
    expect(screen.getByRole("heading", { level: 1 })).toHaveTextContent("One agent is at work.");
    await waitFor(() =>
      expect(running.getAllByRole("link").map((row) => row.querySelector(".run-title")?.textContent)).toEqual([
        "Ada is answering",
        "Ada is working on Check the prices",
        "Ada is working on Fix the login redirect",
      ]),
    );
  });

  it("the sidebar and the phone's strip say all of it, and mark the agent once", async () => {
    await open("/", [LOGIN, REPLY]);
    const words = "Fix the login redirect · also answering";
    const line = await sidebar().findByTitle(words);
    expect(line).toHaveTextContent(words);
    // The end of the line has its own box, so it stays when the title is cut to fit.
    expect(line.lastElementChild?.textContent).toBe(" · also answering");
    expect(sidebar().getByRole("link", { name: `Ada: ${words}` })).toBeInTheDocument();
    // Nothing about a line that changes often is announced.
    expect(line.closest("[aria-live], [role=status]")).toBeNull();
  });

  it("Team: counts agents, and the row names the work", async () => {
    await open("/agents", [LOGIN, PRICES, REPLY]);
    const tree = within(await screen.findByRole("list", { name: "Your team" }));
    await waitFor(() =>
      expect(tree.getAllByRole("link")[0]).toHaveTextContent("Check the prices and 1 more · also answering"),
    );
    expect(screen.getByRole("heading", { level: 1 })).toHaveTextContent("One agent is at work.");
  });

  it("Runs: names each run, and calls a reply a chat and not a task", async () => {
    await open("/runs", [REPLY, LOGIN]);
    const rows = () => main().getAllByRole("link").map((l) => l.querySelector(".task-title")?.textContent);
    await waitFor(() => expect(rows()).toEqual(expect.arrayContaining(["Ada, in a chat", "Ada on Fix the login redirect"])));
    expect(screen.getByRole("heading", { level: 1 })).toHaveTextContent("Two runs are going.");
  });

  it("a computer that does not say what a run is for keeps today's words", async () => {
    await open("/", [run("run-3", "t-chat", MIN)]);
    const running = await main().findByRole("region", { name: "Running now" });
    expect(running.querySelector(".run-title")).toHaveTextContent(/^Ada is working$/);
    expect(await sidebar().findByTitle("Working")).toBeInTheDocument();
  });
});

describe("the agent's page with several runs", () => {
  const rows = () => within(main().getByRole("list", { name: "Recent runs" })).getAllByRole("listitem");

  it("stops exactly the run whose Stop was pressed, once, after a question that names it", async () => {
    const user = userEvent.setup();
    const { calls } = await open("/agents/agent-1", [REPLY, LOGIN], { "runs.cancel": () => ({}) });
    const stop = await main().findByRole("button", { name: "Stop the run on Fix the login redirect" });
    expect(main().getAllByRole("button", { name: /^Stop/ })).toHaveLength(2);
    await user.click(stop);

    const dialog = within(await screen.findByRole("dialog", { name: "Stop Ada's run?" }));
    expect(dialog.getByText(/Its run on Fix the login redirect ends now\./)).toHaveTextContent(
      "What it changed so far stays. Ada's other run goes on.",
    );
    // It starts on Go back: nothing was sent yet.
    expect(dialog.getByRole("button", { name: "Go back" })).toHaveFocus();
    expect(calls.filter((c) => c.method === "runs.cancel")).toEqual([]);
    await user.click(dialog.getByRole("button", { name: "Stop the run" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(calls.filter((c) => c.method === "runs.cancel").map((c) => c.params)).toEqual([
      { company_id: "comp-1", run_id: "run-1" },
    ]);
  });

  it("stops the reply and leaves the work", async () => {
    const user = userEvent.setup();
    const { calls } = await open("/agents/agent-1", [REPLY, LOGIN], { "runs.cancel": () => ({}) });
    await user.click(await main().findByRole("button", { name: /^Stop the reply that started at/ }));
    const dialog = within(await screen.findByRole("dialog", { name: "Stop Ada's reply?" }));
    await user.click(dialog.getByRole("button", { name: "Stop the reply" }));
    await waitFor(() =>
      expect(calls.filter((c) => c.method === "runs.cancel").map((c) => c.params.run_id)).toEqual(["run-3"]),
    );
  });

  it("goes on naming the pressed run when another one starts while the question is open", async () => {
    const user = userEvent.setup();
    const runs = [LOGIN];
    const { calls, emit } = await open("/agents/agent-1", runs, { "runs.cancel": () => ({}) });
    await user.click(await main().findByRole("button", { name: "Stop the run on Fix the login redirect" }));
    const dialog = within(await screen.findByRole("dialog"));
    expect(dialog.queryByText(/other run/)).toBeNull();
    runs.unshift(REPLY);
    await emit("run.started", { run: REPLY });
    expect(await dialog.findByText(/Its run on Fix the login redirect ends now\..*Ada's other run goes on\./)).toBeInTheDocument();
    await user.click(dialog.getByRole("button", { name: "Stop the run" }));
    await waitFor(() =>
      expect(calls.filter((c) => c.method === "runs.cancel").map((c) => c.params.run_id)).toEqual(["run-1"]),
    );
  });

  it("keeps a long run on the page when newer replies would push it out of the list", async () => {
    const replies = Array.from({ length: 20 }, (_, i) =>
      run(`run-9${String(i).padStart(2, "0")}`, "t-chat", MIN, { purpose: "chat", status: "succeeded", finished_at: NOW }),
    );
    await open("/agents/agent-1", [], {
      // The agent's own list ends before the long run; the company's newest runs still have it.
      "runs.list": (p) => ({ runs: p.unseen_failed ? [] : p.agent_id ? replies : [...replies, LOGIN] }),
    });
    await main().findByRole("button", { name: "Stop the run on Fix the login redirect" });
    expect(rows()).toHaveLength(5);
    expect(rows()[0]).toHaveTextContent("Fix the login redirect");
    expect(rows()[1]).toHaveTextContent("A reply in a chat");
    expect(main().getAllByRole("button", { name: /^Stop/ })).toHaveLength(1);
  });

  it("offers no Stop for a run that has not started or that ended", async () => {
    const queued = run("run-5", "t-prices", MIN, { status: "queued", started_at: null });
    const ended = run("run-4", "t-login", MIN, { status: "succeeded", finished_at: NOW });
    await open("/agents/agent-1", [queued, ended]);
    await waitFor(() => expect(rows()).toHaveLength(2));
    expect(main().queryByRole("button", { name: /^Stop/ })).toBeNull();
  });

  it("offers no Stop on an archived agent's page", async () => {
    await open("/agents/agent-1", [LOGIN], { "agents.get": () => ({ agent: { ...ADA, archived_at: NOW } }) });
    await waitFor(() => expect(rows()).toHaveLength(1));
    expect(main().queryByRole("button", { name: /^Stop/ })).toBeNull();
  });
});
