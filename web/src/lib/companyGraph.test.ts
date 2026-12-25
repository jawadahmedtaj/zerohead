import { describe, expect, it } from "vitest";
import type { Run } from "../api/types";
import { agentOf, graphOf, largeCompany, projectOf, taskOf, teamOf } from "../test/companyGraph";
import {
  FOLD_ABOVE,
  LINK_KINDS,
  TASK_STEP,
  graphProjects,
  missingWords,
  neighboursOf,
  nodeHref,
  placeAbove,
  searchGraph,
  startFilters,
  viewGraph,
  type CompanyGraph,
  type GraphFilters,
} from "./companyGraph";
import { bringIn, cutText, fitWhole, layoutGraph, nextNode, startView, zoomAt } from "./companyGraphLayout";

const linksOf = (graph: CompanyGraph) => graph.links.map((l) => `${l.from} -${l.kind}-> ${l.to}`).sort();
const get = (graph: CompanyGraph, id: string) => graph.nodes.get(id)!;
const everything = (graph: CompanyGraph, extra: Partial<GraphFilters> = {}): GraphFilters => ({
  ...startFilters(graph),
  kinds: { team: true, agent: true, project: true, task: true },
  tasks: "all",
  ...extra,
});
const groupsOf = (graph: CompanyGraph, filters: GraphFilters) =>
  Object.fromEntries(viewGraph(graph, filters).groups.map((g) => [g.key, g.ids]));

describe("a task one agent gave another", () => {
  const input = {
    agents: [agentOf("cora"), agentOf("dee"), agentOf("pat", { adapter: "process" })],
    tasks: [
      taskOf("asked", { assignee_agent_id: "dee", created_by: "agent:cora" }),
      taskOf("own", { assignee_agent_id: "dee", created_by: "agent:dee" }),
      taskOf("mine", { assignee_agent_id: "dee", created_by: "user" }),
      taskOf("program", { assignee_agent_id: "dee", created_by: "agent:pat" }),
    ],
  };
  it("says who asked, and which of them can be written to", () => {
    const graph = graphOf({ ...input, asksKnown: true });
    expect(get(graph, "task:asked").askedBy).toEqual({ id: "cora", name: get(graph, "agent:cora").name, chat: true });
    expect(get(graph, "task:own").askedBy).toBeNull();
    expect(get(graph, "task:mine").askedBy).toBeNull();
    expect(get(graph, "task:program").askedBy).toMatchObject({ id: "pat", chat: false });
  });
  it("says nothing for an older computer", () => {
    expect(get(graphOf(input), "task:asked").askedBy).toBeNull();
  });
});

