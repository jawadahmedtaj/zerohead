import { useQueryClient } from "@tanstack/react-query";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type CSSProperties } from "react";
import { Navigate, useLocation, useNavigate, useNavigationType, useParams, useSearchParams } from "react-router";
import { newChatKey, useBotChats, useBotSettings, useCreateThread, useOpenBotChat } from "../api/botChats";
import { hearBot } from "../api/events";
import { useAgents, useCompanies, useCreateAgent, useHarnesses, useHarnessModels, useInbox, useKnownAgents, useMarkInboxReadForTarget, useStandaloneChats } from "../api/hooks";
import { useApi } from "../api/provider";
import { hasBotCharacter, hasBotChats, hasChatParity, hasChatWriter, hasHandoffs } from "../api/serverInfo";
import type { AgentId, CompanyId, TaskId } from "../api/types";
import type { PanelFold } from "../components/bots/BotPanel";
import { BotRail } from "../components/bots/BotRail";
import { NewBotSheet } from "../components/bots/NewBotSheet";
import type { BotTool, Go, Loadable, NewBot, RailPlace } from "../components/bots/types";
import { LoadingState } from "../components/ui";
import { assistantsPath, chatPath, readChatAddress } from "../lib/botChats/address";
import { chatKey } from "../lib/botChats/drafts";
import { keepList, keptList, wasRead } from "../lib/botChats/kept";
import { newBotParams } from "../lib/botChats/newBot";
import { botRow } from "../lib/botChats/rows";
import { useMedia } from "../lib/botChats/useMedia";
import { useHeldDrafts, useOutbox } from "../lib/botChats/useStores";
import { formatErrorMessage } from "../lib/errors";
import { ADAPTER_LABELS } from "../lib/format";
import { AGENT_TOOLS_PATH } from "../lib/harness";
import { fallbackHarnessCatalog } from "../lib/models";
import { agentDisplayName } from "../lib/team";
import { useAgentsState } from "../lib/useAgentsState";
import { useNow } from "../lib/useNow";
import { usePhone } from "../lib/usePhone";
import { useSwitchCompany } from "../lib/useSwitchCompany";
import { useSwitchView } from "../lib/useSwitchView";
import { AskedOpen } from "./chats/AskedOpen";
import { Conversation, Gone } from "./chats/Conversation";
import { ArchivedOver, ResultsOver } from "./chats/Over";
import { Panel } from "./chats/Panel";
import { PanelEdge, usePanelWidth } from "./chats/PanelEdge";
import { linkTo, type GoTo } from "./chats/places";
import { SearchHits } from "./chats/SearchHits";
import { useBotModel } from "./chats/useBotModel";
import "./chats/chats.css";

/**
 * Chats (`plan/51` §3): the bots, one conversation, and what belongs to the bot, side by side, or one
 * at a time on a phone. The address says what is open, so Back closes it.
 */
export function BotChatsPage() {
  const { connection, activeCompanyId } = useApi();
  const { agentId, taskId } = useParams();
  // What a computer can do is known once it answered, and stays known while the connection is gone.
  const [server, setServer] = useState(connection.server);
  if (connection.server && connection.server !== server) setServer(connection.server);
  if (!server) return <LoadingState label="Loading chats…" />;
  if (!hasBotChats(server)) return <Navigate to={assistantsPath({ agentId, taskId })} replace />;
  if (!activeCompanyId) return null;
  return <Chats key={activeCompanyId} companyId={activeCompanyId} />;
}

const PANEL = "zerohead.bot_panel";
const SEARCH_MS = 300;

/** Whether the panel stands beside the chat on this device. Open, until he closes it. */
function usePanelChoice(): [boolean, (open: boolean) => void] {
  const [open, setOpen] = useState(() => {
    try {
      return localStorage.getItem(PANEL) !== "closed";
    } catch {
      return true;
    }
  });
  return [
    open,
    (next) => {
      setOpen(next);
      try {
        localStorage.setItem(PANEL, next ? "open" : "closed");
      } catch {
        // The choice then lasts as long as the page.
      }
    },
  ];
}

interface FromState {
  /** He came with the switch between Chats and Workspace. */
  kept?: boolean;
  focusBox?: boolean;
  said?: string;
}

