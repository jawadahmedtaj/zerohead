import { useEffect, useMemo, useRef, useState } from "react";
import { Link, useNavigate, useParams, useSearchParams } from "react-router";
import { AlertTriangle } from "lucide-react";
import {
  useAgent,
  useAgentMemoryPages,
  useAgents,
  useApprovals,
  useArchiveAgent,
  useBudgets,
  useCancelRun,
  useClearFallbackCooldown,
  useDeleteAgent,
  useFallbackCooldowns,
  useHarnesses,
  useHarnessModels,
  useRestoreAgent,
  useCostsSummary,
  useCreateRoutine,
  useCreateTask,
  useKnownAgents,
  useMemoryProposals,
  useOpenRouterModels,
  useOpenRouterStatus,
  useCompanySettings,
  useRefreshHarnessModels,
  useRefreshOpenRouterModels,
  useTeams,
  useProjects,
  useReloadAgent,
  useRoutines,
  useRunAgentNow,
  useRuns,
  useTasks,
  useUpdateAgent,
  useUsageWindows,
} from "../api/hooks";
import { useBotFiles, useSaveBotNotes, useSetBotAccess } from "../api/botFiles";
import { useBotChats } from "../api/botChats";
import { useApi } from "../api/provider";
import type { Run } from "../api/types";
import {
  hasAgentProjects,
  hasAllConnectors,
  hasAntigravity,
  hasArchive,
  hasBlockTools,
  hasBotChats,
  hasBotFiles,
  hasConnectorToolControls,
  hasFallbackModels,
  hasIndependentAgents,
  hasManagedBrowser,
  hasModelCatalog,
  hasOpenRouter,
  hasOwnInstructions,
  hasRoutines,
  hasSeenMark,
  hasSubagentControl,
  hasWorktrees,
} from "../api/serverInfo";
import { AgentFace } from "../components/AgentFace";
import { AgentLines } from "../components/agent/AgentLines";
import { FileQuestions } from "../components/agent/BotFiles";
import { BotFileSheet } from "../components/agent/BotFileSheet";
import { FallbackChainEditor } from "../components/agent/FallbackChainEditor";
import { ConfirmSheet } from "../components/ConfirmSheet";
import { AgentConnectorsCard } from "../components/connectors/AgentConnectorsCard";
import { TaskRow, useTaskRowFacts } from "../components/TaskRow";
import { TaskCreateSheet } from "../components/TaskCreateForm";
import { TaskDockComposer } from "../components/TaskDockComposer";
import { NewRoutineSheet } from "../components/routines/NewRoutineSheet";
import { nextWords, scheduleWords } from "../lib/routines";
import { ToolNotice, useToolWaiting } from "../components/ToolNotice";
import { ErrorState, InlineAlert, OfflineState } from "../components/ui";
import { fileQuestions, isBotFile, PRIVATE_FILES_WARNING, type FileQuestion } from "../lib/botFiles";
import { countWords } from "../components/bots/botList";
import { chatPath } from "../lib/botChats/address";
import { formatErrorMessage } from "../lib/errors";
import { clockTime } from "../lib/agentsState";
import { ADAPTER_LABELS, formatCostE7 } from "../lib/format";
import {
  activeCooldownFor,
  effectiveFallbackChain,
  fallbackTargetLabel,
  isHarnessAdapter,
  summarizeAgentFallback,
} from "../lib/fallback";
import { OPENROUTER_SETTINGS_PATH, modelSlug, needsInstallKey, openRouterLine } from "../lib/openrouter";
import { agentHolds, isWindowExhausted, pendingByAgent, runNowErrorMessage } from "../lib/governance";
import {
  agentBudget,
  agentDisplayName,
  agentRunRows,
  archiveQuestion,
  archivedDeletedOn,
  deleteQuestion,
  introductionUnderway,
  introductionWaits,
  runDurationWords,
  runStateWords,
  runTitle,
  spendWords,
  spentByAgent,
  stopQuestion,
} from "../lib/team";
import { useAgentLines } from "../lib/useAgentRows";
import { useThisMonth } from "../lib/useNow";
import { agentMemoryBase } from "../lib/memoryScope";
import { agentTaskList } from "../lib/tasks";

/**
 * One agent: who it is and what it does now, what needs the owner (a hold, an approval), its
 * instructions and its settings, each a line that is changed in place (`plan/16`; a secret is only
 * ever "set"), what it spends and its recent runs.
 * Every other control of the old page (assigned tasks, direct reports, connectors) is under
 * Details. The dock at the bottom sends a task straight to this agent, or opens the full new-task form.
 */
/** Whether the instructions and settings were left open, in this browser. */
const SETTINGS_OPEN_KEY = "zerohead.agent_settings_open";

function settingsWereOpen(): boolean {
  try {
    return localStorage.getItem(SETTINGS_OPEN_KEY) === "1";
  } catch {
    return false;
  }
}

function rememberSettingsOpen(open: boolean) {
  try {
    localStorage.setItem(SETTINGS_OPEN_KEY, open ? "1" : "0");
  } catch {
    // A browser that keeps nothing just starts closed next time.
  }
}

/** Runs drawn at the top of the page; the rest are on Runs, filtered to this agent. */
const RUNS_SHOWN = 5;

