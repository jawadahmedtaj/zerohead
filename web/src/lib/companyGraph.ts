import type {
  Agent,
  Approval,
  Company,
  MemoryGraphResult,
  Project,
  Run,
  Task,
  Team,
} from "../api/types";
import type { AgentLine } from "./agentsState";
import { memoryPageHref, teamMemoryPath } from "./memory";
import { askedFor, canChat, isOpenTask, latestRunsByTask, taskState, type StateTone } from "./tasks";
import { onTheirOwn, roleWords } from "./team";
import { teamOutline } from "./teams";

/**
 * The company as a graph: who is in it, where they sit, the work and projects they are
 * linked to, and the pages, notes and people in company memory. Pure. Every link comes from
 * a field of a loaded record or a resolved memory link. A record that is not loaded makes no
 * link: the node says that something is not available, which is never the same as "unassigned".
 * Nodes carry names, titles, roles, tags and states only. No instructions, descriptions,
 * settings, project folders, environments, page bodies or contact details ever enter the model.
 */

export type NodeKind = "company" | "team" | "agent" | "project" | "task" | "memory";

/** Each link points from the record that holds the field to the record it names. */
export type LinkKind =
  | "top"
  | "reports"
  | "member"
  | "team_under"
  | "team_inside"
  | "assigned"
  | "in_project"
  | "attached"
  | "subtask"
  | "blocks"
  | "mentions"
  | "references"
  | "team_memory"
  | "authored";

export const LINK_KINDS: readonly LinkKind[] = [
  "top",
  "reports",
  "member",
  "team_under",
  "team_inside",
  "assigned",
  "in_project",
  "attached",
  "subtask",
  "blocks",
  "mentions",
  "references",
  "team_memory",
  "authored",
];

/** What a link is called from each of its ends, and in the key. */
export const LINK_WORDS: Record<LinkKind, { key: string; out: string; in: string }> = {
  top: { key: "At the top, under you", out: "At the top of", in: "At the top" },
  reports: { key: "Reports to", out: "Reports to", in: "Leads" },
  member: { key: "Member of team", out: "In team", in: "Members" },
  team_under: { key: "Team under agent", out: "Sits under", in: "Teams under it" },
  team_inside: { key: "Team inside team", out: "Inside", in: "Teams inside it" },
  assigned: { key: "Assigned to", out: "Assigned to", in: "Assigned work" },
  in_project: { key: "Task in project", out: "In project", in: "Tasks in it" },
  attached: { key: "Project attached to agent", out: "Attached projects", in: "Attached to" },
  subtask: { key: "Subtask of", out: "Subtask of", in: "Subtasks" },
  blocks: { key: "Blocks", out: "Blocks", in: "Blocked by" },
  mentions: { key: "Note mentions person", out: "Mentions", in: "Mentioned in" },
  references: { key: "Memory links to page", out: "Links to", in: "Linked from" },
  team_memory: { key: "Team memory", out: "Memory of", in: "Team memory" },
  authored: { key: "Last edited memory", out: "Last edited", in: "Last edited by" },
};

export type AgentFacet = "you" | "working" | "paused" | "idle";
/** `missing`: its assignee is not among the loaded records. `unknown`: that list is not loaded. */
export type Assignment = "agent" | "team" | "none" | "missing" | "unknown";

export type MemoryFolderScope =
  | "all"
  | "decisions"
  | "knowledge"
  | "skills"
  | "notes"
  | "people"
  | "teams"
  | "handoffs";

export const MEMORY_FOLDER_SCOPES: readonly { key: MemoryFolderScope; label: string }[] = [
  { key: "all", label: "All memory" },
  { key: "notes", label: "Notes" },
  { key: "people", label: "People" },
  { key: "knowledge", label: "Knowledge" },
  { key: "decisions", label: "Decisions" },
  { key: "skills", label: "Skills" },
  { key: "teams", label: "Team memory" },
  { key: "handoffs", label: "Handoffs" },
];

const MEMORY_FOLDER_WORDS: Record<string, string> = {
  decisions: "Decision",
  knowledge: "Knowledge",
  skills: "Skill",
  notes: "Note",
  people: "Person",
  teams: "Team memory",
  handoffs: "Handoff",
};

export function memoryFolderWord(folder: string | null): string {
  if (!folder) return "Memory";
  return MEMORY_FOLDER_WORDS[folder] ?? "Memory";
}

