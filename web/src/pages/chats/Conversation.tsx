import { useQueryClient } from "@tanstack/react-query";
import { useCallback, useEffect, useMemo, useRef, useState, type DragEvent, type ReactNode } from "react";
import {
  newChatKey,
  useArchiveThread,
  useAskSummary,
  useBotChat,
  useBotSettings,
  useBringOver,
  useContinueAsWork,
  useCreateThread,
  useDeleteThread,
  useDismissResult,
  useEntryText,
  useLooking,
  useReadBotChat,
  useRenameThread,
  useRestoreThread,
  useRetryReply,
  useRetryWork,
  useSetThreadStart,
  useStarEntry,
  useStartFresh,
  useStopBotChat,
  useStopWork,
  useTakeBack,
} from "../../api/botChats";
import { useBotFiles, useResolveBotFile } from "../../api/botFiles";
import { queryKeys } from "../../api/events";
import { useAnswerInbox, useCancelRun, useRunLog, useUpdateAgent } from "../../api/hooks";
import { useApi } from "../../api/provider";
import { hasHandoffs } from "../../api/serverInfo";
import {
  isApiError,
  type AdapterKind,
  type Agent,
  type AgentId,
  type Approval,
  type BotEntry,
  type BotOpenWork,
  type BotWait,
  type BotWork,
  type CompanyId,
  type RunId,
  type TaskId,
  type ThreadFrom,
} from "../../api/types";
import { BotFileSheet } from "../../components/agent/BotFileSheet";
import { AttachmentGallery } from "../../components/attachments/AttachmentGallery";
import { BotTranscript } from "../../components/bots/BotTranscript";
import { BringOverSheet, type Bring } from "../../components/bots/BringOverSheet";
import { threadWord } from "../../components/bots/botList";
import { ChatHead } from "../../components/bots/ChatHead";
import type { ChatAct, ChatEntry, ChatPlace, ChatStatus, EntryOf } from "../../components/bots/chatTypes";
import { hasOpenRequest } from "../../components/bots/chatWords";
import type { EntryTools } from "../../components/bots/Entry";
import { GoTo as GoLink } from "../../components/bots/GoTo";
import type { Go, MenuChoice } from "../../components/bots/types";
import { ConfirmSheet } from "../../components/ConfirmSheet";
import { UiBlockStream } from "../../components/ui-blocks";
import { fileOf, fileQuestions, textDiff, type FileQuestion } from "../../lib/botFiles";
import { chatPath } from "../../lib/botChats/address";
import { aroundMapper, closedHold, entryMapper, stillOut, type FileAsk, type NeedAsk } from "../../lib/botChats/entries";
import { askGrouper, drawnSeq, nameIn, withoutQuestions } from "../../lib/botChats/handoffs";
import { keptPlace } from "../../lib/botChats/kept";
import { replySteps } from "../../lib/botChats/live";
import type { Outbox } from "../../lib/botChats/outbox";
import { botMood, THREAD_MOOD } from "../../lib/botChats/mood";
import { botState, doingWords, threadAsBot, workKey, type WireBot } from "../../lib/botChats/rows";
import { threadStart } from "../../lib/botChats/start";
import { drafts, useOutMessages, useWriting } from "../../lib/botChats/useStores";
import { waitHold, waitLine } from "../../lib/botChats/wait";
import { formatErrorMessage } from "../../lib/errors";
import { usePhone } from "../../lib/usePhone";
import { useReadingMode } from "../../lib/useReadingMode";
import { ChatBox } from "./ChatBox";
import { LiveWords, useLive } from "./Live";
import { useHeadMood } from "./useHeadMood";
import { linkOver, linkTo, outsidePath, type GoTo } from "./places";
import { ApproveIn, LineSheet, ModelSheet, openWords, StopSheet, TaskSheet } from "./sheets";
import { useBotModel, type BotModel } from "./useBotModel";
import { ApprovalCard, NeedOf, useNeeds, type AskedRequestProps } from "./AskedRequest";
import { useAsked } from "./useAsked";
import { useHasParity, useParity } from "./useParity";

export interface ConversationProps {
  companyId: CompanyId;
  bot: WireBot;
  agent?: Agent;
  agents: readonly Agent[];
  names: ReadonlyMap<AgentId, string>;
  /** What the bot itself is set to. A chat can have a choice of its own. */
  model: BotModel;
  taskId: TaskId;
  /** Its name in the drafts and the outbox. */
  chatKey: string;
  outbox: Outbox;
  now: number;
  /** The entry the address asks for. A new object asks again. */
  at?: { seq: number };
  /** Something lies over the chat: nothing in it is read. */
  covered: boolean;
  /** The message box gets the focus, as after New thread. */
  focusBox: boolean;
  /** He comes back to this chat, so it is where he left it. */
  back: boolean;
  /** What was done on the way here, as archiving a thread. */
  said?: string;
  /** The search stays in the address while other chats are opened. */
  search?: string;
  panelOpen: boolean;
  onPanel: () => void;
  onBack: () => void;
  go: GoTo;
}

type Open =
  | { what: "approve"; id: string }
  | { what: "stop"; task_id: TaskId; run_id?: RunId }
  | { what: "stop_work"; id: string; title: string }
  | { what: "fresh" | "rename" | "delete" | "model" }
  | { what: "archive"; open: BotOpenWork }
  | { what: "bring"; task_id: TaskId; text: string; key: string; seen?: number; /** The bot waits for it. */ result_id?: string }
  | { what: "task"; text: string }
  | { what: "file"; question: FileQuestion };

/** The finished answers of a thread: what was said in it, and what work in it came to. */
const isAnswer = (entry: BotEntry) =>
  entry.kind === "reply" || (entry.kind === "result" && entry.run?.status === "succeeded");

/** How long what was read is gathered before the computer is told. */
const READ_MS = 400;
const PAGE = 50;

