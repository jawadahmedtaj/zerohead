import { lazy, Suspense, useEffect, useRef, useState, type RefObject } from "react";
import { Link, Navigate, useLocation, useNavigate, useParams, type RouteObject } from "react-router";
import { useCompanies } from "./api/hooks";
import { useApi } from "./api/provider";
import { hasBotChats, hasChatParity, hasCompanyFreeSettings, hasPersonalSkills, hasStandaloneChat } from "./api/serverInfo";
import { AppShell } from "./components/AppShell";
import { RouteError } from "./components/RouteError";
import { RemoteProblemView } from "./components/RemoteProblemView";
import { Button, ErrorState, LoadingState } from "./components/ui";
import { chatPath } from "./lib/botChats/address";
import { formatErrorMessage } from "./lib/errors";
import { computerKey, startsHere, useFirstStart } from "./lib/firstStart";
import { listRouteForDetailPath } from "./lib/routes";
import { storedView } from "./lib/view";
import { FirstCompanyPage } from "./pages/FirstCompanyPage";
import { PairPage } from "./pages/PairPage";

// The hosted app's own screen. In the build served by the computer this is `null`, and the code
// is not part of the bundle.
const HostedProblemScreen = __ZEROHEAD_HOSTED__
  ? lazy(() => import("./hosted/ProblemScreen"))
  : null;

const HomePage = lazy(() =>
  import("./pages/HomePage").then((m) => ({ default: m.HomePage })),
);
const InboxPage = lazy(() =>
  import("./pages/InboxPage").then((m) => ({ default: m.InboxPage })),
);
const OldChatsPage = lazy(() => import("./pages/OldChatsPage"));
const StandaloneChatPage = lazy(() =>
  import("./pages/StandaloneChatPage").then((m) => ({ default: m.StandaloneChatPage })),
);
const BotChatsPage = lazy(() =>
  import("./pages/BotChatsPage").then((m) => ({ default: m.BotChatsPage })),
);
const AssistantsPage = lazy(() =>
  import("./pages/AssistantsPage").then((m) => ({ default: m.AssistantsPage })),
);
const TasksPage = lazy(() =>
  import("./pages/TasksPage").then((m) => ({ default: m.TasksPage })),
);
const TaskDetailPage = lazy(() =>
  import("./pages/TaskDetailPage").then((m) => ({ default: m.TaskDetailPage })),
);
const AgentsPage = lazy(() =>
  import("./pages/AgentsPage").then((m) => ({ default: m.AgentsPage })),
);
const AgentDetailPage = lazy(() =>
  import("./pages/AgentDetailPage").then((m) => ({ default: m.AgentDetailPage })),
);
const RunsPage = lazy(() =>
  import("./pages/RunsPage").then((m) => ({ default: m.RunsPage })),
);
const RunDetailPage = lazy(() =>
  import("./pages/RunDetailPage").then((m) => ({ default: m.RunDetailPage })),
);
const CompanyGraphPage = lazy(() =>
  import("./pages/CompanyGraphPage").then((m) => ({ default: m.CompanyGraphPage })),
);
const ViewsPage = lazy(() => import("./pages/ViewsPage"));
const MediaPage = lazy(() =>
  import("./pages/MediaPage").then((m) => ({ default: m.MediaPage })),
);
const ProjectsPage = lazy(() =>
  import("./pages/ProjectsPage").then((m) => ({ default: m.ProjectsPage })),
);
const RoutinesPage = lazy(() =>
  import("./pages/RoutinesPage").then((m) => ({ default: m.RoutinesPage })),
);
const RoutineDetailPage = lazy(() =>
  import("./pages/RoutineDetailPage").then((m) => ({ default: m.RoutineDetailPage })),
);
const ActivityPage = lazy(() =>
  import("./pages/ActivityPage").then((m) => ({ default: m.ActivityPage })),
);
const SettingsPage = lazy(() =>
  import("./pages/SettingsPage").then((m) => ({ default: m.SettingsPage })),
);
const AgentToolsPage = lazy(() =>
  import("./pages/AgentToolsPage").then((m) => ({ default: m.AgentToolsPage })),
);
const MemoryLayout = lazy(() =>
  import("./components/memory/MemoryLayout").then((m) => ({
    default: m.MemoryLayout,
  })),
);
const AgentMemoryScope = lazy(() =>
  import("./components/memory/AgentMemoryScope").then((m) => ({
    default: m.AgentMemoryScope,
  })),
);
const MemoryPagesPage = lazy(() =>
  import("./pages/MemoryPagesPage").then((m) => ({ default: m.MemoryPagesPage })),
);
const MemoryNewPage = lazy(() =>
  import("./pages/MemoryNewPage").then((m) => ({ default: m.MemoryNewPage })),
);
const MemoryPageViewPage = lazy(() =>
  import("./pages/MemoryPageViewPage").then((m) => ({
    default: m.MemoryPageViewPage,
  })),
);
const MemorySearchPage = lazy(() =>
  import("./pages/MemorySearchPage").then((m) => ({ default: m.MemorySearchPage })),
);
const MemoryChangesPage = lazy(() =>
  import("./pages/MemoryChangesPage").then((m) => ({
    default: m.MemoryChangesPage,
  })),
);
const MemoryProposalsPage = lazy(() =>
  import("./pages/MemoryProposalsPage").then((m) => ({
    default: m.MemoryProposalsPage,
  })),
);
const SkillsPage = lazy(() =>
  import("./pages/SkillsPage").then((m) => ({
    default: m.SkillsPage,
  })),
);
const SkillDetailPage = lazy(() =>
  import("./pages/SkillDetailPage").then((m) => ({
    default: m.SkillDetailPage,
  })),
);