export interface GraphNode {
  /** The kind and the record's ID, so two kinds never share one. */
  id: string;
  kind: NodeKind;
  refId: string;
  name: string;
  /** One line under the name. */
  status: string;
  tone: StateTone;
  alert: boolean;
  /** An agent's role or a memory person's role; empty for the others. */
  role: string;
  /** A task's number. */
  number: number | null;
  facet: AgentFacet | null;
  assignment: Assignment | null;
  blocked: boolean;
  open: boolean;
  independent: boolean;
  /** For memory nodes: top folder (decisions, knowledge, notes, people, skills, teams, handoffs). */
  memoryFolder: string | null;
  /** For memory nodes: exact repository path. */
  memoryPath: string | null;
  /** For memory note nodes: frontmatter tags. */
  tags: string[];
  /** Number of links touching this node in the full graph. */
  degree: number;
  /** Links this record names whose other end is not among the loaded records. */
  missing: Partial<Record<LinkKind, number>>;
  /** Plain facts that are not links, for the details. */
  notes: string[];
  /** The agent that asked another one for this task, and whether it has a chat. */
  askedBy: { id: string; name: string; chat: boolean } | null;
  updatedAt: number;
}

export interface GraphLink {
  id: string;
  kind: LinkKind;
  from: string;
  to: string;
  /** An attached project that new work goes to by default. */
  byDefault: boolean;
}

export interface CompanyGraph {
  root: string;
  nodes: Map<string, GraphNode>;
  links: GraphLink[];
  linksOf: Map<string, GraphLink[]>;
  /** Where the org tree places a team or an agent: the node above it, for folding and hierarchy. */
  above: Map<string, string>;
  /** Teams and agents in the Team page's order. */
  order: string[];
  /** Tasks: what needs the owner, then what runs, then the most recently changed. */
  tasks: string[];
  projects: string[];
  /** Memory pages: most connected first, then newest change, then path. */
  memory: string[];
  /** Whether the computer says which projects are attached to agents (API level 50). */
  attachmentsKnown: boolean;
}

export interface CompanyGraphInput {
  company: Pick<Company, "id" | "name">;
  agents: readonly Agent[];
  /** Left out while a list is loading or could not be loaded: its links are then unknown. */
  teams: readonly Team[] | undefined;
  projects: readonly Pick<Project, "id" | "name">[] | undefined;
  tasks: readonly Task[] | undefined;
  memory?: MemoryGraphResult | undefined;
  attachmentsKnown: boolean;
  /** Whether its bots ask each other (API level 78), so a task says who asked. */
  asksKnown?: boolean;
  /** Whether the computer has teams at all (API level 19). Below it, no agent is said to be in none. */
  teamsKnown: boolean;
  lines: ReadonlyMap<string, AgentLine>;
  runs: readonly Run[];
  approvals: readonly Approval[];
  unseenFailed: readonly Run[];
  teamTasks: readonly { task: Task; team: Team }[];
  now: number;
}

export const nodeId = (kind: NodeKind, id: string) => `${kind}:${id}`;

/** A project's name and ID, and nothing else of it. */
export function graphProjects(projects: readonly Project[]): Pick<Project, "id" | "name">[] {
  return projects.map(({ id, name }) => ({ id, name }));
}

function plural(n: number, one: string, many = `${one}s`): string {
  return `${n} ${n === 1 ? one : many}`;
}

/** What the agent does now, in the sidebar's words. Paused and idle come before the role, so a cut never hides them. */
function agentStatus(agent: Agent, line: AgentLine | undefined): string {
  const role = roleWords(agent.title);
  if (!line) return role;
  if (line.text === `${role}, paused`) return `Paused · ${role}`;
  if (line.text === `${role}, idle`) return `Idle · ${role}`;
  return line.text;
}

/**
 * Whether every team above this one is loaded and the last of them sits at the top. A missing
 * team, a loop, or an agent on the way up makes it false: nobody then knows it ends with the owner.
 */
function endsAtTop(team: Team, teamById: ReadonlyMap<string, Team>): boolean {
  const seen = new Set<string>();
  let at: Team | undefined = team;
  while (at && !seen.has(at.id)) {
    if (at.parent_agent_id) return false;
    if (!at.parent_team_id) return true;
    seen.add(at.id);
    at = teamById.get(at.parent_team_id);
  }
  return false;
}

/** What an agent's team field says when it makes no link, so that no team and an unknown one differ. */
function teamNotes(agent: Agent, input: CompanyGraphInput): string[] {
  if (agent.independent) return ["Works on its own for you, outside the teams."];
  if (!input.teamsKnown) return [];
  if (!agent.team_id) return ["Not in a team."];
  return input.teams === undefined ? ["In a team, but teams are not loaded."] : [];
}

