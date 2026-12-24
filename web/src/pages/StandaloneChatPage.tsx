import { SlashComposer } from "../components/slash/SlashComposer";
import { useSlashActions } from "../components/slash/useSlashActions";
import { InvocationText } from "../components/slash/SlashInvocationChip";
import * as DropdownMenu from "@radix-ui/react-dropdown-menu";
import { useQueryClient } from "@tanstack/react-query";
import {
  Archive,
  ArchiveRestore,
  ArrowLeft,
  Building2,
  Check,
  ChevronDown,
  ChevronRight,
  ChevronUp,
  Ellipsis,
  MessagesSquare,
  Plus,
  RotateCcw,
  Search,
  Send,
  SlidersHorizontal,
  Square,
  Trash2,
  Unlink,
} from "lucide-react";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { Link, useNavigate, useParams } from "react-router";
import { queryKeys, subscribeStandaloneChatDelta } from "../api/events";
import {
  useCancelStandaloneChat,
  useCompanies,
  useCreateStandaloneChat,
  useDeleteStandaloneChat,
  useHarnesses,
  useHarnessModels,
  useOpenRouterModels,
  useRefreshHarnessModels,
  useSendStandaloneChatMessage,
  useStandaloneChat,
  useStandaloneChatAttachments,
  useStandaloneChatUiBlocks,
  useStandaloneChats,
  useUpdateStandaloneChat,
} from "../api/hooks";
import { useApi } from "../api/provider";
import { hasSlashDispatch, hasStandaloneChat } from "../api/serverInfo";
import type {
  AdapterKind,
  CompanyId,
  EffortLevel,
  ModelOption,
  StandaloneChatGetResult,
  StandaloneChatMessage,
  StandaloneChatSummary,
} from "../api/types";
import { ConfirmSheet } from "../components/ConfirmSheet";
import { SafeMarkdown } from "../components/memory/SafeMarkdown";
import { MediaUploads, useMediaUploads } from "../components/attachments/MediaUploads";
import { AttachmentGallery } from "../components/attachments/AttachmentGallery";
import { UiBlockStream } from "../components/ui-blocks";
import {
  UnifiedModelSelector,
  type AdapterCatalogEntry,
  type ModelSelectionPayload,
  type SheetDensity,
} from "../components/model/UnifiedModelSelector";
import { Button, InlineAlert } from "../components/ui";
import { agoWords } from "../lib/agentsState";
import { formatErrorMessage } from "../lib/errors";
import { ADAPTER_LABELS } from "../lib/format";
import {
  catalogCaption,
  defaultEffortLabel,
  effectiveModelOption,
  fallbackHarnessCatalog,
  validEffortLevels,
} from "../lib/models";
import { parseStoredModelId, serializeOpenRouterModelId } from "../lib/openrouter";
import { formatMoneyE7 } from "../lib/money";
import { useNow } from "../lib/useNow";
import { usePhone } from "../lib/usePhone";
import { useReadingMode } from "../lib/useReadingMode";
import "../styles/chat.css";

const CHAT_HARNESSES: AdapterKind[] = [
  "claude_code",
  "codex",
  "cursor",
  "opencode",
  "pi",
  "antigravity",
];

// These controls can return a notice without starting a model turn.
function isChatQuery(text: string): boolean {
  return /^\/(skills|help|mode)(?:\s|$)/.test(text) ||
    /^\/(company|harness|adapter|model|m|effort|thinking)$/.test(text);
}

function allowedDuringReply(text: string): boolean {
  return /^\/(stop|cancel|cost|usage)$/.test(text) || /^\/(skills|help)(?:\s|$)/.test(text);
}

function isCoarsePointer(): boolean {
  return typeof window !== "undefined" && typeof window.matchMedia === "function"
    ? window.matchMedia("(pointer: coarse)").matches
    : false;
}

/** What a phone's reading mode hides above the messages. */
function chromeAbove(pane: HTMLElement): (HTMLElement | null)[] {
  const shell = pane.closest(".shell");
  return [
    shell?.querySelector<HTMLElement>(".side") ?? null,
    shell?.querySelector<HTMLElement>(".workspace-bar") ?? null,
    pane.parentElement?.querySelector<HTMLElement>(":scope > header") ?? null,
  ];
}

function formatTokens(inp: number | null, out: number | null): string | null {
  const total = (inp ?? 0) + (out ?? 0);
  if (total <= 0) return null;
  if (total >= 1000) {
    return `${(total / 1000).toFixed(1)}k tokens`;
  }
  return `${total} tokens`;
}

function formatAssistantMeta(msg: StandaloneChatMessage): string | null {
  const parts: string[] = [];
  if (msg.adapter) {
    parts.push(ADAPTER_LABELS[msg.adapter] ?? msg.adapter);
  }
  if (msg.model) {
    parts.push(msg.model);
  }
  const tokens = formatTokens(msg.input_tokens, msg.output_tokens);
  if (tokens) parts.push(tokens);
  if (msg.cost_e7 != null && msg.cost_e7 > 0) {
    parts.push(formatMoneyE7(msg.cost_e7));
  }
  return parts.length > 0 ? parts.join(" · ") : null;
}