describe("every node and link", () => {
  it("makes one node per record, and only the links the records name", () => {
    const graph = graphOf({
      agents: [
        agentOf("cora"),
        agentOf("dee", { team_id: "design", reports_to: "cora", project_ids: ["site", "app"], default_project_id: "site" }),
        agentOf("sol", { independent: true }),
      ],
      teams: [
        teamOf("design", { parent_agent_id: "cora" }),
        teamOf("brand", { parent_team_id: "design" }),
        teamOf("ops"),
      ],
      projects: [projectOf("site"), projectOf("app"), projectOf("idle")],
      tasks: [
        taskOf("plan", { assignee_agent_id: "dee", project_id: "site" }),
        taskOf("draw", { assignee_team_id: "design", parent_task_id: "plan", blocked_by: ["plan"], asked_agent_id: "cora" }),
        taskOf("loose"),
      ],
    });
    expect([...graph.nodes.keys()].sort()).toEqual([
      "agent:cora",
      "agent:dee",
      "agent:sol",
      "company:comp-1",
      "project:app",
      "project:idle",
      "project:site",
      "task:draw",
      "task:loose",
      "task:plan",
      "team:brand",
      "team:design",
      "team:ops",
    ]);
    expect(linksOf(graph)).toEqual(
      [
        "agent:cora -top-> company:comp-1",
        "team:ops -top-> company:comp-1",
        "agent:dee -reports-> agent:cora",
        "agent:dee -member-> team:design",
        "team:design -team_under-> agent:cora",
        "team:brand -team_inside-> team:design",
        "agent:dee -attached-> project:site",
        "agent:dee -attached-> project:app",
        "task:plan -assigned-> agent:dee",
        "task:plan -in_project-> project:site",
        "task:draw -assigned-> team:design",
        "task:draw -subtask-> task:plan",
        "task:plan -blocks-> task:draw",
      ].sort(),
    );
    expect(new Set(graph.links.map((l) => l.kind))).toEqual(new Set(LINK_KINDS));
  });

  it("says each link in both directions", () => {
    const graph = graphOf({
      agents: [agentOf("cora"), agentOf("dee", { reports_to: "cora", project_ids: ["site"], default_project_id: "site" })],
      projects: [projectOf("site")],
      tasks: [taskOf("a", { assignee_agent_id: "dee" }), taskOf("b", { blocked_by: ["a"], parent_task_id: "a" })],
    });
    const said = (id: string) => neighboursOf(graph, id).map((g) => `${g.label}: ${g.nodes.map((n) => n.node.name).join()}`);
    expect(said("agent:dee")).toEqual(["Reports to: Cora", "Assigned work: Task a", "Attached projects: Site"]);
    expect(said("agent:cora")).toEqual(["At the top of: Acme", "Leads: Dee"]);
    expect(said("project:site")).toEqual(["Attached to: Dee"]);
    expect(said("task:a")).toEqual(["Assigned to: Dee", "Subtasks: Task b", "Blocks: Task b"]);
    expect(said("task:b")).toEqual(["Subtask of: Task a", "Blocked by: Task a"]);
    expect(neighboursOf(graph, "agent:dee").at(-1)!.nodes[0]!.byDefault).toBe(true);
  });

  it("never takes the agent asked to pick for the assignee, nor an attachment for ownership", () => {
    const graph = graphOf({
      agents: [agentOf("cora", { project_ids: ["site"] })],
      teams: [teamOf("design", { parent_agent_id: "cora" })],
      projects: [projectOf("site")],
      tasks: [taskOf("t", { assignee_team_id: "design", asked_agent_id: "cora", project_id: "site" })],
    });
    expect(linksOf(graph)).not.toContain("task:t -assigned-> agent:cora");
    expect(get(graph, "task:t").assignment).toBe("team");
    expect(get(graph, "task:t").notes[0]).toMatch(/not assigned to Cora/);
    expect(graph.links.filter((l) => l.to === "project:site").map((l) => l.kind).sort()).toEqual(["attached", "in_project"]);
  });

  it("keeps settings, instructions, descriptions, folders and environments out, and private work too", () => {
    const graph = graphOf({
      agents: [agentOf("cora", { instructions: "secret-instructions", adapter_config: { env: { KEY: "secret-env" } } })],
      projects: graphProjects([projectOf("site", { environment_config: { host: "secret-host" } })]),
      tasks: [taskOf("t"), taskOf("diary", { kind: "personal", title: "secret-todo" }), taskOf("chat", { kind: "chat", title: "secret-chat" })],
    });
    expect(JSON.stringify([...graph.nodes.values(), ...graph.links])).not.toContain("secret");
    expect(graphProjects([projectOf("site")])).toEqual([{ id: "site", name: "Site" }]);
  });

  it("opens each node where it already lives", () => {
    const graph = graphOf({ agents: [agentOf("a")], teams: [teamOf("t")], projects: [projectOf("p")], tasks: [taskOf("k")] });
    expect(["company:comp-1", "agent:a", "team:t", "project:p", "task:k"].map((id) => nodeHref(get(graph, id)))).toEqual([
      "/",
      "/agents/a",
      "/agents",
      "/projects",
      "/tasks/k",
    ]);
  });
});

