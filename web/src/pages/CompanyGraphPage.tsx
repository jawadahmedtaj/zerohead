import { useMemo, useRef, useState } from "react";
import type { KeyboardEvent } from "react";
import { SlidersHorizontal } from "lucide-react";
import { useCompanies, useMemoryGraph, useProjects, useTasks, useTeams } from "../api/hooks";
import { useApi } from "../api/provider";
import { hasAgentProjects, hasHandoffs, hasTeams } from "../api/serverInfo";
import type { CompanyId } from "../api/types";
import { GraphCanvas, nodeTitle } from "../components/graph/GraphCanvas";
import { GraphDetails } from "../components/graph/GraphDetails";
import { GraphFilterPanel } from "../components/graph/GraphFilterPanel";
import { ErrorState, LoadingState, OfflineState } from "../components/ui";
import { countWord } from "../lib/agentsState";
import {
  MEMORY_STEP,
  TASK_STEP,
  buildCompanyGraph,
  foldable,
  graphProjects,
  neighboursOf,
  nodeKindWords,
  placeAbove,
  searchGraph,
  startFilters,
  viewGraph,
  type CompanyGraph,
  type GraphFilters,
  type LinkKind,
  type ShownKind,
} from "../lib/companyGraph";
import { teamCounts } from "../lib/team";
import { useAgentLines } from "../lib/useAgentRows";

/**
 * Graph: the company and its memory as an interactive network of links.
 * It only reads, from the lists the app already keeps live plus `memory.graph`.
 * Everything it holds (the picked node, the filters, the search) belongs to one
 * company on one computer, so another one starts afresh.
 */
export function CompanyGraphPage() {
  const { activeCompanyId, activeRemoteId, deviceId } = useApi();
  if (!activeCompanyId) return null;
  return (
    <LiveGraph key={`${activeRemoteId ?? "local"}|${deviceId ?? ""}|${activeCompanyId}`} companyId={activeCompanyId} />
  );
}

function LiveGraph({ companyId }: { companyId: CompanyId }) {
  const { connection, reconnectNow } = useApi();
  const company = useCompanies().data?.find((c) => c.id === companyId);
  const { state, rows, now } = useAgentLines(companyId);
  const teams = useTeams(companyId);
  const projects = useProjects(companyId);
  const tasks = useTasks(companyId);
  const memory = useMemoryGraph(companyId);
  const teamsOn = hasTeams(connection.server);
  const attachmentsKnown = hasAgentProjects(connection.server);
  const asksKnown = hasHandoffs(connection.server);

  // Names and IDs only, from here on.
  const named = useMemo(() => (projects.data ? graphProjects(projects.data) : undefined), [projects.data]);
  const teamList = teamsOn || teams.data ? teams.data : NO_TEAMS;
  const agentsKnown = !state.agentsPending && !(state.agentsError && state.agents.length === 0);
  const teamsSettled = teamList !== undefined || teams.isError;
  const companyName = company?.name ?? "Your company";
  const graph = useMemo(
    () =>
      agentsKnown && teamsSettled
        ? buildCompanyGraph({
            company: { id: companyId, name: companyName },
            agents: state.agents,
            teams: teamList,
            projects: named,
            tasks: tasks.data,
            memory: memory.data,
            attachmentsKnown,
            asksKnown,
            teamsKnown: teamsOn,
            lines: new Map(rows.map((r) => [r.agent.id, r.line])),
            runs: state.runs,
            approvals: state.approvals,
            unseenFailed: state.unseenFailed,
            teamTasks: state.teamTasks,
            now,
          })
        : null,
    [
      agentsKnown,
      teamsSettled,
      companyId,
      companyName,
      state.agents,
      teamList,
      named,
      tasks.data,
      memory.data,
      attachmentsKnown,
      asksKnown,
      teamsOn,
      rows,
      state.runs,
      state.approvals,
      state.unseenFailed,
      state.teamTasks,
      now,
    ],
  );

  if (!graph) {
    return (
      <div className="home">
        <div className="home-body">
          <div className="col">
            <h1 className="say">Graph</h1>
            {state.agentsError ? (
              <ErrorState message="Could not load the company." onRetry={state.retry} />
            ) : connection.state !== "connected" ? (
              <OfflineState resource="the graph" onReconnect={reconnectNow} />
            ) : (
              <LoadingState label="Loading the graph…" />
            )}
          </div>
        </div>
      </div>
    );
  }

  const failed = [
    teams.isError && teamList === undefined ? { what: "teams", retry: teams.refetch } : null,
    tasks.isError && !tasks.data ? { what: "tasks", retry: tasks.refetch } : null,
    projects.isError && !projects.data ? { what: "projects", retry: projects.refetch } : null,
    memory.isError && !memory.data ? { what: "memory", retry: memory.refetch } : null,
  ].filter((f) => f !== null);
  const counts = teamCounts(rows);
  return (
    <GraphScreen
      graph={graph}
      heading={headingWords(companyName, counts.total, teamList?.length ?? 0)}
      sub={activityWords(counts)}
      loaded={{
        team: teamsOn && teamList !== undefined,
        agent: true,
        project: named !== undefined,
        task: tasks.data !== undefined,
        memory: memory.data !== undefined,
      }}
      hasTeamsHere={teamsOn}
      failed={failed.map((f) => f.what)}
      onRetry={() => {
        for (const f of failed) void f.retry();
      }}
    />
  );
}