function memoryStatus(
  folder: string,
  path: string,
  role: string | null | undefined,
  tags: readonly string[],
  teamById: ReadonlyMap<string, Team>,
): string {
  if (folder === "people") return role?.trim() || "Person in memory";
  if (folder === "teams") {
    const match = /^teams\/([^/]+)\//.exec(path);
    const team = match ? teamById.get(match[1]!) : undefined;
    return team ? `${team.name} memory` : "Team memory";
  }
  if (folder === "notes") {
    return tags.length > 0 ? `Note · ${tags.slice(0, 2).join(", ")}` : "Note";
  }
  return memoryFolderWord(folder);
}

export function buildCompanyGraph(input: CompanyGraphInput): CompanyGraph {
  const agents = input.agents.filter((a) => a.archived_at == null && a.deleted_at == null);
  const teams = input.teams ?? [];
  // Chats and the owner's own to-dos are private. A link to one counts as not available.
  const tasks = (input.tasks ?? []).filter((t) => t.kind !== "chat" && t.kind !== "personal");
  const memoryPages = input.memory?.pages ?? [];
  const memoryLinks = input.memory?.links ?? [];
  const agentById = new Map(agents.map((a) => [a.id, a]));
  const teamById = new Map(teams.map((t) => [t.id, t]));

  const nodes = new Map<string, GraphNode>();
  const links: GraphLink[] = [];
  const linksOf = new Map<string, GraphLink[]>();
  const seenLinks = new Set<string>();

  const add = (node: Pick<GraphNode, "kind" | "refId" | "name"> & Partial<GraphNode>): GraphNode => {
    const full: GraphNode = {
      id: nodeId(node.kind, node.refId),
      status: "",
      tone: "plain",
      alert: false,
      role: "",
      number: null,
      facet: null,
      assignment: null,
      blocked: false,
      open: true,
      independent: false,
      memoryFolder: null,
      memoryPath: null,
      tags: [],
      degree: 0,
      missing: {},
      notes: [],
      askedBy: null,
      updatedAt: 0,
      ...node,
    };
    nodes.set(full.id, full);
    return full;
  };
  /** Adds the link when both ends are loaded, or counts it as missing on the record naming it. */
  const link = (kind: LinkKind, from: string, to: string, holder: string, byDefault = false): boolean => {
    if (from === to) return false;
    if (!nodes.has(from) || !nodes.has(to)) {
      const node = nodes.get(holder);
      if (node) node.missing[kind] = (node.missing[kind] ?? 0) + 1;
      return false;
    }
    const id = `${kind}|${from}|${to}`;
    if (seenLinks.has(id)) return true;
    seenLinks.add(id);
    const made = { id, kind, from, to, byDefault };
    links.push(made);
    for (const end of [from, to]) {
      const list = linksOf.get(end);
      if (list) list.push(made);
      else linksOf.set(end, [made]);
    }
    return true;
  };

  // ---- Nodes ----
  const root = add({
    kind: "company",
    refId: input.company.id,
    name: input.company.name,
    status: "You, the owner",
  });

  const memberCount = new Map<string, number>();
  for (const agent of agents) {
    if (agent.team_id) memberCount.set(agent.team_id, (memberCount.get(agent.team_id) ?? 0) + 1);
  }
  for (const team of teams) {
    const members = memberCount.get(team.id) ?? 0;
    add({ kind: "team", refId: team.id, name: team.name, status: members === 0 ? "Nobody yet" : plural(members, "agent") });
  }
  for (const agent of agents) {
    const line = input.lines.get(agent.id);
    const facet: AgentFacet = line?.needsYou
      ? "you"
      : line?.ring === "working"
        ? "working"
        : agent.status === "paused" || line?.text.startsWith("Paused until")
          ? "paused"
          : "idle";
    add({
      kind: "agent",
      refId: agent.id,
      name: agent.name,
      role: roleWords(agent.title),
      status: agentStatus(agent, line),
      tone: facet === "you" ? "you" : facet === "working" ? "alive" : "plain",
      facet,
      independent: Boolean(agent.independent),
      notes: teamNotes(agent, input),
    });
  }
  for (const { id, name } of input.projects ?? []) add({ kind: "project", refId: id, name });

  const runsByTask = latestRunsByTask(input.runs);
  const approvalTasks = new Set(
    input.approvals.filter((a) => a.status === "pending").map((a) => a.task_id),
  );
  const failedTasks = new Set(
    input.unseenFailed.filter((r) => r.status === "failed" && r.seen_at == null).map((r) => r.task_id),
  );
  const pickTasks = new Set(input.teamTasks.map(({ task }) => task.id));
  for (const task of tasks) {
    const assignee = task.assignee_agent_id ? (agentById.get(task.assignee_agent_id) ?? null) : null;
    const state = taskState(task, {
      agent: assignee,
      approval: approvalTasks.has(task.id),
      failedUnseen: failedTasks.has(task.id),
      runs: runsByTask.get(task.id) ?? [],
      now: input.now,
      pickAgent: pickTasks.has(task.id),
    });
    const assignment: Assignment = task.assignee_agent_id
      ? assignee
        ? "agent"
        : "missing"
      : task.assignee_team_id
        ? input.teams === undefined
          ? "unknown"
          : teamById.has(task.assignee_team_id)
            ? "team"
            : "missing"
        : "none";
    const by = input.asksKnown ? askedFor(task, agentById) : null;
    const asked = task.asked_agent_id ? agentById.get(task.asked_agent_id) : undefined;
    add({
      kind: "task",
      refId: task.id,
      name: task.title,
      number: task.number,
      status: state.text,
      tone: state.tone,
      alert: Boolean(state.alert),
      assignment,
      blocked: task.status === "blocked",
      open: isOpenTask(task),
      notes: asked ? [`${asked.name} was asked to pick who does this. It is not assigned to ${asked.name}.`] : [],
      askedBy: by ? { id: by.id, name: by.name, chat: canChat(by) } : null,
      updatedAt: task.updated_at,
    });
  }

  for (const page of memoryPages) {
    const folder = page.folder || page.path.split("/")[0] || "";
    const displayPath = teamMemoryPath(page.path, teams);
    const tags = page.tags ?? [];
    const notes: string[] = [displayPath];
    if (tags.length > 0) notes.push(`Tags: ${tags.join(", ")}`);
    add({
      kind: "memory",
      refId: page.path,
      name: page.title || page.path,
      role: page.role?.trim() ?? "",
      status: memoryStatus(folder, page.path, page.role, tags, teamById),
      memoryFolder: folder,
      memoryPath: page.path,
      tags,
      notes,
      updatedAt: page.changed_at ?? 0,
    });
  }

  // ---- Links ----
  for (const team of teams) {
    const id = nodeId("team", team.id);
    if (team.parent_agent_id) link("team_under", id, nodeId("agent", team.parent_agent_id), id);
    else if (team.parent_team_id) link("team_inside", id, nodeId("team", team.parent_team_id), id);
    else link("top", id, root.id, id);
  }
  for (const agent of agents) {
    const id = nodeId("agent", agent.id);
    if (agent.team_id && input.teams !== undefined) link("member", id, nodeId("team", agent.team_id), id);
    if (agent.reports_to) link("reports", id, nodeId("agent", agent.reports_to), id);
    else if (!agent.independent && !agent.team_id) link("top", id, root.id, id);
    else {
      const team = agent.team_id ? teamById.get(agent.team_id) : undefined;
      if (team && endsAtTop(team, teamById)) nodes.get(id)!.notes.push(`Reports to you, through ${team.name}.`);
    }
    // Attached means the agent can work there. It says nothing about who owns the project.
    if (input.projects !== undefined && input.attachmentsKnown) {
      for (const project of agent.project_ids ?? []) {
        link("attached", id, nodeId("project", project), id, project === agent.default_project_id);
      }
    }
  }
  for (const task of tasks) {
    const id = nodeId("task", task.id);
    if (task.assignee_agent_id) link("assigned", id, nodeId("agent", task.assignee_agent_id), id);
    else if (task.assignee_team_id && input.teams !== undefined) {
      link("assigned", id, nodeId("team", task.assignee_team_id), id);
    }
    if (task.project_id && input.projects !== undefined) link("in_project", id, nodeId("project", task.project_id), id);
    if (task.parent_task_id) link("subtask", id, nodeId("task", task.parent_task_id), id);
    for (const blocker of new Set(task.blocked_by)) link("blocks", nodeId("task", blocker), id, id);
  }
  for (const page of memoryPages) {
    const id = nodeId("memory", page.path);
    const teamMatch = /^teams\/([^/]+)\//.exec(page.path);
    if (teamMatch && input.teams !== undefined) {
      link("team_memory", id, nodeId("team", teamMatch[1]!), id);
    }
    const authorId = page.changed_by?.id;
    if (authorId && authorId.startsWith("agent:")) {
      const agentId = authorId.slice("agent:".length);
      if (agentById.has(agentId)) {
        link("authored", nodeId("agent", agentId), id, id);
      }
    }
  }
  for (const edge of memoryLinks) {
    const from = nodeId("memory", edge.from);
    const to = nodeId("memory", edge.to);
    link(edge.kind === "mentions" ? "mentions" : "references", from, to, from);
  }

  for (const { id } of input.projects ?? []) {
    const node = nodes.get(nodeId("project", id))!;
    const own = linksOf.get(node.id) ?? [];
    const attached = own.filter((l) => l.kind === "attached").length;
    node.status = !input.attachmentsKnown
      ? "Project"
      : attached === 0
        ? "No agent attached"
        : `${plural(attached, "agent")} attached`;
  }

  for (const node of nodes.values()) {
    node.degree = linksOf.get(node.id)?.length ?? 0;
  }

  // ---- The order and the place of teams and agents, as the Team page has them ----
  const above = new Map<string, string>();
  const order: string[] = [];
  const path: string[] = [];
  for (const row of teamOutline(agents, teams)) {
    const id = row.kind === "team" ? nodeId("team", row.team.id) : nodeId("agent", row.agent.id);
    order.push(id);
    path.length = row.depth;
    path.push(id);
    const parent = row.depth > 0 ? path[row.depth - 1] : undefined;
    if (parent) above.set(id, parent);
    else if (linksOf.get(id)?.some((l) => l.kind === "top")) above.set(id, root.id);
  }
  for (const agent of onTheirOwn(agents)) order.push(nodeId("agent", agent.id));

  const rank = (node: GraphNode) => (node.tone === "you" ? 0 : node.tone === "alive" ? 1 : 2);
  const taskNodes = [...nodes.values()].filter((n) => n.kind === "task");
  taskNodes.sort(
    (a, b) => rank(a) - rank(b) || b.updatedAt - a.updatedAt || (b.number ?? 0) - (a.number ?? 0),
  );
  const projects = [...nodes.values()]
    .filter((n) => n.kind === "project")
    .sort((a, b) => a.name.localeCompare(b.name) || a.id.localeCompare(b.id));
  const memoryNodes = [...nodes.values()]
    .filter((n) => n.kind === "memory")
    .sort((a, b) => b.degree - a.degree || b.updatedAt - a.updatedAt || a.refId.localeCompare(b.refId));

  return {
    root: root.id,
    nodes,
    links,
    linksOf,
    above,
    order,
    tasks: taskNodes.map((n) => n.id),
    projects: projects.map((n) => n.id),
    memory: memoryNodes.map((n) => n.id),
    attachmentsKnown: input.attachmentsKnown,
  };
}

