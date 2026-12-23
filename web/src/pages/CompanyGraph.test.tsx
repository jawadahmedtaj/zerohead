import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import type { Task } from "../api/types";
import { useApi } from "../api/provider";
import { agentOf, largeCompany, projectOf, taskOf, teamOf } from "../test/companyGraph";
import { COMPANY, NEVER_ANSWERED, RpcFailure, renderInShell, type RpcHandlers } from "../test/harness";
import { AgentsPage } from "./AgentsPage";
import { CompanyGraphPage } from "./CompanyGraphPage";
import { ProjectsPage } from "./ProjectsPage";

let switchCompany: (id: string) => void = () => undefined;
function Page() {
  switchCompany = useApi().setActiveCompanyId;
  return <CompanyGraphPage />;
}
const ROUTES = [
  { path: "graph", element: <Page /> },
  { path: "agents", element: <AgentsPage /> },
  { path: "projects", element: <ProjectsPage /> },
  { path: "agents/:agentId", element: <p>agent page</p> },
  { path: "tasks/:taskId", element: <p>task page</p> },
];
const OTHER = { ...COMPANY, id: "comp-2", name: "Globex" };

const AGENTS = [
  agentOf("cora", { title: "CTO", created_at: 1 }),
  agentOf("dee", { title: "Designer", reports_to: "cora", team_id: "design", project_ids: ["site"], created_at: 2 }),
];
const TASKS: Task[] = [
  taskOf("plan", { title: "Plan the site", assignee_agent_id: "dee", project_id: "site" }),
  taskOf("draw", { title: "Draw the site", assignee_team_id: "design", parent_task_id: "plan", blocked_by: ["plan"] }),
  taskOf("cost", { title: "Compare costs" }),
];
const HANDLERS: RpcHandlers = {
  "companies.list": () => ({ companies: [COMPANY, OTHER] }),
  "agents.list": () => ({ agents: AGENTS }),
  "teams.list": () => ({ teams: [teamOf("design", { parent_agent_id: "cora" })] }),
  "projects.list": () => ({ projects: [projectOf("site"), projectOf("idle")] }),
  "tasks.list": () => ({ tasks: TASKS }),
};

const render = (handlers: RpcHandlers = {}, serverApiLevel = 68) =>
  renderInShell({
    entry: "/graph",
    routes: ROUTES,
    handlers: { ...HANDLERS, ...handlers },
    serverApiLevel,
    companies: [COMPANY, OTHER],
  });
const canvas = () => within(screen.getByRole("group", { name: /^Graph of/ }));
const node = (name: RegExp) => canvas().getByRole("button", { name });
const kind = (name: RegExp) => within(screen.getByRole("group", { name: "Show on the graph" })).getByRole("button", { name });
const place = () => screen.getByTestId("graph-scene").getAttribute("transform")!;
const links = () => [...document.querySelectorAll("[data-link]")].map((l) => l.getAttribute("data-link"));