const NO_TEAMS: never[] = [];

function headingWords(name: string, agents: number, teams: number): string {
  if (agents === 0 && teams === 0) return `${name} has no agents yet.`;
  const who = `${countWord(agents)} ${agents === 1 ? "agent" : "agents"}`;
  return teams === 0
    ? `${name} has ${who}.`
    : `${name} has ${who} and ${countWord(teams)} ${teams === 1 ? "team" : "teams"}.`;
}

function activityWords({ total, working, needsYou }: ReturnType<typeof teamCounts>): string {
  if (total === 0) return "Add an agent on Team and it shows here.";
  const at = working === 0 ? "Nobody is at work" : `${countWord(working)} at work`;
  const needs = needsYou === 0 ? "nobody needs you" : `${countWord(needsYou)} ${needsYou === 1 ? "needs" : "need"} you`;
  const line = `${at}, ${needs}.`;
  return line.charAt(0).toUpperCase() + line.slice(1);
}

const SHOWN_KINDS: readonly { kind: ShownKind; label: string }[] = [
  { kind: "team", label: "Teams" },
  { kind: "agent", label: "Agents" },
  { kind: "project", label: "Projects" },
  { kind: "task", label: "Tasks" },
  { kind: "memory", label: "Memory" },
];

/** Results listed under the search. */
const RESULTS = 8;