describe("what is not there", () => {
  it("tells unassigned from an assignee that is not loaded", () => {
    const graph = graphOf({
      tasks: [
        taskOf("free"),
        taskOf("gone", { assignee_agent_id: "other-company-agent" }),
        taskOf("team-gone", { assignee_team_id: "other-company-team" }),
      ],
    });
    expect(["free", "gone", "team-gone"].map((t) => get(graph, `task:${t}`).assignment)).toEqual(["none", "missing", "missing"]);
    expect(graph.links).toEqual([]);
    const groups = groupsOf(graph, everything(graph));
    expect(groups.unassigned).toEqual(["task:free"]);
    expect(groups.missing_assignee).toHaveLength(2);
    expect(missingWords(get(graph, "task:gone"))).toEqual(["It is assigned, but its assignee is not available here."]);
    expect(viewGraph(graph, everything(graph, { tasks: "unassigned" })).tasksInScope).toBe(1);
  });

  it("makes no link to another company's records, whatever field names them", () => {
    const graph = graphOf({
      agents: [agentOf("a", { reports_to: "x", team_id: "x", project_ids: ["x", "y"] })],
      teams: [teamOf("t", { parent_agent_id: "x" }), teamOf("u", { parent_team_id: "x" })],
      tasks: [taskOf("k", { project_id: "x", parent_task_id: "x", blocked_by: ["x", "y"] })],
    });
    expect(graph.links).toEqual([]);
    expect(missingWords(get(graph, "agent:a"))).toEqual([
      "Its manager is not available here.",
      "Its team is not available here.",
      "2 attached projects are not available here.",
    ]);
    expect(missingWords(get(graph, "task:k"))).toEqual([
      "Its project is not available here.",
      "Its parent task is not available here.",
      "2 tasks that block it are not available here.",
    ]);
    // With no known place, they are said to have none. They are not put under the owner.
    expect(groupsOf(graph, everything(graph)).loose).toHaveLength(3);
  });

  it("says an agent reports to the owner through its team only when every team above is known", () => {
    const notes = (teams: Parameters<typeof teamOf>[], team_id = "t") =>
      get(graphOf({ agents: [agentOf("a", { team_id }), agentOf("boss")], teams: teams.map((t) => teamOf(...t)) }), "agent:a").notes;
    const through = ["Reports to you, through T."];
    expect(notes([["t"]])).toEqual(through);
    expect(notes([["t", { parent_team_id: "u" }], ["u"]])).toEqual(through);
    // A missing team, a loop, a team inside itself, and an agent above: none of them ends with the owner.
    expect(notes([["t", { parent_team_id: "gone" }]])).toEqual([]);
    expect(notes([["t", { parent_team_id: "u" }], ["u", { parent_team_id: "gone" }]])).toEqual([]);
    expect(notes([["t", { parent_team_id: "u" }], ["u", { parent_team_id: "t" }]])).toEqual([]);
    expect(notes([["t", { parent_team_id: "t" }]])).toEqual([]);
    expect(notes([["t", { parent_team_id: "u" }], ["u", { parent_agent_id: "boss" }]])).toEqual([]);
    expect(notes([["t", { parent_agent_id: "gone" }]])).toEqual([]);
  });

  it("tells an agent in no team from one whose team is missing or not loaded", () => {
    const agents = [agentOf("free"), agentOf("in", { team_id: "gone" }), agentOf("own", { independent: true })];
    const said = (input: Parameters<typeof graphOf>[0]) => {
      const graph = graphOf({ agents, ...input });
      return ["free", "in", "own"].map((a) => [...get(graph, `agent:${a}`).notes, ...missingWords(get(graph, `agent:${a}`))].join());
    };
    const own = "Works on its own for you, outside the teams.";
    expect(said({})).toEqual(["Not in a team.", "Its team is not available here.", own]);
    expect(said({ teams: undefined })).toEqual(["Not in a team.", "In a team, but teams are not loaded.", own]);
    expect(said({ teamsKnown: false, agents: agents.map(({ team_id: _, ...a }) => a) })).toEqual(["", "", own]);
  });

  it("does not say anything about a list that is not loaded", () => {
    const graph = graphOf({
      agents: [agentOf("a", { team_id: "t", project_ids: ["p"] })],
      teams: undefined,
      projects: undefined,
      tasks: [taskOf("k", { assignee_team_id: "t", project_id: "p" })],
    });
    expect(get(graph, "agent:a").missing).toEqual({});
    expect(get(graph, "task:k").missing).toEqual({});
    expect(get(graph, "task:k").assignment).toBe("unknown");
    expect(groupsOf(graph, everything(graph)).unassigned).toBeUndefined();
  });

  it("calls a project unattached only on a computer that says what is attached", () => {
    const input = { agents: [agentOf("a", { project_ids: ["used"] })], projects: [projectOf("used"), projectOf("idle")] };
    const known = graphOf(input);
    expect(groupsOf(known, everything(known))).toMatchObject({ attached: ["project:used"], unattached: ["project:idle"] });
    expect(get(known, "project:idle").status).toBe("No agent attached");
    const older = graphOf({ ...input, attachmentsKnown: false });
    expect(groupsOf(older, everything(older)).unattached).toBeUndefined();
    expect(older.links.some((l) => l.kind === "attached")).toBe(false);
  });

  it("keeps the assignee's name when a filter hides the agent, and draws no line in its place", () => {
    const graph = graphOf({
      agents: [agentOf("cora"), agentOf("dee", { reports_to: "cora" })],
      tasks: [taskOf("k", { assignee_agent_id: "dee" })],
    });
    const view = viewGraph(graph, everything(graph, { kinds: { team: true, agent: false, project: true, task: true } }));
    expect(view.links).toEqual([]);
    expect(view.groups.find((g) => g.key === "hidden_assignee")?.ids).toEqual(["task:k"]);
    expect(view.groups.some((g) => g.key === "unassigned")).toBe(false);
  });

  it("hangs an agent from the nearest one shown, without a made-up link", () => {
    const graph = graphOf({
      agents: [agentOf("cora"), agentOf("dee", { reports_to: "cora", team_id: "design" })],
      teams: [teamOf("design", { parent_agent_id: "cora" })],
    });
    const view = viewGraph(graph, everything(graph, { kinds: { team: false, agent: true, project: false, task: false } }));
    expect(view.above.get("agent:dee")).toBe("agent:cora");
    expect(view.links.map((l) => l.kind).sort()).toEqual(["reports", "top"]);
  });

  it("leaves archived and deleted agents out", () => {
    const graph = graphOf({ agents: [agentOf("a", { archived_at: 5 }), agentOf("b", { deleted_at: 5 })] });
    expect(graph.nodes.size).toBe(1);
  });
});

