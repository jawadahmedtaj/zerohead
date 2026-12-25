import { useQueryClient } from "@tanstack/react-query";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  ChevronRight,
  Compass,
  Contrast,
  MessagesSquare,
  NotebookPen,
  PauseCircle,
  Plus,
  Search,
} from "lucide-react";
import { Link, useLocation, useNavigate } from "react-router";
import { useBotChats, useBotSearch } from "../api/botChats";
import { queryKeys } from "../api/events";
import {
  useCompanies,
  useConnectors,
  useCreateTask,
  useMemoryPages,
  useLenses,
  useOperatorConfig,
  usePauseRoutine,
  useProjects,
  useRoutines,
  useTaskTeams,
} from "../api/hooks";
import { useApi } from "../api/provider";
import {
  hasAgentProjects,
  hasBotChats,
  hasNoteRecall,
  hasOperator,
  hasLenses,
  hasPersonalSkills,
  hasQuickCapture,
  hasRoutines,
  hasSkills,
  hasChatWriter,
} from "../api/serverInfo";
import type { Agent, CompanyId, MemorySearchHit, Task } from "../api/types";
import { chatPath } from "../lib/botChats/address";
import { formatErrorMessage } from "../lib/errors";
import { memoryPageHref } from "../lib/memory";
import {
  classifyOperatorIntent,
  fuzzyScore,
  isOperatorConfigured,
  OPERATOR_DISABLED_COPY,
} from "../lib/operator";
import { OPERATOR_SETTINGS_PATH, SETTINGS_SECTIONS } from "../lib/settings";
import { setTheme } from "../lib/theme";
import { useSwitchCompany } from "../lib/useSwitchCompany";
import { useSwitchView } from "../lib/useSwitchView";
import { viewOf } from "../lib/view";
import type { CommandBarOpenOptions } from "./CommandBarContext";
import { visibleMoreItems } from "./MoreMenu";
import { OperatorPanel } from "./operator/OperatorPanel";
import { useOperatorSession } from "./operator/useOperatorSession";
import { QuickCaptureSheet } from "./capture/QuickCaptureSheet";
import { CommandSheet } from "./CommandSheet";
import { TaskCreateSheet } from "./TaskCreateForm";

const RECALL_DEBOUNCE_MS = 180;
const MAX_RECALL_HITS = 6;
const MAX_MESSAGE_HITS = 6;

interface RecallState {
  gen: number;
  companyId: CompanyId | null;
  query: string;
  hits: MemorySearchHit[];
  failed: boolean;
}

const EMPTY_RECALL: RecallState = { gen: 0, companyId: null, query: "", hits: [], failed: false };

function isRecallPath(path: string): boolean {
  if (!path.startsWith("notes/") && !path.startsWith("people/")) return false;
  if (path.includes("\\") || /[\u0000-\u001f\u007f]/.test(path)) return false;
  const segments = path.split("/");
  if (segments.length < 2) return false;
  return segments.every((seg) => seg.length > 0 && seg !== "." && seg !== "..");
}

function isCurrentThemeLight(): boolean {
  const explicit = document.documentElement.dataset.theme;
  if (explicit === "light") return true;
  if (explicit === "dark") return false;
  return window.matchMedia?.("(prefers-color-scheme: light)")?.matches ?? false;
}

interface Destination {
  label: string;
  to: string;
  meta?: string;
}

interface QuickAction {
  id: "new_task" | "open_chat" | "switch_view" | "switch_theme" | "pause_all_routines";
  label: string;
  meta?: string;
  run: () => void;
}

export interface CommandBarOpenRequest extends CommandBarOpenOptions {
  seq: number;
  companyId: CompanyId | null;
}

interface WorkspaceBarProps {
  companyId: CompanyId | null;
  companyName: string | undefined;
  navigation: Destination[];
  agents: Agent[];
  tasks: Task[];
  agentsLoading?: boolean;
  agentsError?: boolean;
  tasksLoading?: boolean;
  tasksError?: boolean;
  openRequest?: CommandBarOpenRequest | null;
  onConsumeOpenRequest?: (seq: number) => void;
}

/**
 * Search the current computer's enabled screens and active company's work, run deterministic
 * quick actions, and (at API level 65+) ask or plan with the isolated read-only Operator.
 */