// ---- What is shown ---------------------------------------------------------

export type TaskScope = "open" | "you" | "running" | "blocked" | "unassigned" | "finished" | "all";

export const TASK_SCOPES: readonly { key: TaskScope; label: string }[] = [
  { key: "open", label: "Open" },
  { key: "you", label: "Waiting on you" },
  { key: "running", label: "Running" },
  { key: "blocked", label: "Blocked" },
  { key: "unassigned", label: "Unassigned" },
  { key: "finished", label: "Finished" },
  { key: "all", label: "All" },
];

export const AGENT_FACETS: readonly { key: AgentFacet | "any"; label: string }[] = [
  { key: "any", label: "Any status" },
  { key: "you", label: "Needs you" },
  { key: "working", label: "Working" },
  { key: "paused", label: "Paused" },
  { key: "idle", label: "Idle" },
];

/** Tasks are added in steps of this many, so a long list never floods the graph. */
export const TASK_STEP = 24;
/** Memory pages are added in steps of this many, hubs first. */
export const MEMORY_STEP = 120;
/** Above this many teams and agents, the graph starts with its branches folded. */
export const FOLD_ABOVE = 40;

export type ShownKind = Exclude<NodeKind, "company">;

export interface GraphFilters {
  kinds: Record<ShownKind, boolean>;
  agents: AgentFacet | "any";
  tasks: TaskScope;
  memoryFolder: MemoryFolderScope;
  links: Record<LinkKind, boolean>;
  taskLimit: number;
  memoryLimit: number;
  /** 0 = whole graph; 1 or 2 = isolate the picked node's neighborhood to N hops. */
  localDepth: 0 | 1 | 2;
  folded: ReadonlySet<string>;
  /** Shown whatever the filters say: what the owner searched for or picked in the details. */
  pinned: ReadonlySet<string>;
}