describe("odd data", () => {
  it("stands an empty company", () => {
    const graph = graphOf({});
    for (const narrow of [false, true]) {
      const view = viewGraph(graph, startFilters(graph));
      const layout = layoutGraph(graph, view, narrow);
      expect(layout.nodes).toHaveLength(1);
      expect(fitWhole(layout, { width: 300, height: 300 }).k).toBeGreaterThan(0);
    }
  });

  it("stands loops of managers, teams, parents and blockers, and links to itself", () => {
    const graph = graphOf({
      agents: [agentOf("a", { reports_to: "b" }), agentOf("b", { reports_to: "a" }), agentOf("me", { reports_to: "me" })],
      teams: [teamOf("s", { parent_team_id: "t" }), teamOf("t", { parent_team_id: "s" })],
      tasks: [
        taskOf("x", { parent_task_id: "y", blocked_by: ["y", "y", "x"] }),
        taskOf("y", { parent_task_id: "x", blocked_by: ["x"] }),
      ],
    });
    expect(linksOf(graph)).toEqual([
      "agent:a -reports-> agent:b",
      "agent:b -reports-> agent:a",
      "task:x -blocks-> task:y",
      "task:x -subtask-> task:y",
      "task:y -blocks-> task:x",
      "task:y -subtask-> task:x",
      "team:s -team_inside-> team:t",
      "team:t -team_inside-> team:s",
    ]);
    for (const narrow of [false, true]) {
      const layout = layoutGraph(graph, viewGraph(graph, everything(graph)), narrow);
      expect(layout.nodes).toHaveLength(graph.nodes.size);
      expect(layout.links).toHaveLength(graph.links.length);
    }
  });

  it("draws a large company folded, in steps, with no node over another", () => {
    const company = largeCompany(500);
    const started = performance.now();
    const graph = graphOf(company);
    const filters = startFilters(graph);
    expect(graph.order.length).toBeGreaterThan(FOLD_ABOVE);
    const first = viewGraph(graph, filters);
    expect(first.ids.size).toBeLessThan(10);
    expect([...first.foldedCount.values()].reduce((a, b) => a + b, 0)).toBe(graph.order.length - (first.ids.size - 1));

    const work = viewGraph(graph, everything(graph, { folded: new Set() }));
    expect(work.tasksShown).toBe(TASK_STEP);
    expect(work.tasksInScope).toBe(5_000);
    const all = viewGraph(graph, everything(graph, { folded: new Set(), taskLimit: Infinity }));
    expect(all.ids.size).toBe(graph.nodes.size);
    for (const narrow of [false, true]) {
      const layout = layoutGraph(graph, all, narrow);
      const columns = new Map<number, number[]>();
      for (const n of layout.nodes) {
        const key = narrow ? 0 : n.x;
        columns.set(key, [...(columns.get(key) ?? []), n.y]);
      }
      for (const ys of columns.values()) {
        ys.sort((a, b) => a - b);
        for (let i = 1; i < ys.length; i += 1) expect(ys[i]! - ys[i - 1]!).toBeGreaterThanOrEqual(layout.nodes[0]!.h);
      }
      expect(layout.links.every((l) => !/NaN|Infinity/.test(l.d))).toBe(true);
    }
    expect(performance.now() - started).toBeLessThan(5_000);
  });

  it("stands a chain of a thousand managers", () => {
    const agents = Array.from({ length: 1_000 }, (_, i) => agentOf(`a${i}`, { reports_to: i ? `a${i - 1}` : null, created_at: i }));
    const graph = graphOf({ agents });
    const layout = layoutGraph(graph, viewGraph(graph, everything(graph, { folded: new Set() })), true);
    expect(layout.nodes).toHaveLength(1_001);
    expect(layout.nodes.every((n) => n.w > 150)).toBe(true);
    expect(placeAbove(graph, "agent:a999")).toHaveLength(1_000);
  });
});