export function WorkspaceBar({
  companyId,
  companyName,
  navigation,
  agents,
  tasks,
  agentsLoading = false,
  agentsError = false,
  tasksLoading = false,
  tasksError = false,
  openRequest,
  onConsumeOpenRequest,
}: WorkspaceBarProps) {
  const queryClient = useQueryClient();
  const { client, connection } = useApi();
  const switchCompany = useSwitchCompany();
  const { pathname } = useLocation();
  const navigate = useNavigate();

  const [dialog, setDialog] = useState<"search" | "task" | "capture" | null>(null);
  const [drawerMode, setDrawerMode] = useState<"search" | "operator">("search");
  const [operatorInitialPrompt, setOperatorInitialPrompt] = useState<string | undefined>(
    undefined,
  );
  const [query, setQuery] = useState("");
  const [recallInputEpoch, setRecallInputEpoch] = useState(0);
  const [recallState, setRecallState] = useState<RecallState>(EMPTY_RECALL);
  const [commandStatus, setCommandStatus] = useState<string | null>(null);
  const [confirmPauseCompanyId, setConfirmPauseCompanyId] = useState<CompanyId | null>(null);
  const [pausingRoutines, setPausingRoutines] = useState(false);
  const [routinesStaleAfterDisconnect, setRoutinesStaleAfterDisconnect] = useState(false);

  const confirmPauseRoutines =
    Boolean(companyId) &&
    confirmPauseCompanyId === companyId &&
    connection.state === "connected";

  const recallSeq = useRef(0);
  const lastTrimmedQueryRef = useRef("");
  const resultsRef = useRef<HTMLDivElement | null>(null);
  const searchInputRef = useRef<HTMLInputElement | null>(null);
  const confirmPauseBoxRef = useRef<HTMLDivElement | null>(null);
  const cancelPauseBtnRef = useRef<HTMLButtonElement | null>(null);
  const lastOpenSeqRef = useRef(0);
  const connectedRef = useRef(connection.state === "connected");
  connectedRef.current = connection.state === "connected";
  const routinesRefetchInFlightRef = useRef(false);

  const server = connection.server;
  const canCapture = !!companyId && hasQuickCapture(server);
  const canRecall = !!companyId && connection.state === "connected" && hasNoteRecall(server);
  const operatorSupported = hasOperator(server);
  const searchOpen = dialog === "search";

  const companiesQuery = useCompanies();
  const viewsQuery = useLenses(searchOpen ? companyId : null);
  const routinesQuery = useRoutines(searchOpen && hasRoutines(server) ? companyId : null);
  const connectorsQuery = useConnectors(searchOpen ? companyId : null);
  const memoryPagesQuery = useMemoryPages(searchOpen ? companyId : null);
  // Bots and threads by name, and the messages in them, each asked for only while this is open.
  const chatsOn = Boolean(companyId) && hasBotChats(server);
  const inChats = viewOf(pathname) === "chats";
  const switchView = useSwitchView();
  const botsQuery = useBotChats(companyId, searchOpen && chatsOn);
  const operatorConfigQuery = useOperatorConfig(searchOpen && operatorSupported);
  const pauseRoutine = usePauseRoutine();
  const operatorSession = useOperatorSession(companyId);

  const operatorConfigured = isOperatorConfigured(operatorConfigQuery.data?.config);
  const operatorReady =
    operatorSupported && operatorConfigured && Boolean(companyId) && connection.state === "connected";

  const updateQuery = useCallback((nextValue: string) => {
    const nextTrimmed = nextValue.trim();
    setQuery(nextValue);
    if (nextTrimmed !== lastTrimmedQueryRef.current) {
      lastTrimmedQueryRef.current = nextTrimmed;
      recallSeq.current += 1;
      setRecallInputEpoch((epoch) => epoch + 1);
      setRecallState(EMPTY_RECALL);
    }
  }, []);

  const trimmedQuery = query.trim();
  const recallActive =
    searchOpen && drawerMode === "search" && canRecall && trimmedQuery.length >= 2;
  const recallSignature = recallActive
    ? `${companyId ?? ""}\0${trimmedQuery}\0${recallInputEpoch}`
    : "";

  const [recallTracker, setRecallTracker] = useState<{
    signature: string;
    client: typeof client;
    gen: number;
  }>({ signature: "", client, gen: 0 });
  let activeRecallGen = recallTracker.gen;
  if (recallTracker.signature !== recallSignature || recallTracker.client !== client) {
    activeRecallGen = recallTracker.gen + 1;
    setRecallTracker({ signature: recallSignature, client, gen: activeRecallGen });
  }

  // Not with every key: the words he paused at. A row below them belongs to these words only.
  const messagesActive =
    searchOpen && drawerMode === "search" && chatsOn && connection.state === "connected" && trimmedQuery.length >= 2;
  const [messageWords, setMessageWords] = useState("");
  useEffect(() => {
    if (!messagesActive) return setMessageWords("");
    const timer = setTimeout(() => setMessageWords(trimmedQuery), RECALL_DEBOUNCE_MS);
    return () => clearTimeout(timer);
  }, [messagesActive, trimmedQuery]);
  const messagesQuery = useBotSearch(messagesActive ? companyId : null, messageWords);
  const messagesPending = messagesActive && (messageWords !== trimmedQuery || messagesQuery.isFetching);
  const messagesFailed = messagesActive && !messagesPending && messagesQuery.isError;
  const messageHits = useMemo(
    () =>
      messagesActive && messageWords === trimmedQuery
        ? (messagesQuery.data?.pages[0]?.hits ?? []).slice(0, MAX_MESSAGE_HITS)
        : [],
    [messageWords, messagesActive, messagesQuery.data, trimmedQuery],
  );

  const recallSettledForActive =
    recallActive &&
    recallState.gen === activeRecallGen &&
    recallState.companyId === companyId &&
    recallState.query === trimmedQuery;
  const recallPending = recallActive && !recallSettledForActive;
  const recallFailed = recallSettledForActive && recallState.failed;
  const visibleRecallHits = recallSettledForActive ? recallState.hits : [];

  const destinations = [
    ...(companyId ? navigation : []),
    ...(chatsOn ? [{ to: "/chats", label: "Chats" }] : []),
    ...(hasChatWriter(server) ? [{ to: "/chat", label: "Chat" }] : []),
    ...(hasPersonalSkills(server) ? [{ to: "/skills", label: "Skills" }] : []),
    ...visibleMoreItems(server, !!companyId),
    ...(companyId ? [{ to: "/runs", label: "Runs" }] : []),
  ];
  const current = destinations.find(
    ({ to }) =>
      pathname === to ||
      pathname.startsWith(to + "/") ||
      (to === "/budgets" && pathname === "/usage"),
  );

  // These sheets can open from a keyboard shortcut as well as a button.
  const opener = useRef<HTMLElement | null>(null);
  const open = useCallback(
    (
      mode: "search" | "task" | "capture",
      options?: { drawer?: "search" | "operator"; initialPrompt?: string },
    ) => {
      const active = document.activeElement;
      opener.current = active instanceof HTMLElement ? active : null;
      updateQuery("");
      setRecallState(EMPTY_RECALL);
      setCommandStatus(null);
      setConfirmPauseCompanyId(null);
      if (mode === "search") {
        setDrawerMode(options?.drawer === "operator" && operatorSupported ? "operator" : "search");
        setOperatorInitialPrompt(options?.initialPrompt);
      }
      setDialog(mode);
    },
    [operatorSupported, updateQuery],
  );

  const close = useCallback(
    (navigating = false) => {
      if (navigating) opener.current = null;
      recallSeq.current += 1;
      setRecallState(EMPTY_RECALL);
      setCommandStatus(null);
      setConfirmPauseCompanyId(null);
      setOperatorInitialPrompt(undefined);
      if (operatorSession.isStreaming) {
        operatorSession.reset();
      }
      setDialog(null);
    },
    [operatorSession],
  );

  // Clear company-scoped confirmation whenever the active company changes.
  useEffect(() => {
    setConfirmPauseCompanyId(null);
    setCommandStatus(null);
  }, [companyId]);

  // Require fresh online routines data after any disconnect; close open Pause confirmation offline.
  const refetchRoutines = routinesQuery.refetch;
  useEffect(() => {
    if (connection.state !== "connected") {
      setConfirmPauseCompanyId(null);
      setRoutinesStaleAfterDisconnect(true);
      routinesRefetchInFlightRef.current = false;
      return;
    }
    if (
      routinesStaleAfterDisconnect &&
      searchOpen &&
      companyId &&
      hasRoutines(server) &&
      !routinesRefetchInFlightRef.current
    ) {
      routinesRefetchInFlightRef.current = true;
      void refetchRoutines().then((res) => {
        routinesRefetchInFlightRef.current = false;
        if (!res.isError && connectedRef.current) {
          setRoutinesStaleAfterDisconnect(false);
        }
      });
    }
  }, [connection.state, routinesStaleAfterDisconnect, searchOpen, companyId, server, refetchRoutines]);

  // Handle external open requests (e.g. Home quick-task dock's "Ask / Plan" toggle).
  // Bound to the originating company and consumed immediately so remounts never replay stale drafts.
  useEffect(() => {
    if (!openRequest || openRequest.seq === lastOpenSeqRef.current) return;
    lastOpenSeqRef.current = openRequest.seq;
    onConsumeOpenRequest?.(openRequest.seq);
    if (openRequest.companyId !== companyId) return;
    open("search", {
      drawer: openRequest.mode === "operator" ? "operator" : "search",
      initialPrompt: openRequest.initialPrompt,
    });
  }, [openRequest, companyId, onConsumeOpenRequest, open]);

  useEffect(() => {
    if (dialog === null) {
      opener.current?.focus({ preventScroll: true });
      opener.current = null;
    }
  }, [dialog]);

  // Bring the Pause all routines confirmation into view and focus Cancel first (DESIGN.md safety).
  useEffect(() => {
    if (confirmPauseRoutines) {
      confirmPauseBoxRef.current?.scrollIntoView?.({ block: "nearest", behavior: "auto" });
      cancelPauseBtnRef.current?.focus();
    }
  }, [confirmPauseRoutines]);

  useEffect(() => {
    if (!recallActive || !companyId) {
      recallSeq.current += 1;
      setRecallState(EMPTY_RECALL);
      return;
    }
    let cancelled = false;
    const targetGen = activeRecallGen;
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
        let anyFailed = false;
        for (const outcome of outcomes) {
          if (outcome.status !== "fulfilled") {
            anyFailed = true;
            continue;
          }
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
        setRecallState({
          gen: targetGen,
          companyId: targetCompanyId,
          query: targetQuery,
          hits: merged,
          failed: anyFailed,
        });
      });
    }, RECALL_DEBOUNCE_MS);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [recallActive, activeRecallGen, companyId, trimmedQuery, client]);

  useEffect(() => {
    function shortcut(event: KeyboardEvent) {
      const modifier = event.ctrlKey || event.metaKey;
      const search = modifier && event.key.toLowerCase() === "k";
      const capture =
        canCapture &&
        !event.altKey &&
        !event.shiftKey &&
        (modifier ? event.key === "." : event.key.toLowerCase() === "c");
      if ((!search && !capture) || event.defaultPrevented || event.repeat || event.isComposing) {
        return;
      }
      if (document.querySelector('[role="dialog"], [role="alertdialog"], [role="menu"]')) return;
      if (
        capture &&
        document.querySelector('[role="listbox"], [role="combobox"]:not([aria-expanded="false"])')
      ) {
        return;
      }
      if (capture && !modifier) {
        const active = document.activeElement;
        if (
          active?.closest("input, textarea, select, [contenteditable]") ||
          (active instanceof HTMLElement && active.isContentEditable)
        ) {
          return;
        }
      }
      event.preventDefault();
      open(search ? "search" : "capture");
    }
    window.addEventListener("keydown", shortcut);
    return () => window.removeEventListener("keydown", shortcut);
  }, [canCapture, open]);

  const routinesOnlineReady =
    connection.state === "connected" &&
    routinesQuery.isSuccess &&
    !routinesQuery.isFetching &&
    !routinesStaleAfterDisconnect;

  const activeRoutines = useMemo(
    () => (routinesOnlineReady ? (routinesQuery.data ?? []).filter((r) => !r.paused) : []),
    [routinesOnlineReady, routinesQuery.data],
  );

  const quickActions = useMemo<QuickAction[]>(() => {
    const actions: QuickAction[] = [];
    if (companyId) {
      actions.push({
        id: "new_task",
        label: "New task",
        meta: "Action",
        run: () => {
          setConfirmPauseCompanyId(null);
          setCommandStatus(null);
          setDialog("task");
        },
      });
    }
    const legacyChat = hasChatWriter(server);
    if (legacyChat || chatsOn) {
      actions.push({
        id: "open_chat",
        label: legacyChat ? "Open Chat" : "Open Chats",
        meta: "Action",
        run: () => {
          close(true);
          void navigate(legacyChat ? "/chat" : "/chats");
        },
      });
    }
    if (chatsOn) {
      actions.push({
        id: "switch_view",
        label: inChats ? "Switch to Workspace" : "Switch to Chats",
        meta: "Action",
        run: () => {
          close(true);
          switchView(inChats ? "workspace" : "chats");
        },
      });
    }
    actions.push({
      id: "switch_theme",
      label: "Switch theme",
      meta: "Action",
      run: () => {
        const next = isCurrentThemeLight() ? "dark" : "light";
        setTheme(next);
        setCommandStatus(`Switched to ${next} theme.`);
      },
    });
    if (companyId && hasRoutines(server)) {
      const offline = connection.state !== "connected";
      actions.push({
        id: "pause_all_routines",
        label: "Pause all routines",
        meta: offline
          ? "Offline"
          : routinesQuery.isError
            ? "Error"
            : !routinesOnlineReady
              ? "Loading"
              : activeRoutines.length > 0
                ? `${activeRoutines.length} active`
                : "Action",
        run: () => {
          setCommandStatus(null);
          if (connection.state !== "connected") {
            setConfirmPauseCompanyId(null);
            setCommandStatus("Offline. Reconnect to load current routines before pausing.");
            return;
          }
          if (routinesQuery.isError) {
            setCommandStatus(
              formatErrorMessage(routinesQuery.error, "Could not load routines."),
            );
            return;
          }
          if (!routinesOnlineReady) {
            if (!routinesQuery.isFetching && !routinesRefetchInFlightRef.current) {
              routinesRefetchInFlightRef.current = true;
              void routinesQuery.refetch().then((res) => {
                routinesRefetchInFlightRef.current = false;
                if (!res.isError && connectedRef.current) {
                  setRoutinesStaleAfterDisconnect(false);
                }
              });
            }
            setCommandStatus("Loading current routines… try again in a moment.");
            return;
          }
          if (activeRoutines.length === 0) {
            setCommandStatus("All routines are already paused.");
            return;
          }
          setConfirmPauseCompanyId(companyId);
        },
      });
    }
    return actions;
  }, [
    companyId,
    server,
    connection.state,
    routinesOnlineReady,
    activeRoutines.length,
    routinesQuery,
    close,
    navigate,
    chatsOn,
    inChats,
    switchView,
  ]);

  async function executePauseAllRoutines() {
    if (!companyId || confirmPauseCompanyId !== companyId || pausingRoutines) return;
    const targetCompanyId = companyId;
    if (!connectedRef.current || connection.state !== "connected") {
      setConfirmPauseCompanyId(null);
      setCommandStatus("Offline. Reconnect to load current routines before pausing.");
      return;
    }
    if (routinesQuery.isError) {
      setConfirmPauseCompanyId(null);
      setCommandStatus(formatErrorMessage(routinesQuery.error, "Could not load routines."));
      return;
    }
    if (!routinesOnlineReady) {
      setConfirmPauseCompanyId(null);
      setCommandStatus("Loading current routines… try again in a moment.");
      return;
    }
    if (activeRoutines.length === 0) {
      setConfirmPauseCompanyId(null);
      setCommandStatus("All routines are already paused.");
      return;
    }
    setPausingRoutines(true);
    setCommandStatus(null);
    let paused = 0;
    let firstError: string | null = null;
    for (const routine of activeRoutines) {
      if (!connectedRef.current) {
        firstError = "Connection lost before pausing all routines.";
        break;
      }
      try {
        await pauseRoutine.mutateAsync({ company_id: targetCompanyId, routine_id: routine.id });
        paused += 1;
      } catch (err) {
        if (!firstError) {
          firstError = formatErrorMessage(err, `Could not pause ${routine.title}.`);
        }
      }
    }
    setPausingRoutines(false);
    setConfirmPauseCompanyId(null);
    if (firstError) {
      setCommandStatus(
        paused > 0
          ? `Paused ${paused} ${paused === 1 ? "routine" : "routines"}. ${firstError}`
          : firstError,
      );
    } else {
      setCommandStatus(`Paused ${paused} ${paused === 1 ? "routine" : "routines"}.`);
    }
    searchInputRef.current?.focus({ preventScroll: true });
  }

  const matchedLocal = useMemo(() => {
    const term = trimmedQuery;
    const rank = <T,>(items: T[], getLabel: (item: T) => string): T[] => {
      if (!term) return items;
      return items
        .map((item, idx) => ({ item, score: fuzzyScore(getLabel(item), term), idx }))
        .filter((entry) => entry.score > 0)
        .sort((a, b) => b.score - a.score || a.idx - b.idx)
        .map((entry) => entry.item);
    };

    const pages: Destination[] = [
      ...destinations,
      ...SETTINGS_SECTIONS.filter((s) => companyId || s.scope !== "company").map((s) => ({
        to: s.path,
        label: "Settings / " + s.label,
      })),
      ...(companyId
        ? [
            ...(hasSkills(server) && !hasPersonalSkills(server)
              ? [{ to: "/memory/skills", label: "Skills" }]
              : []),
            { to: "/memory/changes", label: "Memory changes" },
            { to: "/memory/proposals", label: "Memory proposals" },
            { to: "/budgets/costs", label: "Costs" },
            { to: "/usage", label: "Usage" },
          ]
        : []),
    ];

    const matchedActions = rank(quickActions, (a) => a.label);
    const matchedCompanies = rank(companiesQuery.data ?? [], (c) => c.name);
    const matchedScreens = rank(pages, (p) => p.label);
    const matchedAgents = companyId
      ? rank(
          agents.map((a) => ({ to: "/agents/" + a.id, label: a.name })),
          (a) => a.label,
        )
      : [];
    const chats: Destination[] = (botsQuery.data?.bots ?? []).flatMap((bot) => [
      { to: chatPath({ agentId: bot.agent_id }), label: bot.name, meta: "Chat" },
      // Threads only once something is typed: a company can have very many.
      ...(term
        ? bot.threads
            .filter((thread) => thread.state !== "not_sent" || thread.title_source === "owner")
            .map((thread) => ({
              to: chatPath({ agentId: bot.agent_id, taskId: thread.task_id }),
              label: thread.title,
              meta: `Thread with ${bot.name}`,
            }))
        : []),
    ]);
    const matchedChats = rank(chats, (c) => c.label);
    const matchedTasks = companyId
      ? rank(
          tasks
            .filter((t) => t.kind !== "chat")
            .map((t) => ({
              to: "/tasks/" + t.id,
              label: "#" + t.number + " " + t.title,
              rawTitle: t.title,
            })),
          (t) => `${t.label} ${t.rawTitle}`,
        )
      : [];
    const views = rank((viewsQuery.data ?? []).map((v) => ({
      to: "/views/" + v.id, label: v.title.trim(),
    })), (v) => v.label);
    const matchedRoutines =
      companyId && hasRoutines(server)
        ? rank(
            (routinesQuery.data ?? []).map((r) => ({
              to: "/routines/" + r.id,
              label: r.title,
              meta: r.paused ? "Paused" : undefined,
            })),
            (r) => r.label,
          )
        : [];
    const matchedConnectors = companyId
      ? rank(
          (connectorsQuery.data ?? []).map((c) => ({
            to: "/connectors/" + c.id,
            label: c.name,
            meta: c.enabled ? undefined : "Off",
          })),
          (c) => c.label,
        )
      : [];
    const recallPaths = new Set(visibleRecallHits.map((h) => h.path));
    const matchedMemory = companyId
      ? rank(
          (memoryPagesQuery.data ?? [])
            .filter((p) => !recallPaths.has(p.path))
            .map((p) => ({
              to: memoryPageHref(p.path),
              label: p.title || p.path,
              meta: p.path,
            })),
          (p) => `${p.label} ${p.meta ?? ""}`,
        )
      : [];

    const total =
      matchedChats.length +
      messageHits.length +
      views.length +
      matchedActions.length +
      matchedCompanies.length +
      matchedScreens.length +
      matchedAgents.length +
      matchedTasks.length +
      matchedRoutines.length +
      matchedConnectors.length +
      matchedMemory.length +
      visibleRecallHits.length;

    return {
      views,
      actions: matchedActions,
      companies: matchedCompanies,
      screens: matchedScreens,
      agents: matchedAgents,
      chats: matchedChats,
      tasks: matchedTasks,
      routines: matchedRoutines,
      connectors: matchedConnectors,
      memory: matchedMemory,
      total,
    };
  }, [
    trimmedQuery,
    destinations,
    companyId,
    server,
    quickActions,
    companiesQuery.data,
    agents,
    tasks,
    viewsQuery.data,
    routinesQuery.data,
    connectorsQuery.data,
    memoryPagesQuery.data,
    botsQuery.data,
    messageHits,
    visibleRecallHits,
  ]);

  const exactLocalMatch = useMemo<
    | { kind: "action"; action: QuickAction }
    | { kind: "route"; to: string }
    | { kind: "company"; id: CompanyId }
    | null
  >(() => {
    if (!trimmedQuery) return null;
    const lower = trimmedQuery.toLowerCase();

    // 1. Deterministic quick commands always win (never incur inference).
    const exactAction = quickActions.find((a) => a.label.toLowerCase() === lower);
    if (exactAction) return { kind: "action", action: exactAction };

    // 2. Exact local targets (screens, agents, raw or numbered task titles, routines,
    //    connectors, memory pages, notes/people recall hits, and companies) always stay local.
    const exactRoute =
      matchedLocal.views.find((v) => v.label.toLowerCase() === lower)?.to ??
      matchedLocal.screens.find((s) => s.label.toLowerCase() === lower)?.to ??
      // A bot is an agent too: the name leads to the one that belongs to this view.
      (inChats ? matchedLocal.chats : matchedLocal.agents).find((a) => a.label.toLowerCase() === lower)?.to ??
      matchedLocal.chats.find((c) => c.label.toLowerCase() === lower)?.to ??
      matchedLocal.agents.find((a) => a.label.toLowerCase() === lower)?.to ??
      matchedLocal.tasks.find(
        (t) => t.label.toLowerCase() === lower || t.rawTitle.toLowerCase() === lower,
      )?.to ??
      matchedLocal.routines.find((r) => r.label.toLowerCase() === lower)?.to ??
      matchedLocal.connectors.find((c) => c.label.toLowerCase() === lower)?.to ??
      matchedLocal.memory.find(
        (m) => m.label.toLowerCase() === lower || (m.meta ?? "").toLowerCase() === lower,
      )?.to ??
      (() => {
        const hit = visibleRecallHits.find(
          (h) => h.title.toLowerCase() === lower || h.path.toLowerCase() === lower,
        );
        return hit ? memoryPageHref(hit.path) : undefined;
      })();
    if (exactRoute) return { kind: "route", to: exactRoute };

    const exactCompany = matchedLocal.companies.find((c) => c.name.toLowerCase() === lower);
    if (exactCompany) return { kind: "company", id: exactCompany.id };

    return null;
  }, [trimmedQuery, quickActions, matchedLocal, visibleRecallHits, inChats]);

  const isSourceLoading = (
    q: { isPending: boolean; isError: boolean; fetchStatus: "fetching" | "paused" | "idle" },
    key: readonly unknown[],
  ) =>
    q.isPending ||
    q.fetchStatus !== "idle" ||
    (!q.isError && Boolean(queryClient.getQueryState(key)?.isInvalidated));

  const localSourcesLoading =
    searchOpen &&
    drawerMode === "search" &&
    connection.state === "connected" &&
    (isSourceLoading(companiesQuery, queryKeys.companies()) ||
      (Boolean(companyId) &&
        (agentsLoading ||
          tasksLoading ||
          (hasLenses(server) && isSourceLoading(viewsQuery, ["lenses", companyId])) ||
          (hasRoutines(server) && isSourceLoading(routinesQuery, queryKeys.routines(companyId!))) ||
          (chatsOn && isSourceLoading(botsQuery, queryKeys.botChats(companyId!))) ||
          isSourceLoading(connectorsQuery, queryKeys.connectors(companyId!)) ||
          isSourceLoading(memoryPagesQuery, queryKeys.memoryPages(companyId!)))));

  const localSourcesFailed =
    searchOpen &&
    drawerMode === "search" &&
    connection.state === "connected" &&
    !localSourcesLoading &&
    (companiesQuery.isError ||
      (Boolean(companyId) &&
        (agentsError ||
          tasksError ||
          (hasLenses(server) && viewsQuery.isError) ||
          (hasRoutines(server) && routinesQuery.isError) ||
          (chatsOn && botsQuery.isError) ||
          connectorsQuery.isError ||
          memoryPagesQuery.isError)));

  const operatorEnterIntent = useMemo(
    () => classifyOperatorIntent(trimmedQuery),
    [trimmedQuery],
  );

  // Single source of truth for both Enter dispatch and the visible "Enter" affordance.
  // Both questions and natural-language instructions require every searchable local source
  // (including background refetches after company switches and debounced notes/people recall)
  // to be fresh and healthy with zero matches before Enter submits to Operator.
  // Never queues deferred automatic inference after results arrive.
  const localLookupReady =
    !recallPending && !recallFailed && !messagesPending && !messagesFailed && !localSourcesLoading && !localSourcesFailed;
  const enterWillAskOperator =
    operatorReady &&
    trimmedQuery.length > 0 &&
    exactLocalMatch === null &&
    matchedLocal.total === 0 &&
    localLookupReady &&
    operatorEnterIntent !== null;

  function openOperatorWithPrompt(promptText: string) {
    if (!operatorSupported) return;
    setConfirmPauseCompanyId(null);
    setCommandStatus(null);
    setDrawerMode("operator");
    const trimmed = promptText.trim();
    if (trimmed && operatorReady && operatorSession.canAskMore) {
      updateQuery("");
      setOperatorInitialPrompt(undefined);
      void operatorSession.ask(trimmed);
    } else if (trimmed) {
      setOperatorInitialPrompt(trimmed);
    }
  }

  function onSearchKeyDown(event: React.KeyboardEvent<HTMLDivElement>) {
    if (confirmPauseRoutines) return;
    if (event.nativeEvent.isComposing || event.keyCode === 229 || event.repeat) return;
    const container = resultsRef.current;
    if (!container) return;

    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      const items = Array.from(
        container.querySelectorAll<HTMLElement>('[data-command-item="true"]'),
      );
      if (!items.length) return;
      const active = document.activeElement;
      const idx = items.findIndex((el) => el === active);
      event.preventDefault();
      if (event.key === "ArrowDown") {
        const next = idx < 0 ? 0 : (idx + 1) % items.length;
        items[next]?.focus();
      } else if (idx <= 0) {
        searchInputRef.current?.focus();
      } else {
        items[idx - 1]?.focus();
      }
      return;
    }

    if (event.key === "Enter" && document.activeElement === searchInputRef.current) {
      if (!trimmedQuery) return;
      if (exactLocalMatch) {
        event.preventDefault();
        if (exactLocalMatch.kind === "action") {
          exactLocalMatch.action.run();
        } else if (exactLocalMatch.kind === "route") {
          close(true);
          void navigate(exactLocalMatch.to);
        } else {
          switchCompany(exactLocalMatch.id, { onBeforeConfirm: () => close(true) });
        }
        return;
      }

      if (enterWillAskOperator) {
        event.preventDefault();
        openOperatorWithPrompt(trimmedQuery);
      }
    }
  }

  function renderLocalResults() {
    const linkSections: Array<[string, Destination[]]> = [
      ["Screens", matchedLocal.screens],
      ["Views", matchedLocal.views],
      ...(inChats
        ? ([["Chats", matchedLocal.chats], ["Agents", matchedLocal.agents]] satisfies Array<[string, Destination[]]>)
        : ([["Agents", matchedLocal.agents], ["Chats", matchedLocal.chats]] satisfies Array<[string, Destination[]]>)),
      ["Tasks", matchedLocal.tasks],
      ["Routines", matchedLocal.routines],
      ["Connectors", matchedLocal.connectors],
      ["Memory", matchedLocal.memory],
    ];

    const showCompanies =
      matchedLocal.companies.length > 1 || (trimmedQuery.length > 0 && matchedLocal.companies.length > 0);

    const hasAnyLocal =
      matchedLocal.actions.length > 0 ||
      showCompanies ||
      linkSections.some(([, list]) => list.length > 0) ||
      messageHits.length > 0 ||
      visibleRecallHits.length > 0;

    return (
      <>
        {commandStatus ? (
          <p className="workspace-command-status" role="status" data-testid="workspace-command-status">
            {commandStatus}
          </p>
        ) : null}

        {confirmPauseRoutines ? (
          <div
            ref={confirmPauseBoxRef}
            className="workspace-confirm-box"
            role="group"
            aria-label="Confirm pause all routines"
            data-testid="pause-routines-confirm"
          >
            <p className="workspace-confirm-title">
              Pause {activeRoutines.length}{" "}
              {activeRoutines.length === 1 ? "active routine" : "active routines"}?
            </p>
            <p className="workspace-confirm-body">
              Scheduled runs will pause immediately until you resume them.
            </p>
            <div className="workspace-confirm-actions">
              <button
                ref={cancelPauseBtnRef}
                type="button"
                className="btn btn-plain"
                disabled={pausingRoutines}
                onClick={() => {
                  setConfirmPauseCompanyId(null);
                  searchInputRef.current?.focus({ preventScroll: true });
                }}
              >
                Cancel
              </button>
              <button
                type="button"
                className="btn"
                disabled={pausingRoutines}
                onClick={() => void executePauseAllRoutines()}
              >
                {pausingRoutines
                  ? "Pausing…"
                  : `Pause ${activeRoutines.length} ${activeRoutines.length === 1 ? "routine" : "routines"}`}
              </button>
            </div>
          </div>
        ) : null}

        {!hasAnyLocal ? (
          <p role="status" data-testid="workspace-local-empty">
            {localSourcesLoading
              ? "Searching workspace…"
              : recallPending
                ? "Searching notes and people…"
                : messagesPending
                ? "Searching messages…"
                : localSourcesFailed || recallFailed || messagesFailed
                  ? operatorReady
                    ? "Some workspace results could not be refreshed. Use Ask / Plan or select Ask Operator below."
                    : "No local matches. Some workspace results could not be refreshed."
                  : enterWillAskOperator
                    ? "No local matches. Press Enter to ask Operator."
                    : operatorReady
                      ? "No local matches. Use Ask / Plan or select Ask Operator below."
                      : "No matches found."}
          </p>
        ) : (
          <>
            {linkSections.map(([title, items]) => {
              if (items.length === 0) return null;
              return (
                <section key={title}>
                  <h3>{title}</h3>
                  {items.map(({ label, to, meta }) => (
                    <Link
                      key={to}
                      to={to}
                      data-command-item="true"
                      onClick={() => close(true)}
                    >
                      <span className="workspace-hit-label">
                        <span>{label}</span>
                        {meta ? <span className="workspace-item-meta">{meta}</span> : null}
                      </span>
                      <ChevronRight className="icon" aria-hidden="true" />
                    </Link>
                  ))}
                </section>
              );
            })}

            {showCompanies ? (
              <section key="Companies" aria-label="Companies">
                <h3>Companies</h3>
                {matchedLocal.companies.map((company) => (
                  <button
                    key={company.id}
                    type="button"
                    data-command-item="true"
                    onClick={() => {
                      switchCompany(company.id, { onBeforeConfirm: () => close(true) });
                    }}
                  >
                    <span className="workspace-hit-label">
                      <span>{company.name}</span>
                      {company.id === companyId ? (
                        <span className="workspace-item-meta">Current</span>
                      ) : null}
                    </span>
                    <ChevronRight className="icon" aria-hidden="true" />
                  </button>
                ))}
              </section>
            ) : null}

            {messageHits.length > 0 ? (
              <section key="Messages" aria-label="Messages">
                <h3>Messages</h3>
                {messageHits.map((hit) => (
                  <Link
                    key={`${hit.task_id}-${hit.seq}`}
                    to={chatPath({
                      agentId: hit.agent_id,
                      ...(hit.thread === undefined ? {} : { taskId: hit.task_id }),
                      at: hit.seq,
                    })}
                    data-command-item="true"
                    onClick={() => close(true)}
                  >
                    <span className="workspace-hit-label workspace-message">
                      <span dir="auto">{hit.kind === "owner" ? "You: " : ""}{hit.text}</span>
                      <span className="workspace-item-meta">
                        {hit.thread === undefined ? hit.bot : `${hit.thread}, thread with ${hit.bot}`}
                        {hit.archived ? " · Archived" : ""}
                      </span>
                    </span>
                    <ChevronRight className="icon" aria-hidden="true" />
                  </Link>
                ))}
              </section>
            ) : null}

            {visibleRecallHits.length > 0 ? (
              <section key="Notes & People" aria-label="Notes & People">
                <h3>Notes &amp; People</h3>
                {visibleRecallHits.map((hit) => (
                  <Link
                    key={hit.path}
                    to={memoryPageHref(hit.path)}
                    data-command-item="true"
                    onClick={() => close(true)}
                  >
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
            ) : null}

            {matchedLocal.actions.length > 0 ? (
              <section key="Quick actions" aria-label="Quick actions">
                <h3>Quick actions</h3>
                {matchedLocal.actions.map((action) => (
                  <button
                    key={action.id}
                    type="button"
                    data-command-item="true"
                    onClick={action.run}
                  >
                    <span className="workspace-hit-label">
                      {action.id === "new_task" ? (
                        <Plus className="icon" aria-hidden="true" />
                      ) : action.id === "open_chat" || action.id === "switch_view" ? (
                        <MessagesSquare className="icon" aria-hidden="true" />
                      ) : action.id === "switch_theme" ? (
                        <Contrast className="icon" aria-hidden="true" />
                      ) : (
                        <PauseCircle className="icon" aria-hidden="true" />
                      )}
                      <span>{action.label}</span>
                      {action.meta ? (
                        <span className="workspace-item-meta">{action.meta}</span>
                      ) : null}
                    </span>
                    <ChevronRight className="icon" aria-hidden="true" />
                  </button>
                ))}
              </section>
            ) : null}
          </>
        )}

        {operatorReady && trimmedQuery.length > 0 ? (
          <section key="Operator" aria-label="Operator">
            <h3>Operator</h3>
            <button
              type="button"
              data-command-item="true"
              data-testid="ask-operator-action"
              data-enter-default={enterWillAskOperator ? "true" : undefined}
              className={enterWillAskOperator ? "workspace-enter-default" : undefined}
              onClick={() => openOperatorWithPrompt(trimmedQuery)}
            >
              <span className="workspace-hit-label">
                <Compass className="icon" aria-hidden="true" />
                <span>Ask Operator: {trimmedQuery}</span>
                {enterWillAskOperator ? (
                  <kbd className="workspace-enter-hint" data-testid="operator-enter-hint">
                    Enter
                  </kbd>
                ) : null}
              </span>
              <ChevronRight className="icon" aria-hidden="true" />
            </button>
          </section>
        ) : null}

        {operatorSupported && !operatorConfigQuery.isLoading && !operatorConfigured ? (
          <div className="workspace-operator-footer" data-testid="workspace-operator-disabled">
            <Link to={OPERATOR_SETTINGS_PATH} onClick={() => close(true)}>
              {OPERATOR_DISABLED_COPY}
            </Link>
          </div>
        ) : null}
      </>
    );
  }

  const searchPlaceholder = operatorReady
    ? "Jump anywhere, run a command, or ask a question"
    : canRecall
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
        <button
          type="button"
          className="btn btn-plain"
          aria-label="Capture"
          aria-keyshortcuts="Control+. Meta+. c"
          onClick={() => open("capture")}
        >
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
        <CommandSheet
          open
          size={drawerMode === "operator" ? "lg" : "md"}
          title={drawerMode === "operator" ? "Ask or plan" : "Search workspace"}
          onEscapeKeyDown={(event) => {
            if (confirmPauseRoutines) {
              event.preventDefault();
              setConfirmPauseCompanyId(null);
              searchInputRef.current?.focus({ preventScroll: true });
            }
          }}
          onOpenChange={(next) => {
            if (!next) close();
          }}
        >
          {drawerMode === "operator" && operatorSupported ? (
            <OperatorPanel
              companyId={companyId}
              companyName={companyName}
              configView={operatorConfigQuery.data}
              configLoading={operatorConfigQuery.isLoading}
              session={operatorSession}
              initialPrompt={operatorInitialPrompt}
              onInitialPromptConsumed={() => setOperatorInitialPrompt(undefined)}
              onBackToSearch={() => {
                setDrawerMode("search");
                window.setTimeout(() => searchInputRef.current?.focus({ preventScroll: true }), 0);
              }}
              onDismiss={() => close()}
              onNavigateAway={() => close(true)}
            />
          ) : (
            <div className="workspace-results" ref={resultsRef} onKeyDown={onSearchKeyDown}>
              <div className="workspace-mode-bar">
                <input
                  ref={searchInputRef}
                  autoFocus
                  type="search"
                  aria-label={searchPlaceholder}
                  placeholder={searchPlaceholder}
                  value={query}
                  onChange={(e) => {
                    setCommandStatus(null);
                    updateQuery(e.target.value);
                  }}
                />
                {operatorSupported ? (
                  <button
                    type="button"
                    className="workspace-operator-btn"
                    data-testid="command-bar-ask-plan"
                    onClick={() => openOperatorWithPrompt(trimmedQuery)}
                  >
                    <Compass className="icon" aria-hidden="true" />
                    <span>Ask / Plan</span>
                  </button>
                ) : null}
              </div>
              {renderLocalResults()}
            </div>
          )}
        </CommandSheet>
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
