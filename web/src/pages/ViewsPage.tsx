import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { Link, useNavigate, useParams } from "react-router";
import { useChangeLens, useLenses, useTeams } from "../api/hooks";
import { useApi } from "../api/provider";
import { hasLenses } from "../api/serverInfo";
import type { AgentFilter, LensSection, LensesCreateParams, SavedLens, TaskStatus, Team } from "../api/types";
import { EntitySnapshotCard } from "../components/ui-blocks/EntitySnapshotCard";
import { MetricTableCard } from "../components/ui-blocks/MetricTableCard";
import { formatTaskStatusLabel } from "../components/ui-blocks/format";
import { formatErrorMessage } from "../lib/errors";

const sections = {
  filtered_tasks: "Recent tasks",
  team_budget_summary: "Team budgets",
  agent_roster: "Agent roster",
  routine_schedule: "Routine schedule",
  spend_comparison: "Agent spend",
};

const statuses: TaskStatus[] = ["backlog", "todo", "in_progress", "in_review", "blocked", "done", "cancelled"];

function initial(kind: LensSection["kind"]): LensSection {
  switch (kind) {
    case "filtered_tasks": return { kind, status: [], team_id: null, limit: 8 };
    case "team_budget_summary": return { kind, team_ids: null };
    case "agent_roster": return { kind, filter: "all" };
    case "routine_schedule": return { kind, include_paused: false };
    case "spend_comparison": return { kind, days: 7 };
  }
}

function toggle<T>(list: T[], value: T) {
  return list.includes(value) ? list.filter((v) => v !== value) : [...list, value];
}

function SectionFields({ section: s, teams, set }: {
  section: LensSection;
  teams: Team[];
  set: (value: LensSection) => void;
}) {
  switch (s.kind) {
    case "filtered_tasks":
      return <>
        <label>Assigned team
          <select value={s.team_id ?? ""} onChange={(e) => set({ ...s, team_id: e.target.value || null })}>
            <option value="">All tasks</option>
            {s.team_id && !teams.some((t) => t.id === s.team_id) && <option value={s.team_id}>Unavailable team</option>}
            {teams.map((t) => <option key={t.id} value={t.id}>{t.name}</option>)}
          </select>
        </label>
        <label>Task limit
          <input type="number" min={1} max={8} required value={s.limit || ""}
            onChange={(e) => set({ ...s, limit: Number(e.target.value) })} />
        </label>
        <p>Status · leave blank for all</p>
        <div className="view-choices">{statuses.map((status) =>
          <label key={status}><input type="checkbox" checked={s.status.includes(status)}
            onChange={() => set({ ...s, status: toggle(s.status, status) })} />{formatTaskStatusLabel(status)}</label>)}</div>
      </>;
    case "team_budget_summary": {
      const ids = s.team_ids ?? [];
      const choices = new Map(teams.map((t) => [t.id, t.name]));
      for (const id of ids) if (!choices.has(id)) choices.set(id, "Unavailable team");
      return <>
        <p>Choose up to 20 teams. Leave blank for the first 20 by name.</p>
        <div className="view-choices">{Array.from(choices, ([id, name]) =>
          <label key={id}><input type="checkbox" checked={ids.includes(id)}
            disabled={ids.length >= 20 && !ids.includes(id)}
            onChange={() => {
              const next = toggle(ids, id);
              set({ ...s, team_ids: next.length ? next : null });
            }} />{name}</label>)}</div>
      </>;
    }
    case "agent_roster":
      return <label>Agents
        <select value={s.filter} onChange={(e) => set({ ...s, filter: e.target.value as AgentFilter })}>
          <option value="all">All</option><option value="active">Active</option>
          <option value="paused">Paused</option><option value="held">Held</option>
        </select>
      </label>;
    case "routine_schedule":
      return <div className="view-choices"><label><input type="checkbox" checked={s.include_paused}
        onChange={(e) => set({ ...s, include_paused: e.target.checked })} />Include paused routines</label></div>;
    case "spend_comparison":
      return <label>Days per period
        <input type="number" min={1} max={365} required value={s.days || ""}
          onChange={(e) => set({ ...s, days: Number(e.target.value) })} />
      </label>;
  }
}