describe("what is shown", () => {
  const run = (task_id: string): Run => ({ id: "r", agent_id: "dee", task_id, status: "running", created_at: 1, started_at: 1 }) as Run;
  const graph = graphOf({
    agents: [agentOf("cora", { status: "paused" }), agentOf("dee", { reports_to: "cora" }), agentOf("max")],
    lines: new Map([
      ["cora", { text: "Engineer, paused", needsYou: false, ring: null }],
      ["dee", { text: "Task live", needsYou: false, ring: "working" }],
      ["max", { text: "Waiting on you", needsYou: true, ring: "you" }],
    ]),
    tasks: [
      taskOf("live", { assignee_agent_id: "dee", updated_at: 1 }),
      taskOf("stuck", { status: "blocked", updated_at: 3 }),
      taskOf("over", { status: "done", updated_at: 9 }),
      taskOf("ask", { assignee_agent_id: "max", updated_at: 2 }),
    ],
    approvals: [{ status: "pending", task_id: "ask" } as never],
    runs: [run("live")],
  });

  it("reads each agent's and task's state", () => {
    expect(["cora", "dee", "max"].map((a) => get(graph, `agent:${a}`).facet)).toEqual(["paused", "working", "you"]);
    expect(get(graph, "agent:cora").status).toBe("Paused · Engineer");
    expect(graph.tasks).toEqual(["task:ask", "task:live", "task:over", "task:stuck"]);
    expect(get(graph, "task:live")).toMatchObject({ tone: "alive" });
    expect(get(graph, "task:ask")).toMatchObject({ tone: "you", status: "Waiting on you" });
  });

  it("starts with the people alone and filters tasks and agents by status", () => {
    expect([...viewGraph(graph, startFilters(graph)).ids]).toEqual(["company:comp-1", "agent:cora", "agent:dee", "agent:max"]);
    const shown = (extra: Partial<GraphFilters>) =>
      [...viewGraph(graph, everything(graph, extra)).ids].filter((id) => id.startsWith("task:")).sort();
    expect(shown({ tasks: "open" })).toEqual(["task:ask", "task:live", "task:stuck"]);
    expect(shown({ tasks: "you" })).toEqual(["task:ask"]);
    expect(shown({ tasks: "running" })).toEqual(["task:live"]);
    expect(shown({ tasks: "blocked" })).toEqual(["task:stuck"]);
    expect(shown({ tasks: "finished" })).toEqual(["task:over"]);
    expect(shown({ taskLimit: 1 })).toEqual(["task:ask"]);
    const working = viewGraph(graph, everything(graph, { agents: "working" })).ids;
    expect([...working].filter((id) => id.startsWith("agent:"))).toEqual(["agent:dee"]);
  });

  it("turns one kind of line off and keeps both its ends", () => {
    const filters = everything(graph);
    const view = viewGraph(graph, { ...filters, links: { ...filters.links, reports: false } });
    expect(view.links.some((l) => l.kind === "reports")).toBe(false);
    expect(view.ids.has("agent:dee")).toBe(true);
  });

  it("shows a pinned node whatever the filters and folds say", () => {
    const view = viewGraph(graph, {
      ...startFilters(graph),
      folded: new Set(["agent:cora"]),
      pinned: new Set(["agent:dee", "task:over"]),
    });
    expect(view.ids.has("agent:dee") && view.ids.has("task:over")).toBe(true);
  });

  it("finds by name, role and number", () => {
    expect(searchGraph(graph, "  ")).toEqual([]);
    expect(searchGraph(graph, "DEE").map((n) => n.id)).toEqual(["agent:dee"]);
    expect(searchGraph(graph, "engineer")).toHaveLength(3);
    const { number } = get(graph, "task:stuck");
    expect(searchGraph(graph, `#${number}`).map((n) => n.id)).toEqual(["task:stuck"]);
    expect(searchGraph(graph, "nobody")).toEqual([]);
  });
});

