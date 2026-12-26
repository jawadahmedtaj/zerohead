import { useQueryClient } from "@tanstack/react-query";
import { Fragment, useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  BookOpen,
  BookMarked,
  Download,
  FolderGit2,
  Play,
  Wallet,
  House,
  Inbox,
  ListChecks,
  Loader2,
  MessagesSquare,
  Plus,
  RefreshCw,
  Users,
  Waypoints,
  WifiOff,
  X,
} from "lucide-react";
import { Link, NavLink, Outlet, useLocation, useNavigate } from "react-router";
import { useBotChats } from "../api/botChats";
import { queryKeys } from "../api/events";
import {
  useCostsSummary,
  useInbox,
  useMemoryPages,
  useProjects,
  useStandaloneChats,
  useTasks,
  useTeams,
} from "../api/hooks";
import { useApi } from "../api/provider";
import { hasBotChats, hasInbox, hasRemotes, hasChatWriter, hasPersonalSkills } from "../api/serverInfo";
import type { Company } from "../api/types";
import { pendingByAgent, totalCosts } from "../lib/governance";
import { formatMoneyE7 } from "../lib/money";
import {
  dismissPwaUpdate,
  getPwaUpdateState,
  subscribePwaUpdate,
} from "../lib/pwa";
import { listRouteForDetailPath } from "../lib/routes";
import { agentsByTeam, teamPath } from "../lib/teams";
import { useAgentRows } from "../lib/useAgentRows";
import { useAgentsState, useAgentsStateAttribute, useAgentsStateTab } from "../lib/useAgentsState";
import { useNow, useThisMonth } from "../lib/useNow";
import { AddComputerSheet } from "./AddComputerSheet";
import { AgentFace, CastContext } from "./AgentFace";
import { castOf } from "../lib/botChats/mood";
import { CompanySwitcher } from "./CompanySwitcher";
import { ComputerSwitcher } from "./ComputerSwitcher";
import { CommandBarProvider, type CommandBarOpenOptions } from "./CommandBarContext";
import { WorkspaceBar, type CommandBarOpenRequest } from "./WorkspaceBar";
import { MoreMenu } from "./MoreMenu";
import { SetupSheet, useSetupSteps } from "./SetupSteps";
import { UnsavedGuardProvider } from "./UnsavedGuard";
import { UpdateNotice } from "./UpdateNotice";
import { Button } from "./ui";
import { memoryScreenPath } from "../lib/memoryScope";
import { isChatsPath } from "../lib/botChats/address";
import { unreadChats } from "../lib/botChats/links";
import { useRememberPlace, useSwitchView } from "../lib/useSwitchView";
import { ViewSwitch } from "./bots/ViewSwitch";
import { useKeptScroll } from "./useKeptScroll";

/** The mark: two peaks holding a dot. The dot is water while any agent runs. */
export function Mark({ running }: { running: boolean }) {
  return (
    <svg className="mark" viewBox="0 0 24 24" aria-hidden="true" data-running={running ? "true" : undefined}>
      <path d="M2 19 8.5 7.5l3.5 6 3.5-7.5L22 19" />
      <circle className="life" cx="12" cy="7.2" r="1.7" />
    </svg>
  );
}

/** Memory's list and one page are drawn; its change feed, search, proposals and new-page form are not yet. */
function isDrawnMemory(path: string): boolean {
  return path === "/memory" || path === "/memory/" || path.startsWith("/memory/page/");
}

const OPEN_TASK = (status: string) => status !== "done" && status !== "cancelled";

const needsWords = (n: number) => `${n} ${n === 1 ? "thing needs" : "things need"} you`;

/** "5 open tasks", "3 agents", "12 pages": what a section's count means, in words. */
function countWords(label: string, n: number): string {
  if (label === "Inbox") return `${n} unread`;
  const unit = label === "Tasks" ? "open task" : label === "Team" ? "agent" : "page";
  return `${n} ${unit}${n === 1 ? "" : "s"}`;
}

/**
 * A section's count: the digit is what the eye reads, the words (visually hidden) are what a
 * screen reader reads as part of the link's name.
 */