export function startFilters(graph: CompanyGraph): GraphFilters {
  return {
    kinds: { team: true, agent: true, project: true, task: false, memory: true },
    agents: "any",
    tasks: "open",
    memoryFolder: "all",
    links: Object.fromEntries(LINK_KINDS.map((k) => [k, true])) as Record<LinkKind, boolean>,
    taskLimit: TASK_STEP,
    memoryLimit: MEMORY_STEP,
    localDepth: 0,
    folded: graph.order.length > FOLD_ABOVE ? foldable(graph) : new Set(),
    pinned: new Set(),
  };
}

/** Every team or agent with another below it. */
export function foldable(graph: CompanyGraph): Set<string> {
  const ids = new Set(graph.above.values());
  ids.delete(graph.root);
  return ids;
}

export function taskInScope(node: GraphNode, scope: TaskScope): boolean {
  switch (scope) {
    case "open":
      return node.open;
    case "you":
      return node.tone === "you";
    case "running":
      return node.tone === "alive";
    case "blocked":
      return node.blocked;
    case "unassigned":
      return node.open && node.assignment === "none";
    case "finished":
      return !node.open;
    case "all":
      return true;
  }
}

export function memoryInScope(node: GraphNode, folder: MemoryFolderScope): boolean {
  return folder === "all" || node.memoryFolder === folder;
}

