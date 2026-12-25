import { describe, expect, it } from "vitest";
import type { Run } from "../api/types";
import { agentOf, graphOf, largeCompany, memoryLinkOf, memoryPageOf, projectOf, taskOf, teamOf } from "../test/companyGraph";
import {
  FOLD_ABOVE,
  LINK_KINDS,
  TASK_STEP,
  graphProjects,
  missingWords,
  neighborhoodOf,
  neighboursOf,
  nodeHref,
  placeAbove,
  searchGraph,
  startFilters,
  viewGraph,
  type CompanyGraph,
  type GraphFilters,
} from "./companyGraph";
import { bringIn, cutText, fitWhole, layoutGraph, nextNode, routeLinks, startView, wrapLabel, zoomAt } from "./companyGraphLayout";

const linksOf = (graph: CompanyGraph) => graph.links.map((l) => `${l.from} -${l.kind}-> ${l.to}`).sort();
const get = (graph: CompanyGraph, id: string) => graph.nodes.get(id)!;
const everything = (graph: CompanyGraph, extra: Partial<GraphFilters> = {}): GraphFilters => ({
  ...startFilters(graph),
  kinds: { team: true, agent: true, project: true, task: true, memory: true },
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
  it("makes one node per record (including memory), and only the links the records name", () => {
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
      memory: {
        pages: [
          memoryPageOf("people/alice.md", { title: "Alice Chen", role: "VP Sales" }),
          memoryPageOf("notes/2026-12-20-call.md", { title: "Call with Alice", tags: ["sales"] }),
          memoryPageOf("decisions/pricing.md", {
            title: "Pricing Strategy",
            changed_by: { id: "agent:cora", name: "Cora" },
          }),
          memoryPageOf("teams/design/brand.md", { title: "Brand Guide" }),
        ],
        links: [
          memoryLinkOf("notes/2026-12-20-call.md", "people/alice.md", "mentions"),
          memoryLinkOf("notes/2026-12-20-call.md", "decisions/pricing.md", "references"),
        ],
      },
    });
    expect([...graph.nodes.keys()].sort()).toEqual([
      "agent:cora",
      "agent:dee",
      "agent:sol",
      "company:comp-1",
      "memory:decisions/pricing.md",
      "memory:notes/2026-12-20-call.md",
      "memory:people/alice.md",
      "memory:teams/design/brand.md",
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
        "agent:cora -authored-> memory:decisions/pricing.md",
        "memory:teams/design/brand.md -team_memory-> team:design",
        "memory:notes/2026-12-20-call.md -mentions-> memory:people/alice.md",
        "memory:notes/2026-12-20-call.md -references-> memory:decisions/pricing.md",
      ].sort(),
    );
    expect(new Set(graph.links.map((l) => l.kind))).toEqual(new Set(LINK_KINDS));
  });

  it("says each link in both directions", () => {
    const graph = graphOf({
      agents: [agentOf("cora"), agentOf("dee", { reports_to: "cora", project_ids: ["site"], default_project_id: "site" })],
      projects: [projectOf("site")],
      tasks: [taskOf("a", { assignee_agent_id: "dee" }), taskOf("b", { blocked_by: ["a"], parent_task_id: "a" })],
      memory: {
        pages: [
          memoryPageOf("notes/sync.md", { title: "Sync" }),
          memoryPageOf("people/alice.md", { title: "Alice" }),
        ],
        links: [memoryLinkOf("notes/sync.md", "people/alice.md", "mentions")],
      },
    });
    const said = (id: string) => neighboursOf(graph, id).map((g) => `${g.label}: ${g.nodes.map((n) => n.node.name).join()}`);
    expect(said("agent:dee")).toEqual(["Reports to: Cora", "Assigned work: Task a", "Attached projects: Site"]);
    expect(said("agent:cora")).toEqual(["At the top of: Acme", "Leads: Dee"]);
    expect(said("project:site")).toEqual(["Attached to: Dee"]);
    expect(said("task:a")).toEqual(["Assigned to: Dee", "Subtasks: Task b", "Blocks: Task b"]);
    expect(said("task:b")).toEqual(["Subtask of: Task a", "Blocked by: Task a"]);
    expect(said("memory:notes/sync.md")).toEqual(["Mentions: Alice"]);
    expect(said("memory:people/alice.md")).toEqual(["Mentioned in: Sync"]);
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

  it("opens each node where it already lives, including memory pages", () => {
    const graph = graphOf({
      agents: [agentOf("a")],
      teams: [teamOf("t")],
      projects: [projectOf("p")],
      tasks: [taskOf("k")],
      memory: { pages: [memoryPageOf("decisions/pricing.md", { title: "Pricing" })], links: [] },
    });
    expect(
      ["company:comp-1", "agent:a", "team:t", "project:p", "task:k", "memory:decisions/pricing.md"].map((id) =>
        nodeHref(get(graph, id)),
      ),
    ).toEqual(["/", "/agents/a", "/agents", "/projects", "/tasks/k", "/memory/page/decisions/pricing.md"]);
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
    expect(groupsOf(graph, everything(graph)).loose).toHaveLength(3);
  });

  it("says an agent reports to the owner through its team only when every team above is known", () => {
    const notes = (teams: Parameters<typeof teamOf>[], team_id = "t") =>
      get(graphOf({ agents: [agentOf("a", { team_id }), agentOf("boss")], teams: teams.map((t) => teamOf(...t)) }), "agent:a").notes;
    const through = ["Reports to you, through T."];
    expect(notes([["t"]])).toEqual(through);
    expect(notes([["t", { parent_team_id: "u" }], ["u"]])).toEqual(through);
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
    const view = viewGraph(
      graph,
      everything(graph, { kinds: { team: true, agent: false, project: true, task: true, memory: true } }),
    );
    expect(view.links).toEqual([]);
    expect(view.groups.find((g) => g.key === "hidden_assignee")?.ids).toEqual(["task:k"]);
    expect(view.groups.some((g) => g.key === "unassigned")).toBe(false);
  });

  it("leaves archived and deleted agents out", () => {
    const graph = graphOf({ agents: [agentOf("a", { archived_at: 5 }), agentOf("b", { deleted_at: 5 })] });
    expect(graph.nodes.size).toBe(1);
  });
});