function Chats({ companyId }: { companyId: CompanyId }) {
  const { connection, activeRemoteId } = useApi();
  const navigate = useNavigate();
  const location = useLocation();
  const params = useParams();
  const [query] = useSearchParams();
  const phone = usePhone();
  const narrow = useMedia("(max-width: 999.98px)");
  const now = useNow(true, 30_000);
  const connected = connection.state === "connected";

  const address = useMemo(() => readChatAddress(params, query), [params, query]);
  const { agentId, taskId: threadId, view } = address;
  const go = useCallback<GoTo>((path, options) => void navigate(path, options), [navigate]);
  const from = (location.state ?? {}) as FromState;

  // ---- The list ----

  const list = useBotChats(companyId);
  const agentsQuery = useAgents(companyId);
  const agents = agentsQuery.data;
  const known = useKnownAgents(companyId).data;
  const names = useMemo<ReadonlyMap<AgentId, string>>(
    () => new Map((known ?? []).map((agent) => [agent.id, agentDisplayName(agent)])),
    [known],
  );
  const prefix = chatKey(activeRemoteId, companyId, "");
  const held = useHeldDrafts(prefix);
  const bots = list.data?.bots;
  const rows = useMemo(() => (bots ?? []).map((bot) => botRow(bot, held, now, threadId)), [bots, held, now, threadId]);
  const companies = useCompanies().data ?? [];
  const switchCompany = useSwitchCompany();
  const switchView = useSwitchView();
  const needsYou = useInbox(companyId).data?.needs_count ?? 0;
  const state = useAgentsState(companyId).result;
  const listKey = `${activeRemoteId ?? "local"}/${companyId}`;
  const [openThreads, setOpenThreads] = useState(() => keptList(listKey).open);

  // Typed into the box at once, and into the address when he pauses: Back then leaves the search.
  const [search, setSearch] = useState(address.search ?? "");
  const written = useRef(address.search ?? "");
  useEffect(() => {
    const now = address.search ?? "";
    if (now !== written.current) {
      written.current = now;
      setSearch(now);
    }
  }, [address.search]);
  const latest = useRef(address);
  latest.current = address;
  useEffect(() => {
    if (search === written.current) return;
    const timer = setTimeout(() => {
      written.current = search;
      go(chatPath({ ...latest.current, search }), { replace: true });
    }, SEARCH_MS);
    return () => clearTimeout(timer);
  }, [go, search]);
  const searched = address.search;

  const [newBot, setNewBot] = useState(false);

  const oldChats = useStandaloneChats(true, hasChatParity(connection.server));
  function railLink(place: RailPlace): Go {
    switch (place.to) {
      case "bot":
        return linkTo(go, chatPath({ agentId: place.agent_id, search: searched }));
      case "thread":
        return linkTo(go, chatPath({ agentId: place.agent_id, taskId: place.task_id, search: searched }));
      case "needs":
        return linkTo(go, "/inbox");
      case "company_memory":
        return linkTo(go, "/memory");
      case "old_chats":
        return hasChatWriter(connection.server) || oldChats.data?.length ? linkTo(go, "/chat") : {};
      case "routines":
        return linkTo(go, "/routines");
      case "spending":
        return linkTo(go, "/budgets");
      case "settings":
        return linkTo(go, "/settings");
    }
  }

  // ---- The chat ----

  const bot = agentId ? bots?.find((one) => one.agent_id === agentId) : undefined;
  // A company with very many threads gets its list without the oldest ones. Asked alone, this bot
  // has room for more. What still does not fit is found with the search.
  const queryClient = useQueryClient();
  const left = bot?.more_threads ?? 0;
  const askedMore = useRef("");
  useEffect(() => {
    const ask = `${agentId}:${left}`;
    if (!left || askedMore.current === ask) return;
    askedMore.current = ask;
    hearBot(queryClient, companyId, agentId);
  }, [agentId, companyId, left, queryClient]);
  const agent = known?.find((one) => one.id === agentId);
  const model = useBotModel(agent);
  const { mainId, opening, trouble: openTrouble, again } = useMainChat(companyId, agentId, bot, connected && !threadId);
  // The main chat has the address of its bot, whoever wrote the longer one.
  const isMain = !threadId || threadId === bot?.task_id;
  const chatId = isMain ? mainId : threadId;
  // What came to the Inbox from this chat, and only asked to be read, is read here.
  useMarkInboxReadForTarget(companyId, bot && chatId ? { task_id: chatId } : {});
  const outbox = useOutbox();
  // A new object asks again, as for the same result pressed twice.
  const { at: atSeq } = address;
  // Back, and the switch, bring him to where he read and not again to the message he once opened.
  const back = useNavigationType() === "POP" || from.kept === true;
  const at = useMemo(
    () => (atSeq === undefined || (back && chatId && wasRead(chatKey(activeRemoteId, companyId, chatId))) ? undefined : { seq: atSeq }),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [atSeq, location.key],
  );

  const [panelChoice, setPanelChoice] = usePanelChoice();
  const [panelWidth, setPanelWidth] = usePanelWidth();
  // What he opened in the panel stays open with the next bot.
  const [folds, setFolds] = useState<readonly PanelFold[]>([]);
  // The work of another bot stands where the panel does, and that one comes back with Back.
  const work = bot && chatId && hasHandoffs(connection.server) ? address.work : undefined;
  const panelOpen = Boolean(bot) && !work && (narrow ? address.panel === true : panelChoice);
  const panelOver = narrow && panelOpen;
  const covered = panelOver || view !== undefined || (narrow && work !== undefined);
  const here = { agentId, ...(isMain ? {} : { taskId: threadId }), search: searched };

  /** Back to the chat: where he came from when that was it, else its own address. */
  function uncover() {
    if (location.key !== "default" && (location.state as { over?: boolean } | null)?.over) void navigate(-1);
    else go(chatPath(here), { replace: true });
  }
  const openPanel = () => go(chatPath({ ...here, panel: true }), { state: { over: true } });

  const createThread = useCreateThread();
  const startingThread = useRef(false);
  function newThread(withBot: AgentId) {
    if (startingThread.current) return;
    startingThread.current = true;
    createThread
      .mutateAsync({ company_id: companyId, agent_id: withBot, key: newChatKey() })
      .then(({ chat }) => go(chatPath({ agentId: withBot, taskId: chat.task_id, search: searched }), { state: { focusBox: true } }))
      .catch((error: unknown) => setNotice(formatErrorMessage(error, "The thread could not be started.")))
      .finally(() => {
        startingThread.current = false;
      });
  }
  const [notice, setNotice] = useState<string | null>(null);

  // On a phone one screen takes the place of another, so the focus goes with it.
  const root = useRef<HTMLDivElement>(null);
  // The list is where he left it when he comes back from Workspace.
  const listed = rows.length > 0;
  useLayoutEffect(() => {
    const scroller = listed ? root.current?.querySelector(".bot-list") : null;
    if (!scroller) return;
    scroller.scrollTop = keptList(listKey).top;
    const note = () => keepList(listKey, { top: scroller.scrollTop });
    scroller.addEventListener("scroll", note, { passive: true });
    return () => scroller.removeEventListener("scroll", note);
  }, [listKey, listed]);
  const screen = `${agentId ?? ""}/${threadId ?? ""}/${view ?? ""}/${panelOver}`;
  const before = useRef(screen);
  useEffect(() => {
    if (before.current === screen) return;
    before.current = screen;
    if (!phone || from.focusBox) return;
    const shown = root.current?.querySelector<HTMLElement>(
      panelOver ? ".panel-back" : view ? ".chats-over" : agentId ? ".chats-chat" : ".bot-rail .bot-row",
    );
    shown?.focus({ preventScroll: true });
  }, [agentId, from.focusBox, panelOver, phone, screen, view]);

  if (threadId && bot?.task_id === threadId) {
    return <Navigate to={chatPath({ ...address, taskId: undefined })} replace />;
  }

  const middle = () => {
    if (!agentId) {
      return (
        <div className="chats-empty">
          <p>{rows.length > 0 ? "Choose a bot on the left." : "Your chats will be here."}</p>
        </div>
      );
    }
    if (!bot) {
      if (list.data) {
        if (!list.data.ready) return <div className="chats-empty"><p>Chats could not be prepared yet.</p></div>;
        return <Gone words="This bot is gone, or it can’t chat." button="All chats" go={linkTo(go, chatPath({ search: searched }))} />;
      }
      return list.isError ? (
        <div className="chats-empty" role="alert">
          <p>This chat could not be loaded.</p>
          <button type="button" className="btn" onClick={() => void list.refetch()}>Try again</button>
        </div>
      ) : (
        <div className="chats-empty"><p role="status">Loading the chat…</p></div>
      );
    }
    if (!chatId) {
      if (bot.closed) {
        return <Gone words={`Nothing was said with ${bot.name} here.`} button="All chats" go={linkTo(go, chatPath({ search: searched }))} />;
      }
      return (
        <div className="chats-empty" role={openTrouble ? "alert" : undefined}>
          {openTrouble ? (
            <>
              <p>{openTrouble}</p>
              <button type="button" className="btn" onClick={again}>Try again</button>
            </>
          ) : (
            <p role="status">{opening || connected ? `Opening the chat with ${bot.name}…` : "Waiting for the connection…"}</p>
          )}
        </div>
      );
    }
    return (
      <Conversation
        key={chatId}
        companyId={companyId}
        bot={bot}
        agent={agent}
        agents={agents ?? []}
        names={names}
        model={model}
        taskId={chatId}
        chatKey={chatKey(activeRemoteId, companyId, chatId)}
        outbox={outbox}
        now={now}
        at={at}
        covered={covered}
        focusBox={from.focusBox === true}
        back={back}
        said={from.said}
        search={searched}
        panelOpen={panelOpen}
        onPanel={() => {
          if (narrow) openPanel();
          else if (work) {
            setPanelChoice(true);
            go(chatPath(here), { replace: true });
          }
          else setPanelChoice(!panelChoice);
        }}
        onBack={() => go(chatPath({ search: searched }))}
        go={go}
      />
    );
  };

  const over = { companyId, now, search: searched, go, onBack: uncover };
  return (
    <div
      ref={root}
      className="chats"
      data-chat={agentId ? "" : undefined}
      data-panel={panelOver ? "over" : undefined}
      data-work={work && narrow ? "over" : undefined}
    >
      <BotRail
        bots={rows}
        state={list.data ? undefined : list.isError ? "failed" : "loading"}
        onRetry={() => void list.refetch()}
        notice={
          list.data?.ready === false ? (
            <p>
              Chats could not be prepared when zerohead started. It tries again the next time it starts. Nothing else
              changed, and your agents are in Workspace.
            </p>
          ) : undefined
        }
        now={now}
        current={agentId ? (isMain ? { to: "bot", agent_id: agentId } : { to: "thread", agent_id: agentId, task_id: threadId! }) : undefined}
        link={railLink}
        onView={switchView}
        search={search}
        onSearch={setSearch}
        searchResults={
          searched && search.trim() ? <SearchHits companyId={companyId} search={searched} mainOf={bots ?? []} now={now} go={go} /> : undefined
        }
        onNewBot={() => setNewBot(true)}
        onNewThread={connected ? newThread : undefined}
        needsYou={needsYou}
        line={state ? { needsYou: state.state === "needs" || state.state === "stopped", running: state.running.length > 0 } : undefined}
        companies={companies}
        companyId={companyId}
        onCompany={(id) => switchCompany(id)}
        openThreads={openThreads}
        onToggleThreads={(id) => {
          const open = openThreads.includes(id) ? openThreads.filter((one) => one !== id) : [...openThreads, id];
          setOpenThreads(open);
          keepList(listKey, { open });
        }}
      />
      <div
        className="chats-main"
        data-sized={panelWidth === null ? undefined : ""}
        style={panelWidth === null ? undefined : ({ "--panel-width": `${panelWidth}px` } as CSSProperties)}
      >
        <div className="chats-middle">
          {middle()}
          {notice ? (
            <div className="chats-said" role="alert">
              <span>{notice}</span>
              <button type="button" className="btn btn-plain" onClick={() => setNotice(null)}>Close</button>
            </div>
          ) : null}
          {bot && view === "results" ? <ResultsOver {...over} bot={bot} /> : null}
          {bot && view === "archived" ? <ArchivedOver {...over} bot={bot} /> : null}
        </div>
        {!narrow && (panelOpen || (bot && work)) ? <PanelEdge width={panelWidth} onWidth={setPanelWidth} /> : null}
        {bot && work ? (
          <AskedOpen
            companyId={companyId}
            agentId={bot.agent_id}
            threadId={isMain ? undefined : threadId}
            handoffId={work}
            agents={known ?? []}
            names={names}
            from={isMain ? `${bot.name}’s chat` : (bot.threads.find((one) => one.task_id === threadId)?.title ?? "the thread")}
            covers={narrow}
            search={searched}
            go={go}
            onBack={uncover}
          />
        ) : null}
        {bot && panelOpen ? (
          <Panel
            key={bot.agent_id}
            companyId={companyId}
            bot={bot}
            agent={agent}
            model={model}
            threadId={isMain ? undefined : threadId}
            now={now}
            search={searched}
            go={go}
            onClose={() => (narrow ? uncover() : setPanelChoice(false))}
            openFolds={folds}
            onToggleFold={(id) => setFolds(folds.includes(id) ? folds.filter((one) => one !== id) : [...folds, id])}
            onNewThread={bot.closed ? undefined : () => newThread(bot.agent_id)}
          />
        ) : null}
      </div>
      <NewBotIn
        companyId={companyId}
        open={newBot}
        onOpenChange={setNewBot}
        go={go}
        onMade={(id) => go(chatPath({ agentId: id }))}
      />
    </div>
  );
}