const ApprovalsPage = lazy(() =>
  import("./pages/ApprovalsPage").then((m) => ({ default: m.ApprovalsPage })),
);
const ApprovalDetailPage = lazy(() =>
  import("./pages/ApprovalDetailPage").then((m) => ({
    default: m.ApprovalDetailPage,
  })),
);
const ConnectorsPage = lazy(() =>
  import("./pages/ConnectorsPage").then((m) => ({ default: m.ConnectorsPage })),
);
const ConnectorDetailPage = lazy(() =>
  import("./pages/ConnectorDetailPage").then((m) => ({
    default: m.ConnectorDetailPage,
  })),
);
const SpendLayout = lazy(() =>
  import("./components/spending/SpendLayout").then((m) => ({
    default: m.SpendLayout,
  })),
);
const BudgetsPage = lazy(() =>
  import("./pages/BudgetsPage").then((m) => ({ default: m.BudgetsPage })),
);
const CostsPage = lazy(() =>
  import("./pages/CostsPage").then((m) => ({ default: m.CostsPage })),
);
const UsagePage = lazy(() =>
  import("./pages/UsagePage").then((m) => ({ default: m.UsagePage })),
);

/** The memory screens, under /memory and under an agent's own memory (`plan/14`). */
const memoryScreens = [
  {
    index: true,
    element: (
      <Suspense fallback={<RouteFallback />}>
        <MemoryPagesPage />
      </Suspense>
    ),
  },
  {
    path: "new",
    element: (
      <Suspense fallback={<RouteFallback />}>
        <MemoryNewPage />
      </Suspense>
    ),
  },
  {
    path: "page/*",
    element: (
      <Suspense fallback={<RouteFallback />}>
        <MemoryPageViewPage />
      </Suspense>
    ),
  },
  {
    path: "search",
    element: (
      <Suspense fallback={<RouteFallback />}>
        <MemorySearchPage />
      </Suspense>
    ),
  },
  {
    path: "changes",
    element: (
      <Suspense fallback={<RouteFallback />}>
        <MemoryChangesPage />
      </Suspense>
    ),
  },
  {
    path: "proposals",
    element: (
      <Suspense fallback={<RouteFallback />}>
        <MemoryProposalsPage />
      </Suspense>
    ),
  },
  {
    path: "skills",
    element: (
      <Suspense fallback={<RouteFallback />}>
        <SkillsPage />
      </Suspense>
    ),
  },
  {
    path: "skills/*",
    element: (
      <Suspense fallback={<RouteFallback />}>
        <SkillDetailPage />
      </Suspense>
    ),
  },
];

function RouteFallback() {
  return <LoadingState label="Loading screen…" />;
}

/** Assistants became Chats. The old screen stays for a computer whose bots have no chats yet. */
function AssistantsRoute() {
  const { connection } = useApi();
  const { agentId, threadId } = useParams();
  if (!hasBotChats(connection.server)) return <AssistantsPage />;
  return <Navigate to={chatPath({ agentId, taskId: threadId })} replace />;
}

