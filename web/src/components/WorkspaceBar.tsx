import { useEffect, useRef, useState } from "react";
import { ChevronRight, NotebookPen, Plus, Search } from "lucide-react";
import { Link, useLocation, useNavigate } from "react-router";
import { useCreateTask, useProjects, useTaskTeams } from "../api/hooks";
import { useApi } from "../api/provider";
import {
  hasAgentProjects,
  hasAssistants,
  hasNoteRecall,
  hasPersonalSkills,
  hasQuickCapture,
  hasSkills,
  hasStandaloneChat,
} from "../api/serverInfo";
import type { Agent, CompanyId, MemorySearchHit, Task } from "../api/types";
import { memoryPageHref } from "../lib/memory";
import { SETTINGS_SECTIONS } from "../lib/settings";
import { visibleMoreItems } from "./MoreMenu";
import { QuickCaptureSheet } from "./capture/QuickCaptureSheet";
import { Sheet } from "./Sheet";
import { TaskCreateSheet } from "./TaskCreateForm";

const RECALL_DEBOUNCE_MS = 180;
const MAX_RECALL_HITS = 6;

interface RecallState {
  companyId: CompanyId | null;
  query: string;
  hits: MemorySearchHit[];
}

const EMPTY_RECALL: RecallState = { companyId: null, query: "", hits: [] };

function isRecallPath(path: string): boolean {
  if (!path.startsWith("notes/") && !path.startsWith("people/")) return false;
  if (path.includes("\\") || /[\u0000-\u001f\u007f]/.test(path)) return false;
  const segments = path.split("/");
  if (segments.length < 2) return false;
  return segments.every((seg) => seg.length > 0 && seg !== "." && seg !== "..");
}

interface Destination {
  label: string;
  to: string;
}

interface WorkspaceBarProps {
  companyId: CompanyId | null;
  companyName: string | undefined;
  navigation: Destination[];
  agents: Agent[];
  tasks: Task[];
}