describe("Graph", () => {
  it("opens with the people, and adds projects and tasks when asked", async () => {
    const user = userEvent.setup();
    await render();
    expect(await screen.findByRole("heading", { level: 1, name: "Acme has two agents and one team." })).toBeInTheDocument();
    expect(node(/^Agent Dee\. Idle · Designer/)).toBeInTheDocument();
    expect(node(/^Team Design\. 1 agent/)).toBeInTheDocument();
    expect(canvas().queryByRole("button", { name: /^Task/ })).toBeNull();
    expect(links().sort()).toEqual([
      "member|agent:dee|team:design",
      "reports|agent:dee|agent:cora",
      "team_under|team:design|agent:cora",
      "top|agent:cora|company:comp-1",
    ]);

    await user.click(kind(/^Tasks/));
    expect(node(/^Task #\d+ Compare costs\. Unassigned/)).toBeInTheDocument();
    expect(links()).toContain("assigned|task:draw|team:design");
    expect(canvas().queryByRole("button", { name: /^Project/ })).toBeNull();
    await user.click(kind(/^Projects/));
    expect(node(/^Project Idle\. No agent attached/)).toBeInTheDocument();
    expect(screen.getByText("Showing 1 team, 2 agents, 2 projects, 3 matching tasks.")).toBeInTheDocument();
    expect(document.querySelector(".graph-page")!.innerHTML).not.toMatch(/secret|style=/);

    await user.click(kind(/^Tasks/));
    expect(canvas().queryByRole("button", { name: /^Task/ })).toBeNull();
  });

  it("picks a node, goes to a neighbour, and links to its page", async () => {
    const user = userEvent.setup();
    const { router } = await render();
    await screen.findByRole("heading", { level: 1, name: /^Acme/ });
    await user.click(node(/^Agent Dee/));
    expect(node(/^Agent Dee/)).toHaveAttribute("aria-pressed", "true");
    let details = within(screen.getByRole("region", { name: "Dee" }));
    expect(within(details.getByRole("list", { name: "Reports to" })).getByRole("button")).toHaveTextContent("Cora");
    expect(details.getByText(/It does not mean ownership/)).toBeInTheDocument();
    // Its work is not on the graph yet: one press puts it there.
    await user.click(details.getByRole("button", { name: "Show its work" }));
    expect(node(/^Task #\d+ Plan the site/)).toBeInTheDocument();

    await user.click(within(details.getByRole("list", { name: "Assigned work" })).getByRole("button"));
    details = within(await screen.findByRole("region", { name: /Plan the site/ }));
    expect(details.getByRole("heading", { level: 2 })).toHaveFocus();
    expect(details.getByRole("list", { name: "Subtasks" })).toHaveTextContent("Draw the site");
    expect(details.getByRole("link", { name: "Open task" })).toHaveAttribute("href", "/tasks/plan");
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("region", { name: /Plan the site/ })).toBeNull();
    expect(node(/^Task #\d+ Plan the site/)).toHaveFocus();

    await user.click(node(/^Agent Dee/));
    await user.click(screen.getByRole("link", { name: "Open agent" }));
    expect(router.state.location.pathname).toBe("/agents/dee");
  });

  it("opens a team in its sheet on Team", async () => {
    const user = userEvent.setup();
    const { router } = await render();
    await screen.findByRole("heading", { level: 1, name: /^Acme/ });
    await user.click(node(/^Team Design/));
    await user.click(screen.getByRole("link", { name: "Open team" }));
    expect(router.state.location.pathname).toBe("/agents");
    expect(within(await screen.findByRole("dialog")).getByLabelText("Name")).toHaveValue("Design");
  });

  it("goes to a project's own row on Projects, and opens nothing there", async () => {
    const user = userEvent.setup();
    const { router, calls } = await render();
    await screen.findByRole("heading", { level: 1, name: /^Acme/ });
    await user.click(kind(/^Projects/));
    await user.click(node(/^Project Idle/));
    await user.click(screen.getByRole("link", { name: "Open project" }));
    const row = await screen.findByRole("group", { name: "Idle" });
    await waitFor(() => expect(row).toHaveFocus());
    expect(router.state.location).toMatchObject({ pathname: "/projects", state: null });
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(calls.some((c) => /^projects\.(?!list)/.test(c.method))).toBe(false);
  });

  it("goes nowhere for a project that is not in the company", async () => {
    const { router } = await render();
    await act(() => router.navigate("/projects", { state: { showProject: "another-company-project" } }));
    await screen.findByRole("group", { name: "Idle" });
    await waitFor(() => expect(router.state.location.state).toBeNull());
    expect(document.activeElement?.closest("[data-project]") ?? null).toBeNull();
  });

  it("works with the keyboard alone: one stop, arrows, Enter, Escape, zoom and pan", async () => {
    const user = userEvent.setup();
    await render();
    await screen.findByRole("heading", { level: 1, name: /^Acme/ });
    expect(document.querySelectorAll('[data-node][tabindex="0"]')).toHaveLength(1);
    act(() => node(/^Company Acme/).focus());
    await user.keyboard("{ArrowRight}");
    expect(node(/^Agent Cora/)).toHaveFocus();
    await user.keyboard("{ArrowRight}{ArrowRight}");
    expect(node(/^Agent Dee/)).toHaveFocus();
    await user.keyboard("{Enter}");
    expect(screen.getByRole("region", { name: "Dee" })).toBeInTheDocument();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("region", { name: "Dee" })).toBeNull();
    await user.keyboard("{Home} ");
    expect(screen.getByRole("region", { name: "Acme" })).toBeInTheDocument();

    const before = place();
    await user.keyboard("{Shift>}{ArrowRight}{/Shift}");
    expect(place()).not.toBe(before);
    const panned = place();
    await user.keyboard("+");
    expect(screen.getByText("125%")).toBeInTheDocument();
    expect(place()).not.toBe(panned);
    await user.keyboard("-0");
    expect(screen.getByText("100%")).toBeInTheDocument();
  });

  it("zooms, fits and resets with the buttons", async () => {
    const user = userEvent.setup();
    await render();
    await screen.findByRole("heading", { level: 1, name: /^Acme/ });
    const start = place();
    await user.click(screen.getByRole("button", { name: "Zoom in" }));
    expect(place()).not.toBe(start);
    await user.click(screen.getByRole("button", { name: "Fit everything" }));
    expect(place()).toBe(start);
    await user.click(screen.getByRole("button", { name: "Zoom out" }));
    await user.click(kind(/^Tasks/));
    await user.click(node(/^Agent Dee/));
    await user.click(screen.getByRole("button", { name: "Reset the graph" }));
    expect(place()).toBe(start);
    expect(screen.queryByRole("region", { name: "Dee" })).toBeNull();
    expect(kind(/^Tasks/)).toHaveAttribute("aria-pressed", "false");
  });

  it("pans with one pointer, pinches with two, and takes a still press for a tap", async () => {
    await render();
    await screen.findByRole("heading", { level: 1, name: /^Acme/ });
    const svg = screen.getByRole("group", { name: "Graph of Acme" });
    // jsdom's own pointer events carry no position.
    const touch = (type: "pointerdown" | "pointermove" | "pointerup", pointerId: number, clientX: number, clientY: number) =>
      fireEvent(
        svg,
        Object.assign(new MouseEvent(type, { bubbles: true, clientX, clientY, button: 0 }), { pointerId, pointerType: "touch" }),
      );
    const start = place();
    const [, x, y, k] = start.match(/translate\((\S+) (\S+)\) scale\((\S+)\)/)!.map(Number);

    touch("pointerdown", 1, 100, 100);
    touch("pointermove", 1, 102, 101);
    expect(place()).toBe(start);
    touch("pointermove", 1, 140, 130);
    expect(place()).toBe(`translate(${x! + 40} ${y! + 30}) scale(${k})`);
    touch("pointerup", 1, 140, 130);
    // The click that ends a pan picks nothing.
    fireEvent.click(node(/^Agent Dee/), { detail: 1 });
    expect(screen.queryByRole("region", { name: "Dee" })).toBeNull();

    touch("pointerdown", 1, 100, 100);
    touch("pointerdown", 2, 200, 100);
    touch("pointermove", 2, 250, 100);
    expect(Number(place().match(/scale\((\S+)\)/)![1])).toBeCloseTo(k! * 1.5);
    touch("pointerup", 1, 100, 100);
    touch("pointerup", 2, 250, 100);

    touch("pointerdown", 3, 50, 50);
    touch("pointerup", 3, 50, 50);
    fireEvent.click(node(/^Agent Dee/));
    expect(screen.getByRole("region", { name: "Dee" })).toBeInTheDocument();
    // A tap on the empty map clears it.
    fireEvent.click(svg);
    expect(screen.queryByRole("region", { name: "Dee" })).toBeNull();

    const beforeWheel = place();
    fireEvent.wheel(svg, { deltaY: 40 });
    expect(place()).not.toBe(beforeWheel);
    const zoom = place().match(/scale\((\S+)\)/)![1];
    fireEvent.wheel(svg, { deltaY: -40, ctrlKey: true });
    expect(Number(place().match(/scale\((\S+)\)/)![1])).toBeGreaterThan(Number(zoom));
  });

  it("picks when a still touch lifts, once, and never after a pan, a pinch or a cancel", async () => {
    const { router } = await render();
    await screen.findByRole("heading", { level: 1, name: /^Acme/ });
    const svg = screen.getByRole("group", { name: "Graph of Acme" });
    const send = (on: Element, type: string, pointerId: number, clientX = 100, pointerType = "touch") =>
      fireEvent(
        on,
        Object.assign(new MouseEvent(type, { bubbles: true, clientX, clientY: 100, button: 0 }), { pointerId, pointerType }),
      );
    /** False when the page cancelled it, which keeps the browser from sending the tap's click. */
    const lift = () => fireEvent.touchEnd(svg, { cancelable: true });
    const picked = () => document.querySelector('[data-node][aria-pressed="true"]')?.getAttribute("data-node") ?? null;
    const dee = () => node(/^Agent Dee/);

    // A pan, a cancelled press and both fingers of a pinch, one of them still: nothing is picked.
    send(dee(), "pointerdown", 1);
    send(dee(), "pointermove", 1, 140);
    send(dee(), "pointerup", 1, 140);
    expect(lift()).toBe(true);
    send(dee(), "pointerdown", 2);
    send(dee(), "pointercancel", 2);
    send(dee(), "pointerup", 2);
    send(dee(), "pointerdown", 3);
    send(svg, "pointerdown", 4, 200);
    send(svg, "pointermove", 4, 240);
    send(svg, "pointerup", 4, 240);
    send(dee(), "pointerup", 3);
    expect(lift()).toBe(true);
    expect(picked()).toBeNull();

    // Right after it, a tap picks with no click at all, and the click it might send does nothing more.
    send(dee(), "pointerdown", 5);
    expect(picked()).toBeNull();
    send(dee(), "pointerup", 5);
    expect(picked()).toBe("agent:dee");
    expect(dee()).toHaveFocus();
    expect(lift()).toBe(false);
    fireEvent.click(node(/^Agent Cora/), { detail: 1 });
    fireEvent.click(svg, { detail: 1 });
    expect(picked()).toBe("agent:dee");

    // A mouse waits for its click, and a click from assistive technology comes with no press.
    send(node(/^Agent Cora/), "pointerdown", 6, 100, "mouse");
    send(node(/^Agent Cora/), "pointerup", 6, 100, "mouse");
    expect(picked()).toBe("agent:dee");
    fireEvent.click(node(/^Agent Cora/), { detail: 1 });
    expect(picked()).toBe("agent:cora");
    send(svg, "pointerdown", 7);
    send(svg, "pointerup", 7);
    expect(picked()).toBeNull();
    fireEvent.click(dee());
    expect(picked()).toBe("agent:dee");
    expect(router.state.location.pathname).toBe("/graph");
  });

  it("presses a zoom button when a still touch lifts, once, and not after a slide or a cancel", async () => {
    await render();
    await screen.findByRole("heading", { level: 1, name: /^Acme/ });
    const button = screen.getByRole("button", { name: "Zoom in" });
    const send = (type: string, clientX = 10) =>
      fireEvent(
        button,
        Object.assign(new MouseEvent(type, { bubbles: true, clientX, clientY: 10, button: 0 }), { pointerId: 1, pointerType: "touch" }),
      );
    send("pointerdown");
    send("pointerup", 60);
    send("pointerdown");
    send("pointercancel");
    send("pointerup");
    expect(fireEvent.touchEnd(button, { cancelable: true })).toBe(true);
    expect(screen.getByText("100%")).toBeInTheDocument();
    send("pointerdown");
    send("pointerup");
    expect(fireEvent.touchEnd(button, { cancelable: true })).toBe(false);
    fireEvent.click(button, { detail: 1 });
    expect(screen.getByText("125%")).toBeInTheDocument();
    // The keyboard and assistive technology still press it with a click alone.
    fireEvent.click(button);
    expect(screen.getByText("156%")).toBeInTheDocument();
  });

  it("finds what is not on the graph yet and puts it there", async () => {
    const user = userEvent.setup();
    await render();
    await screen.findByRole("heading", { level: 1, name: /^Acme/ });
    const search = screen.getByRole("searchbox", { name: "Search the graph" });
    await user.type(search, "site");
    expect(screen.getByText("3 matches")).toBeInTheDocument();
    await user.click(within(screen.getByRole("list", { name: "Search results" })).getByRole("button", { name: /Draw the site/ }));
    expect(node(/^Task #\d+ Draw the site/)).toHaveAttribute("aria-pressed", "true");
    expect(search).toHaveValue("");
    await user.type(search, "zzz");
    expect(screen.getByText("Nothing here has that name.")).toBeInTheDocument();
    await user.keyboard("{Escape}");
    expect(search).toHaveValue("");
    await user.type(search, "cora{Enter}");
    expect(screen.getByRole("region", { name: "Cora" })).toBeInTheDocument();
  });

  it("filters by status and by line, and folds a branch", async () => {
    const user = userEvent.setup();
    await render();
    await screen.findByRole("heading", { level: 1, name: /^Acme/ });
    await user.click(screen.getByRole("button", { name: "Filters" }));
    const panel = within(screen.getByRole("region", { name: "Filters and key" }));
    await user.click(panel.getByRole("checkbox", { name: /^Reports to/ }));
    expect(links().some((l) => l?.startsWith("reports"))).toBe(false);
    await user.selectOptions(panel.getByLabelText("Task status"), "unassigned");
    expect(node(/^Task #\d+ Compare costs/)).toBeInTheDocument();
    expect(canvas().queryByRole("button", { name: /Plan the site/ })).toBeNull();
    await user.selectOptions(panel.getByLabelText("Agent status"), "working");
    expect(canvas().queryByRole("button", { name: /^Agent/ })).toBeNull();
    await user.selectOptions(panel.getByLabelText("Agent status"), "any");
    await user.click(panel.getByRole("button", { name: "Fold all branches" }));
    expect(node(/^Agent Cora.*2 folded below it/)).toBeInTheDocument();
    await user.click(panel.getByRole("button", { name: "Unfold all" }));
    await user.click(panel.getByRole("button", { name: "Close filters" }));
    expect(screen.getByRole("button", { name: /^Filters/ })).toHaveFocus();
    await user.click(node(/^Agent Cora/));
    await user.click(screen.getByRole("button", { name: "Fold" }));
    expect(canvas().queryByRole("button", { name: /^Agent Dee/ })).toBeNull();
    await user.click(screen.getByRole("button", { name: "Unfold" }));
    expect(node(/^Agent Dee/)).toBeInTheDocument();
  });

  it("follows live changes, keeps the picked node, and lets go of one that is gone", async () => {
    const user = userEvent.setup();
    let agents = AGENTS;
    let tasks = TASKS;
    const { emit } = await render({ "agents.list": () => ({ agents }), "tasks.list": () => ({ tasks }) });
    await screen.findByRole("heading", { level: 1, name: /^Acme/ });
    await user.click(kind(/^Tasks/));
    await user.click(node(/^Agent Dee/));
    await emit("agent.updated", { agent: { ...AGENTS[1]!, name: "Delia" } });
    expect(await screen.findByRole("region", { name: "Delia" })).toBeInTheDocument();
    const fresh = taskOf("new", { title: "Fresh work", assignee_agent_id: "dee" });
    tasks = [...TASKS, fresh];
    await emit("task.created", { task: fresh });
    expect(await canvas().findByRole("button", { name: /^Task #\d+ Fresh work/ })).toBeInTheDocument();
    agents = [AGENTS[0]!];
    await emit("agent.deleted", { agent_id: "dee" });
    await waitFor(() => expect(canvas().queryByRole("button", { name: /^Agent D/ })).toBeNull());
    expect(screen.queryByRole("region", { name: "Delia" })).toBeNull();
    // Its task is still assigned: it is not called unassigned.
    expect(node(/^Task #\d+ Plan the site\. Assignee not available/)).toBeInTheDocument();
  });

  it("drops everything at once on another company, late answers included", async () => {
    const user = userEvent.setup();
    let holdTasks = true;
    const { sockets, calls } = await render({
      "agents.list": ({ company_id }) => ({ agents: company_id === OTHER.id ? [agentOf("gus")] : AGENTS }),
      "teams.list": ({ company_id }) => ({ teams: company_id === OTHER.id ? [] : [teamOf("design", { parent_agent_id: "cora" })] }),
      "projects.list": () => ({ projects: [] }),
      "tasks.list": ({ company_id }) => (company_id === COMPANY.id && holdTasks ? NEVER_ANSWERED : { tasks: [] }),
    });
    await screen.findByRole("heading", { level: 1, name: /^Acme/ });
    await user.click(node(/^Agent Dee/));
    await user.type(screen.getByRole("searchbox", { name: "Search the graph" }), "cora");
    act(() => switchCompany(OTHER.id));
    expect(document.querySelector(".graph-page")?.textContent ?? "").not.toMatch(/Dee|Cora|Acme/);
    await screen.findByRole("heading", { level: 1, name: "Globex has one agent." });
    expect(screen.getByRole("searchbox", { name: "Search the graph" })).toHaveValue("");
    expect(screen.queryByRole("region", { name: "Dee" })).toBeNull();

    // The first company's tasks answer only now.
    holdTasks = false;
    const sent = sockets[0]!.sent.map((f) => (typeof f === "string" ? JSON.parse(f) : f) as { id: string; method: string; params: { company_id?: string } });
    const late = sent.filter((f) => f.method === "tasks.list" && f.params.company_id === COMPANY.id);
    expect(late.length).toBeGreaterThan(0);
    await act(async () => {
      for (const frame of late) sockets[0]!.replyOk(frame.id, { tasks: TASKS });
    });
    await act(async () => {
      sockets[0]!.triggerMessage({ event: "task.created", company_id: COMPANY.id, seq: 99, data: { task: TASKS[0] } });
    });
    expect(kind(/^Tasks/)).toHaveTextContent("0");
    expect(document.querySelector(".graph-page")!.textContent).not.toMatch(/Dee|Cora|Plan the site/);
    expect(calls.some((c) => /\.(create|update|delete|set)/.test(c.method))).toBe(false);
  });

  it("adds a long list of tasks in steps, and starts a large company folded", async () => {
    const user = userEvent.setup();
    const { agents, teams, tasks, projects } = largeCompany(120);
    await render({
      "agents.list": () => ({ agents }),
      "teams.list": () => ({ teams }),
      "tasks.list": () => ({ tasks }),
      "projects.list": () => ({ projects }),
    });
    await screen.findByRole("heading", { level: 1, name: "Acme has 120 agents and twelve teams." });
    expect(document.querySelectorAll("[data-node]").length).toBeLessThan(10);
    await user.click(kind(/^Tasks/));
    expect(screen.getByText(/24 of 1200 matching tasks/)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Show 24 more tasks" }));
    expect(screen.getByText(/48 of 1200 matching tasks/)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Show fewer" }));
    expect(screen.getByText(/24 of 1200 matching tasks/)).toBeInTheDocument();
    // Search reaches inside a folded branch.
    await user.type(screen.getByRole("searchbox", { name: "Search the graph" }), "agent-77{Enter}");
    expect(node(/^Agent Agent-77\./)).toHaveAttribute("aria-pressed", "true");
  });

  it("asks an older computer for no teams, and says nothing of attachments", async () => {
    const user = userEvent.setup();
    const { calls } = await render({ "agents.list": () => ({ agents: [agentOf("cora")] }) }, 18);
    await screen.findByRole("heading", { level: 1, name: "Acme has one agent." });
    expect(calls.some((c) => c.method === "teams.list")).toBe(false);
    expect(within(screen.getByRole("group", { name: "Show on the graph" })).queryByRole("button", { name: /^Teams/ })).toBeNull();
    await user.click(kind(/^Projects/));
    expect(node(/^Project Idle/)).not.toHaveAccessibleName(/attached/);
  });

  it("says what could not be loaded, and keeps the rest", async () => {
    const user = userEvent.setup();
    let broken = true;
    await render({
      "teams.list": () => {
        if (broken) throw new RpcFailure("internal", "no");
        return { teams: [teamOf("design", { parent_agent_id: "cora" })] };
      },
      "tasks.list": () => {
        if (broken) throw new RpcFailure("internal", "no");
        return { tasks: TASKS };
      },
    });
    expect(await screen.findByRole("alert")).toHaveTextContent("Could not load teams and tasks.");
    expect(node(/^Agent Dee/)).toBeInTheDocument();
    expect(kind(/^Tasks/)).toBeDisabled();
    broken = false;
    await user.click(screen.getByRole("button", { name: "Try again" }));
    expect(await canvas().findByRole("button", { name: /^Team Design/ })).toBeInTheDocument();
    await waitFor(() => expect(kind(/^Tasks/)).toBeEnabled());
  });

  it("stands an empty company, and a company that cannot be loaded", async () => {
    await render({ "agents.list": () => ({ agents: [] }), "teams.list": () => ({ teams: [] }), "tasks.list": () => ({ tasks: [] }), "projects.list": () => ({ projects: [] }) });
    expect(await screen.findByRole("heading", { level: 1, name: "Acme has no agents yet." })).toBeInTheDocument();
    expect(node(/^Company Acme/)).toBeInTheDocument();
  });

  it("offers a retry when the agents cannot be loaded", async () => {
    await render({ "agents.list": () => { throw new RpcFailure("internal", "no"); } });
    expect(await screen.findByText("Could not load the company.")).toBeInTheDocument();
  });
});