export function AgentDetailPage() {
  const { agentId } = useParams<{ agentId: string }>();
  const [searchParams, setSearchParams] = useSearchParams();
  const requestedFile = searchParams.get("file");
  const { activeCompanyId, connection, isRemote, reconnectNow } = useApi();

  const agentQuery = useAgent(activeCompanyId, agentId ?? null);
  const agentsQuery = useAgents(activeCompanyId);
  // Names only: a manager or an author may be archived or deleted by now.
  const knownQuery = useKnownAgents(activeCompanyId);
  const tasksQuery = useTasks(activeCompanyId, agentId ? { assignee_agent_id: agentId } : undefined);
  const allTasksQuery = useTasks(activeCompanyId);
  // From API level 73 the introduction happens in the agent's chat, which the list above leaves out.
  const chatsQuery = useTasks(
    activeCompanyId,
    { assignee_agent_id: agentId, kind: "chat" },
    Boolean(agentId) && hasBotChats(connection.server),
  );
  // The shell asks for it too, to count what is new.
  const bot = useBotChats(activeCompanyId).data?.bots.find((one) => one.agent_id === agentId);
  const projectsQuery = useProjects(
    hasAgentProjects(connection.server) ? activeCompanyId : null,
  );
  const runsQuery = useRuns(activeCompanyId, agentId ? { agent_id: agentId, limit: 20 } : undefined);
  const pendingApprovalsQuery = useApprovals(activeCompanyId, "pending");
  const month = useThisMonth();
  const costsQuery = useCostsSummary(activeCompanyId, month, "agent");
  const { state, rows, now } = useAgentLines(activeCompanyId);
  const rowFacts = useTaskRowFacts(activeCompanyId);
  // Its own memory (`plan/14`): kept when it stops working on its own, so asked for either way;
  // never for a deleted agent, whose memory went with its folder (`plan/12` §5).
  const ownMemoryLevel =
    hasIndependentAgents(connection.server) &&
    agentQuery.data !== undefined &&
    agentQuery.data.deleted_at == null;
  const ownPagesQuery = useAgentMemoryPages(activeCompanyId, agentId ?? null, ownMemoryLevel);
  const hasOwnMemory = ownMemoryLevel && Array.isArray(ownPagesQuery.data);
  const ownProposalsQuery = useMemoryProposals(
    hasOwnMemory ? activeCompanyId : null,
    agentId ?? null,
  );

  // Its `soul.md`, its notes and what it may read (`plan/51` §6); gone with a deleted agent.
  const botFiles = hasBotFiles(connection.server);
  const filesQuery = useBotFiles(activeCompanyId, agentId ?? null, ownMemoryLevel);
  const saveNotes = useSaveBotNotes();
  const setAccess = useSetBotAccess();
  const [deciding, setDeciding] = useState<FileQuestion | null>(null);

  const updateAgent = useUpdateAgent();
  const reloadAgent = useReloadAgent();
  const runAgentNow = useRunAgentNow();
  const openRouterStatus = useOpenRouterStatus();
  const modelHarness =
    agentQuery.data && agentQuery.data.adapter !== "http" && agentQuery.data.adapter !== "process"
      ? agentQuery.data.adapter
      : undefined;
  const harnessModels = useHarnessModels(modelHarness, modelHarness !== undefined);
  const harnessesQuery = useHarnesses();
  const fallbackSupported = hasFallbackModels(connection.server);
  const budgetsQuery = useBudgets(fallbackSupported ? activeCompanyId : null);
  const cooldownsQuery = useFallbackCooldowns();
  const usageWindowsQuery = useUsageWindows();
  const clearCooldown = useClearFallbackCooldown();
  const [editingFallback, setEditingFallback] = useState(false);
  const refreshHarnessModels = useRefreshHarnessModels();
  const openRouterModels = useOpenRouterModels();
  const refreshOpenRouterModels = useRefreshOpenRouterModels();
  const companySettings = useCompanySettings(activeCompanyId);
  const teamsQuery = useTeams(activeCompanyId);
  const toolWaiting = useToolWaiting(agentQuery.data?.adapter);
  const createTask = useCreateTask();
  const routinesQuery = useRoutines(activeCompanyId);
  const createRoutine = useCreateRoutine();
  const [newRoutine, setNewRoutine] = useState(false);
  const archiveAgent = useArchiveAgent();
  const restoreAgent = useRestoreAgent();
  const deleteAgent = useDeleteAgent();
  const navigate = useNavigate();
  const [asking, setAsking] = useState<"archive" | "delete" | null>(null);
  const cancelRun = useCancelRun();
  // The run whose Stop was pressed: only that one is ever stopped.
  const [stopping, setStopping] = useState<Run | null>(null);
  // Restore is sent once per press: a second press before the page draws again sends nothing.
  const restoring = useRef(false);

  const [taskTitle, setTaskTitle] = useState<string | null>(null);
  const [taskProjectId, setTaskProjectId] = useState<string | null | undefined>(undefined);
  const [createdTask, setCreatedTask] = useState<Awaited<ReturnType<typeof createTask.mutateAsync>> | null>(null);
  const [settingsOpen, setSettingsOpen] = useState(settingsWereOpen);
  const [draft, setDraft] = useState("");
  const [notice, setNotice] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);

  useEffect(() => {
    setDraft("");
    setTaskTitle(null);
    setCreatedTask(null);
    setDeciding(null);
    setStopping(null);
  }, [agentId]);

  const agents = agentsQuery.data ?? [];
  const allTasks = allTasksQuery.data ?? [];
  const projects = projectsQuery.data ?? [];
  const tasksById = useMemo(() => new Map(allTasks.map((t) => [t.id, t])), [allTasks]);
  const seenMark = hasSeenMark(connection.server);
  const canArchive = hasArchive(connection.server);
  const canAttachProjects = hasAgentProjects(connection.server);

  const agent = agentQuery.data;

  useEffect(() => {
    if (!requestedFile) return;
    const clearFileParam = () => {
      setSearchParams(
        (prev) => {
          if (!prev.has("file")) return prev;
          const next = new URLSearchParams(prev);
          next.delete("file");
          return next;
        },
        { replace: true },
      );
    };
    if (!botFiles || !isBotFile(requestedFile)) {
      clearFileParam();
      return;
    }
    if (!agent) return;
    if (agent.archived_at != null || agent.deleted_at != null) {
      clearFileParam();
      return;
    }
    const view = filesQuery.data;
    if (!view) {
      if (filesQuery.isError) clearFileParam();
      return;
    }
    const match = fileQuestions(view).find((q) => q.path === requestedFile);
    if (match) {
      setDeciding(match);
      clearFileParam();
    } else if (!filesQuery.isFetching) {
      clearFileParam();
    }
  }, [
    requestedFile,
    botFiles,
    agent,
    filesQuery.data,
    filesQuery.isError,
    filesQuery.isFetching,
    setSearchParams,
  ]);
  const crumb = (
    <p className="crumb">
      <Link to="/agents">Team</Link> / {agent ? agentDisplayName(agent) : "…"}
      {agent?.archived_at != null && agent.deleted_at == null ? " (archived)" : ""}
    </p>
  );

  if (!agent && !agentQuery.isError && connection.state !== "connected") {
    return (
      <div className="home">
        <div className="home-body">
          <div className="col">
            {crumb}
            <h1 className="say">One moment.</h1>
            <OfflineState resource="this agent" onReconnect={reconnectNow} />
          </div>
        </div>
      </div>
    );
  }
  if (agentQuery.isError || !agent || !activeCompanyId) {
    return (
      <div className="home">
        <div className="home-body">
          <div className="col">
            {crumb}
            <h1 className="say">{agentQuery.isError ? "Could not load this agent." : "One moment."}</h1>
            {agentQuery.isError ? (
              <ErrorState
                title="Could not load agent"
                message={formatErrorMessage(agentQuery.error, "This agent may not exist.")}
                onRetry={() => void agentQuery.refetch()}
              />
            ) : (
              <p className="sub">Loading this agent.</p>
            )}
          </div>
        </div>
      </div>
    );
  }

  const line = rows.find((r) => r.agent.id === agent.id)?.line ?? null;
  const known = knownQuery.data ?? agents;
  const manager = agent.reports_to ? (known.find((a) => a.id === agent.reports_to) ?? null) : null;
  const directReports = agents.filter((a) => a.reports_to === agent.id);
  const runs = runsQuery.data ?? [];
  const runRows = agentRunRows(agent.id, runs, state.runs, RUNS_SHOWN);
  const askStop = (run: Run) =>
    stopQuestion(
      agent,
      run,
      run.task_id ? tasksById.get(run.task_id) : null,
      runRows.filter((r) => r.status === "running" && r.id !== run.id).length,
      now,
    );
  const stopAsk = stopping ? askStop(stopping) : null;
  const itsTasks = agentTaskList(tasksQuery.data ?? [], rowFacts.waiting, rowFacts.runningIds);
  const pending = pendingApprovalsQuery.data ?? [];
  const holds = agentHolds(agent, now, pendingByAgent(pending).get(agent.id) ?? 0);
  const firstNeedsYou = holds.find((h) => h.tone !== "info")?.key;
  const budget = agentBudget(agent.id, state.budgets.budgets);
  const spend = spendWords(spentByAgent(costsQuery.data ?? []).get(agent.id), budget);

  const writtenByAgent = (() => {
    const author = agent.instructions_author;
    if (!agent.instructions || !author?.startsWith("agent:")) return null;
    const authorId = author.slice("agent:".length);
    const authorName =
      authorId === agent.id ? agent.name : (known.find((a) => a.id === authorId)?.name ?? agent.name);
    const at = agent.instructions_updated_at ?? agent.updated_at;
    const date = new Date(at).toLocaleDateString("en-GB", { day: "numeric", month: "long", year: "numeric" });
    return { name: authorName, date };
  })();

  async function toggleStatus() {
    if (!activeCompanyId || !agent) return;
    setActionError(null);
    setNotice(null);
    try {
      await updateAgent.mutateAsync({
        company_id: activeCompanyId,
        agent_id: agent.id,
        status: agent.status === "active" ? "paused" : "active",
      });
    } catch (err) {
      setActionError(formatErrorMessage(err, "Could not update agent status."));
    }
  }

  async function handleRunNow() {
    if (!activeCompanyId || !agent) return;
    setActionError(null);
    setNotice(null);
    try {
      await runAgentNow.mutateAsync({ company_id: activeCompanyId, agent_id: agent.id });
      setNotice(`Wakeup queued for ${agent.name}.`);
    } catch (err) {
      setActionError(runNowErrorMessage(err, "Could not run agent."));
    }
  }

  const model = (() => {
    const value = (agent.adapter_config as Record<string, unknown> | null)?.model;
    return typeof value === "string" && value ? value : null;
  })();
  // "Pi · OpenRouter · anthropic/claude-sonnet-4-5" (plan/15), and whether it waits for the key.
  const slug = modelSlug(agent.adapter, agent.adapter_config);
  const runsWith =
    slug !== null
      ? openRouterLine(ADAPTER_LABELS[agent.adapter], slug)
      : `${ADAPTER_LABELS[agent.adapter]}${model ? `, ${model}` : ""}`;
  const waitsForKey =
    hasOpenRouter(connection.server) &&
    openRouterStatus.data?.key.set === false &&
    agent.status === "active" &&
    needsInstallKey(agent.adapter, agent.adapter_config);
  const archived = agent.archived_at != null && agent.deleted_at == null;
  const deleted = agent.deleted_at != null;
  // Archived or deleted: nothing here starts, wakes or changes it, but Restore and Delete now.
  const retired = archived || deleted;
  // The owner's own script or web service takes tasks and has no chat.
  const talks = hasBotChats(connection.server) && agent.adapter !== "http" && agent.adapter !== "process";
  const introTasks = [...(tasksQuery.data ?? []), ...(chatsQuery.data ?? [])];
  const introducing = introductionUnderway(
    agent,
    introTasks,
    runs,
    Boolean(toolWaiting) || holds.length > 0,
  );
  // Made with "Wait before its first run" (`plan/16` §4): Resume is what starts its introduction.
  const waitsForResume = introductionWaits(agent, introTasks, runs);
  const memoryWords = agent.independent ? "its own memory" : "company memory";
  const files = botFiles && !deleted ? filesQuery.data : undefined;
  const questions = fileQuestions(files);
  const openTasks = (tasksQuery.data ?? []).filter(
    (t) => t.status !== "done" && t.status !== "cancelled",
  ).length;
  const archiveAsk = archiveQuestion(
    agent,
    { openTasks, manager, reports: directReports },
    Date.now(),
  );
  const deleteAsk = deleteQuestion(agent);

  async function handleRestore() {
    if (!activeCompanyId || !agent || restoring.current) return;
    restoring.current = true;
    setActionError(null);
    setNotice(null);
    try {
      await restoreAgent.mutateAsync({ company_id: activeCompanyId, agent_id: agent.id });
      setNotice(`${agent.name} is back, paused. Resume it when you are ready.`);
    } catch (err) {
      setActionError(formatErrorMessage(err, "Could not restore the agent."));
    } finally {
      restoring.current = false;
    }
  }

  return (
    <div className="home agent-page">
      <div className="home-body">
        <div className="col">
          <header className="top">
            <div className="top-text">
              {crumb}
              <h1 className="say say-name">{agentDisplayName(agent)}</h1>
              <p className="meta-row">
                <span className="who">
                  <AgentFace id={agent.id} name={agent.name} ring={line?.ring ?? null} small />
                  {agent.title.trim() || "Agent"}
                </span>
                {line ? (
                  <span className="doing" data-you={line.needsYou ? "true" : undefined}>
                    {line.text}
                  </span>
                ) : null}
                <span>{runsWith}</span>
                <span>
                  {manager ? (
                    <>
                      Reports to <Link to={`/agents/${manager.id}`}>{manager.name}</Link>
                    </>
                  ) : agent.independent ? (
                    "Works on its own, for you"
                  ) : (
                    "Reports to you"
                  )}
                </span>
                {spend ? <span>{spend}{budget ? " this month" : ""}</span> : null}
              </p>
            </div>
            {retired ? (
              talks && archived && bot ? (
                <div className="top-acts">
                  <Link to={chatPath({ agentId: agent.id })} className="btn">Read the chat</Link>
                </div>
              ) : null
            ) : (
            <div className="top-acts">
              {talks ? (
                <Link
                  to={chatPath({ agentId: agent.id })}
                  className="btn"
                  aria-label={bot?.unread ? `Talk to ${agent.name}, ${countWords(bot.unread)} new` : undefined}
                >
                  Talk to {agent.name}
                  {bot?.unread ? <span className="view-unread">{countWords(bot.unread)}</span> : null}
                </Link>
              ) : null}
              <button
                type="button"
                className="btn"
                disabled={agent.status === "paused" || runAgentNow.isPending || Boolean(toolWaiting)}
                onClick={() => void handleRunNow()}
              >
                Run now
              </button>
              <button
                type="button"
                className="btn btn-plain"
                disabled={updateAgent.isPending}
                onClick={() => void toggleStatus()}
              >
                {agent.status === "active" ? "Pause" : "Resume"}
              </button>
              {canArchive ? (
                <button type="button" className="btn btn-plain" onClick={() => setAsking("archive")}>
                  Archive
                </button>
              ) : null}
            </div>
            )}
          </header>

          {archived ? (
            <div className="slips" role="status" aria-label="Archived">
              <div className="slip">
                <div className="slip-body">
                  <p className="slip-say">
                    Deleted for good on {archivedDeletedOn(agent.archived_at ?? 0)}.
                  </p>
                  <p className="slip-meta">
                    {agent.name} is archived and does no work. Restore it to keep it.
                  </p>
                </div>
                <div className="slip-acts">
                  <button
                    type="button"
                    className="btn"
                    disabled={restoreAgent.isPending}
                    onClick={() => void handleRestore()}
                  >
                    Restore
                  </button>
                  <button type="button" className="btn btn-plain" onClick={() => setAsking("delete")}>
                    Delete now
                  </button>
                </div>
              </div>
            </div>
          ) : null}
          {deleted ? (
            <p className="home-note" role="status">
              {agent.name} was deleted for good. Its past runs and costs keep its name.
            </p>
          ) : null}

          {notice ? (
            <InlineAlert tone="success" className="mt-4">
              {notice}
            </InlineAlert>
          ) : null}
          {retired ? null : (
            <ToolNotice adapter={agent.adapter} who={agent.name} className="home-note" />
          )}
          {!retired && waitsForKey ? (
            <p className="home-note text-xs text-[var(--text-secondary)]" role="status">
              <b className="font-semibold text-[var(--text)]">Waiting for an OpenRouter key.</b>{" "}
              {agent.name} starts no run until you add one.{" "}
              <Link to={OPENROUTER_SETTINGS_PATH} className="underline">
                Add your OpenRouter key in Settings
              </Link>
            </p>
          ) : null}
          {waitsForResume ? (
            <p className="home-note" role="status">
              {agent.name} is paused. Resume starts its introduction: it reads {memoryWords} and
              writes its instructions.{talks ? " What it says is in its chat." : ""}
            </p>
          ) : null}
          {actionError ? <InlineAlert className="mt-4">{actionError}</InlineAlert> : null}

          {/* A retired agent's holds are inert: nothing to say and nothing to act on. */}
          {!retired && holds.length > 0 ? (
            <ul className="slips" aria-label="Why this agent is not running">
              {holds.map((hold) => {
                const needsYou = hold.tone !== "info";
                const link =
                  hold.to && hold.toLabel ? (
                    <Link
                      to={hold.to}
                      className={needsYou ? (hold.key === firstNeedsYou ? "btn btn-main" : "btn") : "btn btn-plain"}
                    >
                      {hold.toLabel}
                    </Link>
                  ) : null;
                // A hold that lifts by itself is a note; only one that needs the owner is a slip,
                // and only the first of those has the Main button (DESIGN.md: one per screen).
                return needsYou ? (
                  <li key={hold.key} className="slip" data-hold-rule={hold.rule}>
                    <div className="slip-body">
                      <p className="slip-say">{hold.title}</p>
                      <p className="slip-meta">{hold.ends}</p>
                    </div>
                    {link ? <div className="slip-acts">{link}</div> : null}
                  </li>
                ) : (
                  <li key={hold.key} className="hold-note" data-hold-rule={hold.rule}>
                    <p className="home-note">
                      {hold.title} {hold.ends}
                    </p>
                    {link}
                  </li>
                );
              })}
            </ul>
          ) : null}

          <FileQuestions
            name={agent.name}
            questions={questions}
            main={retired || firstNeedsYou === undefined}
            onLook={(question) => {
              setNotice(null);
              setDeciding(question);
            }}
          />

          {/* Its work comes first: the owner opens an agent to see what it has and what it did. */}
          <section aria-labelledby="agent-tasks-title">
            <h2 className="label" id="agent-tasks-title">
              Its tasks
            </h2>
            {tasksQuery.isLoading ? (
              <p className="home-note">Loading its tasks.</p>
            ) : itsTasks.shown.length === 0 ? (
              <p className="home-note">{agent.name} has no tasks.</p>
            ) : (
              <ul className="task-list" aria-label="Its tasks">
                {itsTasks.shown.map((task) => (
                  <TaskRow key={task.id} task={task} facts={rowFacts} showAgent={false} />
                ))}
              </ul>
            )}
            {itsTasks.more ? (
              <p className="home-note">
                <Link to={`/tasks?show=all&agent=${agent.id}`} className="inline-link">
                  All its tasks
                </Link>
              </p>
            ) : null}
          </section>

          {hasRoutines(connection.server) && !deleted ? (
            <section aria-labelledby="agent-routines-title" data-testid="agent-routines">
              <h2 className="label" id="agent-routines-title">
                Routines
              </h2>
              {(() => {
                const mine = (routinesQuery.data ?? []).filter((r) => r.agent_id === agent.id);
                return mine.length === 0 ? (
                  <p className="home-note">
                    No routine gives {agent.name} work on a schedule.{" "}
                    {retired ? null : (
                      <button type="button" className="link-btn" onClick={() => setNewRoutine(true)}>
                        New routine
                      </button>
                    )}
                  </p>
                ) : (
                  <>
                    <ul className="task-list" aria-label={`${agent.name}'s routines`}>
                      {mine.map((routine) => (
                        <li key={routine.id}>
                          <Link to={`/routines/${routine.id}`} className="task-row">
                            <span className="task-main">
                              <span className="task-title">{routine.title}</span>
                              <span className="task-sub">
                                {scheduleWords(routine.schedule)} ({routine.time_zone}) · {nextWords(routine, Date.now())}
                              </span>
                            </span>
                            <span className="task-state">{routine.last_note ?? ""}</span>
                          </Link>
                        </li>
                      ))}
                    </ul>
                    {retired ? null : (
                      <p className="home-note">
                        <button type="button" className="link-btn" onClick={() => setNewRoutine(true)}>
                          New routine
                        </button>
                      </p>
                    )}
                  </>
                );
              })()}
            </section>
          ) : null}

          <section aria-labelledby="agent-runs-title">
            <h2 className="label" id="agent-runs-title">
              Recent runs
            </h2>
            {runsQuery.isLoading ? (
              <p className="home-note">Loading its runs.</p>
            ) : runRows.length === 0 ? (
              <p className="home-note">{agent.name} has not run yet.</p>
            ) : (
              <ul className="task-list agent-runs" aria-label="Recent runs">
                {runRows.map((run) => {
                  const task = run.task_id ? tasksById.get(run.task_id) : null;
                  const stateOf = runStateWords(run, now, seenMark);
                  const cost = formatCostE7(run.cost_e7) ?? (run.estimated_cost_e7 ? `${formatCostE7(run.estimated_cost_e7)} (estimate)` : null);
                  const title = runTitle(run, task);
                  // The computer stops a run that is running, not one that has not started.
                  const canStop = run.status === "running" && !retired;
                  return (
                    <li key={run.id} className={canStop ? "run-stop" : undefined}>
                      <Link to={`/runs/${run.id}`} className="task-row">
                        <span className="task-main">
                          <span className="task-title">{title}</span>
                          <span className="task-sub">
                            {[task ? `Task ${task.number}` : null, runDurationWords(run, now) || null]
                              .filter(Boolean)
                              .join(". ")}
                          </span>
                        </span>
                        <span className="task-state" data-tone={stateOf.tone === "plain" ? undefined : stateOf.tone}>
                          {stateOf.alert ? (
                            <AlertTriangle className="alert-icon" aria-hidden="true" />
                          ) : (
                            <span
                              className="dot"
                              data-tone={stateOf.tone === "plain" ? undefined : stateOf.tone}
                              aria-hidden="true"
                            />
                          )}
                          {stateOf.text}
                        </span>
                        {canStop ? null : (
                          <span className="task-cost" aria-hidden={cost ? undefined : true}>
                            {cost ?? ""}
                          </span>
                        )}
                      </Link>
                      {canStop ? (
                        <button
                          type="button"
                          className="btn btn-plain"
                          aria-label={askStop(run).label}
                          onClick={() => setStopping(run)}
                        >
                          Stop
                        </button>
                      ) : null}
                    </li>
                  );
                })}
              </ul>
            )}
            {runs.some((run) => !runRows.includes(run)) ? (
              <p className="home-note">
                <Link to={`/runs?agent=${agent.id}`} className="inline-link">
                  All its runs
                </Link>
              </p>
            ) : null}
          </section>

          {/* Its instructions and settings wait under one toggle; the page leads with its work.
              Whether it is open is remembered in this browser only. */}
          <details
            className="task-details agent-fold"
            open={settingsOpen}
            onToggle={(e) => {
              const open = e.currentTarget.open;
              setSettingsOpen(open);
              rememberSettingsOpen(open);
            }}
          >
            <summary>Instructions and settings</summary>
            <AgentLines
              agent={agent}
              agents={agents}
              manager={manager}
              readOnly={retired}
              canWorkOnItsOwn={hasIndependentAgents(connection.server)}
              canBlockTools={hasBlockTools(connection.server)}
              openRouter={
                hasOpenRouter(connection.server) ? { keySet: openRouterStatus.data?.key.set } : undefined
              }
              onUpdate={(patch) =>
                updateAgent.mutateAsync({ company_id: activeCompanyId, agent_id: agent.id, ...patch })
              }
              onReload={() => reloadAgent.mutateAsync({ company_id: activeCompanyId, agent_id: agent.id })}
              writtenBy={writtenByAgent}
              files={
                botFiles && !deleted
                  ? {
                      view: files,
                      failed: filesQuery.isError,
                      onRetry: () => void filesQuery.refetch(),
                      onSaveNotes: (content, shown) =>
                        saveNotes.mutateAsync({
                          company_id: activeCompanyId,
                          agent_id: agent.id,
                          content,
                          shown,
                        }),
                      onAccess: (company_read, expected_revision) =>
                        setAccess.mutateAsync({
                          company_id: activeCompanyId,
                          agent_id: agent.id,
                          company_read,
                          expected_revision,
                        }),
                      onLook: (question) => {
                        setNotice(null);
                        setDeciding(question);
                      },
                    }
                  : undefined
              }
              teams={teamsQuery.enabled ? teamsQuery.data : undefined}
              projects={canAttachProjects ? projects : undefined}
              canModelCatalog={hasModelCatalog(connection.server)}
              canAntigravity={hasAntigravity(connection.server)}
              modelCatalog={harnessModels.data?.find((c) => c.harness === agent.adapter)}
              onRefreshModels={
                hasModelCatalog(connection.server)
                  ? () => refreshHarnessModels.mutate(agent.adapter)
                  : undefined
              }
              refreshingModels={refreshHarnessModels.isPending}
              openRouterCatalog={openRouterModels.data}
              onRefreshOpenRouterModels={
                hasModelCatalog(connection.server)
                  ? () => refreshOpenRouterModels.mutate()
                  : undefined
              }
              refreshingOpenRouterModels={refreshOpenRouterModels.isPending}
              ownInstructions={
                hasOwnInstructions(connection.server)
                  ? { company: companySettings.data?.agents_edit_own_instructions }
                  : undefined
              }
              useAllConnectors={
                hasAllConnectors(connection.server) &&
                (!hasConnectorToolControls(connection.server) ||
                  companySettings.data?.granular_connector_access === true)
                  ? { company: companySettings.data?.agents_use_all_connectors }
                  : undefined
              }
              fullSubagentControl={
                hasSubagentControl(connection.server)
                  ? { company: companySettings.data?.agents_full_subagent_control }
                  : undefined
              }
              canWorkspaceMode={hasWorktrees(connection.server)}
              canManagedBrowser={hasManagedBrowser(connection.server)}
              noInstructions={
                introducing
                  ? `${agent.name} is reading ${memoryWords} and writing its instructions.`
                  : botFiles
                    ? `No instructions yet. ${agent.name} works from the task and from what is in memory.`
                    : `No instructions yet. ${agent.name} works from the task and from ${memoryWords} alone.`
              }
              budget={
                budget ? (
                  <>
                    {spend ?? ""}{" "}
                    <span className="line-quiet">
                      {budget.hard_stop ? "stops runs at the limit" : "warns at the limit"}
                    </span>
                  </>
                ) : agent.independent ? (
                  <>
                    None of its own yet, so only the company's budget caps it{" "}
                    <Link to="/budgets">Give it a budget</Link>
                  </>
                ) : (
                  <>
                    No budget of its own <Link to="/budgets">Open budgets</Link>
                  </>
                )
              }
            />
            {fallbackSupported && isHarnessAdapter(agent.adapter) ? (
              <div className="mt-4 space-y-2 border-t border-[var(--border)] pt-3" data-testid="agent-fallback-section">
                <div className="flex flex-wrap items-baseline justify-between gap-2">
                  <span className="text-xs font-medium text-[var(--text-secondary)]">
                    Fallback models
                  </span>
                  {!retired && !editingFallback ? (
                    <button
                      type="button"
                      className="btn btn-plain"
                      onClick={() => setEditingFallback(true)}
                    >
                      Edit
                    </button>
                  ) : null}
                </div>
                {editingFallback ? (
                  <FallbackChainEditor
                    chain={agent.fallback_chain ?? []}
                    mode={agent.fallback_mode ?? "inherit"}
                    harnesses={harnessesQuery.data ?? []}
                    primaryAdapter={agent.adapter}
                    budgets={budgetsQuery.data?.budgets}
                    agentId={agent.id}
                    teamId={agent.team_id}
                    saving={updateAgent.isPending}
                    onSave={async (nextChain, nextMode) => {
                      await updateAgent.mutateAsync({
                        company_id: activeCompanyId,
                        agent_id: agent.id,
                        fallback_chain: nextChain,
                        ...(nextMode ? { fallback_mode: nextMode } : {}),
                      });
                      setEditingFallback(false);
                    }}
                    onCancel={() => setEditingFallback(false)}
                  />
                ) : (
                  <>
                    <p className="text-sm text-[var(--text)]">
                      {summarizeAgentFallback(
                        agent,
                        companySettings.data?.default_fallback_chain ?? [],
                      )}
                    </p>
                    {(() => {
                      const effChain = effectiveFallbackChain(
                        agent,
                        companySettings.data?.default_fallback_chain ?? [],
                      );
                      const primaryModel =
                        typeof (agent.adapter_config as Record<string, unknown>)?.["model"] ===
                        "string"
                          ? ((agent.adapter_config as Record<string, unknown>)["model"] as string)
                          : null;
                      const cd = activeCooldownFor(
                        cooldownsQuery.data ?? [],
                        agent.adapter,
                        primaryModel,
                        now,
                      );
                      const fullWindow = (usageWindowsQuery.data ?? []).find(
                        (w) => w.adapter === agent.adapter && isWindowExhausted(w, now),
                      );
                      if ((!cd && !fullWindow) || effChain.length === 0) return null;
                      return (
                        <div className="flex flex-wrap items-center justify-between gap-2 rounded-md border border-[var(--border)] bg-[var(--surface-subtle)] px-2.5 py-2 text-xs text-[var(--text-secondary)]">
                          <span>
                            Using fallback: {fallbackTargetLabel(effChain[0]!)}.{" "}
                            {cd
                              ? `${ADAPTER_LABELS[agent.adapter] ?? agent.adapter} is on cooldown until ${clockTime(cd.until_at, now)}.`
                              : `${ADAPTER_LABELS[agent.adapter] ?? agent.adapter}'s usage window is full${fullWindow?.resets_at ? ` until ${clockTime(fullWindow.resets_at, now)}` : ""}.`}
                          </span>
                          {cd && !isRemote ? (
                            <button
                              type="button"
                              disabled={clearCooldown.isPending}
                              className="font-medium text-[var(--accent-text)] hover:underline"
                              onClick={() => {
                                setActionError(null);
                                void clearCooldown
                                  .mutateAsync({
                                    adapter: cd.adapter,
                                    ...(cd.model_key ? { model_key: cd.model_key } : {}),
                                  })
                                  .catch((err) => {
                                    setActionError(
                                      formatErrorMessage(err, "Could not clear cooldown."),
                                    );
                                  });
                              }}
                            >
                              Try primary now
                            </button>
                          ) : null}
                        </div>
                      );
                    })()}
                  </>
                )}
              </div>
            ) : null}
          </details>

          {!deleted && (agent.independent || hasOwnMemory) ? (
            <section aria-labelledby="agent-memory-title" data-testid="agent-memory">
              <h2 className="label" id="agent-memory-title">
                Memory
              </h2>
              <OwnMemory
                agentName={agent.name}
                independent={Boolean(agent.independent)}
                everyAgentHasOne={botFiles}
                readsCompany={files?.company_read}
                archived={archived}
                base={agentMemoryBase(agent.id)}
                pages={ownPagesQuery.data ?? null}
                waiting={archived ? 0 : (ownProposalsQuery.data?.length ?? 0)}
                loading={ownPagesQuery.isLoading}
              />
            </section>
          ) : null}

          <details className="task-details">
            <summary>Details</summary>
            <div className="agent-more">
              {directReports.length > 0 ? (
                <section>
                  <h2 className="label">Direct reports</h2>
                  <ul className="task-list">
                    {directReports.map((child) => (
                      <li key={child.id}>
                        <Link to={`/agents/${child.id}`} className="task-row">
                          <span className="task-main">
                            <span className="task-title">{child.name}</span>
                            <span className="task-sub">{child.title}</span>
                          </span>
                        </Link>
                      </li>
                    ))}
                  </ul>
                </section>
              ) : null}
              <AgentConnectorsCard agentId={agent.id} />
            </div>
          </details>
        </div>
      </div>

      {retired ? null : (
        <TaskDockComposer
          key={agent.id}
          companyId={activeCompanyId}
          inputId="agent-new-task"
          label={`Give ${agent.name} a task`}
          placeholder={`Give ${agent.name} a task`}
          draft={draft}
          onDraftChange={setDraft}
          fixedAssignee={{ agentId: agent.id, name: agent.name }}
          agents={agents}
          teams={teamsQuery.enabled ? teamsQuery.data : undefined}
          canAttachProjects={canAttachProjects}
          projects={projects}
          createdTask={createdTask}
          isPending={createTask.isPending}
          onCreateTask={(params) => createTask.mutateAsync(params)}
          onOpenDetails={({ title, projectId }) => {
            setTaskProjectId(projectId);
            setTaskTitle(title);
          }}
        />
      )}

      {deciding && files ? (
        <BotFileSheet
          key={`${agent.id}:${deciding.path}:${deciding.kind}`}
          companyId={activeCompanyId}
          agentName={agent.name}
          view={files}
          question={deciding}
          onClose={() => setDeciding(null)}
          onDecided={(message) => {
            setDeciding(null);
            setNotice(message);
          }}
        />
      ) : null}

      <ConfirmSheet
        open={asking === "archive"}
        title={archiveAsk.title}
        body={archiveAsk.body}
        action="Archive"
        calm
        onClose={() => setAsking(null)}
        onConfirm={async () => {
          await archiveAgent.mutateAsync({ company_id: activeCompanyId, agent_id: agent.id });
          setAsking(null);
          setNotice(null);
        }}
      />
      <ConfirmSheet
        open={asking === "delete"}
        title={deleteAsk.title}
        body={deleteAsk.body}
        action="Delete for good"
        calm
        onClose={() => setAsking(null)}
        onConfirm={async () => {
          await deleteAgent.mutateAsync({ company_id: activeCompanyId, agent_id: agent.id });
          setAsking(null);
          void navigate("/agents");
        }}
      />

      <ConfirmSheet
        open={stopAsk !== null}
        title={stopAsk?.title ?? ""}
        body={stopAsk?.body ?? ""}
        action={stopAsk?.action ?? "Stop the run"}
        calm
        onClose={() => setStopping(null)}
        onConfirm={async () => {
          if (!stopping) return;
          await cancelRun.mutateAsync({ company_id: activeCompanyId, run_id: stopping.id });
          setStopping(null);
        }}
      />

      {hasRoutines(connection.server) ? (
        <NewRoutineSheet
          open={newRoutine}
          onOpenChange={setNewRoutine}
          companyId={activeCompanyId}
          agents={agents}
          agentId={agent.id}
          onCreate={(params) => createRoutine.mutateAsync(params)}
          onCreated={(routine) => {
            setNewRoutine(false);
            void navigate(`/routines/${routine.id}`);
          }}
        />
      ) : null}

      {taskTitle !== null ? (
        <TaskCreateSheet
          title={`New task for ${agent.name}`}
          companyId={activeCompanyId}
          agents={agents}
          projects={projects}
          tasks={allTasks}
          defaultAssigneeId={agent.id}
          defaultTitle={taskTitle}
          defaultProjectId={taskProjectId}
          canAttachProjects={canAttachProjects}
          submitting={createTask.isPending}
          onSubmit={(params) => createTask.mutateAsync(params)}
          onCreated={(task) => {
            setDraft("");
            setTaskTitle(null);
            setTaskProjectId(undefined);
            setCreatedTask(task);
          }}
          onCancel={() => {
            setTaskTitle(null);
            setTaskProjectId(undefined);
          }}
        />
      ) : null}
    </div>
  );
}