/** Search the current computer's enabled screens and the active company's cached work. */
export function WorkspaceBar({ companyId, companyName, navigation, agents, tasks }: WorkspaceBarProps) {
  const { client, connection } = useApi();
  const { pathname } = useLocation();
  const [dialog, setDialog] = useState<"search" | "task" | "capture" | null>(null);
  const [query, setQuery] = useState("");
  const [recallState, setRecallState] = useState<RecallState>(EMPTY_RECALL);
  const recallSeq = useRef(0);
  const resultsRef = useRef<HTMLDivElement | null>(null);
  const server = connection.server;
  const canCapture = !!companyId && hasQuickCapture(server);
  const canRecall = !!companyId && hasNoteRecall(server);
  const trimmedQuery = query.trim();
  const visibleRecallHits =
    dialog === "search" &&
    canRecall &&
    trimmedQuery.length >= 2 &&
    recallState.companyId === companyId &&
    recallState.query === trimmedQuery
      ? recallState.hits
      : [];
  const destinations = [
    ...(companyId ? navigation : []),
    ...(hasStandaloneChat(server) ? [{ to: "/chat", label: "Chat" }] : []),
    ...(hasPersonalSkills(server) ? [{ to: "/skills", label: "Skills" }] : []),
    ...visibleMoreItems(server, !!companyId),
    ...(companyId ? [{ to: "/runs", label: "Runs" }] : []),
  ];
  const current = destinations.find(
    ({ to }) =>
      pathname === to || pathname.startsWith(to + "/") || (to === "/budgets" && pathname === "/usage"),
  );
  // These sheets can open from a keyboard shortcut as well as a button.
  const opener = useRef<HTMLElement | null>(null);
  function open(mode: "search" | "task" | "capture") {
    const active = document.activeElement;
    opener.current = active instanceof HTMLElement ? active : null;
    setQuery("");
    setRecallState(EMPTY_RECALL);
    setDialog(mode);
  }

  function close(navigating = false) {
    if (navigating) opener.current = null;
    recallSeq.current += 1;
    setRecallState(EMPTY_RECALL);
    setDialog(null);
  }

  useEffect(() => {
    if (dialog === null) {
      opener.current?.focus({ preventScroll: true });
      opener.current = null;
    }
  }, [dialog]);

  useEffect(() => {
    if (dialog !== "search" || !companyId || !canRecall || trimmedQuery.length < 2) {
      recallSeq.current += 1;
      setRecallState(EMPTY_RECALL);
      return;
    }
    let cancelled = false;
    const targetCompanyId = companyId;
    const targetQuery = trimmedQuery;
    const timer = window.setTimeout(() => {
      const seq = ++recallSeq.current;
      void Promise.allSettled([
        client.rpc("memory.search", {
          company_id: targetCompanyId,
          query: targetQuery,
          folder: "notes",
          recency_weighted: true,
          limit: MAX_RECALL_HITS,
        }),
        client.rpc("memory.search", {
          company_id: targetCompanyId,
          query: targetQuery,
          folder: "people",
          recency_weighted: true,
          limit: MAX_RECALL_HITS,
        }),
      ]).then((outcomes) => {
        if (cancelled || seq !== recallSeq.current) return;
        const byPath = new Map<string, MemorySearchHit>();
        for (const outcome of outcomes) {
          if (outcome.status !== "fulfilled") continue;
          for (const hit of outcome.value.hits) {
            if (!isRecallPath(hit.path)) continue;
            const prev = byPath.get(hit.path);
            if (!prev || hit.score > prev.score) {
              byPath.set(hit.path, hit);
            }
          }
        }
        const merged = [...byPath.values()]
          .sort((a, b) => {
            if (b.score !== a.score) return b.score - a.score;
            const aTs = a.captured_at ?? Number.MIN_SAFE_INTEGER;
            const bTs = b.captured_at ?? Number.MIN_SAFE_INTEGER;
            if (bTs !== aTs) return bTs - aTs;
            return a.path.localeCompare(b.path);
          })
          .slice(0, MAX_RECALL_HITS);
        setRecallState({ companyId: targetCompanyId, query: targetQuery, hits: merged });
      });
    }, RECALL_DEBOUNCE_MS);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [dialog, companyId, canRecall, trimmedQuery, client]);

  useEffect(() => {
    function shortcut(event: KeyboardEvent) {
      const modifier = event.ctrlKey || event.metaKey;
      const search = modifier && event.key.toLowerCase() === "k";
      const capture = canCapture && !event.altKey && !event.shiftKey &&
        (modifier ? event.key === "." : event.key.toLowerCase() === "c");
      if ((!search && !capture) || event.defaultPrevented || event.repeat || event.isComposing) return;
      if (document.querySelector('[role="dialog"], [role="alertdialog"], [role="menu"]')) return;
      if (capture && document.querySelector('[role="listbox"], [role="combobox"]:not([aria-expanded="false"])')) return;
      if (capture && !modifier) {
        const active = document.activeElement;
        if (
          active?.closest("input, textarea, select, [contenteditable]") ||
          (active instanceof HTMLElement && active.isContentEditable)
        ) return;
      }
      event.preventDefault();
      open(search ? "search" : "capture");
    }
    window.addEventListener("keydown", shortcut);
    return () => window.removeEventListener("keydown", shortcut);
  }, [canCapture]);

  function onSearchKeyDown(event: React.KeyboardEvent<HTMLDivElement>) {
    if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
    const container = resultsRef.current;
    if (!container) return;
    const links = Array.from(container.querySelectorAll<HTMLAnchorElement>("a[href]"));
    if (!links.length) return;
    const active = document.activeElement;
    const idx = links.findIndex((el) => el === active);
    event.preventDefault();
    if (event.key === "ArrowDown") {
      const next = idx < 0 ? 0 : (idx + 1) % links.length;
      links[next]?.focus();
    } else if (idx <= 0) {
      container.querySelector<HTMLInputElement>("input[type='search']")?.focus();
    } else {
      links[idx - 1]?.focus();
    }
  }

  function results() {
    const term = query.trim().toLowerCase();
    const pages: Destination[] = [
      ...destinations,
      ...SETTINGS_SECTIONS.filter((s) => companyId || s.scope !== "company").map((s) => ({
        to: s.path,
        label: "Settings / " + s.label,
      })),
      ...(companyId
        ? [
            ...(hasSkills(server) && !hasPersonalSkills(server) ? [{ to: "/memory/skills", label: "Skills" }] : []),
            { to: "/memory/changes", label: "Memory changes" },
            { to: "/memory/proposals", label: "Memory proposals" },
            { to: "/budgets/costs", label: "Costs" },
            { to: "/usage", label: "Usage" },
          ]
        : []),
    ];
    const groups: [string, Destination[]][] = [["Screens", pages]];
    if (companyId) {
      groups.push(
        [
          "Agents",
          agents.map((a) => ({
            to: (a.independent && hasAssistants(server) ? "/assistants/" : "/agents/") + a.id,
            label: a.name,
          })),
        ],
        [
          "Tasks",
          tasks
            .filter((t) => t.kind !== "chat")
            .map((t) => ({
              to: "/tasks/" + t.id,
              label: "#" + t.number + " " + t.title,
            })),
        ],
      );
    }
    const matches = groups.map(([title, items]) => {
      const found = items.filter((item) => item.label.toLowerCase().includes(term));
      if (!found.length) return null;
      return (
        <section key={title}>
          <h3>{title}</h3>
          {found.map(({ label, to }) => (
            <Link key={to} to={to} onClick={() => close(true)}>
              {label}
              <ChevronRight className="icon" aria-hidden="true" />
            </Link>
          ))}
        </section>
      );
    });
    const notePeopleSection = visibleRecallHits.length ? (
      <section key="Notes & People" aria-label="Notes & People">
        <h3>Notes &amp; People</h3>
        {visibleRecallHits.map((hit) => (
          <Link key={hit.path} to={memoryPageHref(hit.path)} onClick={() => close(true)}>
            <span className="workspace-hit-label">
              <span>{hit.title}</span>
              <span className="workspace-hit-kind">
                {hit.path.startsWith("people/") ? "Person" : "Note"}
              </span>
            </span>
            <ChevronRight className="icon" aria-hidden="true" />
          </Link>
        ))}
      </section>
    ) : null;
    return matches.some(Boolean) || notePeopleSection ? (
      <>
        {matches}
        {notePeopleSection}
      </>
    ) : (
      <p role="status">No matches found.</p>
    );
  }

  const searchPlaceholder = canRecall
    ? "Find a screen, agent, task, note or person"
    : "Find a screen, agent or task";

  return (
    <header className="workspace-bar">
      <div className="workspace-where">
        <strong>{companyName ?? "zerohead"}</strong>
        {current ? (
          <span>
            <span className="divider"> / </span>
            {current.label}
          </span>
        ) : null}
      </div>
      <button
        type="button"
        className="btn btn-plain"
        aria-label="Search workspace"
        aria-keyshortcuts="Control+k Meta+k"
        onClick={() => open("search")}
      >
        <Search className="icon" aria-hidden="true" />
        <span>Search</span>
      </button>
      {canCapture && (
        <button type="button" className="btn btn-plain" aria-label="Capture"
          aria-keyshortcuts="Control+. Meta+. c" onClick={() => open("capture")}>
          <NotebookPen className="icon" aria-hidden="true" />
          <span>Capture</span>
        </button>
      )}
      {companyId ? (
        <button type="button" className="btn workspace-create" onClick={() => open("task")}>
          <Plus className="icon" aria-hidden="true" />
          New task
        </button>
      ) : null}
      {dialog === "capture" && canCapture && companyId && (
        <QuickCaptureSheet key={companyId} companyId={companyId} agents={agents} close={close} />
      )}
      {dialog === "search" ? (
        <Sheet open title="Search workspace" onOpenChange={() => close()}>
          <div className="workspace-results" ref={resultsRef} onKeyDown={onSearchKeyDown}>
            <input
              autoFocus
              type="search"
              aria-label={searchPlaceholder}
              placeholder={searchPlaceholder}
              value={query}
              onChange={(e) => setQuery(e.target.value)}
            />
            {results()}
          </div>
        </Sheet>
      ) : null}
      {dialog === "task" && companyId ? (
        <WorkspaceTask companyId={companyId} agents={agents} tasks={tasks} close={close} />
      ) : null}
    </header>
  );
}

function WorkspaceTask({
  companyId,
  agents,
  tasks,
  close,
}: Pick<WorkspaceBarProps, "agents" | "tasks"> & {
  companyId: CompanyId;
  close: (navigating?: boolean) => void;
}) {
  const { connection } = useApi();
  const navigate = useNavigate();
  const create = useCreateTask();
  const projects = useProjects(companyId);
  const teams = useTaskTeams(companyId);
  return (
    <TaskCreateSheet
      title="New task"
      companyId={companyId}
      agents={agents}
      tasks={tasks}
      projects={projects.data ?? []}
      teams={teams}
      canAttachProjects={hasAgentProjects(connection.server)}
      submitting={create.isPending}
      onSubmit={(params) => create.mutateAsync(params)}
      onCreated={(task) => {
        close(true);
        void navigate("/tasks/" + task.id);
      }}
      onCancel={() => close()}
    />
  );
}
