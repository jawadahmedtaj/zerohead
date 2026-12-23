import { useState } from "react";
import { ChevronRight } from "lucide-react";
import { Link, useNavigate } from "react-router";
import { useAgents, useCreateRoutine, useKnownAgents, useRoutines } from "../api/hooks";
import { useApi } from "../api/provider";
import { hasRoutines } from "../api/serverInfo";
import type { Agent, Routine } from "../api/types";
import { NewRoutineSheet } from "../components/routines/NewRoutineSheet";
import { ErrorState, OfflineState } from "../components/ui";
import { routineLine } from "../lib/routines";
import { agentDisplayName } from "../lib/team";

/** The name a routine's line gives its agent: "Bo, deleted" for one that is gone. */
export function agentNameOf(known: Agent[] | undefined, id: string): string {
  const agent = known?.find((a) => a.id === id);
  return agent ? agentDisplayName(agent) : "an agent";
}

type Show = "all" | "active" | "paused";
type Order = "list" | "due";
interface View {
  companyId: string | null;
  show: Show;
  agent: string;
  order: Order;
}
const SHOWS: Array<[Show, string]> = [
  ["all", "All"],
  ["active", "Active"],
  ["paused", "Paused"],
];

function viewFor(companyId: string | null): View {
  return { companyId, show: "all", agent: "", order: "list" };
}

/** The routines a view shows, in its order; the loaded list itself is never changed. */
export function visibleRoutines(list: Routine[], view: Pick<View, "show" | "agent" | "order">): Routine[] {
  const shown = list.filter(
    (r) =>
      (view.show === "all" || (view.show === "paused") === r.paused) &&
      (view.agent === "" || r.agent_id === view.agent),
  );
  if (view.order !== "due") return shown;
  return shown
    .map((routine, index) => ({ routine, index }))
    .sort((a, b) => {
      const x = a.routine.next_due_at;
      const y = b.routine.next_due_at;
      if (x == null && y == null) return a.index - b.index;
      if (x == null) return 1;
      if (y == null) return -1;
      return x - y || a.index - b.index;
    })
    .map((e) => e.routine);
}

/** The routines' sentence: "3 routines, 1 paused." */
function routinesSentence(routines: Routine[]): string {
  if (routines.length === 0) return "No routines yet.";
  const paused = routines.filter((r) => r.paused).length;
  const n = routines.length;
  return `${n} ${n === 1 ? "routine" : "routines"}${paused ? `, ${paused} paused` : ""}.`;
}

/**
 * More → Routines (`plan/20`): each routine in words, with New routine. A routine makes one task
 * for one agent when it is due; nothing here starts a run.
 */
export function RoutinesPage() {
  const { activeCompanyId, connection, reconnectNow } = useApi();
  const routines = useRoutines(activeCompanyId);
  const agents = useAgents(activeCompanyId);
  const known = useKnownAgents(activeCompanyId);
  const create = useCreateRoutine();
  const navigate = useNavigate();
  const [creating, setCreating] = useState(false);
  const [stored, setView] = useState<View>(() => viewFor(activeCompanyId));
  const view = stored.companyId === activeCompanyId ? stored : viewFor(activeCompanyId);
  const update = (patch: Partial<View>) => setView({ ...view, ...patch, companyId: activeCompanyId });
  const now = Date.now();

  if (!activeCompanyId) return null;
  if (connection.server && !hasRoutines(connection.server)) return <NoRoutinesHere />;
  const list = routines.data ?? null;
  const offline = list === null && connection.state !== "connected";

  return (
    <div className="home routines-page">
      <div className="home-body">
        <div className="col">
          <header className="top">
            <div className="top-text">
              <h1 className="say">{list ? routinesSentence(list) : "Routines"}</h1>
              <p className="sub">
                A routine gives an agent the same task on a schedule: one at a time, never more than one an
                hour.
              </p>
            </div>
            <div className="top-acts">
              <button type="button" className="btn btn-main" onClick={() => setCreating(true)}>
                New routine
              </button>
            </div>
          </header>

          {offline ? (
            <OfflineState resource="routines" onReconnect={reconnectNow} />
          ) : routines.isError ? (
            <ErrorState message="Could not load your routines." onRetry={() => void routines.refetch()} />
          ) : list === null ? (
            <p className="home-note">Loading your routines.</p>
          ) : list.length === 0 ? (
            <p className="home-note">
              Nothing runs on a schedule yet. New routine makes one, such as a morning check every weekday.
            </p>
          ) : (
            <RoutineList
              list={list}
              view={view}
              update={update}
              reset={() => setView(viewFor(activeCompanyId))}
              agentName={(id) => agentNameOf(known.data, id)}
              now={now}
            />
          )}
        </div>
      </div>

      <NewRoutineSheet
        open={creating}
        onOpenChange={setCreating}
        companyId={activeCompanyId}
        agents={agents.data ?? []}
        onCreate={(params) => create.mutateAsync(params)}
        onCreated={(routine) => {
          setCreating(false);
          void navigate(`/routines/${routine.id}`);
        }}
      />
    </div>
  );
}