/**
 * The Memory section of an agent with a memory of its own (`plan/14`; every agent from API level
 * 72, `plan/51` §6): how many pages, who reads them, and the way into the same screens as company
 * memory. What waits for review is the only part in amber.
 */
function OwnMemory({
  agentName,
  independent,
  everyAgentHasOne,
  readsCompany,
  archived,
  base,
  pages,
  waiting,
  loading,
}: {
  agentName: string;
  independent: boolean;
  /** API level 72: an agent in the team has its own memory too. */
  everyAgentHasOne: boolean;
  /** On its own, and the owner lets it read company memory. Undefined while not known. */
  readsCompany: boolean | undefined;
  /** Archived (`plan/12`): kept for the owner to read, and nothing writes to it. */
  archived: boolean;
  base: string;
  pages: { path: string }[] | null;
  waiting: number;
  loading: boolean;
}) {
  if (loading) return <p className="home-note">Loading its memory.</p>;
  const count = pages?.length ?? 0;
  const pageWords = count === 0 ? "no pages yet" : `${count} ${count === 1 ? "page" : "pages"}`;
  const words = () => {
    if (archived) {
      return `${agentName} is archived. Its memory is kept, with ${pageWords}, for you to read; nothing writes to it until you restore ${agentName}.`;
    }
    if (!everyAgentHasOne) {
      return independent
        ? `${agentName} has a memory of its own, with ${pageWords}. Through zerohead's memory tools, only ${agentName} reads it, and it does not read company memory.`
        : `${agentName} uses company memory again. Its own memory is kept, with ${pageWords}; nothing was copied.`;
    }
    const own = `${agentName} has a memory of its own, with ${pageWords}. Only ${agentName} reads it.`;
    if (!independent) return `${own} It uses company memory as well.`;
    if (readsCompany === undefined) return own;
    return readsCompany ? `${own} You let it read company memory as well.` : `${own} It does not read company memory.`;
  };
  return (
    <div className="prose-box">
      <p>{words()}</p>
      <p className="own-memory-links">
        <Link to={base} className="inline-link">
          Open its memory
        </Link>
        {waiting > 0 ? (
          <Link to={`${base}/proposals`} className="own-memory-waiting">
            {waiting} {waiting === 1 ? "page waits" : "pages wait"} for your review
          </Link>
        ) : null}
      </p>
      {everyAgentHasOne ? <p className="private-note">{PRIVATE_FILES_WARNING}</p> : null}
    </div>
  );
}