function NavCount({
  count,
  words,
  you = false,
  testId,
}: {
  count: number;
  words: string;
  you?: boolean;
  testId?: string;
}) {
  return (
    <>
      <span className="nav-count" data-you={you ? "true" : undefined} data-testid={testId} aria-hidden="true">
        {count}
      </span>
      <span className="sr-only">{` ${words}`}</span>
    </>
  );
}

/** The switch in Workspace, with how many chats have something new. */
function ShellSwitch({ unread }: { unread: number }) {
  return <ViewSwitch view="workspace" onView={useSwitchView()} unread={unread} />;
}

export function AppShell({ companies }: { companies: Company[] }) {
  const {
    activeCompanyId,
    connection,
    localConnection,
    hosted,
    isRemote,
    selectComputer,
    reconnectNow,
  } = useApi();
  const [pwaUpdate, setPwaUpdate] = useState(() => getPwaUpdateState());
  const [setupOpen, setSetupOpen] = useState(false);
  const [addComputerOpen, setAddComputerOpen] = useState(false);
  const commandBarSeqRef = useRef(0);
  const [commandBarRequest, setCommandBarRequest] = useState<CommandBarOpenRequest | null>(null);
  const openCommandBar = useCallback(
    (options?: CommandBarOpenOptions) => {
      commandBarSeqRef.current += 1;
      setCommandBarRequest({
        seq: commandBarSeqRef.current,
        companyId: activeCompanyId,
        ...options,
      });
    },
    [activeCompanyId],
  );
  const consumeCommandBarRequest = useCallback((seq: number) => {
    setCommandBarRequest((prev) => (prev && prev.seq === seq ? null : prev));
  }, []);
  useEffect(() => {
    setCommandBarRequest(null);
  }, [activeCompanyId]);
  const commandBarValue = useMemo(() => ({ openCommandBar }), [openCommandBar]);
  const location = useLocation();
  const navigate = useNavigate();
  const workspacePaneRef = useRef<HTMLElement | null>(null);

  const queryClient = useQueryClient();
  const state = useAgentsState(activeCompanyId);
  const { result } = state;
  useAgentsStateAttribute(activeCompanyId ? (result?.state ?? null) : null);
  useAgentsStateTab(activeCompanyId ? result : null);

  const tasksQuery = useTasks(activeCompanyId);
  const agentsInvalidated = Boolean(
    activeCompanyId && queryClient.getQueryState(queryKeys.agents(activeCompanyId))?.isInvalidated,
  );
  const tasksInvalidated = Boolean(
    activeCompanyId && queryClient.getQueryState(queryKeys.tasks(activeCompanyId))?.isInvalidated,
  );
  const pagesQuery = useMemoryPages(activeCompanyId);
  // Projects are loaded here so the new-task form opens with them ready.
  useProjects(activeCompanyId);
  const monthRange = useThisMonth();
  const costsQuery = useCostsSummary(activeCompanyId, monthRange, "agent");
  const setup = useSetupSteps(activeCompanyId);
  const now = useNow(true, 30_000);

  const tasks = tasksQuery.data;
  const pending = useMemo(() => pendingByAgent(state.approvals), [state.approvals]);
  const rows = useAgentRows(state.agents, result, pending, tasks, now, state.harnesses);
  // Agents grouped by team (plan/22): those in no team first, then each team with people.
  const teams = useTeams(activeCompanyId).data;
  const sections = useMemo(() => {
    const lineOf = new Map(rows.map((r) => [r.agent.id, r]));
    return agentsByTeam(
      rows.map((r) => r.agent),
      teams ?? [],
    ).map(({ team, agents }) => ({ team, rows: agents.map((a) => lineOf.get(a.id)!) }));
  }, [rows, teams]);
  const orderedRows = useMemo(() => sections.flatMap((s) => s.rows), [sections]);

  const needsCount = result?.needs.length ?? 0;
  const anyRunning = (result?.running.length ?? 0) > 0;
  const amber = result?.state === "needs" || result?.state === "stopped";

  const spend = useMemo(() => {
    if (!costsQuery.data) return null;
    const totals = totalCosts(costsQuery.data);
    const budget = state.budgets.budgets.find((b) => b.scope === "company");
    if (totals.hasUnpriced && !totals.countedE7) return "Unpriced usage this month";
    const amount = formatMoneyE7(totals.countedE7);
    return `${budget ? `${amount} of ${formatMoneyE7(budget.limit_e7)}` : amount} this month${
      totals.hasUnpriced ? ", some unpriced" : ""
    }`;
  }, [costsQuery.data, state.budgets]);

  useEffect(() => subscribePwaUpdate(setPwaUpdate), []);

  // A tapped notification asks the open app to go to its screen (see public/push-sw.js).
  useEffect(() => {
    const container = typeof navigator === "undefined" ? undefined : navigator.serviceWorker;
    if (!container?.addEventListener) return;
    const onMessage = (event: MessageEvent) => {
      const data = event.data as { type?: unknown; url?: unknown } | null;
      if (
        data?.type === "zerohead:navigate" &&
        typeof data.url === "string" &&
        /^\/(?!\/)/.test(data.url)
      ) {
        void navigate(data.url);
      }
    };
    container.addEventListener("message", onMessage);
    return () => container.removeEventListener?.("message", onMessage);
  }, [navigate]);

  const localDown =
    isRemote &&
    (localConnection.state === "reconnecting" ||
      localConnection.state === "disconnected" ||
      ((localConnection.state === "connecting" || localConnection.state === "authenticating") &&
        localConnection.reconnectAttempt > 0));

  const showConnectionBanner =
    localDown ||
    connection.state === "blocked" ||
    connection.state === "reconnecting" ||
    connection.state === "disconnected" ||
    connection.state === "connecting" ||
    connection.state === "authenticating";

  const isConnecting =
    !localDown &&
    (connection.state === "connecting" || connection.state === "authenticating");

  const clock = useNow(connection.retryAt !== null);
  const retryIn =
    connection.retryAt !== null && connection.state === "reconnecting"
      ? ` Next try in ${Math.max(0, Math.ceil((connection.retryAt - clock) / 1000))}s.`
      : "";
  const bannerMessage = localDown
    ? localConnection.state === "reconnecting" || localConnection.reconnectAttempt > 0
      ? `Cannot reach this computer's zerohead server. Reconnecting (attempt ${localConnection.reconnectAttempt})… Cached data may be out of date.`
      : "Cannot reach this computer's zerohead server. Cached data may be out of date."
    : connection.problem && connection.state !== "connecting"
      ? `${connection.problem.title}. ${connection.problem.message}${retryIn} Cached data may be out of date.`
      : connection.state === "reconnecting"
      ? `Connection lost. Reconnecting (attempt ${connection.reconnectAttempt})… Cached data may be out of date.`
      : connection.state === "connecting"
        ? "Reconnecting to zerohead… Cached data may be out of date."
        : connection.state === "authenticating"
          ? "Signing in to zerohead… Cached data may be out of date."
          : "Disconnected from the zerohead server. Cached data may be out of date.";

  // The screens drawn after the mockup (Home, Tasks, one task, Runs, one run) fill the working area themselves,
  // with their box docked at its bottom; the others still sit in a padded container.
  const isHome = location.pathname === "/";
  const isStandaloneChat =
    location.pathname === "/chat" || location.pathname.startsWith("/chat/");
  // Chats has its own list, menu and way back (`plan/51` §3): no sidebar and no bar at the bottom.
  const isChats = isChatsPath(location.pathname);
  const chatsOn = hasBotChats(connection.server) && companies.length > 0;
  const bots = useBotChats(activeCompanyId, chatsOn).data;
  const unread = unreadChats(bots);
  const cast = useMemo(() => castOf(bots?.bots), [bots]);
  const isSettingsGridRoute =
    /^\/settings(?:\/(?:general|company|tools|notifications|devices))?\/?$/.test(location.pathname);
  const inboxOn = hasInbox(connection.server);
  const standaloneChatOn = hasChatWriter(connection.server);
  const hasCompanies = companies.length > 0;
  const inboxQuery = useInbox(activeCompanyId);
  const inboxUnread = inboxQuery.data?.unread_count ?? 0;
  const standaloneChatsQuery = useStandaloneChats(false, standaloneChatOn);
  const standaloneRunningCount = useMemo(
    () => (standaloneChatsQuery.data ?? []).filter((c) => c.is_running).length,
    [standaloneChatsQuery.data],
  );

  // Keep the PWA app badge in sync with unread Inbox items where the platform supports it (`plan/29` §6).
  useEffect(() => {
    if (!inboxOn || typeof navigator === "undefined") return;
    const nav = navigator as Navigator & {
      setAppBadge?: (count?: number) => Promise<void>;
      clearAppBadge?: () => Promise<void>;
    };
    if (inboxUnread > 0 && typeof nav.setAppBadge === "function") {
      void nav.setAppBadge(inboxUnread).catch(() => {});
    } else if (inboxUnread === 0 && typeof nav.clearAppBadge === "function") {
      void nav.clearAppBadge().catch(() => {});
    }
  }, [inboxOn, inboxUnread]);

  // An agent's own memory (`/agents/:id/memory/...`) is drawn like company memory's screens.
  const memoryScreen = memoryScreenPath(location.pathname);
  const drawn =
    isHome ||
    isStandaloneChat ||
    isChats ||
    location.pathname === "/media" ||
    location.pathname === "/graph" ||
    location.pathname === "/views" ||
    location.pathname.startsWith("/views/") ||
    location.pathname === "/inbox" ||
    location.pathname === "/assistants" ||
    location.pathname.startsWith("/assistants/") ||
    location.pathname === "/tasks" ||
    location.pathname.startsWith("/tasks/") ||
    location.pathname === "/runs" ||
    location.pathname.startsWith("/runs/") ||
    location.pathname === "/settings" ||
    location.pathname.startsWith("/settings/") ||
    location.pathname === "/agents" ||
    location.pathname === "/connectors" ||
    location.pathname === "/routines" ||
    location.pathname.startsWith("/routines/") ||
    (location.pathname.startsWith("/agents/") && memoryScreen === null) ||
    (memoryScreen !== null && isDrawnMemory(memoryScreen));
  const openTasks = tasks ? tasks.filter((t) => OPEN_TASK(t.status)).length : null;

  const navItems = [
    { to: "/", label: "Home", icon: House, end: true, count: null as number | null },
    ...(inboxOn
      ? [
          {
            to: "/inbox",
            label: "Inbox",
            icon: Inbox,
            end: false,
            count: inboxUnread > 0 ? inboxUnread : null,
          },
        ]
      : []),
    { to: "/tasks", label: "Tasks", icon: ListChecks, end: false, count: openTasks },
    { to: "/agents", label: "Team", icon: Users, end: false, count: result ? state.agents.length : null },
    { to: "/memory", label: "Memory", icon: BookOpen, end: false, count: pagesQuery.data?.length ?? null },
  ];

  // On phones at API levels 42–76, Chat takes the 3rd slot (Home, Inbox, Chat, Tasks, More) moving Team under More (`plan/42` §6).
  const tabItems = !hasCompanies
    ? standaloneChatOn
      ? [{ to: "/chat", label: "Chat", icon: MessagesSquare, end: false, count: standaloneRunningCount > 0 ? standaloneRunningCount : null }]
      : []
    : standaloneChatOn
      ? [
          { to: "/", label: "Home", icon: House, end: true, count: null as number | null },
          ...(inboxOn
            ? [
                {
                  to: "/inbox",
                  label: "Inbox",
                  icon: Inbox,
                  end: false,
                  count: inboxUnread > 0 ? inboxUnread : null,
                },
              ]
            : []),
          {
            to: "/chat",
            label: "Chat",
            icon: MessagesSquare,
            end: false,
            count: standaloneRunningCount > 0 ? standaloneRunningCount : null,
          },
          { to: "/tasks", label: "Tasks", icon: ListChecks, end: false, count: openTasks },
        ]
      : inboxOn
        ? navItems.filter((item) => item.to !== "/memory")
        : navItems;

  useRememberPlace();
  useKeptScroll(workspacePaneRef);

  useEffect(() => {
    const pane = workspacePaneRef.current;
    if (!pane) return;
    const raw = location.hash;
    if (!raw || raw.length <= 1) return;
    let hashId = raw.slice(1);
    try {
      hashId = decodeURIComponent(hashId);
    } catch {
      return;
    }
    const target = pane.querySelector<HTMLElement>(`#${CSS.escape(hashId)}`);
    if (!target) return;
    target.scrollIntoView({ block: "start" });
  }, [location.hash]);

  return (
    <UnsavedGuardProvider>
      <CastContext.Provider value={cast}>
      <CommandBarProvider value={commandBarValue}>
      <div className={isChats ? "shell shell-bots" : isStandaloneChat ? "shell shell-chat" : "shell"}>
        <a href="#content" className="skip-link">
          Skip to content
        </a>

        {isChats ? null : <aside className="side" aria-label="Sidebar">
          <div
            className="runline"
            aria-hidden="true"
            data-tone={amber ? "amber" : "still"}
            data-running={anyRunning ? "true" : undefined}
          />
          <Link to="/" className="brand" aria-label="zerohead, Home">
            <Mark running={anyRunning} />
            <span className="brand-name">zerohead</span>
          </Link>
          {chatsOn ? <ShellSwitch unread={unread} /> : null}
          <ComputerSwitcher onAddComputer={() => setAddComputerOpen(true)} />
          {standaloneChatOn || hasPersonalSkills(connection.server) ? (
            <nav
              className="nav nav-personal"
              aria-label="Computer navigation"
            >
              {standaloneChatOn && <NavLink to="/chat" className="nav-item">
                <MessagesSquare className="icon" aria-hidden="true" />
                Chat
                {standaloneRunningCount > 0 ? (
                  <span
                    className="ml-auto inline-flex items-center gap-1.5 text-xs text-[var(--water)]"
                    data-testid="standalone-chat-running"
                  >
                    <span
                      className="h-1.5 w-1.5 rounded-full bg-[var(--water)] animate-pulse"
                      aria-hidden="true"
                    />
                    <span>{standaloneRunningCount}</span>
                    <span className="sr-only"> replying</span>
                  </span>
                ) : null}
              </NavLink>}
              {hasPersonalSkills(connection.server) && (
                <NavLink to="/skills" className="nav-item">
                  <BookMarked className="icon" aria-hidden="true" />
                  Skills
                </NavLink>
              )}
            </nav>
          ) : null}
          {hasCompanies ? (
            <>
              <CompanySwitcher companies={companies} />

              <nav className="nav" aria-label="Main navigation">
                {/* From level 73 "Workspace" is the name of this whole view. */}
                <p className="side-label">{chatsOn ? "Work" : "Workspace"}</p>
                {navItems.map(({ to, label, icon: Icon, end, count }) => (
                  <Fragment key={to}>
                    {to === "/agents" ? <p className="side-label">Company</p> : null}
                    <NavLink to={to} end={end} className="nav-item">
                      <Icon className="icon" aria-hidden="true" />
                      {label}
                      {to === "/" ? (
                        needsCount > 0 ? (
                          <NavCount count={needsCount} words={needsWords(needsCount)} you testId="needs-count-desktop" />
                        ) : null
                      ) : count !== null ? (
                        <NavCount count={count} words={countWords(label, count)} />
                      ) : null}
                    </NavLink>
                    {to === "/agents" ? (
                      <NavLink className="nav-item" to="/graph">
                        <Waypoints className="icon" aria-hidden="true" />Graph
                      </NavLink>
                    ) : null}
                  </Fragment>
                ))}
                <NavLink className="nav-item" to="/projects">
                  <FolderGit2 className="icon" aria-hidden="true" />Projects
                </NavLink>
                <NavLink className="nav-item" to="/runs">
                  <Play className="icon" aria-hidden="true" />Runs
                </NavLink>
                <NavLink className="nav-item" to="/budgets">
                  <Wallet className="icon" aria-hidden="true" />Spending
                </NavLink>
              </nav>

              <div className="side-agents">
            <div className="side-head">
              <p className="side-label" id="side-agents-label">
                Agents
              </p>
              <Link
                to="/agents"
                state={{ openNewAgent: true }}
                className="side-add"
                aria-label="New agent"
                title="New agent"
              >
                <Plus className="icon" aria-hidden="true" />
              </Link>
            </div>
            {rows.length === 0 ? (
              <p className="side-empty">{result ? "No agents yet." : "Loading…"}</p>
            ) : null}
            <div className="agents">
              {sections.map(({ team, rows: teamRows }) => (
                <div key={team?.id ?? "no-team"} className="side-team">
                  {team ? (
                    <p className="side-team-label" id={`side-team-${team.id}`}>
                      {teamPath(team, teams ?? [])}
                    </p>
                  ) : null}
                  <ul
                    className="side-team-list"
                    aria-labelledby={team ? `side-agents-label side-team-${team.id}` : "side-agents-label"}
                  >
                    {teamRows.map(({ agent, line }) => (
                      <li key={agent.id}>
                        <Link
                          to={`/agents/${agent.id}`}
                          className="agent-row"
                        >
                          <AgentFace id={agent.id} name={agent.name} ring={line.ring} />
                          <span className="agent-text">
                            <span className="agent-name">{agent.name}</span>
                            {line.more ? (
                              // The task's title is cut to fit, never what the agent does beside it.
                              <span className="doing doing-both" title={line.text}>
                                <span>{line.text.slice(0, -line.more.length)}</span>
                                <span>{line.more}</span>
                              </span>
                            ) : (
                              <span className="doing" data-you={line.needsYou ? "true" : undefined} title={line.text}>
                                {line.text}
                              </span>
                            )}
                          </span>
                        </Link>
                      </li>
                    ))}
                  </ul>
                </div>
              ))}
            </div>
              </div>
            </>
          ) : (
            <div className="side-no-company">
              <Link to="/" className="nav-item">
                <Plus className="icon" aria-hidden="true" />
                Create a company
              </Link>
            </div>
          )}

          {/* On a phone, and only where he looks how everybody is doing. Team has them all. */}
          {isHome && orderedRows.length > 0 ? (
            <ul className="strip-agents" aria-label="Agents">
              {orderedRows.map(({ agent, line }) => (
                <li key={agent.id}>
                  <Link to={`/agents/${agent.id}`} className="agent-row" aria-label={`${agent.name}: ${line.text}`}>
                    <AgentFace id={agent.id} name={agent.name} ring={line.ring} />
                    <span className="agent-name">{agent.name}</span>
                  </Link>
                </li>
              ))}
            </ul>
          ) : null}

          <div className="side-foot">
            {spend ? (
              <Link to="/budgets" className="foot-link">
                {spend}
              </Link>
            ) : null}
            {setup.steps && setup.left > 0 ? (
              <button type="button" className="foot-link" onClick={() => setSetupOpen(true)}>
                {setup.left} setup {setup.left === 1 ? "step" : "steps"} left
              </button>
            ) : null}
            <MoreMenu variant="side" hasCompanies={hasCompanies} />
          </div>
        </aside>}

        <div className="main" data-settings={/^\/settings(\/|$)/.test(location.pathname) || undefined}>
          {showConnectionBanner ? (
            <div
              role="status"
              aria-live="polite"
              className="flex flex-wrap items-center justify-between gap-2 border-b border-[var(--border)] bg-[var(--surface-subtle)] px-4 py-2 text-xs text-[var(--text)]"
            >
              <div className="flex items-center gap-2">
                {isConnecting ? (
                  <Loader2
                    className="h-4 w-4 shrink-0 animate-spin text-[var(--text-secondary)]"
                    aria-hidden="true"
                  />
                ) : (
                  <WifiOff
                    className="h-4 w-4 shrink-0 text-[var(--text-secondary)]"
                    aria-hidden="true"
                  />
                )}
                <span>{bannerMessage}</span>
              </div>
              <div className="flex items-center gap-2">
                {!isConnecting ? (
                  <Button size="sm" variant="secondary" onClick={reconnectNow}>
                    <RefreshCw className="h-3.5 w-3.5" aria-hidden="true" />
                    Reconnect
                  </Button>
                ) : null}
                {isRemote ? (
                  <Button
                    size="sm"
                    variant="secondary"
                    onClick={() => {
                      selectComputer(null);
                      const listRoute = listRouteForDetailPath(location.pathname);
                      if (listRoute) void navigate(listRoute);
                    }}
                  >
                    Switch back to This computer
                  </Button>
                ) : null}
              </div>
            </div>
          ) : null}

          {pwaUpdate.needRefresh ? (
            <div
              role="status"
              aria-live="polite"
              className="flex flex-wrap items-center justify-between gap-2 border-b border-[var(--border)] bg-[var(--surface-subtle)] px-4 py-2 text-xs text-[var(--text)]"
            >
              <div className="flex items-center gap-2">
                <Download
                  className="h-4 w-4 shrink-0 text-[var(--text-secondary)]"
                  aria-hidden="true"
                />
                <span>A new version of zerohead is ready.</span>
              </div>
              <div className="flex items-center gap-1.5">
                <Button
                  size="sm"
                  variant="primary"
                  onClick={() => void pwaUpdate.applyUpdate()}
                >
                  Reload
                </Button>
                <button
                  type="button"
                  aria-label="Dismiss update notice"
                  onClick={dismissPwaUpdate}
                  className="flex h-9 w-9 items-center justify-center rounded-lg text-[var(--text-secondary)] hover:bg-[var(--surface-hover)] cursor-pointer"
                >
                  <X className="h-4 w-4" aria-hidden="true" />
                </button>
              </div>
            </div>
          ) : null}

          <UpdateNotice />

          <WorkspaceBar
            key={activeCompanyId ?? "none"}
            companyId={activeCompanyId}
            companyName={companies.find((company) => company.id === activeCompanyId)?.name}
            navigation={navItems}
            agents={state.agents}
            tasks={tasks ?? []}
            agentsLoading={
              Boolean(activeCompanyId) &&
              (state.agentsPending ||
                state.agentsFetching ||
                (!state.agentsError && agentsInvalidated))
            }
            agentsError={Boolean(activeCompanyId) && state.agentsError}
            tasksLoading={
              Boolean(activeCompanyId) &&
              (tasksQuery.isPending ||
                tasksQuery.fetchStatus !== "idle" ||
                (!tasksQuery.isError && tasksInvalidated))
            }
            tasksError={Boolean(activeCompanyId) && tasksQuery.isError}
            openRequest={commandBarRequest}
            onConsumeOpenRequest={consumeCommandBarRequest}
          />

          <main
            id="content"
            ref={workspacePaneRef}
            tabIndex={-1}
            className={
              isStandaloneChat || isChats
                ? "main-area main-area-chat"
                : isSettingsGridRoute
                  ? "main-area main-area-settings"
                  : "main-area main-area-pane"
            }
            data-testid="workspace-pane"
          >
            {drawn ? (
              <Outlet key={isStandaloneChat ? "standalone-chat" : (activeCompanyId ?? "none")} />
            ) : (
              <div className="page-wrap">
                <Outlet key={isStandaloneChat ? "standalone-chat" : (activeCompanyId ?? "none")} />
              </div>
            )}
          </main>
        </div>

        {isChats ? null : <nav className="tabs" aria-label="Primary navigation">
          {tabItems.map(({ to, label, icon: Icon, end, count }) => (
            <NavLink key={to} to={to} end={end} className="tab">
              <Icon className="icon" aria-hidden="true" />
              {label}
              {to === "/" && needsCount > 0 ? (
                <NavCount count={needsCount} words={needsWords(needsCount)} you testId="needs-count-mobile" />
              ) : to === "/inbox" && count !== null ? (
                <NavCount count={count} words={countWords("Inbox", count)} testId="inbox-count-mobile" />
              ) : to === "/chat" && count !== null ? (
                <NavCount count={count} words={countWords("Chat", count)} testId="chat-running-mobile" />
              ) : null}
            </NavLink>
          ))}
          <MoreMenu
            variant="tab"
            hasCompanies={hasCompanies}
            setupLeft={setup.steps ? setup.left : 0}
            onOpenSetup={() => setSetupOpen(true)}
            onAddComputer={() => setAddComputerOpen(true)}
          />
        </nav>}

        {setup.steps ? (
          <SetupSheet
            open={setupOpen}
            onOpenChange={setSetupOpen}
            steps={setup.steps}
            onDismissNotifications={setup.dismissNotifications}
          />
        ) : null}

        {!hosted && hasRemotes(localConnection.server) ? (
          <AddComputerSheet open={addComputerOpen} onOpenChange={setAddComputerOpen} />
        ) : null}
      </div>
      </CommandBarProvider>
      </CastContext.Provider>
    </UnsavedGuardProvider>
  );
}