function ChatRoute() {
  const { connection } = useApi();
  const [server, setServer] = useState(connection.server);
  const [draft, setDraft] = useState("");
  if (connection.server && connection.server !== server) setServer(connection.server);
  if (!server) return <RouteFallback />;
  if (!hasChatParity(server)) return <StandaloneChatPage onDraft={setDraft} />;
  // A second window may have been writing when this computer updated. Keep its words here only.
  if (draft) {
    return (
      <div className="space-y-3 overflow-auto p-4">
        <p role="status">Old chats no longer take messages. Copy your draft to continue in Chats.</p>
        <p className="whitespace-pre-wrap [overflow-wrap:anywhere]">{draft}</p>
        <Link className="btn" to="/chats">Open Chats</Link>
      </div>
    );
  }
  return <OldChatsPage />;
}

function AuthenticatedShell({ opened }: { opened: RefObject<boolean> }) {
  const {
    connection,
    activeCompanyId,
    setActiveCompanyId,
    reconnectNow,
    unpairLocal,
    hosted,
    isRemote,
    activeRemoteId,
    selectComputer,
  } = useApi();
  const location = useLocation();
  const navigate = useNavigate();
  const companiesQuery = useCompanies();
  const companies = companiesQuery.data;
  const starting = startsHere(useFirstStart(), computerKey(activeRemoteId), companies ?? []);

  // The choice between Chats and Workspace says where the app starts: at an address of its own a
  // link was opened, and later "/" is Home.
  const openChats =
    !opened.current &&
    location.pathname === "/" &&
    location.key === "default" &&
    Boolean(companies?.length) &&
    hasBotChats(connection.server) &&
    storedView() === "chats";
  useEffect(() => {
    if (companies) opened.current = true;
  }, [companies, opened]);

  // Ensure an active company is selected whenever companies are available
  useEffect(() => {
    if (!companies) return;
    if (!companies.length) {
      if (activeCompanyId) setActiveCompanyId(null);
      return;
    }
    if (!activeCompanyId || !companies.some((c) => c.id === activeCompanyId)) {
      const first = companies[0];
      if (first) {
        setActiveCompanyId(first.id);
      }
    }
  }, [companies, activeCompanyId, setActiveCompanyId]);

  // Through Connect, until the computer answers: say what is happening, and why when it fails.
  // A stop (refused, unlinked, ...) always gets the whole screen, with what to do about it.
  if (
    HostedProblemScreen &&
    hosted &&
    (connection.state === "blocked" || (!companies && connection.state !== "connected"))
  ) {
    return (
      <Suspense fallback={<RouteFallback />}>
        <HostedProblemScreen />
      </Suspense>
    );
  }

  // Viewing a remembered remote computer through this computer's proxy: same rule, with
  // "Switch back to This computer" always available.
  if (
    isRemote &&
    (connection.state === "blocked" || (!companies && connection.state !== "connected"))
  ) {
    return <RemoteProblemView />;
  }

  // Only show full-screen loading on first connect before companies are loaded;
  // subsequent reconnects keep the shell and active screen mounted.
  if (
    !companies &&
    (connection.state === "connecting" || connection.state === "authenticating")
  ) {
    return (
      <div className="flex min-h-dvh items-center justify-center bg-[var(--bg)] px-4">
        <LoadingState
          label={
            connection.state === "authenticating"
              ? "Signing in…"
              : "Connecting to zerohead…"
          }
        />
      </div>
    );
  }

  if (
    (connection.state === "reconnecting" ||
      connection.state === "disconnected") &&
    !companies
  ) {
    return (
      <div className="flex min-h-dvh items-center justify-center bg-[var(--bg)] px-4">
        <div className="w-full max-w-md space-y-3">
          <ErrorState
            title="Cannot reach the zerohead server"
            message={
              connection.state === "reconnecting"
                ? `Reconnecting (attempt ${connection.reconnectAttempt})… Make sure zerohead serve is running.`
                : "The server is currently unreachable."
            }
            onRetry={reconnectNow}
          />
          <div className="flex justify-center">
            <Button variant="ghost" size="sm" onClick={unpairLocal}>
              Use a different pairing code
            </Button>
          </div>
        </div>
      </div>
    );
  }

  if (companiesQuery.isLoading && !companies) {
    return (
      <div className="flex min-h-dvh items-center justify-center bg-[var(--bg)] px-4">
        <LoadingState label="Loading companies…" />
      </div>
    );
  }

  if (companiesQuery.isError && !companies) {
    return (
      <div className="flex min-h-dvh items-center justify-center bg-[var(--bg)] px-4">
        <div className="w-full max-w-md space-y-3">
          <ErrorState
            title="Could not load companies"
            message={formatErrorMessage(
              companiesQuery.error,
              "Unexpected error while loading companies.",
            )}
            onRetry={() => void companiesQuery.refetch()}
          />
          {isRemote ? (
            <div className="flex justify-center">
              <Button
                variant="secondary"
                size="sm"
                onClick={() => {
                  selectComputer(null);
                  const listRoute = listRouteForDetailPath(location.pathname);
                  if (listRoute) void navigate(listRoute);
                }}
              >
                Switch back to This computer
              </Button>
            </div>
          ) : null}
        </div>
      </div>
    );
  }

  const zeroCompanyShellRoute =
    (hasPersonalSkills(connection.server) && /^\/skills(?:\/|$)/.test(location.pathname)) ||
    (hasCompanyFreeSettings(connection.server) && /^\/settings(?:\/|$)/.test(location.pathname)) ||
    (hasStandaloneChat(connection.server) && /^\/chat(?:\/|$)/.test(location.pathname));

  // A first start that made its company and not yet its bot goes on there (`lib/firstStart.ts`).
  if (companies && (companies.length === 0 || starting) && !zeroCompanyShellRoute) {
    return <FirstCompanyPage />;
  }
  if (openChats) return <Navigate to={chatPath({})} replace />;

  return <AppShell companies={companies ?? []} />;
}