/** One conversation: its messages, its box, and everything that can be done in it. Give it a key per chat. */
export function Conversation(props: ConversationProps) {
  const { companyId, bot, agent, taskId, chatKey, outbox, now, go, search, covered } = props;
  const name = bot.name;
  const agentId = bot.agent_id;
  const { client, connection } = useApi();
  const queryClient = useQueryClient();
  const phone = usePhone();
  const connected = connection.state === "connected";

  const page = useBotChat(companyId, taskId);
  const chat = page.data?.chat;
  const wire = page.data?.entries;
  const isMain = chat ? chat.is_main : bot.task_id === taskId;

  // A chat that was opened before may lack what came since. It is asked first, so the place of
  // "New" is right and nothing moves under the eyes. Without a connection the old one is shown.
  const [settled, setSettled] = useState(() => {
    const row = bot.task_id === taskId ? bot : bot.threads.find((thread) => thread.task_id === taskId);
    return !page.data || !row || (page.data.entries.at(-1)?.seq ?? 0) >= row.last_seq || page.data.has_after;
  });
  if (!settled && (!page.isFetching || !connected)) setSettled(true);

  // ---- What is drawn ----

  // Only of this chat: an entry of another one can have the same number.
  const [whole, setWhole] = useState<ReadonlyMap<number, string>>(() => new Map());
  const threads = useMemo(() => new Map(bot.threads.map((thread) => [thread.task_id, thread])), [bot.threads]);
  const model = useBotModel(agent, chat?.model, chat?.adapter_override);
  // A message the tool can't take fails the same way again.
  const retry = wire?.some((entry) => entry.seq === chat?.retry_seq && entry.run?.refusal) ? undefined : chat?.retry_seq;
  const [mapEntries] = useState(entryMapper);
  const [mapAround] = useState(aroundMapper);
  const [group] = useState(askGrouper);
  const canAsk = hasHandoffs(connection.server);
  const lines = useMemo(() => (wire && canAsk ? withoutQuestions(wire) : wire), [canAsk, wire]);
  const mapped = useMemo(
    () => (lines ? group(mapEntries(lines, { bot: name, now, names: props.names, threads, whole, ...(retry !== undefined ? { retry } : {}) })) : undefined),
    // `now` is only for a time that a waiting thread names, and that thread changes when it comes.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [group, mapEntries, lines, name, props.names, threads, whole, retry],
  );

  const reply = chat?.reply;
  const log = useRunLog(companyId, reply?.id ?? null).data;
  const hasParity = useHasParity();
  const { live, onWords } = useLive(hasParity, { reply, log, wire, generation: chat?.generation });

  const messages = useOutMessages(outbox, chatKey);
  useEffect(() => {
    if (wire) outbox.settled(chatKey, stillOut(messages, wire));
  }, [chatKey, messages, outbox, wire]);

  const files = useBotFiles(companyId, agentId, !bot.closed).data ?? undefined;
  const fileAsks = useMemo(() => suggestions(files, wire, isMain), [files, isMain, wire]);

  // What the bots it asked need from the owner stands here too. It is the same request as in Needs you.
  const asks = useMemo(() => (canAsk ? (wire ?? []).flatMap((entry) => (entry.kind === "handoff" && entry.handoff ? [entry.handoff] : [])) : []), [canAsk, wire]);
  const needs = useNeeds(companyId, asks, props.names, canAsk);
  const needAsks = useMemo<readonly NeedAsk[]>(
    () => [
      ...needs.map(({ item, bot: who, ask }) => ({
        item,
        bot: who,
        after: drawnSeq(mapped ?? [], wire?.findLast((entry) => entry.kind === "handoff" && entry.handoff?.id === ask.id)?.seq ?? 0),
      })),
      // Asked deeper down in the work: this chat's message box does not answer another bot.
      ...(canAsk ? (chat?.asks ?? []) : [])
        .filter((item) => item.agent_id && item.agent_id !== agentId && !item.done_at && !needs.some((need) => need.item.id === item.id))
        .map((item) => ({ item, bot: nameIn(props.names, item.agent_id!) })),
    ],
    [agentId, canAsk, chat?.asks, mapped, needs, props.names, wire],
  );

  const limitShown = chat?.wait?.why === "run_limit";
  const entries = useMemo(
    () =>
      mapped && lines && chat
        ? mapAround(mapped, lines, name, {
            asks: chat.asks,
            needs: needAsks,
            files: fileAsks,
            limitShown,
            live,
            out: messages,
            has_before: page.data!.has_before,
            has_after: page.data!.has_after,
          })
        : undefined,
    [chat, fileAsks, limitShown, lines, live, mapAround, mapped, messages, name, needAsks, page.data],
  );

  // ---- Where it is read ----

  const { loadOlder, loadNewer, showAround, showNewest } = page;
  const older = usePart(loadOlder);
  const newer = usePart(loadNewer);
  const newest = usePart(showNewest);
  const [target, setTarget] = useState<{ seq: number }>();
  const [sent, setSent] = useState(0);
  const loaded = useRef(wire);
  loaded.current = wire;

  const find = useCallback(
    async (seq: number) => {
      try {
        if (!loaded.current?.some((entry) => entry.seq === seq)) await showAround(seq);
        setTarget({ seq });
      } catch (error) {
        setTarget(undefined);
        setTrouble(formatErrorMessage(error, "That message could not be loaded."));
      }
    },
    [showAround],
  );
  // A message in a group is found at the place of the group.
  const targetSeq = target && drawnSeq(mapped ?? [], target.seq);
  const shownTarget = useMemo(() => (target && targetSeq !== undefined ? { seq: targetSeq } : undefined), [target, targetSeq]);
  const { at } = props;
  const [found, setFound] = useState<typeof at>(undefined);
  useEffect(() => {
    if (!at || !connected) return;
    let gone = false;
    void find(at.seq).then(() => !gone && setFound(at));
    return () => {
      gone = true;
    };
  }, [at, connected, find]);
  // Until the message is there the chat is not shown at its end first. Once shown it stays.
  const [ready, setReady] = useState(false);
  if (!ready && settled && (!at || found === at || !connected)) setReady(true);

  const read = useReadBotChat();
  const sendRead = useRef(read.mutate);
  sendRead.current = read.mutate;
  const seen = useRef({ to: 0, told: 0, timer: undefined as ReturnType<typeof setTimeout> | undefined });
  const lastRead = chat?.last_read_seq ?? 0;
  const tellRead = useCallback(() => {
    const now = seen.current;
    clearTimeout(now.timer);
    now.timer = undefined;
    if (now.to <= now.told) return;
    now.told = now.to;
    sendRead.current({ company_id: companyId, task_id: taskId, through_seq: now.to });
  }, [companyId, taskId]);
  const noteRead = (seq: number) => {
    const to = Math.floor(seq);
    if (to <= Math.max(lastRead, seen.current.to)) return;
    seen.current.to = to;
    if (!covered) seen.current.timer ??= setTimeout(tellRead, READ_MS);
  };
  useEffect(() => {
    if (!covered) tellRead();
  }, [covered, tellRead]);
  useEffect(
    () => () => {
      if (seen.current.timer) tellRead();
    },
    [tellRead],
  );

  useLooking(companyId, taskId, !covered);

  const paneRef = useRef<HTMLDivElement>(null);
  const boxRef = useRef<HTMLDivElement>(null);
  const rootRef = useRef<HTMLElement>(null);
  const [kept] = useState(() => keptPlace(chatKey, props.back));
  const reading = useReadingMode({
    enabled: phone && Boolean(entries) && !covered,
    blocked: false,
    paneRef,
    composerRef: boxRef,
    chromeAbove: () => [".chat-top", ".chat-only"].map((part) => rootRef.current?.querySelector<HTMLElement>(`:scope > ${part}`) ?? null),
  });
  const focusBox = () => boxRef.current?.querySelector("textarea")?.focus();
  const wantsBox = props.focusBox;
  useEffect(() => {
    if (wantsBox) focusBox();
  }, [wantsBox]);

  // ---- What is done ----

  const [open, setOpen] = useState<Open | null>(null);
  const [said, setSaid] = useState<{ words: string; go?: Go; button?: string } | null>(props.said ? { words: props.said } : null);
  const [trouble, setTrouble] = useState<string | null>(null);
  const close = () => setOpen(null);
  /** Something small that needs no question. What goes wrong is said above the box. */
  const act = useCallback(async (action: () => Promise<unknown>, fallback: string) => {
    setSaid(null);
    setTrouble(null);
    try {
      await action();
    } catch (error) {
      setTrouble(formatErrorMessage(error, fallback));
    }
  }, []);

  const createThread = useCreateThread();
  const star = useStarEntry();
  const takeBack = useTakeBack();
  const stop = useStopBotChat();
  const stopWork = useStopWork();
  const retryWork = useRetryWork();
  const dismissResult = useDismissResult();
  const continueAsWork = useContinueAsWork();
  const cancelRun = useCancelRun();
  const again = useRetryReply();
  const fresh = useStartFresh();
  const rename = useRenameThread();
  const archive = useArchiveThread();
  const restore = useRestoreThread();
  const remove = useDeleteThread();
  const setStart = useSetThreadStart();
  const askSummary = useAskSummary();
  const bringOver = useBringOver();
  const settings = useBotSettings();
  const answer = useAnswerInbox();
  const updateAgent = useUpdateAgent();
  const resolveFile = useResolveBotFile();
  const entryText = useEntryText();
  const asked = useAsked({ companyId, names: props.names, go });
  const here = { company_id: companyId, task_id: taskId };
  const mainPath = chatPath({ agentId, search });

  const starting = useRef(false);
  const newThread = (from?: ThreadFrom) =>
    act(async () => {
      if (starting.current) return;
      starting.current = true;
      try {
        const made = await createThread.mutateAsync({ company_id: companyId, agent_id: agentId, key: newChatKey(), ...(from ? { from } : {}) });
        go(chatPath({ agentId, taskId: made.chat.task_id, search }), { state: { focusBox: true } });
      } finally {
        starting.current = false;
      }
    }, "The thread could not be started.");
  const agentsById = useMemo(() => new Map(props.agents.map((one) => [one.id, one])), [props.agents]);
  const canStart = isMain && !bot.closed;
  const parity = useParity({
    on: hasParity, companyId, taskId, chatKey, name, agent, own: props.model, model, chat, wire, canStart, now, search, go, act,
    closed: Boolean(bot.closed), onSaid: setSaid,
  });
  /** For the message box: what was dropped anywhere on the chat, and the files of a message he takes out. */
  const [added, setAdded] = useState<readonly File[]>();
  const drop = {
    onDragOver: (event: DragEvent) => event.dataTransfer.types.includes("Files") && event.preventDefault(),
    onDrop: (event: DragEvent) => {
      if (event.dataTransfer.files.length === 0) return;
      event.preventDefault();
      if (chat && !chat.closed && !bot.closed && chat.archived_at === undefined) setAdded([...event.dataTransfer.files]);
    },
  };

  /** All the words of an entry, also when only its start is here. */
  const wordsOf = async (entry: BotEntry): Promise<string> => {
    const known = entry.task_id === taskId ? whole.get(entry.seq) : undefined;
    if (known !== undefined || !entry.more) return known ?? entry.text ?? "";
    return entryText.mutateAsync({ company_id: companyId, task_id: entry.task_id, seq: entry.seq });
  };
  const showWhole = (entry: BotEntry) =>
    act(async () => {
      const text = await wordsOf(entry);
      setWhole((old) => new Map(old).set(entry.seq, text));
    }, "The rest could not be loaded.");

  /** The work behind a line of a card, as it is now. */
  const workOf = (id: string): BotWork | undefined =>
    threads.get(id)?.work ?? wire?.flatMap((entry) => entry.work ?? []).findLast((work) => workKey(work) === id);

  /** Opens the sheet with one message, or with the last finished reply of a thread. */
  const bring = (from: TaskId, seq?: number) =>
    act(async () => {
      let list = from === taskId ? (wire ?? []) : [];
      let now = chat;
      if (from !== taskId || page.data?.has_after) {
        const newestPage = await client.rpc("bot_chats.entries", { company_id: companyId, task_id: from, limit: PAGE });
        list = newestPage.entries;
        now = newestPage.chat;
      }
      const entry =
        seq !== undefined ? wire?.find((one) => one.seq === seq) : list.findLast((one) => isAnswer(one) && one.generation === now?.generation);
      const work = now?.work;
      setOpen({
        what: "bring",
        task_id: from,
        text: entry ? await wordsOf(entry) : "",
        key: newChatKey(),
        seen: now?.last_seq,
        ...(work?.held && work.id ? { result_id: work.id } : {}),
      });
    }, "The answer could not be loaded.");

  const onBring = async ({ text, to_memory, always }: Bring) => {
    if (open?.what !== "bring") return;
    const result = await bringOver.mutateAsync({
      company_id: companyId,
      task_id: open.task_id,
      text,
      key: open.key,
      ...(to_memory ? { to_memory } : {}),
      ...(open.seen !== undefined ? { expected_last_seq: open.seen } : {}),
      ...(open.result_id ? { result_id: open.result_id } : {}),
    });
    setSaid({
      words: result.memory_problem
        ? `It is in the main chat, but not in memory.md: ${result.memory_problem}`
        : to_memory
          ? "It is in the main chat and in memory.md."
          : "It is in the main chat.",
      ...(isMain ? {} : { button: "Open the main chat", go: linkTo(go, mainPath) }),
    });
    if (always) await settings.mutateAsync({ company_id: companyId, agent_id: agentId, threads_return: "always" });
  };

  const goOn = (id?: string, thread?: TaskId) =>
    act(async () => {
      const wait: BotWait | undefined = thread ? threads.get(thread)?.wait : chat?.wait;
      const item = id ? chat?.asks.find((one) => one.id === id) : undefined;
      const root = item?.root_id
        ? { id: item.root_id, revision: item.root_revision ?? 0 }
        : wait?.why === "run_limit"
          ? wait.root
          : null;
      if (!root) return;
      await client.rpc("roots.continue", {
        company_id: companyId,
        root_id: root.id,
        expected_revision: root.revision,
        request_id: `continue:${root.revision}`,
      });
      await queryClient.invalidateQueries({ queryKey: queryKeys.botChat(companyId, taskId) });
    }, "It could not go on. Try again.");

  const tryArchive = (confirm: boolean) => async () => {
    const result = await archive.mutateAsync({ ...here, ...(confirm ? { confirm: true } : {}) });
    if (!result.archived) return setOpen({ what: "archive", open: result.open ?? { running: 0, waiting: 0, asks: 0 } });
    close();
    go(mainPath, { state: { said: `“${chat?.title ?? "The thread"}” is archived. It is in the menu under Archived threads.` } });
  };

  function onAct(action: ChatAct) {
    switch (action.do) {
      case "approve":
        return setOpen({ what: "approve", id: action.id });
      case "asked":
        return void act(
          async () => asked.onAct(action.act, asks.find((one) => one.id === action.act.id)),
          "That did not work. Try again.",
        );
      case "answer": {
        const item = chat?.asks.find((one) => one.id === action.id);
        return void act(async () => {
          await answer.mutateAsync({
            company_id: companyId,
            item_id: action.id,
            ...(item?.kind === "decision" ? { choice: action.answer } : { body: action.answer }),
          });
          await queryClient.invalidateQueries({ queryKey: queryKeys.botChat(companyId, taskId) });
        }, "Your answer could not be sent.");
      }
      case "accept": {
        const question = fileQuestions(files).find((one) => fileAskId(one) === action.id);
        return question ? setOpen({ what: "file", question }) : undefined;
      }
      case "ignore": {
        const question = fileQuestions(files).find((one) => fileAskId(one) === action.id);
        const proposal = question && fileOf(files, question.path)?.proposal;
        if (!files || !question || !proposal) return;
        return void act(async () => {
          await resolveFile.mutateAsync({
            company_id: companyId,
            agent_id: agentId,
            review_id: proposal.review_id,
            expected_revision: files.revision,
            decision: "ignore",
          });
          setSaid({ words: `Nothing changed in ${question.path}.` });
        }, "It could not be ignored. Look at it again.");
      }
      case "stop": {
        if (threads.has(action.task_id)) return setOpen({ what: "stop", task_id: action.task_id });
        const work = workOf(action.task_id);
        // On an older computer a task is stopped on its own page.
        return work?.id
          ? setOpen({ what: "stop_work", id: work.id, title: work.task?.title ?? "this work" })
          : go(`/tasks/${action.task_id}`);
      }
      case "stop_reply":
        return setOpen({ what: "stop", task_id: taskId, ...(reply ? { run_id: reply.id } : {}) });
      case "retry": {
        const work = workOf(action.task_id);
        if (work?.id && work.can_retry) {
          const params = { company_id: companyId, work_id: work.id, key: newChatKey() };
          return void act(() => retryWork.mutateAsync(params), "It could not be tried again.");
        }
        const thread = threads.get(action.task_id);
        if (!thread) return;
        return void act(
          () => again.mutateAsync({ company_id: companyId, task_id: thread.task_id, seq: thread.last_seq, key: newChatKey() }),
          "It could not be tried again. Open the thread to see why.",
        );
      }
      case "retry_reply": {
        const seq = action.seq ?? retry;
        if (seq === undefined) return;
        return void act(() => again.mutateAsync({ ...here, seq, key: newChatKey() }), "It could not be tried again.");
      }
      case "continue":
        return void goOn(action.id, action.task_id);
      case "send_again":
      case "take_out": {
        const message = messages.find((one) => one.key === action.key);
        if (action.do === "send_again" && !message?.lost_files) return outbox.sendAgain(action.key);
        const out = outbox.take(action.key);
        if (out) drafts().putBack(chatKey, out.body, out.quote);
        if (hasParity && out?.files.length) setAdded([...out.files]);
        return focusBox();
      }
      case "cancel_upload":
        return outbox.cancelUpload(action.key);
      case "bring":
        return void bring(action.task_id ?? taskId, action.seq);
      case "always_off":
        return void act(
          () => settings.mutateAsync({ company_id: companyId, agent_id: agentId, threads_return: "ask" }),
          "It could not be turned off.",
        );
      case "start_without":
        return void act(
          () => setStart.mutateAsync({ ...here, start: { to: action.without ? "without" : "with" } }),
          "It could not be changed.",
        );
      case "retry_start": {
        const summary = chat?.start?.summary;
        if (!summary) return;
        return void act(() => askSummary.mutateAsync({ ...here, summary_id: summary.id }), "It could not be tried again.");
      }
      case "raise_budget":
        return go("/budgets");
      case "resume":
        return void act(
          () => updateAgent.mutateAsync({ company_id: companyId, agent_id: agentId, status: "active" }),
          `${name} could not be resumed.`,
        );
      case "restore":
        return void act(() => restore.mutateAsync(here), "The thread could not be restored.");
      case "dismiss": {
        const work_id = workOf(action.task_id)?.id;
        if (!work_id) return;
        return void act(
          () => dismissResult.mutateAsync({ company_id: companyId, work_id }),
          "It could not be dismissed.",
        );
      }
      case "continue_as_work":
        return void act(
          () => continueAsWork.mutateAsync({ ...here, seq: action.seq }),
          "It could not go on as work.",
        );
    }
  }

  function link(place: ChatPlace): Go {
    if (place.to === "main") return linkTo(go, mainPath);
    if (place.to === "handoff") {
      return linkOver(go, chatPath({ agentId, ...(isMain ? {} : { taskId }), work: place.id, search }));
    }
    if (place.to === "thread") return linkTo(go, chatPath({ agentId, taskId: place.task_id, search }));
    const path = outsidePath(place);
    return path ? linkTo(go, path) : {};
  }

  const bySeq = useMemo(() => new Map((wire ?? []).map((entry) => [entry.seq, entry])), [wire]);
  function messageMenu(entry: ChatEntry): readonly MenuChoice[] {
    const from = bySeq.get(entry.seq);
    if (!from || (entry.kind !== "owner" && entry.kind !== "reply")) return [];
    const withWords = (use: (words: string) => unknown, fallback: string) => () =>
      void act(async () => use(await wordsOf(from)), fallback);
    const text = entry.body.trim();
    return [
      ...(chat && !bot.closed
        ? [
            {
              id: "reply",
              label: "Reply",
              onPress: () => {
                drafts().set(chatKey, {
                  quote: { seq: entry.seq, from: entry.kind === "owner" ? "owner" : "bot", text: text.slice(0, 200) || "Your files" },
                });
                focusBox();
              },
            },
          ]
        : []),
      ...(text ? [{ id: "copy", label: "Copy", onPress: withWords((words) => navigator.clipboard.writeText(words), "It could not be copied.") }] : []),
      ...(canStart
        ? [{ id: "thread", label: "Start a thread here", note: "It starts from a short summary", onPress: () => void newThread({ at: "entry", seq: entry.seq }) }]
        : []),
      ...(!isMain && text ? [{ id: "bring", label: "Bring over", note: "To the main chat", onPress: () => void bring(taskId, entry.seq) }] : []),
      ...(text ? [{ id: "task", label: "Turn into a task", onPress: parity.makeTask ? () => parity.makeTask!(entry.seq) : withWords((words) => setOpen({ what: "task", text: words }), "The message could not be loaded.") }] : []),
      {
        id: "star",
        label: entry.starred ? "Remove star" : "Star",
        note: "Starred messages are in Results",
        onPress: () => void act(() => star.mutateAsync({ ...here, seq: entry.seq, starred: !entry.starred }), "The star could not be saved."),
      },
      ...(from.waiting
        ? [
            {
              id: "back",
              label: "Take back",
              note: `${name} has not read it yet`,
              onPress: () =>
                void act(async () => {
                  const { body } = await takeBack.mutateAsync({ ...here, seq: entry.seq });
                  drafts().putBack(chatKey, body);
                  if (hasParity && from.attachments?.length) setSaid({ words: "The files of this message are gone. Add them again to send them." });
                  focusBox();
                }, "It could not be taken back."),
            },
          ]
        : []),
    ];
  }

  const filesOf: EntryTools["files"] = (entry) => {
    const from = bySeq.get(entry.seq);
    if (!from) {
      const out = entry.kind === "owner" && messages.find((message) => message.key === entry.delivery?.key);
      return out && out.files.length > 0 ? <p className="chat-small">{out.files.map((file) => file.name).join(", ")}</p> : null;
    }
    const more = from.more && !whole.has(entry.seq);
    if (!more && !from.attachments?.length) return null;
    return (
      <>
        {more ? (
          <button type="button" className="btn btn-plain chats-more" onClick={() => void showWhole(from)}>
            Show the whole message
          </button>
        ) : null}
        {from.attachments?.length ? <AttachmentGallery attachments={from.attachments} scope={{ companyId }} /> : null}
      </>
    );
  };

  // ---- What it says of itself ----

  const thread = bot.threads.find((one) => one.task_id === taskId);
  const state = chat ? chat.state : (thread?.state ?? "done");
  const summing = chat?.summary?.state === "running" || chat?.summary?.state === "waiting";
  const status = ((): ChatStatus | null => {
    if (!chat) return null;
    const closed = chat.closed ?? bot.closed;
    if (closed) return { is: "held", hold: closedHold(closed, name) };
    if (chat.archived_at !== undefined) return { is: "held", hold: { why: "archived_thread" } };
    if (reply) return { is: "working", ...(live?.step ? { step: live.step } : {}) };
    // What is about to start in a moment is worth a line only while a message waits for it.
    if (chat.wait && (chat.wait.why !== "next_pass" || wire?.some((entry) => entry.waiting))) {
      return { is: "held", hold: waitHold(chat.wait, name, now) };
    }
    if (bot.state === "paused") return { is: "held", hold: { why: "paused" } };
    if (isMain && summing) return { is: "held", hold: { why: "other", words: `${name} sums up older messages. You can keep writing.` } };
    if (isMain || !wire?.some(isAnswer)) return null;
    // One that failed or is too long waits for him all the same.
    return chat.returns_by_itself && !chat.work?.held ? { is: "always" } : { is: "stays" };
  })();

  /** The last entry when he changed what the thread starts from. */
  const [changedAt, setChangedAt] = useState<number>();
  const start = useMemo(() => {
    if (!chat) return undefined;
    const mine = (wire ?? []).filter((entry) => entry.kind === "owner");
    return threadStart(chat, {
      written: mine.length > 0 || messages.length > 0,
      changed: changedAt !== undefined && !mine.some((entry) => entry.seq > changedAt),
    });
  }, [changedAt, chat, messages.length, wire]);

  const menu = (): readonly MenuChoice[] => {
    const view = (id: "results" | "archived", label: string, note?: string): MenuChoice => ({
      id, label, note, ...linkOver(go, chatPath({ agentId, ...(isMain ? {} : { taskId }), view: id, search })),
    });
    const setting = (id: string, label: string, change: Partial<Pick<WireBot, "pinned" | "muted" | "threads_return">>, note?: string): MenuChoice => ({
      id, label, note,
      onPress: () => void act(() => settings.mutateAsync({ company_id: companyId, agent_id: agentId, ...change }), "It could not be saved."),
    });
    if (!chat) return [];
    if (!isMain) {
      if (chat.archived_at !== undefined) {
        return [
          ...(bot.closed ? [] : [{ id: "restore", label: "Restore", onPress: () => onAct({ do: "restore" }) }]),
          { id: "delete", label: "Delete thread", note: "What was said in it is gone for good", onPress: () => setOpen({ what: "delete" }) },
        ];
      }
      return [
        ...(bot.closed ? [] : [{ id: "bring", label: "Bring over", note: "To the main chat", onPress: () => void bring(taskId) }]),
        { id: "rename", label: "Rename", onPress: () => setOpen({ what: "rename" }) },
        view("results", `Results of ${name}`),
        { id: "archive", label: "Archive thread", note: `You find it in the menu of ${name}’s chat`, onPress: () => void act(tryArchive(false), "The thread could not be archived.") },
      ];
    }
    return [
      view("results", "Results", "Files, finished work and starred messages"),
      ...(bot.archived_threads > 0 ? [view("archived", "Archived threads", String(bot.archived_threads))] : []),
      setting("pin", bot.pinned ? "Unpin" : "Pin", { pinned: !bot.pinned }, bot.pinned ? undefined : "Keeps it at the top of the list"),
      setting("mute", bot.muted ? "Unmute" : "Mute", { muted: !bot.muted }, bot.muted ? undefined : `You still hear when ${name} needs you`),
      ...(bot.threads_return === "always" || bot.threads.some((one) => one.by_bot)
        ? [
            setting(
              "return",
              bot.threads_return === "always" ? "Ask before results come over" : "Bring results over by themselves",
              { threads_return: bot.threads_return === "always" ? "ask" : "always" },
              `Of the threads ${name} starts`,
            ),
          ]
        : []),
      ...(bot.closed ? [] : [{ id: "fresh", label: "Start fresh", note: `${name} forgets this chat. You keep the messages.`, onPress: () => setOpen({ what: "fresh" }) }]),
    ];
  };

  const mood = useHeadMood(isMain ? botMood(bot) : THREAD_MOOD[state], Boolean(reply), useWriting(chatKey));
  const gone = page.isError && !page.data && isApiError(page.error) && page.error.code === "not_found";
  const headDoing = isMain
    ? (doingWords(bot.doing, now) ?? HEAD_WORDS[botState(bot)])
    : chat?.wait && state === "waiting"
      ? waitLine(chat.wait, now)
      : threadWord({ state, unread: 0 });

  if (gone) {
    return <Gone words="This thread is gone." button="Open the main chat" go={linkTo(go, mainPath)} />;
  }
  return (
    <section
      ref={rootRef}
      className="chats-chat"
      {...(hasParity ? drop : {})}
      data-reading={reading.reading || undefined}
      data-covered={covered || undefined}
      inert={covered}
      tabIndex={-1}
      aria-label={isMain ? `Chat with ${name}` : `Thread ${chat?.title ?? thread?.title ?? ""} with ${name}`}
    >
      <ChatHead
        bot={name}
        botId={agentId}
        look={bot.look}
        mood={mood}
        state={isMain ? botState(bot) : threadAsBot(state)}
        doing={headDoing}
        role={isMain ? (bot.lead ? "Lead" : bot.title) || undefined : undefined}
        thread={isMain ? undefined : { title: chat?.title ?? thread?.title ?? "Thread", main: linkTo(go, mainPath) }}
        model={{
          name: [parity.tool, model.name].filter(Boolean).join(" · "),
          effort: model.effort,
          onPress: parity.picker ? parity.onPick : () => agent && setOpen({ what: "model" }),
        }}
        picker={parity.picker}
        only={parity.only}
        answerOnly={parity.line !== null}
        onNewThread={canStart ? () => void newThread() : undefined}
        menu={() => [...menu(), ...parity.menu()]}
        panelOpen={props.panelOpen}
        onPanel={props.onPanel}
        onBack={props.onBack}
      />
      {parity.line}
      {hasParity && reply && !covered ? (
        <LiveWords key={reply.id} companyId={companyId} taskId={taskId} runId={reply.id} onWords={onWords} />
      ) : null}
      <BotTranscript
        chatId={taskId}
        bot={name}
        entries={ready ? entries : undefined}
        failed={page.isError && !page.data ? { onRetry: () => void page.refetch() } : undefined}
        now={now}
        // Just under the next one, so what stands between the entries is not new by itself.
        readThrough={lastRead + 0.999}
        start={start}
        onSavePoints={async (points) => {
          await setStart.mutateAsync({ ...here, start: { to: "text", text: points.join("\n") } });
          setChangedAt(chat?.last_seq ?? 0);
        }}
        older={page.data?.has_before ? older : undefined}
        newer={page.data?.has_after ? { ...newer, onNewest: newest.onLoad } : undefined}
        target={shownTarget}
        kept={kept}
        sent={sent}
        onRead={noteRead}
        onFind={(seq) => void find(Math.floor(seq))}
        onAct={onAct}
        link={link}
        messageMenu={messageMenu}
        files={filesOf}
        cards={(entry) => {
          const card = bySeq.get(entry.seq)?.card;
          return card ? <UiBlockStream blocks={[card]} scope={{ kind: "company", companyId }} /> : null;
        }}
        request={
          canAsk
            ? (entry, main, plain) => (
                <ChatRequest
                  request={entry}
                  known={bySeq.get(entry.seq)?.approval}
                  item={needAsks.find(({ item }) => (item.approval_id ?? item.id) === entry.id)}
                  plain={plain}
                  companyId={companyId}
                  names={props.names}
                  agentsById={agentsById}
                  now={now}
                  main={main}
                  go={go}
                  onApprove={(id) => setOpen({ what: "approve", id })}
                />
              )
            : undefined
        }
        steps={(entry) => (
          <Steps companyId={companyId} runId={entry.run_id} adapter={bySeq.get(entry.seq)?.run?.adapter} />
        )}
        paneRef={paneRef}
        reading={reading}
      />
      {trouble || said ? (
        <div className="chats-said" role={trouble ? "alert" : "status"}>
          <span dir="auto">{trouble ?? said!.words}</span>
          {!trouble && said?.go ? <GoLink go={said.go} className="btn btn-plain">{said.button}</GoLink> : null}
          <button type="button" className="btn btn-plain" onClick={() => (setTrouble(null), setSaid(null))}>Close</button>
        </div>
      ) : null}
      <ChatBox
        ref={boxRef}
        companyId={companyId}
        agentId={agentId}
        agent={agent}
        bot={name}
        chat={chat}
        chatKey={chatKey}
        outbox={outbox}
        now={now}
        status={status}
        plainSend={entries ? hasOpenRequest(entries) : false}
        onSent={() => {
          setSaid(null);
          setTrouble(null);
          setSent((count) => count + 1);
          if (page.data?.has_after) newest.onLoad();
        }}
        onThread={canStart ? () => void newThread() : undefined}
        onAct={onAct}
        link={link}
        reading={reading.reading}
        onShow={reading.restore}
        added={added}
        parity={hasParity}
        model={hasParity ? model : undefined}
        saving={parity.saving}
        onClear={parity.onClear}
      />
      {parity.sheets}
      {asked.sheet}

      {open?.what === "approve" ? (
        <ApproveIn
          key={open.id}
          companyId={companyId}
          id={open.id}
          approval={wire?.find((entry) => entry.approval?.id === open.id)?.approval}
          agentName={name}
          names={props.names}
          now={now}
          onClose={close}
          onDecided={(words) => {
            close();
            setSaid({ words });
            void queryClient.invalidateQueries({ queryKey: queryKeys.botChat(companyId, taskId) });
          }}
        />
      ) : null}
      {open?.what === "stop" ? (
        <StopSheet
          bot={name}
          main={open.task_id === bot.task_id}
          replying={open.run_id !== undefined && reply?.id === open.run_id}
          onReply={() => cancelRun.mutateAsync({ company_id: companyId, run_id: open.run_id! })}
          onAll={() => stop.mutateAsync({ company_id: companyId, task_id: open.task_id })}
          onClose={close}
        />
      ) : null}
      <ConfirmSheet
        open={open?.what === "stop_work"}
        title={`Stop “${open?.what === "stop_work" ? open.title : ""}”?`}
        body={`${name} stops this work and everything it started. What was written is kept, and you can try it again.`}
        action="Stop"
        calm
        onClose={close}
        onConfirm={async () => {
          if (open?.what !== "stop_work") return;
          await stopWork.mutateAsync({ company_id: companyId, work_id: open.id });
          close();
        }}
      />
      {open?.what === "file" && files ? (
        <BotFileSheet
          companyId={companyId}
          agentName={name}
          view={files}
          question={open.question}
          onClose={close}
          onDecided={(words) => {
            close();
            setSaid({ words });
          }}
        />
      ) : null}
      {open?.what === "model" && agent && chat ? (
        <ModelSheet
          companyId={companyId}
          agent={agent}
          own={props.model}
          chat={{ id: taskId, model, chosen: chat.model }}
          go={go}
          onClose={close}
        />
      ) : null}
      {open?.what === "task" ? (
        <TaskSheet
          companyId={companyId}
          chatId={taskId}
          text={open.text}
          agents={props.agents}
          onClose={close}
          onMade={(task) => {
            close();
            setSaid({ words: `Task ${task.number} is made.`, button: "Open", go: linkTo(go, `/tasks/${task.id}`) });
          }}
        />
      ) : null}
      {open?.what === "rename" && chat ? (
        <LineSheet
          title="Rename this thread"
          label="Name"
          note={`${name} is not told the name.`}
          value={chat.title}
          check={(text) => (!text ? "Give it a name." : text.length > 60 ? "Use at most 60 characters." : null)}
          onSave={(title) => rename.mutateAsync({ ...here, title })}
          onClose={close}
        />
      ) : null}
      <BringOverSheet
        open={open?.what === "bring"}
        onOpenChange={(next) => !next && close()}
        bot={name}
        text={open?.what === "bring" ? open.text : ""}
        byBot={open?.what === "bring" && open.result_id !== undefined}
        onBring={onBring}
      />
      <ConfirmSheet
        open={open?.what === "fresh"}
        title={`Start fresh with ${name}?`}
        body={`${name} forgets what was said here, and keeps its files and memory. What it does for this chat is stopped, and a question that is still open is closed. You keep the messages above a line.`}
        action="Start fresh"
        calm
        onClose={close}
        onConfirm={async () => {
          await fresh.mutateAsync({ ...here, generation: chat!.generation, key: newChatKey() });
          close();
        }}
      />
      <ConfirmSheet
        open={open?.what === "archive"}
        title="Archive this thread all the same?"
        body={`It still has ${open?.what === "archive" ? openWords(open.open) : ""}. All of that is stopped and closed first, without an answer. What was written is kept.`}
        action="Stop and archive"
        calm
        onClose={close}
        onConfirm={tryArchive(true)}
      />
      <ConfirmSheet
        open={open?.what === "delete"}
        title="Delete this thread?"
        body="What was said in it and its notes are gone for good. Tasks, files and what it cost stay."
        action="Delete thread"
        calm
        onClose={close}
        onConfirm={async () => {
          await remove.mutateAsync(here);
          drafts().clear(chatKey);
          close();
          go(mainPath, { replace: true, state: { said: "The thread is deleted." } });
        }}
      />
    </section>
  );
}