/** Nodes within `depth` hops of `center`, following active links. */
export function neighborhoodOf(
  graph: CompanyGraph,
  center: string,
  depth: 1 | 2,
  allowedLinks?: Readonly<Record<LinkKind, boolean>>,
): Set<string> {
  const reached = new Set<string>();
  if (!graph.nodes.has(center)) return reached;
  reached.add(center);
  let frontier = [center];
  for (let step = 0; step < depth; step += 1) {
    const next: string[] = [];
    for (const id of frontier) {
      for (const l of graph.linksOf.get(id) ?? []) {
        if (allowedLinks && !allowedLinks[l.kind]) continue;
        const other = l.from === id ? l.to : l.from;
        if (!reached.has(other)) {
          reached.add(other);
          next.push(other);
        }
      }
    }
    frontier = next;
    if (frontier.length === 0) break;
  }
  return reached;
}

export interface GraphGroup {
  key:
    | "tree"
    | "own"
    | "loose"
    | "hidden_assignee"
    | "missing_assignee"
    | "unassigned"
    | "attached"
    | "unattached"
    | "memory";
  label: string;
  ids: string[];
}

export interface GraphView {
  ids: Set<string>;
  links: GraphLink[];
  /** The nearest shown node above each shown one, for hierarchy/folding. */
  above: Map<string, string>;
  below: Map<string, string[]>;
  groups: GraphGroup[];
  /** Teams and agents folded away under a node. */
  foldedCount: Map<string, number>;
  tasksInScope: number;
  tasksShown: number;
  memoryInScope: number;
  memoryShown: number;
}