function GraphScreen({
  graph,
  heading,
  sub,
  loaded,
  hasTeamsHere,
  failed,
  onRetry,
}: {
  graph: CompanyGraph;
  heading: string;
  sub: string;
  loaded: Record<ShownKind, boolean>;
  hasTeamsHere: boolean;
  failed: string[];
  onRetry: () => void;
}) {
  const [filters, setFilters] = useState<GraphFilters>(() => startFilters(graph));
  const [picked, setPicked] = useState<string | null>(null);
  const [filtersOpen, setFiltersOpen] = useState(false);
  const [query, setQuery] = useState("");
  const [placeKey, setPlaceKey] = useState(0);
  const filterButton = useRef<HTMLButtonElement | null>(null);
  const screen = useRef<HTMLDivElement | null>(null);

  // A node that is gone from the live data is not picked any more.
  const node = picked ? (graph.nodes.get(picked) ?? null) : null;
  const selected = node?.id ?? null;
  const view = useMemo(() => viewGraph(graph, filters, selected), [graph, filters, selected]);
  const results = useMemo(() => searchGraph(graph, query), [graph, query]);
  const folds = useMemo(() => foldable(graph), [graph]);
  const totals = useMemo(() => {
    const kinds: Record<ShownKind, number> = { team: 0, agent: 0, project: 0, task: 0, memory: 0 };
    for (const n of graph.nodes.values()) if (n.kind !== "company") kinds[n.kind] += 1;
    const links = new Map<LinkKind, number>();
    for (const l of graph.links) links.set(l.kind, (links.get(l.kind) ?? 0) + 1);
    return { kinds, links };
  }, [graph]);
  const shown = useMemo(() => {
    const kinds: Record<ShownKind, number> = { team: 0, agent: 0, project: 0, task: 0, memory: 0 };
    for (const id of view.ids) {
      const kind = graph.nodes.get(id)!.kind;
      if (kind !== "company") kinds[kind] += 1;
    }
    return kinds;
  }, [graph, view]);

  /** The owner changed what is shown: the drawing is placed again. */
  function change(next: Partial<GraphFilters>) {
    setFilters((prev) => ({ ...prev, pinned: new Set(selected ? [selected] : []), ...next }));
    setPlaceKey((k) => k + 1);
  }

  /** Picks a node, and puts it on the graph when a filter, a fold or a limit kept it off. */
  function select(id: string | null) {
    setPicked(id);
    if (!id) {
      if (filters.localDepth > 0) {
        setFilters((prev) => ({ ...prev, localDepth: 0 }));
        setPlaceKey((k) => k + 1);
      }
      return;
    }
    setFiltersOpen(false);
    if (view.ids.has(id)) return;
    const path = placeAbove(graph, id);
    setFilters((prev) => ({
      ...prev,
      folded: new Set([...prev.folded].filter((f) => !path.includes(f))),
      pinned: new Set([...prev.pinned, id]),
    }));
  }

  function focusCanvas() {
    screen.current?.querySelector<SVGGElement>('[data-node][tabindex="0"]')?.focus({ preventScroll: true });
  }

  function reset() {
    setFilters(startFilters(graph));
    setFiltersOpen(false);
    setPicked(null);
    setQuery("");
    setPlaceKey((k) => k + 1);
  }

  function choose(id: string) {
    select(id);
    setQuery("");
  }

  function onSearchKey(event: KeyboardEvent<HTMLInputElement>) {
    if (event.key === "Escape" && query) {
      event.preventDefault();
      setQuery("");
    } else if (event.key === "Enter" && results[0]) {
      event.preventDefault();
      choose(results[0].id);
    }
  }

  const work = node
    ? neighboursOf(graph, node.id)
        .flatMap((g) => g.nodes)
        .filter(({ node: n }) => (n.kind === "task" && n.open) || n.kind === "project")
        .map(({ node: n }) => n.id)
        .filter((id) => !view.ids.has(id))
    : [];
  const canFold = node !== null && folds.has(node.id);
  const moreTasks = filters.kinds.task && filters.localDepth === 0 ? view.tasksInScope - view.tasksShown : 0;
  const moreMemory = filters.kinds.memory && filters.localDepth === 0 ? view.memoryInScope - view.memoryShown : 0;
  const active =
    filters.agents !== "any" ||
    filters.tasks !== "open" ||
    filters.memoryFolder !== "all" ||
    filters.localDepth > 0 ||
    Object.values(filters.links).some((on) => !on);

  return (
    <div className="graph-page" ref={screen}>
      <header className="graph-head">
        <div className="graph-title">
          <h1 className="say">{heading}</h1>
          <p className="sub">{sub}</p>
        </div>
        <div className="graph-tools">
          <div className="graph-search">
            <input
              type="search"
              className="search-in"
              aria-label="Search the graph"
              placeholder="Search the graph"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              onKeyDown={onSearchKey}
              autoComplete="off"
              enterKeyHint="search"
            />
            {query.trim() ? (
              <div className="graph-results">
                <p role="status">
                  {results.length === 0
                    ? "Nothing here has that name."
                    : results.length > RESULTS
                      ? `The first ${RESULTS} of ${results.length} matches`
                      : `${results.length} ${results.length === 1 ? "match" : "matches"}`}
                </p>
                {results.length > 0 ? (
                  <ul aria-label="Search results">
                    {results.slice(0, RESULTS).map((n) => (
                      <li key={n.id}>
                        <button type="button" className="graph-neighbour" onClick={() => choose(n.id)}>
                          <span className="graph-neighbour-name">{nodeTitle(n)}</span>
                          <span className="graph-neighbour-kind">{nodeKindWords(n)}</span>
                        </button>
                      </li>
                    ))}
                  </ul>
                ) : null}
              </div>
            ) : null}
          </div>
          <button
            ref={filterButton}
            type="button"
            className="filter graph-kind graph-filters-button"
            aria-expanded={filtersOpen}
            aria-controls={filtersOpen ? "graph-filters" : undefined}
            onClick={() => {
              setFiltersOpen((open) => !open);
              if (!filtersOpen) setPicked(null);
            }}
          >
            <SlidersHorizontal className="icon" aria-hidden="true" />
            Filters
            {active ? <span className="filter-count">on</span> : null}
          </button>
          <div className="graph-kinds" role="group" aria-label="Show on the graph">
            {SHOWN_KINDS.filter(({ kind }) => kind !== "team" || hasTeamsHere).map(({ kind, label }) => (
              <button
                key={kind}
                type="button"
                className="filter graph-kind"
                aria-pressed={filters.kinds[kind]}
                disabled={!loaded[kind]}
                onClick={() => change({ kinds: { ...filters.kinds, [kind]: !filters.kinds[kind] }, localDepth: 0 })}
              >
                {label}
                <span className="filter-count">{loaded[kind] ? totals.kinds[kind] : "–"}</span>
              </button>
            ))}
          </div>
        </div>
        {failed.length > 0 ? (
          <p className="graph-failed" role="alert">
            Could not load {failed.join(" and ")}. What is missing here may still exist.
            <button type="button" className="btn" onClick={onRetry}>
              Try again
            </button>
          </p>
        ) : null}
      </header>

      <div className="graph-body">
        <GraphCanvas
          graph={graph}
          view={view}
          selected={selected}
          onSelect={select}
          onReset={reset}
          placeKey={placeKey}
        />
        {filtersOpen ? (
          <GraphFilterPanel
            filters={filters}
            counts={totals.links}
            onChange={change}
            onFoldAll={folds.size > 0 ? () => change({ folded: folds, pinned: new Set() }) : null}
            onUnfoldAll={filters.folded.size > 0 ? () => change({ folded: new Set() }) : null}
            onClose={() => {
              setFiltersOpen(false);
              filterButton.current?.focus();
            }}
          />
        ) : node ? (
          <GraphDetails
            graph={graph}
            node={node}
            onSelect={select}
            onClose={() => {
              select(null);
              focusCanvas();
            }}
            fold={
              canFold
                ? {
                    folded: filters.folded.has(node.id),
                    toggle: () => {
                      const folded = new Set(filters.folded);
                      if (!folded.delete(node.id)) folded.add(node.id);
                      setFilters((prev) => ({ ...prev, folded }));
                    },
                  }
                : null
            }
            onShowWork={
              work.length > 0
                ? () => setFilters((prev) => ({ ...prev, pinned: new Set([...prev.pinned, ...work.slice(0, TASK_STEP)]) }))
                : null
            }
            localDepth={filters.localDepth}
            onLocalDepth={(localDepth) => change({ localDepth })}
          />
        ) : null}
      </div>

      <footer className="graph-foot">
        <p className="sr-only" role="status">
          {node ? `Details of ${nodeTitle(node)} are shown.` : ""}
        </p>
        <p>{shownWords(shown, totals.kinds, filters, view.tasksInScope, view.memoryInScope)}</p>
        {moreTasks > 0 ? (
          <button
            type="button"
            className="btn"
            onClick={() => setFilters((prev) => ({ ...prev, taskLimit: prev.taskLimit + TASK_STEP }))}
          >
            Show {Math.min(TASK_STEP, moreTasks)} more tasks
          </button>
        ) : null}
        {filters.taskLimit > TASK_STEP && filters.kinds.task ? (
          <button type="button" className="btn btn-plain" onClick={() => change({ taskLimit: TASK_STEP })}>
            Show fewer tasks
          </button>
        ) : null}
        {moreMemory > 0 ? (
          <button
            type="button"
            className="btn"
            onClick={() => setFilters((prev) => ({ ...prev, memoryLimit: prev.memoryLimit + MEMORY_STEP }))}
          >
            Show {Math.min(MEMORY_STEP, moreMemory)} more memory
          </button>
        ) : null}
        {filters.memoryLimit > MEMORY_STEP && filters.kinds.memory ? (
          <button type="button" className="btn btn-plain" onClick={() => change({ memoryLimit: MEMORY_STEP })}>
            Show fewer memory
          </button>
        ) : null}
      </footer>
    </div>
  );
}