/** A request with everything that is known of it. `item`: another bot asks it. */
function ChatRequest({
  request,
  known,
  item,
  plain,
  ...rest
}: { request: EntryOf<"request">; known?: Approval; item?: NeedAsk; plain: ReactNode } & AskedRequestProps) {
  if (item) return <NeedOf {...rest} item={item.item} bot={item.bot} />;
  const { request: what } = request;
  // The mapper gives a new place to one that was just settled.
  if (what.type !== "approval") return null;
  return <ApprovalCard {...rest} id={request.id} title={what.title} known={known} plain={plain} />;
}

const HEAD_WORDS = {
  idle: "Idle",
  working: "Working",
  needs: "Waiting on you",
  held: "Held",
  waiting: "Waiting",
  paused: "Paused",
  archived: "Archived",
} as const;

/** One side of the messages that is loaded on request, with what became of it. */
function usePart(load: () => Promise<void>) {
  const [state, setState] = useState<"loading" | "failed" | null>(null);
  const going = useRef(false);
  const onLoad = useCallback(() => {
    if (going.current) return;
    going.current = true;
    setState("loading");
    load()
      .then(() => setState(null), () => setState("failed"))
      .finally(() => {
        going.current = false;
      });
  }, [load]);
  return { loading: state === "loading", failed: state === "failed", onLoad };
}