describe("odd data", () => {
  it("stands an empty company", () => {
    const graph = graphOf({});
    const view = viewGraph(graph, startFilters(graph));
    const layout = layoutGraph(graph, view);
    expect(layout.nodes).toHaveLength(1);
    expect(fitWhole(layout, { width: 300, height: 300 }).k).toBeGreaterThan(0);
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
    const layout = layoutGraph(graph, viewGraph(graph, everything(graph)));
    expect(layout.nodes).toHaveLength(graph.nodes.size);
    expect(layout.links).toHaveLength(graph.links.length);
    // Parallel/bidirectional edges curve cleanly instead of collapsing on top of one another.
    expect(layout.links.some((l) => l.d.includes("Q"))).toBe(true);
  });

  it("draws a large company folded, in steps, and settles cleanly with finite geometry", () => {
    const company = largeCompany(200);
    const started = performance.now();
    const graph = graphOf(company);
    const filters = startFilters(graph);
    expect(graph.order.length).toBeGreaterThan(FOLD_ABOVE);
    const first = viewGraph(graph, filters);
    expect([...first.foldedCount.values()].reduce((a, b) => a + b, 0)).toBeGreaterThan(0);

    const work = viewGraph(graph, everything(graph, { folded: new Set() }));
    expect(work.tasksShown).toBe(TASK_STEP);
    expect(work.tasksInScope).toBe(2_000);
    const layout = layoutGraph(graph, work);
    expect(layout.nodes.every((n) => Number.isFinite(n.x) && Number.isFinite(n.y) && n.r > 0)).toBe(true);
    expect(layout.links.every((l) => !/NaN|Infinity/.test(l.d))).toBe(true);
    expect(performance.now() - started).toBeLessThan(5_000);
  });

  it("stands a chain of a thousand managers", () => {
    const agents = Array.from({ length: 1_000 }, (_, i) => agentOf(`a${i}`, { reports_to: i ? `a${i - 1}` : null, created_at: i }));
    const graph = graphOf({ agents });
    expect(placeAbove(graph, "agent:a999")).toHaveLength(1_000);
    const layout = layoutGraph(graph, viewGraph(graph, startFilters(graph)));
    expect(layout.nodes.every((n) => Number.isFinite(n.x) && Number.isFinite(n.y))).toBe(true);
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
    memory: {
      pages: [
        memoryPageOf("notes/sync.md", { title: "Launch Sync", tags: ["launch"] }),
        memoryPageOf("people/alice.md", { title: "Alice Chen", role: "Advisor" }),
        memoryPageOf("decisions/pricing.md", { title: "Pricing" }),
      ],
      links: [memoryLinkOf("notes/sync.md", "people/alice.md", "mentions")],
    },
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

  it("filters tasks, agents, memory folders, and local hops", () => {
    const shownTasks = (extra: Partial<GraphFilters>) =>
      [...viewGraph(graph, everything(graph, extra)).ids].filter((id) => id.startsWith("task:")).sort();
    expect(shownTasks({ tasks: "open" })).toEqual(["task:ask", "task:live", "task:stuck"]);
    expect(shownTasks({ tasks: "you" })).toEqual(["task:ask"]);
    expect(shownTasks({ tasks: "running" })).toEqual(["task:live"]);
    expect(shownTasks({ tasks: "blocked" })).toEqual(["task:stuck"]);
    expect(shownTasks({ tasks: "finished" })).toEqual(["task:over"]);
    expect(shownTasks({ taskLimit: 1 })).toEqual(["task:ask"]);
    const working = viewGraph(graph, everything(graph, { agents: "working" })).ids;
    expect([...working].filter((id) => id.startsWith("agent:"))).toEqual(["agent:dee"]);

    const notesOnly = viewGraph(graph, everything(graph, { memoryFolder: "notes" })).ids;
    expect([...notesOnly].filter((id) => id.startsWith("memory:"))).toEqual(["memory:notes/sync.md"]);

    const oneHop = neighborhoodOf(graph, "memory:notes/sync.md", 1);
    expect([...oneHop].sort()).toEqual(["memory:notes/sync.md", "memory:people/alice.md"]);
    const localView = viewGraph(graph, { ...startFilters(graph), localDepth: 1 }, "memory:notes/sync.md");
    expect([...localView.ids].sort()).toEqual(["memory:notes/sync.md", "memory:people/alice.md"]);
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

  it("finds by name, role, path, tag and number", () => {
    expect(searchGraph(graph, "  ")).toEqual([]);
    expect(searchGraph(graph, "DEE").map((n) => n.id)).toEqual(["agent:dee"]);
    expect(searchGraph(graph, "engineer")).toHaveLength(3);
    expect(searchGraph(graph, "launch").map((n) => n.id)).toEqual(["memory:notes/sync.md"]);
    expect(searchGraph(graph, "advisor").map((n) => n.id)).toEqual(["memory:people/alice.md"]);
    const { number } = get(graph, "task:stuck");
    expect(searchGraph(graph, `#${number}`).map((n) => n.id)).toEqual(["task:stuck"]);
    expect(searchGraph(graph, "nobody")).toEqual([]);
  });
});

describe("the constellation layout", () => {
  const graph = graphOf({
    agents: [agentOf("cora"), agentOf("dee", { reports_to: "cora", team_id: "design" }), agentOf("eli", { reports_to: "cora" })],
    teams: [teamOf("design", { parent_agent_id: "cora" })],
    tasks: [taskOf("k", { assignee_agent_id: "dee" })],
  });
  const view = viewGraph(graph, everything(graph));
  const layout = layoutGraph(graph, view);

  it("clips every link cleanly outside each node circle and scales hub radii with degree", () => {
    for (const { link, x1, y1, x2, y2 } of layout.links) {
      const from = layout.at.get(link.from)!;
      const to = layout.at.get(link.to)!;
      expect(Math.hypot(x1 - from.x, y1 - from.y)).toBeGreaterThanOrEqual(from.r - 0.5);
      expect(Math.hypot(x2 - to.x, y2 - to.y)).toBeGreaterThanOrEqual(to.r - 0.5);
    }
    expect(layout.at.get("agent:cora")!.r).toBeGreaterThan(layout.at.get("task:k")!.r);
  });

  it("is deterministic for the same data and keeps nodes separated", () => {
    expect(layoutGraph(graph, view)).toEqual(layout);
    for (let i = 0; i < layout.nodes.length; i += 1) {
      for (let j = i + 1; j < layout.nodes.length; j += 1) {
        const a = layout.nodes[i]!;
        const b = layout.nodes[j]!;
        expect(Math.hypot(a.x - b.x, a.y - b.y)).toBeGreaterThanOrEqual(a.r + b.r);
      }
    }
  });

  it("re-routes links cleanly when a node is dragged", () => {
    const moved = new Map(layout.at);
    const cora = moved.get("agent:cora")!;
    moved.set("agent:cora", { ...cora, x: cora.x + 250, y: cora.y - 120 });
    const rerouted = routeLinks(view.links, moved);
    const link = rerouted.find((l) => l.link.to === "agent:cora")!;
    expect(Math.hypot(link.x2 - (cora.x + 250), link.y2 - (cora.y - 120))).toBeLessThan(cora.r + 4);
  });

  it("moves between nodes with arrow keys", () => {
    const dirs = ["ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight"] as const;
    const targets = dirs.map((d) => nextNode(layout, view, "agent:cora", d)).filter(Boolean);
    expect(targets.length).toBeGreaterThan(0);
  });

  it("zooms about a point, within limits, and brings a node in", () => {
    const start = startView(layout, { width: 900, height: 600 }, graph.root);
    const near = zoomAt(start, 1.25, { x: 100, y: 100 });
    expect((100 - near.x) / near.k).toBeCloseTo((100 - start.x) / start.k);
    expect(zoomAt(start, 1_000, { x: 0, y: 0 }).k).toBe(3);
    expect(zoomAt(start, 0.0001, { x: 0, y: 0 }).k).toBe(0.1);
    const box = { width: 300, height: 300 };
    const node = layout.at.get("task:k")!;
    const moved = bringIn({ x: 0, y: 0, k: 1 }, node, box);
    expect(moved.x + (node.x - node.r)).toBeGreaterThanOrEqual(0);
    expect(moved.x + (node.x + node.r)).toBeLessThanOrEqual(300);
  });

  it("keeps the tap area and measured label above the controls, starting at the left if too wide", () => {
    const box = { width: 390, height: 220 };
    const node = { ...layout.at.get("task:k")!, x: 0, y: 0 };
    const label = { x: 14, y: -21, width: 150, height: 42 };
    const moved = bringIn({ x: 350, y: 200, k: 2 }, node, box, label);
    expect(moved.x + (label.x + label.width) * moved.k).toBeLessThanOrEqual(box.width);
    expect(moved.y + (label.y + label.height) * moved.k).toBeLessThanOrEqual(box.height - 64);
    const wide = bringIn({ ...moved, k: 3 }, node, box, label);
    expect(wide.x - 16 * wide.k).toBe(0);
    expect(wide.y + label.y * wide.k).toBeGreaterThanOrEqual(0);
    const small = bringIn({ x: -100, y: 200, k: 0.25 }, node, box, label);
    expect(small.x).toBeGreaterThanOrEqual(22);
    expect(small.y + 22).toBeLessThanOrEqual(box.height - 64);
  });

  it("wraps multi-line node labels and cuts long text", () => {
    expect(wrapLabel("Ada")).toEqual(["Ada"]);
    expect(wrapLabel("ICM Zettelkasten Standard 0.1 About", 14, 3)).toEqual([
      "ICM",
      "Zettelkasten",
      "Standard 0.1…",
    ]);
    expect(cutText("Ada", 100, 14)).toBe("Ada");
    expect(cutText("A very long name that does not fit", 100, 14)).toMatch(/^A very.*…$/);
  });
});