function RoutineList(props: {
  list: Routine[];
  view: View;
  update: (patch: Partial<View>) => void;
  reset: () => void;
  agentName: (id: string) => string;
  now: number;
}) {
  const { list, view, update, reset, agentName, now } = props;
  const agentIds = [...new Set(list.map((r) => r.agent_id))];
  const agentOptions = agentIds
    .map((id) => ({ id, name: agentName(id) }))
    .sort((a, b) => a.name.localeCompare(b.name));
  // A chosen agent no longer among the routines (one was deleted) keeps its option.
  if (view.agent && !agentIds.includes(view.agent)) agentOptions.push({ id: view.agent, name: agentName(view.agent) });
  const shown = visibleRoutines(list, view);
  const changed = view.show !== "all" || view.agent !== "" || view.order !== "list";
  const extra = view.agent !== "" || view.order !== "list";

  return (
    <>
      <div className="grouping" role="group" aria-label="Show routines">
        {SHOWS.map(([key, label]) => (
          <button
            type="button"
            key={key}
            className="filter"
            aria-pressed={view.show === key}
            onClick={() => update({ show: key })}
          >
            {label}
          </button>
        ))}
        {changed ? (
          <button type="button" className="filter" onClick={reset}>
            Reset
          </button>
        ) : null}
      </div>
      <details className="more-filters" open={extra || undefined}>
        <summary>
          <ChevronRight className="fold-icon" aria-hidden="true" />
          More filters{extra ? " (on)" : ""}
        </summary>
        <div className="more-filters-body">
          <label>
            <span>Agent</span>
            <select
              aria-label="Filter by agent"
              value={view.agent}
              onChange={(e) => update({ agent: e.target.value })}
            >
              <option value="">Any agent</option>
              {agentOptions.map((a) => (
                <option key={a.id} value={a.id}>
                  {a.name}
                </option>
              ))}
            </select>
          </label>
          <label>
            <span>Order</span>
            <select
              aria-label="Order routines"
              value={view.order}
              onChange={(e) => update({ order: e.target.value as Order })}
            >
              <option value="list">As listed</option>
              <option value="due">Soonest due first</option>
            </select>
          </label>
        </div>
      </details>
      {shown.length === 0 ? (
        <p className="home-note" role="status">
          No routines match these filters.{" "}
          <button type="button" className="btn" onClick={reset}>
            Show all routines
          </button>
        </p>
      ) : (
        <ul className="task-list" aria-label="Routines">
          {shown.map((routine) => (
            <li key={routine.id}>
              <Link to={`/routines/${routine.id}`} className="task-row">
                <span className="task-main">
                  <span className="task-title">{routine.title}</span>
                  <span className="task-sub">{routineLine(routine, agentName(routine.agent_id), now)}</span>
                </span>
                <span className="task-state">{routine.last_note ?? ""}</span>
              </Link>
            </li>
          ))}
        </ul>
      )}
    </>
  );
}

/** A computer older than routines (`ROUTINES_API_LEVEL`): said once, and nothing is asked of it. */
export function NoRoutinesHere() {
  return (
    <div className="home">
      <div className="home-body">
        <div className="col">
          <h1 className="say">Routines</h1>
          <p className="sub">This computer runs a zerohead without routines. Update it to use them.</p>
        </div>
      </div>
    </div>
  );
}