export function viewGraph(
  graph: CompanyGraph,
  filters: GraphFilters,
  focusId: string | null = null,
): GraphView {
  const { nodes } = graph;
  const { pinned, folded, kinds } = filters;
  const ids = new Set<string>([graph.root]);
  const foldedCount = new Map<string, number>();
  const foldedAway = new Set<string>();

  // In order, a node comes after the one above it, so one pass settles every fold.
  for (const id of graph.order) {
    const node = nodes.get(id)!;
    const parent = graph.above.get(id);
    if (parent && (folded.has(parent) || foldedAway.has(parent))) {
      foldedAway.add(id);
      for (let at: string | undefined = parent; at; at = graph.above.get(at)) {
        if (folded.has(at) && !foldedAway.has(at)) {
          foldedCount.set(at, (foldedCount.get(at) ?? 0) + 1);
          break;
        }
      }
      if (!pinned.has(id)) continue;
    }
    const fits =
      node.kind === "agent"
        ? kinds.agent && (filters.agents === "any" || node.facet === filters.agents)
        : kinds.team;
    if (fits || pinned.has(id)) ids.add(id);
  }

  const assigneeOf = (id: string) =>
    graph.linksOf.get(id)?.find((l) => l.kind === "assigned" && l.from === id)?.to ?? null;
  const scopedTasks = graph.tasks.filter((id) => taskInScope(nodes.get(id)!, filters.tasks));
  let tasksShown = 0;
  if (kinds.task) {
    for (const id of scopedTasks) {
      if (tasksShown >= filters.taskLimit) break;
      ids.add(id);
      tasksShown += 1;
    }
  }
  for (const id of pinned) if (nodes.get(id)?.kind === "task") ids.add(id);
  for (const id of graph.projects) if (kinds.project || pinned.has(id)) ids.add(id);

  const scopedMemory = graph.memory.filter((id) => memoryInScope(nodes.get(id)!, filters.memoryFolder));
  let memoryShown = 0;
  if (kinds.memory) {
    for (const id of scopedMemory) {
      if (memoryShown >= filters.memoryLimit) break;
      ids.add(id);
      memoryShown += 1;
    }
  }
  for (const id of pinned) if (nodes.get(id)?.kind === "memory") ids.add(id);

  // Local neighborhood isolation ("blown-up local graph" mode): when active with a picked node,
  // keep only nodes within `localDepth` hops (also pulling in direct neighbours that filters hid).
  if (filters.localDepth !== 0 && focusId && nodes.has(focusId)) {
    const local = neighborhoodOf(graph, focusId, filters.localDepth, filters.links);
    ids.clear();
    for (const id of local) ids.add(id);
  }

  // ---- Hierarchy metadata & grouping ----
  const above = new Map<string, string>();
  const below = new Map<string, string[]>();
  const groups: Record<GraphGroup["key"], GraphGroup> = {
    tree: { key: "tree", label: "", ids: ids.has(graph.root) ? [graph.root] : [] },
    own: { key: "own", label: "On their own", ids: [] },
    loose: { key: "loose", label: "Place not available", ids: [] },
    hidden_assignee: { key: "hidden_assignee", label: "Assigned, but not shown here", ids: [] },
    missing_assignee: { key: "missing_assignee", label: "Assignee not available", ids: [] },
    unassigned: { key: "unassigned", label: "Unassigned work", ids: [] },
    attached: { key: "attached", label: "", ids: [] },
    unattached: { key: "unattached", label: "Not attached to an agent", ids: [] },
    memory: { key: "memory", label: "Memory", ids: [] },
  };
  const hang = (id: string, parent: string) => {
    above.set(id, parent);
    const list = below.get(parent);
    if (list) list.push(id);
    else below.set(parent, [id]);
  };
  for (const id of graph.tasks) {
    if (!ids.has(id)) continue;
    const node = nodes.get(id)!;
    const assignee = assigneeOf(id);
    if (assignee && ids.has(assignee)) hang(id, assignee);
    else if (assignee) groups.hidden_assignee.ids.push(id);
    else if (node.assignment === "none") groups.unassigned.ids.push(id);
    else groups.missing_assignee.ids.push(id);
  }
  for (const id of graph.order) {
    if (!ids.has(id)) continue;
    if (nodes.get(id)!.independent) {
      groups.own.ids.push(id);
      continue;
    }
    let parent = graph.above.get(id);
    while (parent && !ids.has(parent)) parent = graph.above.get(parent);
    if (parent) hang(id, parent);
    else groups.loose.ids.push(id);
  }
  for (const id of graph.projects) {
    if (!ids.has(id)) continue;
    const attached = !graph.attachmentsKnown || graph.linksOf.get(id)?.some((l) => l.kind === "attached");
    groups[attached ? "attached" : "unattached"].ids.push(id);
  }
  for (const id of graph.memory) {
    if (ids.has(id)) groups.memory.ids.push(id);
  }

  return {
    ids,
    links: graph.links.filter((l) => filters.links[l.kind] && ids.has(l.from) && ids.has(l.to)),
    above,
    below,
    groups: Object.values(groups).filter((g) => g.ids.length > 0),
    foldedCount,
    tasksInScope: scopedTasks.length,
    tasksShown,
    memoryInScope: scopedMemory.length,
    memoryShown,
  };
}

/** The nodes above `id`, nearest first, that must be unfolded for it to show. */
export function placeAbove(graph: CompanyGraph, id: string): string[] {
  const start =
    graph.nodes.get(id)?.kind === "task"
      ? graph.linksOf.get(id)?.find((l) => l.kind === "assigned" && l.from === id)?.to
      : graph.above.get(id);
  const path: string[] = [];
  const seen = new Set<string>();
  for (let at = start; at && !seen.has(at); at = graph.above.get(at)) {
    seen.add(at);
    path.push(at);
  }
  return path;
}

// ---- Search and neighbours --------------------------------------------------