/** "Showing 4 teams, 12 agents, 3 projects, 18 memory pages, 24 of 57 matching tasks." */
function shownWords(
  shown: Record<ShownKind, number>,
  totals: Record<ShownKind, number>,
  filters: GraphFilters,
  tasksInScope: number,
  memoryInScope: number,
): string {
  const parts = SHOWN_KINDS.filter(({ kind }) => totals[kind] > 0 && (filters.kinds[kind] || shown[kind] > 0)).map(
    ({ kind, label }) => {
      if (kind === "task") {
        const all = Math.max(tasksInScope, shown.task);
        return shown.task === all
          ? `${all} ${all === 1 ? "matching task" : "matching tasks"}`
          : `${shown.task} of ${all} matching tasks`;
      }
      if (kind === "memory") {
        const all = Math.max(memoryInScope, shown.memory);
        return shown.memory === all
          ? `${all} ${all === 1 ? "memory page" : "memory pages"}`
          : `${shown.memory} of ${all} memory pages`;
      }
      const all = totals[kind];
      const word = label.toLowerCase();
      return shown[kind] === all
        ? `${all} ${all === 1 ? word.replace(/s$/, "") : word}`
        : `${shown[kind]} of ${all} ${word}`;
    },
  );
  return parts.length === 0 ? "Showing the company." : `Showing ${parts.join(", ")}.`;
}