function ViewForm({ company, lens, cancel, save, pending }: {
  company: string;
  lens?: SavedLens;
  cancel: () => void;
  save: (params: LensesCreateParams) => void;
  pending: boolean;
}) {
  const [title, setTitle] = useState(lens?.title ?? "");
  const [description, setDescription] = useState(lens?.description ?? "");
  const [items, setItems] = useState<LensSection[]>(lens?.sections ?? [initial("filtered_tasks")]);
  const teams = useTeams(company);
  return <form className="view-form" onSubmit={(event) => {
    event.preventDefault();
    if (!pending) save({ company_id: company, title: title.trim(), description: description.trim() || null, sections: items });
  }}>
    <h1 className="say">{lens ? "Edit view" : "New view"}</h1>
    <label>Title<input required value={title} onChange={(e) => setTitle(e.target.value)} /></label>
    <label>Description (optional)<input value={description} onChange={(e) => setDescription(e.target.value)} /></label>
    {items.map((section, i) => {
      const set = (next: LensSection) => setItems(items.map((item, j) => j === i ? next : item));
      return <fieldset key={i}>
        <legend className="label">Section {i + 1}</legend>
        <label>Show<select value={section.kind} onChange={(e) => set(initial(e.target.value as LensSection["kind"]))}>
          {Object.entries(sections).map(([kind, name]) => <option key={kind} value={kind}>{name}</option>)}
        </select></label>
        <SectionFields section={section} teams={teams.data ?? []} set={set} />
        {items.length > 1 && <div className="view-actions">
          {i > 0 && <button className="btn btn-plain" type="button" onClick={() => {
            const next = [...items];
            next.splice(i, 1);
            next.splice(i - 1, 0, section);
            setItems(next);
          }}>Move up</button>}
          <button className="btn btn-plain" type="button" onClick={() => setItems(items.filter((_, j) => j !== i))}>Remove section</button>
        </div>}
      </fieldset>;
    })}
    {teams.isError && <p role="alert">Could not load teams.</p>}
    {items.length < 4 && <button className="btn btn-plain" type="button"
      onClick={() => setItems([...items, initial("agent_roster")])}>Add section</button>}
    <div className="view-actions">
      <button className="btn" type="submit" disabled={pending || !title.trim()}>Save view</button>
      <button className="btn btn-plain" type="button" disabled={pending} onClick={cancel}>Cancel</button>
    </div>
  </form>;
}

function ViewDetail({ lens }: { lens: SavedLens }) {
  const { client } = useApi();
  const query = useQuery({
    queryKey: ["lenses", lens.company_id, lens.id, lens.updated_at],
    queryFn: () => client.rpc("lenses.evaluate", { company_id: lens.company_id, lens_id: lens.id }),
    retry: false,
    staleTime: 0,
    gcTime: 0,
  });
  return <>
    <h1 className="say">{lens.title}</h1>
    {lens.description && <p className="sub">{lens.description}</p>}
    <div className="ui-block-stream">
      {query.isPending && <p>Loading view…</p>}
      {query.isError && <p role="alert">{formatErrorMessage(query.error, "Could not load this view.")}</p>}
      {query.data?.map((payload, i) => {
        const block = { id: lens.id + "-" + i, status: "resolved" as const };
        if (payload.kind === "entity_snapshot") return <EntitySnapshotCard key={i} block={block} payload={payload} companyId={lens.company_id} />;
        if (payload.kind === "metric_table") return <MetricTableCard key={i} block={block} payload={payload} />;
        return null;
      })}
    </div>
    <button className="btn btn-plain" disabled={query.isFetching} onClick={() => void query.refetch()}>Refresh</button>
  </>;
}

function Views({ company, id }: { company: string; id?: string }) {
  const list = useLenses(company);
  const lens = list.data?.find((l) => l.id === id);
  const [mode, setMode] = useState<"read" | "edit" | "delete">("read");
  const navigate = useNavigate();
  const change = useChangeLens(company, id);
  function submit(params: LensesCreateParams | null) {
    change.mutate(params, { onSuccess: (saved) => {
      setMode("read");
      void navigate(saved ? "/views/" + saved.id : "/views", { replace: !!id });
    }});
  }
  function cancel() { change.reset(); setMode("read"); }

  if (list.isPending) return <p>Loading views…</p>;
  if (list.isError) return <p role="alert">Could not load views. <button className="btn" onClick={() => void list.refetch()}>Retry</button></p>;
  if (id && !lens && mode !== "delete") return <><p>This view is unavailable.</p><Link to="/views">All views</Link></>;
  return <>
    {mode === "edit" ? <ViewForm company={company} lens={lens} cancel={cancel} pending={change.isPending} save={submit} />
      : lens ? <>
        <Link to="/views">All views</Link>
        <ViewDetail lens={lens} />
        <div className="view-actions">
          {mode === "delete" ? <>
            <p>Delete this saved view? Its tasks and teams will stay in place.</p>
            <button className="btn" disabled={change.isPending} onClick={() => submit(null)}>Confirm delete</button>
            <button className="btn btn-plain" disabled={change.isPending} onClick={cancel}>Cancel</button>
          </> : <>
            <button className="btn btn-plain" onClick={() => setMode("edit")}>Edit view</button>
            <button className="btn btn-plain" onClick={() => setMode("delete")}>Delete view</button>
          </>}
        </div>
      </> : <>
        <h1 className="say">Views</h1>
        <p className="sub">Save up to four sections together. Each view refreshes when you open it.</p>
        {list.data.map((view) => <Link className="view-row" key={view.id} to={"/views/" + view.id}>
          <strong>{view.title}</strong>{view.description && <span>{view.description}</span>}
        </Link>)}
        {list.data.length < 10 ? <button className="btn" onClick={() => setMode("edit")}>New view</button>
          : <p>All 10 views are in use. Delete a view to make room.</p>}
      </>}
    {change.isError && <p role="alert">{formatErrorMessage(change.error, "Could not change this view.")}</p>}
  </>;
}

export default function ViewsPage() {
  const { id } = useParams();
  const { activeCompanyId, connection } = useApi();
  return <div className="home views-page"><div className="home-body"><div className="col">
    {activeCompanyId && connection.state === "connected" && hasLenses(connection.server)
      ? <Views key={activeCompanyId + id} company={activeCompanyId} id={id} />
      : <p>Views need a connected company with API level 66 or later.</p>}
  </div></div></div>;
}