export const KIND_WORDS: Record<NodeKind, string> = {
  company: "Company",
  team: "Team",
  agent: "Agent",
  project: "Project",
  task: "Task",
  memory: "Memory",
};

export function nodeKindWords(node: GraphNode): string {
  return node.kind === "memory" ? memoryFolderWord(node.memoryFolder) : KIND_WORDS[node.kind];
}

/** Everything loaded whose name, role, path, tag or number has the text, best first. Empty text finds nothing. */
export function searchGraph(graph: CompanyGraph, text: string): GraphNode[] {
  const query = text.trim().toLocaleLowerCase();
  if (!query) return [];
  const bare = query.replace(/^#/, "");
  const score = (node: GraphNode): number => {
    const name = node.name.toLocaleLowerCase();
    if (node.number !== null && String(node.number) === bare) return 0;
    if (query.startsWith("#")) return -1;
    if (name === query) return 0;
    if (name.startsWith(query)) return 1;
    if (name.includes(` ${query}`)) return 2;
    if (name.includes(query)) return 3;
    if (node.role.toLocaleLowerCase().includes(query)) return 4;
    if (node.memoryPath?.toLocaleLowerCase().includes(query)) return 5;
    if (node.tags.some((t) => t.toLocaleLowerCase().includes(query))) return 6;
    return -1;
  };
  return [...graph.nodes.values()]
    .map((node) => ({ node, at: score(node) }))
    .filter(({ at }) => at >= 0)
    .sort((a, b) => a.at - b.at || b.node.degree - a.node.degree)
    .map(({ node }) => node);
}

export interface NeighbourGroup {
  key: string;
  label: string;
  kind: LinkKind;
  nodes: { node: GraphNode; byDefault: boolean }[];
}

/** What a node is linked to, by the kind of link and its direction. */
export function neighboursOf(graph: CompanyGraph, id: string): NeighbourGroup[] {
  const groups = new Map<string, NeighbourGroup>();
  for (const link of graph.linksOf.get(id) ?? []) {
    const out = link.from === id;
    const node = graph.nodes.get(out ? link.to : link.from)!;
    const key = `${link.kind}-${out ? "out" : "in"}`;
    const group = groups.get(key);
    const entry = { node, byDefault: link.byDefault };
    if (group) group.nodes.push(entry);
    else {
      const words = LINK_WORDS[link.kind];
      groups.set(key, { key, kind: link.kind, label: out ? words.out : words.in, nodes: [entry] });
    }
  }
  const at = (g: NeighbourGroup) => LINK_KINDS.indexOf(g.kind) * 2 + (g.key.endsWith("-in") ? 1 : 0);
  return [...groups.values()].sort((a, b) => at(a) - at(b));
}

const MISSING_WORDS: Partial<Record<LinkKind, [string, string]>> = {
  reports: ["Its manager is not available here.", ""],
  member: ["Its team is not available here.", ""],
  team_under: ["The agent it sits under is not available here.", ""],
  team_inside: ["The team it sits inside is not available here.", ""],
  assigned: ["It is assigned, but its assignee is not available here.", ""],
  in_project: ["Its project is not available here.", ""],
  attached: ["One attached project is not available here.", "attached projects are not available here."],
  subtask: ["Its parent task is not available here.", ""],
  blocks: ["One task that blocks it is not available here.", "tasks that block it are not available here."],
  team_memory: ["Its team is not available here.", ""],
};

/** Says each link whose other end is not loaded, so it is never read as "none". */
export function missingWords(node: GraphNode): string[] {
  return LINK_KINDS.flatMap((kind) => {
    const n = node.missing[kind] ?? 0;
    const words = MISSING_WORDS[kind];
    if (!n || !words) return [];
    return [n === 1 || !words[1] ? words[0] : `${n} ${words[1]}`];
  });
}

/** What the page of a node without an address of its own needs to find it: only its ID. */
export function nodeState(node: GraphNode): { openTeam: string } | { showProject: string } | undefined {
  if (node.kind === "team") return { openTeam: node.refId };
  if (node.kind === "project") return { showProject: node.refId };
  return undefined;
}

/** Where a node's own page is. A team opens in its sheet on Team, a project at its row on Projects. */
export function nodeHref(node: GraphNode): string {
  switch (node.kind) {
    case "company":
      return "/";
    case "team":
      return "/agents";
    case "agent":
      return `/agents/${node.refId}`;
    case "task":
      return `/tasks/${node.refId}`;
    case "project":
      return "/projects";
    case "memory":
      return memoryPageHref(node.memoryPath ?? node.refId);
  }
}