function AuthGate() {
  const { paired, connection, localConnection, activeRemoteId } = useApi();
  const opened = useRef(false);
  if (!paired || localConnection.state === "revoked" || connection.state === "revoked") {
    return <PairPage />;
  }
  return <AuthenticatedShell key={activeRemoteId ?? "local"} opened={opened} />;
}

/** Each screen fails on its own, so the shell around it stays. */
function withRouteError(routes: RouteObject[]): RouteObject[] {
  return routes.map((route) => ({ ...route, errorElement: <RouteError /> }));
}

export const appRoutes: RouteObject[] = [
  {
    errorElement: <RouteError />,
    path: "/pair",
    element: __ZEROHEAD_HOSTED__ ? <Navigate to="/" replace /> : <PairPage />,
  },
  {
    path: "/",
    element: <AuthGate />,
    errorElement: <RouteError />,
    children: withRouteError([
      {
        index: true,
        element: (
          <Suspense fallback={<RouteFallback />}>
            <HomePage />
          </Suspense>
        ),
      },
      {
        path: "inbox",
        element: (
          <Suspense fallback={<RouteFallback />}>
            <InboxPage />
          </Suspense>
        ),
      },
      {
        path: "skills",
        element: <Suspense fallback={<RouteFallback />}><SkillsPage /></Suspense>,
      },
      {
        path: "skills/*",
        element: <Suspense fallback={<RouteFallback />}><SkillDetailPage /></Suspense>,
      },
      {
        path: "chat",
        element: (
          <Suspense fallback={<RouteFallback />}>
            <ChatRoute />
          </Suspense>
        ),
      },
      {
        path: "chat/:chatId",
        element: (
          <Suspense fallback={<RouteFallback />}>
            <ChatRoute />
          </Suspense>
        ),
      },
      {
        // One element for all three, so the list and what is on its way stay when a chat is opened.
        path: "chats/:agentId?/:taskId?",
        element: (
          <Suspense fallback={<RouteFallback />}>
            <BotChatsPage />
          </Suspense>
        ),
      },
      {
        path: "assistants",
        element: (
          <Suspense fallback={<RouteFallback />}>
            <AssistantsRoute />
          </Suspense>
        ),
      },
      {
        path: "assistants/:agentId",
        element: (
          <Suspense fallback={<RouteFallback />}>
            <AssistantsRoute />
          </Suspense>
        ),
      },
      {
        path: "assistants/:agentId/:threadId",
        element: (
          <Suspense fallback={<RouteFallback />}>
            <AssistantsRoute />
          </Suspense>
        ),
      },
      {
        path: "tasks",
        element: (
          <Suspense fallback={<RouteFallback />}>
            <TasksPage />
          </Suspense>
        ),
      },
      {
        path: "tasks/:taskId",
        element: (
          <Suspense fallback={<RouteFallback />}>
            <TaskDetailPage />
          </Suspense>
        ),
      },
      {
        path: "agents",
        element: (
          <Suspense fallback={<RouteFallback />}>
            <AgentsPage />
          </Suspense>
        ),
      },
      {
        path: "agents/:agentId/memory",
        element: (
          <Suspense fallback={<RouteFallback />}>
            <AgentMemoryScope />
          </Suspense>
        ),
        children: memoryScreens,
      },
      {
        path: "agents/:agentId",
        element: (
          <Suspense fallback={<RouteFallback />}>
            <AgentDetailPage />
          </Suspense>
        ),
      },
      {
        path: "runs",
        element: (
          <Suspense fallback={<RouteFallback />}>
            <RunsPage />
          </Suspense>
        ),
      },
      {
        path: "runs/:runId",
        element: (
          <Suspense fallback={<RouteFallback />}>
            <RunDetailPage />
          </Suspense>
        ),
      },
      {
        path: "graph",
        element: (
          <Suspense fallback={<RouteFallback />}>
            <CompanyGraphPage />
          </Suspense>
        ),
      },
      {
        path: "views/:id?",
        element: <Suspense fallback={<RouteFallback />}><ViewsPage /></Suspense>,
      },
      {
        path: "media",
        element: (
          <Suspense fallback={<RouteFallback />}>
            <MediaPage />
          </Suspense>
        ),
      },
      {
        path: "projects",
        element: (
          <Suspense fallback={<RouteFallback />}>
            <ProjectsPage />
          </Suspense>
        ),
      },
      {
        path: "routines",
        element: (
          <Suspense fallback={<RouteFallback />}>
            <RoutinesPage />
          </Suspense>
        ),
      },
      {
        path: "routines/:routineId",
        element: (
          <Suspense fallback={<RouteFallback />}>
            <RoutineDetailPage />
          </Suspense>
        ),
      },
      {
        path: "activity",
        element: (
          <Suspense fallback={<RouteFallback />}>
            <ActivityPage />
          </Suspense>
        ),
      },
      {
        path: "settings",
        element: (
          <Suspense fallback={<RouteFallback />}>
            <SettingsPage />
          </Suspense>
        ),
      },
      {
        path: "settings/agent-tools",
        element: (
          <Suspense fallback={<RouteFallback />}>
            <AgentToolsPage />
          </Suspense>
        ),
      },
      {
        path: "settings/:section",
        element: (
          <Suspense fallback={<RouteFallback />}>
            <SettingsPage />
          </Suspense>
        ),
      },
      {
        path: "memory",
        element: (
          <Suspense fallback={<RouteFallback />}>
            <MemoryLayout />
          </Suspense>
        ),
        children: memoryScreens,
      },
      {
        path: "approvals",
        element: (
          <Suspense fallback={<RouteFallback />}>
            <ApprovalsPage />
          </Suspense>
        ),
      },
      {
        path: "approvals/:approvalId",
        element: (
          <Suspense fallback={<RouteFallback />}>
            <ApprovalDetailPage />
          </Suspense>
        ),
      },
      {
        path: "connectors",
        element: (
          <Suspense fallback={<RouteFallback />}>
            <ConnectorsPage />
          </Suspense>
        ),
      },
      {
        path: "connectors/:connectorId",
        element: (
          <Suspense fallback={<RouteFallback />}>
            <ConnectorDetailPage />
          </Suspense>
        ),
      },
      {
        element: (
          <Suspense fallback={<RouteFallback />}>
            <SpendLayout />
          </Suspense>
        ),
        children: [
          {
            path: "budgets",
            element: (
              <Suspense fallback={<RouteFallback />}>
                <BudgetsPage />
              </Suspense>
            ),
          },
          {
            path: "budgets/costs",
            element: (
              <Suspense fallback={<RouteFallback />}>
                <CostsPage />
              </Suspense>
            ),
          },
          {
            path: "usage",
            element: (
              <Suspense fallback={<RouteFallback />}>
                <UsagePage />
              </Suspense>
            ),
          },
        ],
      },
      { path: "*", element: <Navigate to="/" replace /> },
    ]),
  },
];