export function StandaloneChatPage() {
  const { chatId } = useParams<{ chatId?: string }>();
  const navigate = useNavigate();
  const { client, connection } = useApi();
  const queryClient = useQueryClient();
  const now = useNow(true, 30_000);

  const supported = hasStandaloneChat(connection.server);
  const [mobilePane, setMobilePane] = useState<"list" | "chat">(chatId ? "chat" : "list");
  const [showArchived, setShowArchived] = useState(false);
  const [search, setSearch] = useState("");
  const [draft, setDraft] = useState("");
  const draftRevRef = useRef(0);
  const updateDraft = useCallback((next: string) => {
    draftRevRef.current += 1;
    setDraft(next);
  }, []);
  const [editingTitle, setEditingTitle] = useState(false);
  const [titleInput, setTitleInput] = useState("");
  const [confirmDeleteOpen, setConfirmDeleteOpen] = useState(false);
  const [contextNotice, setContextNotice] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const [liveActivity, setLiveActivity] = useState<Record<string, string>>({});
  const [loadingOlder, setLoadingOlder] = useState(false);

  // Defaults for a brand-new chat before the first message is sent.
  const [newAdapter, setNewAdapter] = useState<AdapterKind | null>(null);
  const [newModel, setNewModel] = useState<string>("");
  const [newEffort, setNewEffort] = useState<EffortLevel | "">("");
  const [newCompanyId, setNewCompanyId] = useState<CompanyId | null>(null);
  const [modelSelectorOpen, setModelSelectorOpen] = useState(false);
  const [selectorDensity, setSelectorDensity] = useState<SheetDensity>("full");
  const [customModelOpen, setCustomModelOpen] = useState(false);
  const [customModelHarness, setCustomModelHarness] = useState<AdapterKind | null>(null);
  const [customModelDraft, setCustomModelDraft] = useState("");

  // Per-chat optimistic + serialized latest-wins save queues so switching chats while a save is
  // in flight never blocks the new chat or lets stale completions/failures clobber newer choices.
  type ChatSettingsSnapshot = {
    adapter: AdapterKind;
    model: string | null;
    effort: EffortLevel | null;
  };
  type ChatSaveQueue = {
    inFlight: boolean;
    pending: ChatSettingsSnapshot | null;
    desired: ChatSettingsSnapshot;
    lastCommitted: ChatSettingsSnapshot;
    seq: number;
    drainPromise: Promise<string | null> | null;
    lastError: string | null;
  };
  const [optimisticByChat, setOptimisticByChat] = useState<Record<string, ChatSettingsSnapshot>>({});
  const saveQueuesRef = useRef<Map<string, ChatSaveQueue>>(new Map());
  const activeChatIdRef = useRef<string | null>(chatId ?? null);
  activeChatIdRef.current = chatId ?? null;

  const sendingRef = useRef(false);
  const media = useMediaUploads({ chatId });
  const [sendingMedia, setSendingMedia] = useState(false);
  // Keep the empty chat for a retry if staging failed before the first message.
  const preparedChat = useRef<{ id: string; settings: string } | null>(null);
  const chatGenRef = useRef(0);
  const scrollRef = useRef<HTMLDivElement | null>(null);
  const endRef = useRef<HTMLDivElement | null>(null);
  const nearBottomRef = useRef(true);
  const composerRef = useRef<HTMLDivElement | null>(null);
  const phone = usePhone();
  const [settingsOpen, setSettingsOpen] = useState(false);

  const chatsQuery = useStandaloneChats(false, supported);
  const archivedChatsQuery = useStandaloneChats(true, supported && showArchived);
  const activeChatQuery = useStandaloneChat(chatId ?? null, supported && Boolean(chatId));
  const chatAttachmentsQuery = useStandaloneChatAttachments(supported ? (chatId ?? null) : null);
  const chatAttachments = useMemo(
    () => chatAttachmentsQuery.data ?? [],
    [chatAttachmentsQuery.data],
  );
  const chatUiBlocksQuery = useStandaloneChatUiBlocks(
    supported ? (chatId ?? null) : null,
    supported && Boolean(chatId),
  );
  const chatUiBlocks = useMemo(
    () => chatUiBlocksQuery.data ?? [],
    [chatUiBlocksQuery.data],
  );
  const companiesQuery = useCompanies();
  const harnessesQuery = useHarnesses();

  const createChat = useCreateStandaloneChat();
  const sendMessage = useSendStandaloneChatMessage();
  const cancelChat = useCancelStandaloneChat();
  const updateChat = useUpdateStandaloneChat();
  const deleteChat = useDeleteStandaloneChat();
  const refreshHarnessModels = useRefreshHarnessModels();

  const connectedHarnesses = useMemo(() => {
    const list = harnessesQuery.data ?? [];
    return list.filter(
      (h) => h.state === "connected" && CHAT_HARNESSES.includes(h.harness),
    );
  }, [harnessesQuery.data]);

  const activeChat = chatId ? (activeChatQuery.data?.chat ?? null) : null;
  const activeOptimistic = activeChat ? (optimisticByChat[activeChat.id] ?? null) : null;

  const effectiveAdapter: AdapterKind | null =
    activeOptimistic?.adapter ??
    activeChat?.adapter ??
    newAdapter ??
    connectedHarnesses[0]?.harness ??
    null;

  const harnessModelsQuery = useHarnessModels(
    undefined,
    connectedHarnesses.length > 0 || Boolean(effectiveAdapter),
  );
  const openRouterNeeded =
    effectiveAdapter === "pi" ||
    effectiveAdapter === "opencode" ||
    connectedHarnesses.some((h) => h.harness === "pi" || h.harness === "opencode");
  const openRouterModelsQuery = useOpenRouterModels(openRouterNeeded);
  const openRouterModels = useMemo<ModelOption[]>(
    () => openRouterModelsQuery.data?.models ?? [],
    [openRouterModelsQuery.data],
  );

  const nativeModelsForHarness = useMemo(() => {
    const map = new Map<AdapterKind, ModelOption[]>();
    const discoveredList = harnessModelsQuery.data ?? [];

    const allHarnesses = new Set<AdapterKind>(connectedHarnesses.map((h) => h.harness));
    if (effectiveAdapter) allHarnesses.add(effectiveAdapter);

    for (const h of allHarnesses) {
      const discovered = discoveredList.find((c) => c.harness === h);
      const base =
        discovered?.models && discovered.models.length > 0
          ? discovered.models
          : fallbackHarnessCatalog(h).models;
      map.set(h, [...base]);
    }
    return map;
  }, [connectedHarnesses, effectiveAdapter, harnessModelsQuery.data]);

  const messages = chatId ? (activeChatQuery.data?.messages ?? []) : [];
  const hasMore = chatId ? Boolean(activeChatQuery.data?.has_more) : false;
  const dispatch = hasSlashDispatch(connection.server);
  const target = chatId ? { chat_id: chatId } : { company_id: newCompanyId ?? undefined };
  const slash = useSlashActions({ surface: "chat", ...target });
  const isRunning = activeChat?.is_running ?? false;

  const isChatLoading = Boolean(chatId) && activeChatQuery.isLoading && !activeChat;
  const isChatNotFound = Boolean(chatId) && activeChatQuery.isError && !activeChat;

  const currentModelId = activeChat
    ? (activeOptimistic ? activeOptimistic.model : activeChat.model)
    : newModel || null;
  const currentEffort = activeChat
    ? (activeOptimistic ? activeOptimistic.effort : activeChat.effort)
    : newEffort || null;

  const parsedCurrentModel = useMemo(
    () =>
      effectiveAdapter
        ? parseStoredModelId({ adapter: effectiveAdapter, stored: currentModelId })
        : { slug: "", openrouter: false },
    [effectiveAdapter, currentModelId],
  );
  const currentIsOpenRouter = parsedCurrentModel.openrouter;
  const currentDisplayModelId = parsedCurrentModel.slug;

  const nativeModelOptions = useMemo(
    () => (effectiveAdapter ? (nativeModelsForHarness.get(effectiveAdapter) ?? []) : []),
    [effectiveAdapter, nativeModelsForHarness],
  );
  const activeModelPool = currentIsOpenRouter ? openRouterModels : nativeModelOptions;

  const effectiveModelOpt = useMemo(
    () => effectiveModelOption(currentDisplayModelId, activeModelPool),
    [activeModelPool, currentDisplayModelId],
  );

  const activeAdapterDisconnected = Boolean(
    activeChat &&
      !harnessesQuery.isLoading &&
      !connectedHarnesses.some((h) => h.harness === activeChat.adapter),
  );

  const adapterCatalogs = useMemo<AdapterCatalogEntry[]>(() => {
    const discoveredList = harnessModelsQuery.data ?? [];
    const list: AdapterCatalogEntry[] = [];
    if (activeAdapterDisconnected && activeChat) {
      const h = activeChat.adapter;
      const discovered = discoveredList.find((c) => c.harness === h) ?? fallbackHarnessCatalog(h);
      list.push({
        harness: h,
        label: `${ADAPTER_LABELS[h] ?? h} (disconnected)`,
        models: nativeModelsForHarness.get(h) ?? [],
        ...(h === "pi" || h === "opencode" ? { openrouterModels: openRouterModels } : {}),
        caption: catalogCaption(discovered),
        disconnected: true,
      });
    }
    for (const info of connectedHarnesses) {
      const h = info.harness;
      const discovered = discoveredList.find((c) => c.harness === h) ?? fallbackHarnessCatalog(h);
      list.push({
        harness: h,
        label: ADAPTER_LABELS[h] ?? h,
        models: nativeModelsForHarness.get(h) ?? [],
        ...(h === "pi" || h === "opencode" ? { openrouterModels: openRouterModels } : {}),
        caption: catalogCaption(discovered),
        onRefresh: () => refreshHarnessModels.mutate(h),
        refreshing: refreshHarnessModels.isPending && refreshHarnessModels.variables === h,
      });
    }
    return list;
  }, [
    activeAdapterDisconnected,
    activeChat,
    connectedHarnesses,
    harnessModelsQuery.data,
    nativeModelsForHarness,
    openRouterModels,
    refreshHarnessModels,
  ]);

  const chatHarnessDisconnected = useMemo(() => {
    if (harnessesQuery.isLoading) return false;
    if (!activeChat) return connectedHarnesses.length === 0;
    return !connectedHarnesses.some((h) => h.harness === activeChat.adapter);
  }, [harnessesQuery.isLoading, activeChat, connectedHarnesses]);

  const readingMode = useReadingMode({
    enabled: phone && mobilePane === "chat" && Boolean(activeChat),
    blocked: editingTitle || customModelOpen,
    paneRef: scrollRef,
    composerRef,
    chromeAbove,
  });
  const { reading, keepPlace, reset: resetReading } = readingMode;

  // Keep mobile pane synced when navigating directly to `/chat/:chatId`.
  useEffect(() => {
    if (chatId) {
      setMobilePane("chat");
    }
  }, [chatId]);

  // Reset per-chat local UI state and bump async generation when switching chats.
  useLayoutEffect(() => {
    preparedChat.current = null;
    sendingRef.current = false;
    setSendingMedia(false);
    updateDraft("");
    setContextNotice(null);
    setActionError(null);
    setEditingTitle(false);
    setConfirmDeleteOpen(false);
    setLoadingOlder(false);
    setModelSelectorOpen(false);
    setSelectorDensity("full");
    setCustomModelOpen(false);
    setCustomModelHarness(null);
    setCustomModelDraft("");
    nearBottomRef.current = true;
    setSettingsOpen(false);
    resetReading();
    return () => { chatGenRef.current += 1; };
  }, [chatId, client, resetReading]);

  // Close open model/effort sheet & custom ID input immediately when a chat run starts.
  useEffect(() => {
    if (isRunning) {
      setModelSelectorOpen(false);
      setCustomModelOpen(false);
    }
  }, [isRunning]);

  // Track live tool/thinking activity labels from streaming delta events.
  useEffect(() => {
    return subscribeStandaloneChatDelta((payload) => {
      if (payload.activity) {
        setLiveActivity((prev) => ({ ...prev, [payload.message_id]: payload.activity! }));
      } else if (payload.delta) {
        setLiveActivity((prev) => {
          if (!(payload.message_id in prev)) return prev;
          const next = { ...prev };
          delete next[payload.message_id];
          return next;
        });
      }
    });
  }, []);

  // Clear live activity labels when a message finishes without a trailing text delta.
  useEffect(() => {
    setLiveActivity((prev) => {
      const keys = Object.keys(prev);
      if (keys.length === 0) return prev;
      let changed = false;
      const next = { ...prev };
      for (const id of keys) {
        const msg = messages.find((m) => m.id === id);
        if (msg && msg.status !== "running") {
          delete next[id];
          changed = true;
        }
      }
      return changed ? next : prev;
    });
  }, [messages]);

  // Auto-scroll to bottom only when the user is near the bottom (avoid fighting manual scroll-up
  // and avoid "smooth" jank on every 60ms streaming delta).
  const lastMsg = messages[messages.length - 1];
  const lastMsgContent = lastMsg?.content ?? "";
  useEffect(() => {
    if (!nearBottomRef.current) return;
    if (endRef.current && typeof endRef.current.scrollIntoView === "function") {
      endRef.current.scrollIntoView({ behavior: "auto", block: "end" });
    }
  }, [messages.length, lastMsgContent]);

  function handleStreamScroll() {
    const el = scrollRef.current;
    if (!el) return;
    const distance = el.scrollHeight - el.scrollTop - el.clientHeight;
    nearBottomRef.current = distance < 80;
    readingMode.onScroll();
  }

  const activeChats = useMemo(() => {
    const q = search.trim().toLowerCase();
    const list = chatsQuery.data ?? [];
    if (!q) return list;
    return list.filter(
      (c) =>
        c.title.toLowerCase().includes(q) ||
        (c.last_preview?.toLowerCase().includes(q) ?? false) ||
        (c.company_name?.toLowerCase().includes(q) ?? false),
    );
  }, [chatsQuery.data, search]);

  const archivedChats = useMemo(() => {
    const q = search.trim().toLowerCase();
    const list = (archivedChatsQuery.data ?? []).filter((c) => c.archived_at != null);
    if (!q) return list;
    return list.filter(
      (c) =>
        c.title.toLowerCase().includes(q) ||
        (c.last_preview?.toLowerCase().includes(q) ?? false),
    );
  }, [archivedChatsQuery.data, search]);

  if (!supported) {
    return (
      <div className="flex h-full items-center justify-center p-6">
        <div className="max-w-md text-center space-y-2">
          <h1 className="text-lg font-medium text-[var(--text)]">Standalone Chat</h1>
          <p className="text-sm text-[var(--text-muted)]">
            Update this computer to API level 42 or newer to use standalone Chat.
          </p>
        </div>
      </div>
    );
  }

  async function handleSend(overrideContent?: string, retry = false) {
    const text = (overrideContent ?? draft).trim();
    const withMedia = !retry && media.files.length > 0;
    if ((!text && !withMedia) || sendingRef.current) return;
    if (withMedia && (!media.enabled || isRunning)) return;
    if (isChatLoading || isChatNotFound || activeChat?.archived_at != null) return;
    if (isRunning && !(dispatch && allowedDuringReply(text))) return;
    const query = !withMedia && dispatch && isChatQuery(text);
    if (chatHarnessDisconnected && !query) return;
    const gen = chatGenRef.current;
    const submittedDraftRev = draftRevRef.current;
    let clearedDraftRev: number | null = null;
    const clearSubmittedDraftIfUnchanged = () => {
      if (!retry && chatGenRef.current === gen && draftRevRef.current === submittedDraftRev) {
        updateDraft("");
        clearedDraftRev = draftRevRef.current;
      }
    };
    setActionError(null);
    nearBottomRef.current = true;
    sendingRef.current = true;
    setSendingMedia(withMedia);
    try {
      // Await any in-flight model/effort update on this chat before sending or running slash
      // commands so messages never run under an earlier selection. Preserve draft on failure.
      if (activeChat) {
        const saveErr = await waitForChatSettingsSave(activeChat.id);
        if (chatGenRef.current !== gen) return;
        if (saveErr) {
          setActionError(saveErr);
          return;
        }
      }
      const settings = {
        model: newModel.trim() || undefined,
        effort: newEffort || undefined,
        company_id: newCompanyId ?? undefined,
      };
      if (withMedia) {
        // Only send can resolve a slash command with files. A separate slash.execute
        // could run a control command before the server has a chance to reject it.
        let id = activeChat?.id;
        if (!id) {
          if (!effectiveAdapter) throw new Error("Connect an agent tool in Settings → Agent tools first.");
          const params = { adapter: effectiveAdapter, ...settings };
          const key = JSON.stringify(params);
          if (preparedChat.current?.settings !== key) {
            const created = await createChat.mutateAsync(params);
            if (chatGenRef.current !== gen) return;
            preparedChat.current = { id: created.chat.id, settings: key };
          }
          id = preparedChat.current.id;
        }
        const chat_id = id;
        await media.submitStaged((staged_upload_ids) =>
          sendMessage.mutateAsync({ chat_id, content: text, staged_upload_ids }), chat_id);
        if (chatGenRef.current !== gen) return;
        clearSubmittedDraftIfUnchanged();
        if (!activeChat) {
          setMobilePane("chat");
          void navigate(`/chat/${chat_id}`);
        }
        return;
      }
      if (!activeChat && query && /^\/(skills|help)$/.test(text)) {
        clearSubmittedDraftIfUnchanged();
        void navigate("/skills");
        return;
      }
      // Compaction needs the ordered user and assistant pair returned by send.
      const compact = /^\/(compact|compress)(?:\s|$)/.test(text);
      if ((activeChat || query) && !compact && await slash.resolve(text)) {
        clearSubmittedDraftIfUnchanged();
        return;
      }
      if (chatGenRef.current !== gen) return;
      if (activeChat) {
        clearSubmittedDraftIfUnchanged();
        await sendMessage.mutateAsync({ chat_id: activeChat.id, content: text });
      } else {
        const adapter = effectiveAdapter;
        if (!adapter) {
          setActionError("Connect an agent tool in Settings → Agent tools first.");
          return;
        }
        clearSubmittedDraftIfUnchanged();
        const res = await createChat.mutateAsync({
          adapter,
          ...settings,
          initial_message: text,
        });
        if (chatGenRef.current === gen) {
          setMobilePane("chat");
          void navigate(`/chat/${res.chat.id}`);
        }
      }
    } catch (err) {
      if (chatGenRef.current === gen) {
        setActionError(formatErrorMessage(err, "Could not send message."));
        if (!retry && clearedDraftRev !== null && draftRevRef.current === clearedDraftRev) {
          updateDraft(text);
        }
      }
    } finally {
      if (chatGenRef.current === gen) {
        sendingRef.current = false;
        setSendingMedia(false);
      }
    }
  }

  async function handleLoadEarlier() {
    if (!activeChat || !hasMore || loadingOlder || messages.length === 0) return;
    const firstId = messages[0]?.id;
    if (!firstId) return;
    const gen = chatGenRef.current;
    setLoadingOlder(true);
    setActionError(null);
    try {
      const older = await client.rpc("standalone_chat.get", {
        chat_id: activeChat.id,
        limit: 100,
        before_message_id: firstId,
      });
      if (chatGenRef.current !== gen) return;
      queryClient.setQueryData<StandaloneChatGetResult>(
        queryKeys.standaloneChat(activeChat.id),
        (prev) => {
          if (!prev) return older;
          const existingIds = new Set(prev.messages.map((m) => m.id));
          const prepended = older.messages.filter((m) => !existingIds.has(m.id));
          return {
            ...prev,
            has_more: older.has_more,
            messages: [...prepended, ...prev.messages],
          };
        },
      );
    } catch (err) {
      if (chatGenRef.current === gen) {
        setActionError(formatErrorMessage(err, "Could not load earlier messages."));
      }
    } finally {
      if (chatGenRef.current === gen) {
        setLoadingOlder(false);
      }
    }
  }

  async function handleStop() {
    if (!activeChat) return;
    setActionError(null);
    try {
      await cancelChat.mutateAsync({ chat_id: activeChat.id });
    } catch (err) {
      setActionError(formatErrorMessage(err, "Could not stop the reply."));
    }
  }

  async function handleSaveTitle() {
    setEditingTitle(false);
    if (!activeChat) return;
    const trimmed = titleInput.trim();
    if (!trimmed || trimmed === activeChat.title) return;
    try {
      await updateChat.mutateAsync({ chat_id: activeChat.id, title: trimmed });
    } catch (err) {
      setActionError(formatErrorMessage(err, "Could not rename chat."));
    }
  }

  async function handleChangeCompany(nextCompanyId: CompanyId | null) {
    setActionError(null);
    if (!activeChat) {
      setNewCompanyId(nextCompanyId);
      return;
    }
    if (nextCompanyId === activeChat.company_id) return;
    const prevName = activeChat.company_name;
    try {
      const res = await updateChat.mutateAsync({
        chat_id: activeChat.id,
        company_id: nextCompanyId,
      });
      if (nextCompanyId === null && prevName) {
        setContextNotice(
          `Disconnected from ${prevName}. Next message starts a fresh independent session.`,
        );
      } else if (res.chat.company_name) {
        setContextNotice(
          `Connected to ${res.chat.company_name} with read-only access to company memory. Next message starts a fresh session.`,
        );
      }
    } catch (err) {
      setActionError(formatErrorMessage(err, "Could not update company context."));
    }
  }

  async function waitForChatSettingsSave(targetChatId: string): Promise<string | null> {
    const queue = saveQueuesRef.current.get(targetChatId);
    if (!queue || !queue.drainPromise) return null;
    return await queue.drainPromise;
  }

  function enqueueChatSettingsSave(
    targetChatId: string,
    baseline: ChatSettingsSnapshot,
    next: ChatSettingsSnapshot,
  ) {
    let queue = saveQueuesRef.current.get(targetChatId);
    if (!queue) {
      queue = {
        inFlight: false,
        pending: null,
        desired: next,
        lastCommitted: baseline,
        seq: 0,
        drainPromise: null,
        lastError: null,
      };
      saveQueuesRef.current.set(targetChatId, queue);
    }
    queue.seq += 1;
    queue.desired = next;
    queue.pending = next;
    queue.lastError = null;
    setOptimisticByChat((prev) => ({ ...prev, [targetChatId]: next }));
    if (queue.inFlight) return;

    queue.inFlight = true;
    queue.drainPromise = (async (): Promise<string | null> => {
      try {
        while (queue.pending) {
          const item = queue.pending;
          const runSeq = queue.seq;
          queue.pending = null;

          const adapterChanged = item.adapter !== queue.lastCommitted.adapter;
          const modelChanged = item.model !== queue.lastCommitted.model;
          const effortChanged = item.effort !== queue.lastCommitted.effort;
          if (!adapterChanged && !modelChanged && !effortChanged) {
            queue.lastError = null;
            if (queue.seq === runSeq && activeChatIdRef.current === targetChatId) {
              setActionError(null);
            }
            continue;
          }

          try {
            const res = await updateChat.mutateAsync({
              chat_id: targetChatId,
              ...(adapterChanged ? { adapter: item.adapter } : {}),
              ...(adapterChanged || modelChanged ? { model: item.model } : {}),
              ...(adapterChanged || effortChanged ? { effort: item.effort } : {}),
            });
            queue.lastCommitted = {
              adapter: res.chat.adapter,
              model: res.chat.model,
              effort: res.chat.effort,
            };
            queue.lastError = null;
            if (queue.seq === runSeq && activeChatIdRef.current === targetChatId) {
              setActionError(null);
            }
          } catch (err) {
            const msg = formatErrorMessage(err, "Could not update model settings.");
            // Publish failure only for the latest sequence so superseded errors never linger
            // after a newer selection is queued or recovers.
            if (queue.seq === runSeq) {
              queue.lastError = msg;
              if (activeChatIdRef.current === targetChatId) {
                setActionError(msg);
              }
              queue.pending = null;
              break;
            }
          }
        }
        return queue.lastError;
      } finally {
        queue.inFlight = false;
        queue.drainPromise = null;
        if (!queue.pending) {
          saveQueuesRef.current.delete(targetChatId);
          setOptimisticByChat((prev) => {
            if (!(targetChatId in prev)) return prev;
            const copy = { ...prev };
            delete copy[targetChatId];
            return copy;
          });
        }
      }
    })();
  }

  function handleSelectModelAndEffort(
    selection: ModelSelectionPayload,
    options?: { rawCustom?: boolean },
  ) {
    if (isRunning) return;
    if (selection.other) {
      setCustomModelHarness(selection.harness);
      setCustomModelDraft(currentModelId ?? "");
      setCustomModelOpen(true);
      return;
    }
    setCustomModelOpen(false);
    setActionError(null);
    const nextAdapter = selection.harness;
    const rawInput = selection.modelId.trim();

    let nextModel: string | null;
    let lookupSlug: string;
    let nextIsOpenRouter: boolean;
    if (options?.rawCustom) {
      nextModel = rawInput || null;
      const parsed = parseStoredModelId({ adapter: nextAdapter, stored: nextModel });
      lookupSlug = parsed.slug;
      nextIsOpenRouter = parsed.openrouter;
    } else {
      nextIsOpenRouter = Boolean(
        selection.openrouter && (nextAdapter === "pi" || nextAdapter === "opencode"),
      );
      lookupSlug = rawInput;
      nextModel =
        serializeOpenRouterModelId({
          adapter: nextAdapter,
          slug: rawInput,
          openrouter: nextIsOpenRouter,
          hasExplicitProvider: false,
        }) || null;
    }
    const nextPool = nextIsOpenRouter
      ? openRouterModels
      : (nativeModelsForHarness.get(nextAdapter) ?? fallbackHarnessCatalog(nextAdapter).models);
    const nextSupportedEfforts = validEffortLevels(lookupSlug, nextPool);

    const existingQueue = activeChat ? saveQueuesRef.current.get(activeChat.id) : undefined;
    const baseAdapter = activeChat
      ? (existingQueue ? existingQueue.desired.adapter : activeChat.adapter)
      : effectiveAdapter;
    const baseEffort = activeChat
      ? (existingQueue ? existingQueue.desired.effort : activeChat.effort)
      : currentEffort;

    let nextEffort: EffortLevel | null;
    if (selection.effort !== undefined) {
      nextEffort = selection.effort;
    } else if (nextAdapter !== baseAdapter) {
      nextEffort = null;
    } else if (baseEffort && !nextSupportedEfforts.includes(baseEffort)) {
      nextEffort = null;
    } else {
      nextEffort = baseEffort;
    }

    if (!activeChat) {
      setNewAdapter(nextAdapter);
      setNewModel(nextModel ?? "");
      setNewEffort(nextEffort ?? "");
      return;
    }

    enqueueChatSettingsSave(
      activeChat.id,
      {
        adapter: activeChat.adapter,
        model: activeChat.model,
        effort: activeChat.effort,
      },
      {
        adapter: nextAdapter,
        model: nextModel,
        effort: nextEffort,
      },
    );
  }

  function handleChangeEffort(nextEffort: EffortLevel | null) {
    if (isRunning) return;
    setActionError(null);
    if (!activeChat) {
      setNewEffort(nextEffort ?? "");
      return;
    }
    const existingQueue = saveQueuesRef.current.get(activeChat.id);
    const base: ChatSettingsSnapshot = existingQueue?.desired ?? {
      adapter: activeChat.adapter,
      model: activeChat.model,
      effort: activeChat.effort,
    };
    enqueueChatSettingsSave(
      activeChat.id,
      {
        adapter: activeChat.adapter,
        model: activeChat.model,
        effort: activeChat.effort,
      },
      {
        ...base,
        effort: nextEffort,
      },
    );
  }

  async function handleToggleArchive() {
    if (!activeChat) return;
    setActionError(null);
    try {
      const nextArchived = activeChat.archived_at == null;
      await updateChat.mutateAsync({ chat_id: activeChat.id, archived: nextArchived });
      if (nextArchived) {
        setMobilePane("list");
        void navigate("/chat");
      }
    } catch (err) {
      setActionError(formatErrorMessage(err, "Could not update archive status."));
    }
  }

  async function handleDelete() {
    if (!activeChat) return;
    setActionError(null);
    try {
      await deleteChat.mutateAsync({ chat_id: activeChat.id });
      setConfirmDeleteOpen(false);
      setMobilePane("list");
      void navigate("/chat");
    } catch (err) {
      setActionError(formatErrorMessage(err, "Could not delete chat."));
    }
  }

  function handleComposerKeyDown(e: React.KeyboardEvent<HTMLTextAreaElement>) {
    if (e.key !== "Enter") return;
    if (e.shiftKey || e.nativeEvent.isComposing || e.keyCode === 229 || isCoarsePointer()) {
      return;
    }
    e.preventDefault();
    void handleSend();
  }

  const selectedCompanyId = activeChat ? activeChat.company_id : newCompanyId;
  const companies = companiesQuery.data ?? [];
  const selectedCompanyName = activeChat
    ? activeChat.company_name
    : (companies.find((c) => c.id === newCompanyId)?.name ?? null);

  const mediaDisabled = sendingMedia || createChat.isPending || sendMessage.isPending ||
    chatHarnessDisconnected || activeChat?.archived_at != null || isRunning;
  const showModelControls =
    !isChatLoading && !isChatNotFound && Boolean(effectiveAdapter) && (connectedHarnesses.length > 0 || Boolean(activeChat));

  // A phone keeps the model and company out of the way once there is something to read.
  const canFoldSettings = phone && Boolean(activeChat) && messages.length > 0;
  const settingsFolded = canFoldSettings && !settingsOpen && !customModelOpen;
  const settingsSummary = [
    effectiveModelOpt?.label || currentDisplayModelId || (effectiveAdapter ? ADAPTER_LABELS[effectiveAdapter] : ""),
    selectedCompanyName ? `${selectedCompanyName}, read-only` : "Independent",
  ].filter(Boolean).join(" · ");

  return (
    <div
      className="chat-page flex h-full min-h-0 bg-[var(--page)] text-[var(--text)]"
      data-pane={mobilePane}
      data-reading={reading ? "true" : undefined}
    >
      {/* Left rail: chat list */}
      <aside
        aria-label="Chats"
        className={`${
          mobilePane === "chat" ? "hidden md:flex" : "flex"
        } w-full md:w-[260px] shrink-0 flex-col border-r border-[var(--line)] bg-[var(--side)] min-h-0`}
      >
        <div className="flex shrink-0 items-center justify-between gap-2 border-b border-[var(--line)] px-3 py-3">
          <h1 className="text-sm font-semibold text-[var(--text)]">Chat</h1>
          <Button
            size="sm"
            variant="ghost"
            className="min-h-11 md:min-h-8"
            onClick={() => {
              setContextNotice(null);
              setActionError(null);
              setMobilePane("chat");
              void navigate("/chat");
            }}
          >
            <Plus className="h-3.5 w-3.5" aria-hidden="true" />
            New chat
          </Button>
        </div>

        <div className="shrink-0 border-b border-[var(--line)] px-3 py-2">
          <div className="relative">
            <Search
              className="pointer-events-none absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-[var(--text-muted)]"
              aria-hidden="true"
            />
            <input
              type="search"
              value={search}
              onChange={(e) => setSearch(e.target.value)}
              placeholder="Search chats…"
              aria-label="Search chats"
              className="w-full min-h-11 md:min-h-8 rounded-[var(--rounded-control)] border border-[var(--line)] bg-[var(--page)] py-1.5 pl-8 pr-2.5 text-base sm:text-sm text-[var(--text)] placeholder:text-[var(--text-muted)] focus:border-[var(--field-line)] focus:outline-none"
            />
          </div>
        </div>

        <div data-testid="chat-list" className="min-h-0 flex-1 overflow-y-auto px-2 py-2 space-y-1">
          {activeChats.length === 0 ? (
            <p className="px-2 py-6 text-center text-xs text-[var(--text-muted)]">
              {search ? "No matching chats." : "No chats yet. Tap New chat to start."}
            </p>
          ) : (
            activeChats.map((item) => (
              <ChatListItem
                key={item.id}
                chat={item}
                selected={item.id === chatId}
                now={now}
                onSelect={() => setMobilePane("chat")}
              />
            ))
          )}

          <div className="pt-2 border-t border-[var(--line)] mt-2">
            <button
              type="button"
              onClick={() => setShowArchived((v) => !v)}
              className="flex min-h-11 md:min-h-8 w-full items-center gap-1.5 rounded-[var(--rounded-control)] px-2 py-1.5 text-xs text-[var(--text-muted)] hover:bg-[var(--hover)] hover:text-[var(--text)] cursor-pointer"
            >
              {showArchived ? (
                <ChevronDown className="h-3.5 w-3.5" aria-hidden="true" />
              ) : (
                <ChevronRight className="h-3.5 w-3.5" aria-hidden="true" />
              )}
              Archived
            </button>
            {showArchived ? (
              <div className="mt-1 space-y-1">
                {archivedChats.length === 0 ? (
                  <p className="px-2 py-2 text-xs text-[var(--text-muted)]">No archived chats.</p>
                ) : (
                  archivedChats.map((item) => (
                    <ChatListItem
                      key={item.id}
                      chat={item}
                      selected={item.id === chatId}
                      now={now}
                      onSelect={() => setMobilePane("chat")}
                    />
                  ))
                )}
              </div>
            ) : null}
          </div>
        </div>
      </aside>

      {/* Main conversation pane */}
      <section
        aria-label="Conversation"
        className={`${
          mobilePane === "chat" ? "flex" : "hidden md:flex"
        } flex-1 flex-col min-w-0 min-h-0 bg-[var(--page)]`}
      >
        {/* Header bar */}
        <header className="chat-head flex shrink-0 flex-wrap items-center justify-between gap-2 border-b border-[var(--line)] px-4 py-2.5">
          <div className="chat-title flex items-center gap-2 min-w-0">
            <button
              type="button"
              aria-label="Back to chats"
              onClick={() => {
                setMobilePane("list");
                if (chatId) void navigate("/chat");
              }}
              className="md:hidden flex h-11 w-11 items-center justify-center rounded-[var(--rounded-control)] text-[var(--text-secondary)] hover:bg-[var(--hover)] cursor-pointer"
            >
              <ArrowLeft className="h-4 w-4" aria-hidden="true" />
            </button>

            {isChatLoading ? (
              <span className="text-sm font-medium text-[var(--text-muted)]">Loading chat…</span>
            ) : isChatNotFound ? (
              <span className="text-sm font-medium text-[var(--text-muted)]">Chat not found</span>
            ) : activeChat ? (
              editingTitle ? (
                <input
                  type="text"
                  autoFocus
                  value={titleInput}
                  onChange={(e) => setTitleInput(e.target.value)}
                  onBlur={() => void handleSaveTitle()}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") void handleSaveTitle();
                    if (e.key === "Escape") setEditingTitle(false);
                  }}
                  aria-label="Edit chat title"
                  className="min-h-11 md:min-h-8 rounded-[var(--rounded-control)] border border-[var(--field-line)] bg-[var(--raised)] px-2 py-1 text-base sm:text-sm font-medium text-[var(--text)] focus:outline-none"
                />
              ) : (
                <button
                  type="button"
                  onClick={() => {
                    setTitleInput(activeChat.title);
                    setEditingTitle(true);
                  }}
                  title="Click to rename"
                  aria-label={activeChat.title}
                  className="min-h-11 md:min-h-8 min-w-0 truncate text-left text-sm font-medium text-[var(--text)] hover:underline cursor-pointer"
                >
                  {activeChat.title}
                  {settingsFolded ? (
                    <span id="chat-settings-summary" className="block truncate text-xs font-normal text-[var(--text-muted)]">
                      {settingsSummary}
                    </span>
                  ) : null}
                </button>
              )
            ) : (
              <span className="text-sm font-medium text-[var(--text)]">New chat</span>
            )}
          </div>

          <div className="chat-head-actions flex flex-wrap items-center gap-2">
            {canFoldSettings ? (
              <button
                type="button"
                aria-label="Model and company"
                aria-expanded={!settingsFolded}
                aria-controls="chat-settings"
                aria-describedby={settingsFolded ? "chat-settings-summary" : undefined}
                disabled={customModelOpen}
                onClick={() => keepPlace(() => setSettingsOpen((open) => !open))}
                className="chat-settings-toggle flex h-11 w-11 items-center justify-center rounded-[var(--rounded-control)] text-[var(--text-secondary)] hover:bg-[var(--hover)] cursor-pointer aria-expanded:bg-[var(--current)]"
              >
                <SlidersHorizontal className="h-4 w-4" aria-hidden="true" />
              </button>
            ) : null}
            <div id="chat-settings" className="chat-settings contents" data-folded={settingsFolded ? "true" : undefined}>
            {/* Unified Split-Cap Trigger (Editorial Model Sheet + Compact Effort Tuning Mode) */}
            {showModelControls && effectiveAdapter ? (
              <UnifiedModelSelector
                variant="split"
                align="end"
                label="Model"
                harness={effectiveAdapter}
                adapters={adapterCatalogs}
                value={currentDisplayModelId || null}
                valueOpenRouter={currentIsOpenRouter}
                isOther={customModelOpen}
                effort={currentEffort}
                effortDefaultLabel={defaultEffortLabel(effectiveModelOpt)}
                showEffortPane
                enableFavoriteShortcuts
                allowDefault
                allowOther
                disconnected={activeAdapterDisconnected}
                disabled={isRunning}
                open={modelSelectorOpen}
                onOpenChange={(next) => {
                  if (isRunning && next) return;
                  setModelSelectorOpen(next);
                }}
                density={selectorDensity}
                onDensityChange={setSelectorDensity}
                onEffortChange={(next) => handleChangeEffort(next)}
                onSelect={(selection) => handleSelectModelAndEffort(selection)}
              />
            ) : null}

            {customModelOpen && effectiveAdapter ? (
              <form
                className="flex items-center gap-1.5"
                onSubmit={(e) => {
                  e.preventDefault();
                  const targetHarness = customModelHarness ?? effectiveAdapter;
                  handleSelectModelAndEffort(
                    {
                      harness: targetHarness,
                      modelId: customModelDraft.trim(),
                    },
                    { rawCustom: true },
                  );
                }}
              >
                <input
                  type="text"
                  aria-label="Other model"
                  placeholder="Type custom model ID…"
                  autoFocus
                  value={customModelDraft}
                  onChange={(e) => setCustomModelDraft(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === "Escape") {
                      e.preventDefault();
                      setCustomModelOpen(false);
                    }
                  }}
                  disabled={isRunning}
                  className="min-h-11 md:min-h-8 w-44 rounded-[var(--rounded-control)] border border-[var(--field-line)] bg-[var(--raised)] px-2.5 py-1 font-mono text-xs text-[var(--text)] placeholder:text-[var(--text-muted)] focus:outline-none"
                />
                <Button type="submit" size="sm" variant="primary" disabled={isRunning}>
                  Apply
                </Button>
                <Button
                  type="button"
                  size="sm"
                  variant="ghost"
                  onClick={() => setCustomModelOpen(false)}
                >
                  Cancel
                </Button>
              </form>
            ) : null}

            {/* Independent / Company context pill */}
            {!isChatLoading && !isChatNotFound ? (
              <DropdownMenu.Root modal={false}>
                <DropdownMenu.Trigger asChild>
                  <button
                    type="button"
                    disabled={isRunning}
                    title={
                      isRunning
                        ? "Stop the reply before changing company context."
                        : selectedCompanyName
                          ? `Read-only access to ${selectedCompanyName} memory. Change or disconnect company.`
                          : "Connect a company for read-only access to its memory"
                    }
                    data-testid="company-context-pill"
                    className="inline-flex min-h-11 md:min-h-8 items-center gap-1.5 rounded-[var(--rounded-control)] border border-[var(--line)] bg-[var(--raised)] px-2.5 py-1 text-xs text-[var(--text-secondary)] hover:bg-[var(--hover)] hover:text-[var(--text)] disabled:opacity-50 cursor-pointer"
                  >
                    {selectedCompanyName ? (
                      <>
                        <Building2 className="h-3.5 w-3.5 text-[var(--water)]" aria-hidden="true" />
                        <span className="max-w-[140px] truncate">{selectedCompanyName}</span>
                        <span className="whitespace-nowrap text-[var(--text-muted)]">
                          <span className="sr-only md:not-sr-only">Memory · </span>Read-only
                        </span>
                      </>
                    ) : (
                      <>
                        <Unlink className="h-3.5 w-3.5 text-[var(--text-muted)]" aria-hidden="true" />
                        <span>Independent</span>
                      </>
                    )}
                    <ChevronDown className="h-3 w-3 text-[var(--text-muted)]" aria-hidden="true" />
                  </button>
                </DropdownMenu.Trigger>
                <DropdownMenu.Portal>
                  <DropdownMenu.Content
                    className="menu"
                    align="end"
                    sideOffset={6}
                    collisionPadding={8}
                  >
                    <DropdownMenu.Item
                      className="menu-item"
                      onSelect={() => void handleChangeCompany(null)}
                    >
                      <span className="flex w-4 items-center justify-center">
                        {selectedCompanyId === null ? <Check className="h-3.5 w-3.5" /> : null}
                      </span>
                      <span>
                        {selectedCompanyId !== null
                          ? "Disconnect (Independent)"
                          : "Independent (no company)"}
                      </span>
                    </DropdownMenu.Item>
                    {companies.length > 0 ? <DropdownMenu.Separator className="menu-sep" /> : null}
                    {companies.map((c) => (
                      <DropdownMenu.Item
                        key={c.id}
                        className="menu-item"
                        onSelect={() => void handleChangeCompany(c.id)}
                      >
                        <span className="flex w-4 items-center justify-center">
                          {selectedCompanyId === c.id ? <Check className="h-3.5 w-3.5" /> : null}
                        </span>
                        <span className="truncate">{c.name}</span>
                      </DropdownMenu.Item>
                    ))}
                  </DropdownMenu.Content>
                </DropdownMenu.Portal>
              </DropdownMenu.Root>
            ) : null}
            </div>

            {/* Overflow menu for existing chat */}
            {activeChat ? (
              <DropdownMenu.Root modal={false}>
                <DropdownMenu.Trigger asChild>
                  <button
                    type="button"
                    aria-label="Chat options"
                    className="chat-options flex h-11 w-11 md:h-8 md:w-8 items-center justify-center rounded-[var(--rounded-control)] text-[var(--text-secondary)] hover:bg-[var(--hover)] cursor-pointer"
                  >
                    <Ellipsis className="h-4 w-4" aria-hidden="true" />
                  </button>
                </DropdownMenu.Trigger>
                <DropdownMenu.Portal>
                  <DropdownMenu.Content className="menu" align="end" sideOffset={6}>
                    <DropdownMenu.Item
                      className="menu-item"
                      onSelect={() => void handleToggleArchive()}
                    >
                      {activeChat.archived_at == null ? (
                        <>
                          <Archive className="icon" aria-hidden="true" />
                          Archive chat
                        </>
                      ) : (
                        <>
                          <ArchiveRestore className="icon" aria-hidden="true" />
                          Unarchive chat
                        </>
                      )}
                    </DropdownMenu.Item>
                    <DropdownMenu.Item
                      className="menu-item"
                      onSelect={() => setConfirmDeleteOpen(true)}
                    >
                      <Trash2 className="icon" aria-hidden="true" />
                      Delete chat
                    </DropdownMenu.Item>
                  </DropdownMenu.Content>
                </DropdownMenu.Portal>
              </DropdownMenu.Root>
            ) : null}
          </div>
        </header>

        {/* Message stream */}
        <div
          ref={scrollRef}
          onScroll={handleStreamScroll}
          {...readingMode.inputProps}
          data-testid="chat-messages"
          className="min-h-0 flex-1 overflow-y-auto px-4 py-6"
        >
          <div className="mx-auto w-full max-w-[var(--column-width)] space-y-5">
            {isChatLoading ? (
              <div className="py-16 text-center text-sm text-[var(--text-muted)]" role="status">
                Loading chat…
              </div>
            ) : isChatNotFound ? (
              <div className="py-16 text-center space-y-3">
                <h2 className="text-base font-medium text-[var(--text)]">Chat not found</h2>
                <p className="mx-auto max-w-md text-sm text-[var(--text-muted)]">
                  This chat may have been deleted or is no longer available.
                </p>
                <Button
                  variant="primary"
                  onClick={() => {
                    setMobilePane("chat");
                    void navigate("/chat");
                  }}
                >
                  Start a new chat
                </Button>
              </div>
            ) : (
              <>
                {chatHarnessDisconnected ? (
                  <InlineAlert tone="warning">
                    {connectedHarnesses.length === 0
                      ? "No agent tool is connected yet. "
                      : `${ADAPTER_LABELS[activeChat!.adapter]} is disconnected. `}
                    <Link to="/settings/agent-tools" className="underline">
                      Open Settings → Agent tools
                    </Link>
                  </InlineAlert>
                ) : null}

                {actionError && !media.files.length ? <InlineAlert tone="error">{actionError}</InlineAlert> : null}

                {hasMore ? (
                  <div className="flex justify-center">
                    <Button
                      size="sm"
                      variant="ghost"
                      className="min-h-11 md:min-h-8"
                      disabled={loadingOlder}
                      onClick={() => void handleLoadEarlier()}
                    >
                      {loadingOlder ? "Loading…" : "Load earlier messages"}
                    </Button>
                  </div>
                ) : null}

                {!activeChat && messages.length === 0 ? (
                  <div className="py-16 text-center space-y-2">
                    <MessagesSquare
                      className="mx-auto h-7 w-7 text-[var(--text-muted)]"
                      aria-hidden="true"
                    />
                    <h2 className="text-base font-medium text-[var(--text)]">
                      {selectedCompanyName ? `Chat with ${selectedCompanyName} memory` : "Start an independent chat"}
                    </h2>
                    <p className="mx-auto max-w-md text-sm text-[var(--text-muted)]">
                      {selectedCompanyName
                        ? "Ask about company decisions, notes, people, teams, or skills. This chat can read company memory and cannot change it."
                        : "Talk directly with your connected AI tool. Attach a company above for read-only access to its memory."}
                    </p>
                  </div>
                ) : null}

                {messages.map((msg, idx) => {
                  const previousCommand = messages[idx - 1]?.invocation?.command;
                  const compacting = msg.status === "running" && (previousCommand === "/compact" || previousCommand === "/compress");
                  if (msg.message_kind === "command_notice" || compacting) {
                    return <div key={msg.id} className="slash-notice" role="status">
                      {msg.status === "running" ? "Compacting earlier messages…" : msg.error || msg.content}
                    </div>;
                  }
                  const msgAttachments = chatAttachments.filter((a) => a.message_id === msg.id);
                  const gallery = activeChat && msgAttachments.length > 0
                    ? <AttachmentGallery attachments={msgAttachments} scope={{ chatId: activeChat.id }} />
                    : null;
                  if (msg.role === "user") {
                    return (
                      <div key={msg.id} className="flex justify-end">
                        <div className="chat-owner max-w-[85%] rounded-[var(--rounded-card)] border border-[var(--line)] bg-[var(--raised)] px-3.5 py-2.5 text-sm text-[var(--text)] whitespace-pre-wrap [overflow-wrap:anywhere]">
                          <InvocationText invocation={msg.invocation} text={msg.content} />
                          {gallery}
                          <div className="mt-1 text-right text-[11px] text-[var(--text-muted)]">
                            {agoWords(msg.created_at, now)}
                          </div>
                        </div>
                      </div>
                    );
                  }

                  const meta = msg.status === "complete" ? formatAssistantMeta(msg) : null;
                  const prevUser =
                    idx > 0 && messages[idx - 1]?.role === "user" ? messages[idx - 1] : null;
                  const activity = liveActivity[msg.id];
                  const msgUiBlocks = activeChat
                    ? chatUiBlocks.filter((b) => b.turn_id === msg.id)
                    : [];

                  return (
                    <div key={msg.id} className="space-y-1.5">
                      {(msg.content ||
                        (msg.status !== "running" &&
                          msgAttachments.length === 0 &&
                          msgUiBlocks.length === 0)) && (
                        <div className="text-sm leading-relaxed text-[var(--text)]">
                          {msg.content ? (
                            <SafeMarkdown content={msg.content} />
                          ) : (
                            <p className="text-xs text-[var(--text-muted)] italic">No reply text.</p>
                          )}
                        </div>
                      )}
                      {activeChat && msgUiBlocks.length > 0 ? (
                        <UiBlockStream
                          blocks={msgUiBlocks}
                          scope={{ kind: "standalone_chat", chatId: activeChat.id }}
                          now={now}
                        />
                      ) : null}
                      {gallery}

                      {msg.status === "running" ? (
                        <div
                          className="flex items-center gap-2 text-xs text-[var(--text-secondary)]"
                          data-testid="streaming-indicator"
                        >
                          <span
                            className="h-2 w-2 rounded-full bg-[var(--water)] animate-pulse"
                            aria-hidden="true"
                          />
                          <span>{activity || "Thinking…"}</span>
                        </div>
                      ) : null}

                      {meta ? (
                        <p className="text-[11px] text-[var(--text-muted)]">{meta}</p>
                      ) : null}

                      {msg.status === "failed" || msg.status === "cancelled" ? (
                        <div className="flex flex-wrap items-center gap-2 text-xs text-[var(--text-muted)]">
                          <span>
                            {msg.error ||
                              (msg.status === "cancelled" ? "Stopped." : "Reply failed.")}
                          </span>
                          {prevUser && !isRunning && !chatAttachments.some((a) => a.message_id === prevUser.id) ? (
                            <Button
                              size="sm"
                              variant="ghost"
                              onClick={() => void handleSend(prevUser.content, true)}
                            >
                              <RotateCcw className="h-3 w-3" aria-hidden="true" />
                              Retry
                            </Button>
                          ) : null}
                        </div>
                      ) : null}
                    </div>
                  );
                })}

                {contextNotice ? (
                  <p
                    role="status"
                    data-testid="context-notice"
                    className="border-t border-b border-[var(--line)] py-2 text-center text-xs text-[var(--text-muted)]"
                  >
                    {contextNotice}
                  </p>
                ) : null}

                <div ref={endRef} />
              </>
            )}
          </div>
        </div>

        {/* Docked composer */}
        {!isChatLoading && !isChatNotFound ? (
          <div ref={composerRef} data-testid="chat-composer"
            className="chat-composer shrink-0 border-t border-[var(--line)] bg-[var(--page)] px-4 py-3"
            {...media.mediaTarget(mediaDisabled)}>
            <div className="chat-composer-extras mx-auto w-full max-w-[var(--column-width)]">
              {actionError && media.files.length > 0 && <InlineAlert tone="error">{actionError}</InlineAlert>}
              <MediaUploads queue={media} label="Attach media" disabled={mediaDisabled} />
              {slash.feedback}
            </div>
            <div className="chat-composer-row mx-auto flex w-full max-w-[var(--column-width)] items-end gap-2">
              <SlashComposer
                context={{ surface: "chat", ...target, adapter: effectiveAdapter ?? undefined }}
                voiceCompanyId={activeChat?.company_id ?? null}
                model={currentModelId}
                value={draft}
                onValueChange={updateDraft}
                onRun={text => void handleSend(text)}
                onKeyDown={handleComposerKeyDown}
                readOnly={sendingMedia}
                disabled={(chatHarnessDisconnected && !dispatch) || activeChat?.archived_at != null}
                placeholder={
                  activeChat?.archived_at != null
                    ? "Unarchive this chat to send messages."
                    : phone ? "Message…" : "Message… (Enter to send, Shift+Enter for new line)"
                }
                aria-label="Chat message"
                rows={phone ? 1 : 2}
                className="flex-1 resize-none rounded-input border border-[var(--field-line)] bg-[var(--raised)] p-2 text-base placeholder:text-[var(--text-muted)] disabled:opacity-60 sm:text-sm"
              />
              {isRunning && !(dispatch && allowedDuringReply(draft.trim())) ? (
                <Button
                  variant="secondary"
                  className="min-h-11"
                  onClick={() => void handleStop()}
                  disabled={cancelChat.isPending}
                >
                  <Square className="h-3.5 w-3.5" aria-hidden="true" />
                  <span className="chat-send-label">Stop</span>
                </Button>
              ) : (
                <Button
                  variant="primary"
                  className="min-h-11"
                  onClick={() => void handleSend()}
                  disabled={
                    (!draft.trim() && !media.files.length) ||
                    sendingMedia ||
                    (chatHarnessDisconnected && !(dispatch && isChatQuery(draft.trim()))) ||
                    activeChat?.archived_at != null ||
                    createChat.isPending ||
                    sendMessage.isPending
                  }
                >
                  <Send className="h-3.5 w-3.5" aria-hidden="true" />
                  <span className="chat-send-label">Send</span>
                </Button>
              )}
            </div>
          </div>
        ) : null}
        {reading ? (
          <button
            type="button"
            className="chat-restore"
            data-testid="chat-restore"
            onClick={(e) => readingMode.restore(e.detail === 0)}
          >
            {/* Shown by the hidden composer's own dictation state (chat.css). */}
            <span className="chat-restore-voice" data-voice="recording">
              <span className="chat-restore-dot" aria-hidden="true" />
              Recording ·
            </span>
            <span className="chat-restore-voice" data-voice="transcribing">Transcribing ·</span>
            <span className="chat-restore-voice" data-voice="error">Dictation stopped ·</span>
            Show message box
            <ChevronUp className="icon" aria-hidden="true" />
          </button>
        ) : null}
      </section>

      <ConfirmSheet
        open={confirmDeleteOpen}
        onClose={() => setConfirmDeleteOpen(false)}
        title="Delete this chat?"
        body="This permanently removes the chat history and its workspace folder."
        action="Delete chat"
        calm
        onConfirm={handleDelete}
      />
    </div>
  );
}