export const fileAskId = (question: FileQuestion) => `${question.kind}:${question.path}`;

/** The changes the bot suggests to its files, each in the chat it was made in, else in the main one. */
function suggestions(files: Parameters<typeof fileQuestions>[0], wire: readonly BotEntry[] | undefined, isMain: boolean): FileAsk[] {
  return fileQuestions(files).flatMap((question): FileAsk[] => {
    const file = fileOf(files, question.path);
    if (question.kind !== "suggested" || !file?.proposal) return [];
    const { text, created_at, run_id } = file.proposal;
    const mine = run_id !== undefined && wire?.some((entry) => entry.run?.id === run_id);
    if (!isMain && !mine) return [];
    const changed = textDiff(file.approved, text).split("\n");
    const lines = (sign: "+" | "-") => changed.filter((line) => line.startsWith(sign)).map((line) => line.slice(1)).join("\n").trim();
    return [{ id: fileAskId(question), file: question.path, added: lines("+"), removed: lines("-"), at: created_at, run_id }];
  });
}

function Steps({ companyId, runId, adapter }: { companyId: CompanyId; runId?: RunId; adapter?: AdapterKind }) {
  const log = useRunLog(companyId, runId ?? null);
  const steps = useMemo(() => (log.data ? replySteps(log.data, adapter) : null), [adapter, log.data]);
  if (log.isError) {
    return (
      <span role="alert">
        It could not be loaded.{" "}
        <button type="button" className="btn btn-plain" onClick={() => void log.refetch()}>Try again</button>
      </span>
    );
  }
  if (!steps) return <span role="status">Loading…</span>;
  if (steps.length === 0) return <span>Answered without other steps</span>;
  return (
    <ul className="chat-work-steps">
      {steps.map((step, i) => <li key={i}>{step}</li>)}
    </ul>
  );
}

/** What is not there any more, with the way on. */
export function Gone({ words, button, go }: { words: ReactNode; button: string; go: Go }) {
  return (
    <div className="chats-gone" role="status">
      <p>{words}</p>
      <GoLink go={go} className="btn">{button}</GoLink>
    </div>
  );
}