/** The bot's main chat. It is made the first time it is opened, once, and that starts nothing. */
function useMainChat(companyId: CompanyId, agentId: AgentId | undefined, bot: { task_id?: TaskId; closed?: string } | undefined, enabled: boolean) {
  const open = useOpenBotChat();
  const [made, setMade] = useState<{ agent: AgentId; id?: TaskId; trouble?: string } | null>(null);
  const asked = useRef<AgentId | null>(null);
  const { mutateAsync } = open;
  const needed = enabled && Boolean(agentId && bot && !bot.task_id && !bot.closed);
  const ask = useCallback(
    (id: AgentId) => {
      asked.current = id;
      setMade(null);
      mutateAsync({ company_id: companyId, agent_id: id }).then(
        ({ chat }) => setMade({ agent: id, id: chat.task_id }),
        (error: unknown) => setMade({ agent: id, trouble: formatErrorMessage(error, "The chat could not be opened.") }),
      );
    },
    [companyId, mutateAsync],
  );
  useEffect(() => {
    if (needed && agentId && asked.current !== agentId) ask(agentId);
  }, [agentId, ask, needed]);
  const mine = made?.agent === agentId ? made : null;
  return {
    mainId: bot?.task_id ?? mine?.id,
    opening: open.isPending,
    trouble: mine?.trouble,
    again: () => agentId && ask(agentId),
  };
}