function ChatListItem({
  chat,
  selected,
  now,
  onSelect,
}: {
  chat: StandaloneChatSummary;
  selected: boolean;
  now: number;
  onSelect: () => void;
}) {
  return (
    <Link
      to={`/chat/${chat.id}`}
      onClick={onSelect}
      className={`block min-h-11 rounded-[var(--rounded-control)] px-2.5 py-2 transition-colors ${
        selected
          ? "bg-[var(--current)] text-[var(--text)]"
          : "text-[var(--text-secondary)] hover:bg-[var(--hover)] hover:text-[var(--text)]"
      }`}
    >
      <div className="flex items-center justify-between gap-1.5">
        <span className="truncate text-xs font-medium text-[var(--text)]">{chat.title}</span>
        <span className="flex shrink-0 items-center gap-1.5 text-[11px] text-[var(--text-muted)]">
          {chat.is_running ? (
            <span
              className="h-1.5 w-1.5 rounded-full bg-[var(--water)] animate-pulse"
              aria-label="Replying"
            />
          ) : null}
          {agoWords(chat.last_message_at, now)}
        </span>
      </div>
      <div className="mt-1 flex items-center justify-between gap-2">
        <span className="truncate text-[11px] text-[var(--text-muted)]">
          {chat.last_preview || "Empty chat"}
        </span>
        <span className="shrink-0 text-[10px] text-[var(--text-muted)]">
          {chat.company_name ?? "Independent"}
        </span>
      </div>
    </Link>
  );
}