describe("the drawing", () => {
  const graph = graphOf({
    agents: [agentOf("cora"), agentOf("dee", { reports_to: "cora", team_id: "design" }), agentOf("eli", { reports_to: "cora" })],
    teams: [teamOf("design", { parent_agent_id: "cora" })],
    tasks: [taskOf("k", { assignee_agent_id: "dee" })],
  });
  const view = viewGraph(graph, everything(graph));
  const layout = layoutGraph(graph, view, false);

  it("ends every line at the node it points to", () => {
    for (const { link, end } of layout.links) {
      const to = layout.at.get(link.to)!;
      expect([to.x, to.x + to.w]).toContain(end.x);
      expect(end.y).toBeGreaterThanOrEqual(to.y);
      expect(end.y).toBeLessThanOrEqual(to.y + to.h);
    }
  });

  it("is the same for the same data", () => {
    expect(layoutGraph(graph, view, false)).toEqual(layout);
  });

  it("goes from node to node with the arrows", () => {
    expect(nextNode(layout, view, "agent:cora", "ArrowLeft")).toBe("company:comp-1");
    expect(nextNode(layout, view, "team:design", "ArrowRight")).toBe("agent:dee");
    expect(nextNode(layout, view, "agent:eli", "ArrowDown")).toBe("team:design");
    expect(nextNode(layout, view, "company:comp-1", "ArrowLeft")).toBeNull();
    const narrow = layoutGraph(graph, view, true);
    expect(nextNode(narrow, view, "agent:dee", "ArrowLeft")).toBe("team:design");
    expect(nextNode(narrow, view, "agent:cora", "ArrowRight")).toBe("agent:eli");
  });

  it("zooms about a point, within limits, and brings a node in", () => {
    const start = startView(layout, { width: 900, height: 600 }, graph.root, false);
    const near = zoomAt(start, 1.25, { x: 100, y: 100 });
    expect((100 - near.x) / near.k).toBeCloseTo((100 - start.x) / start.k);
    expect(zoomAt(start, 1_000, { x: 0, y: 0 }).k).toBe(2);
    expect(zoomAt(start, 0.0001, { x: 0, y: 0 }).k).toBe(0.1);
    const box = { width: 300, height: 300 };
    const node = layout.at.get("task:k")!;
    const moved = bringIn({ x: 0, y: 0, k: 1 }, node, box);
    expect(moved.x + node.x).toBeGreaterThanOrEqual(0);
    expect(moved.x + node.x + node.w).toBeLessThanOrEqual(300);
  });

  it("cuts long names, and leaves short ones", () => {
    expect(cutText("Ada", 100, 14)).toBe("Ada");
    expect(cutText("A very long name that does not fit", 100, 14)).toMatch(/^A very.*…$/);
    expect(cutText("👩‍🚀🚀🚀🚀🚀🚀🚀🚀🚀", 60, 14)).toMatch(/…$/);
  });
});