/** The sheet with the connected tools. They are asked for when it is first opened. */
function NewBotIn({
  companyId,
  open,
  onOpenChange,
  go,
  onMade,
}: {
  companyId: CompanyId;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  go: GoTo;
  onMade: (agentId: AgentId) => void;
}) {
  const harnesses = useHarnesses();
  const catalogs = useHarnessModels(undefined, open).data;
  const create = useCreateAgent();
  const settings = useBotSettings();
  const character = hasBotCharacter(useApi().connection.server);
  const { data, isError, refetch } = harnesses;
  const tools = useMemo<Loadable<BotTool>>(() => {
    if (!data) return isError ? "failed" : "loading";
    return data
      .filter((tool) => tool.state === "connected")
      .map(({ harness }) => {
        const found = catalogs?.find((catalog) => catalog.harness === harness);
        return {
          harness,
          label: ADAPTER_LABELS[harness],
          models: found?.models.length ? found.models : fallbackHarnessCatalog(harness).models,
        };
      });
  }, [catalogs, data, isError]);

  async function make(bot: NewBot) {
    const agent = await create.mutateAsync({ ...newBotParams(companyId, bot), introduce: true });
    if (character && bot.look) {
      const voice = bot.tone ? { voice: { tone: bot.tone, words: "" } } : {};
      // The bot exists already. Without this it only has the look of its ID.
      await settings.mutateAsync({ company_id: companyId, agent_id: agent.id, look: bot.look, ...voice }).catch(() => {});
    }
    onMade(agent.id);
  }

  return (
    <NewBotSheet
      open={open}
      onOpenChange={onOpenChange}
      tools={tools}
      onRetryTools={() => void refetch()}
      plain={!character}
      agentTools={linkTo(go, AGENT_TOOLS_PATH)}
      onCreate={make}
    />
  );
}
