import { useEffect, useRef, useState, type ReactNode } from "react";
import { newChatKey, useChatOptions, useClearChat, useCreateThread, useMakeChatTask } from "../../api/botChats";
import { useApi } from "../../api/provider";
import { hasChatParity } from "../../api/serverInfo";
import type { Agent, BotConversation, BotEntry, CompanyId, TaskId } from "../../api/types";
import { AnswerOnlyLine, type AnswerOnlyProps } from "../../components/bots/AnswerOnly";
import type { Go, MenuChoice } from "../../components/bots/types";
import { ConfirmSheet } from "../../components/ConfirmSheet";
import { UnifiedModelSelector } from "../../components/model/UnifiedModelSelector";
import { chatPath } from "../../lib/botChats/address";
import { isLost } from "../../lib/botChats/outbox";
import { drafts } from "../../lib/botChats/useStores";
import { toolName } from "../../lib/botChats/wait";
import { resolveModelOption } from "../../lib/models";
import { usePhone } from "../../lib/usePhone";
import { linkTo, type GoTo } from "./places";
import { OldChatSheet } from "./OldChats";
import { hasOwnChoice, useChatTool } from "./useChatTool";
import type { BotModel } from "./useBotModel";

/** Level 77. What the computer can do stays known while the connection is gone. */
export function useHasParity(): boolean {
  const { connection } = useApi();
  const [server, setServer] = useState(connection.server);
  if (connection.server && connection.server !== server) setServer(connection.server);
  return hasChatParity(server);
}

export interface ParityProps {
  /** `useHasParity`. Without it nothing of all this is shown. */
  on: boolean;
  companyId: CompanyId;
  taskId: TaskId;
  chatKey: string;
  /** The bot's name. */
  name: string;
  agent?: Agent;
  own: BotModel;
  model: BotModel;
  chat?: BotConversation;
  wire?: readonly BotEntry[];
  /** A new thread can be started from here. */
  canStart: boolean;
  /** The bot itself takes no messages any more. */
  closed: boolean;
  now: number;
  search?: string;
  go: GoTo;
  /** Does something small, and says above the box what went wrong. */
  act: (action: () => Promise<unknown>, fallback: string) => Promise<void>;
  onSaid: (said: { words: string; button?: string; go?: Go }) => void;
}

/**
 * What today's Chat has and a bot's chat got with API level 77: its own tool, Answer only, a task from
 * a message, deleting the messages, and a thread from an old chat.
 */
export function useParity(props: ParityProps) {
  const { on, companyId, taskId, name, agent, own, model, chat, wire, act, onSaid, go } = props;
  const phone = usePhone();
  const here = { company_id: companyId, task_id: taskId };
  const canChange = on && Boolean(chat && agent) && !props.closed && !chat?.closed && chat?.archived_at === undefined;

  // ---- Tool, model and thinking level ----

  const [picking, setPicking] = useState(false);
  const [picked, setPicked] = useState(false);
  const tool = useChatTool({
    companyId, agent, own, model, chat, opened: on && picked, onSaid: (words) => onSaid({ words }),
  });
  function pick(open: boolean) {
    setPicking(open);
    if (open) setPicked(true);
    // On a phone its button is not shown, and the focus goes to the menu it was opened from.
    else if (phone) setTimeout(() => document.querySelector<HTMLElement>('.chat-top [aria-haspopup="menu"]')?.focus());
  }
  // A model without levels takes the button of the level away, and the focus that went back to it.
  const saved = useRef(false);
  useEffect(() => {
    if (tool.saving) saved.current = true;
    else if (saved.current && !picking && document.activeElement === document.body) {
      saved.current = false;
      const row = phone ? '[aria-haspopup="menu"]' : ".ems-split-left";
      document.querySelector<HTMLElement>(`.chat-top ${row}`)?.focus({ preventScroll: true });
    }
  }, [tool.saving, model, picking, phone]);
  const mineTool = !chat?.adapter_override || chat.adapter_override === agent?.adapter;
  const picker: ReactNode =
    canChange && chat && tool.tool ? (
      <UnifiedModelSelector
        label="Model"
        variant="split"
        align="end"
        harness={tool.tool}
        adapters={tool.tools}
        value={chat.model.model_from === "chat" ? model.id : ""}
        valueOpenRouter={model.openrouter}
        defaultOption={resolveModelOption(model.id, model.models)?.option}
        triggerLabel={model.name}
        effort={tool.level ?? (chat.model.effort_from === "chat" ? model.level : "")}
        effortDefaultLabel={chat.model.effort_from === "chat" ? undefined : model.effort}
        inheritedEffort={mineTool ? own.level : ""}
        showEffortPane
        enableFavoriteShortcuts
        open={picking}
        onOpenChange={pick}
        onSelect={(selection) => void act(() => tool.choose(selection), "It could not be saved.")}
      />
    ) : undefined;

  // ---- Answer only ----

  const options = useChatOptions();
  const [turning, setTurning] = useState(false);
  const answerOnly = on && chat?.answer_only === true;
  const turn = () =>
    void act(async () => {
      if (turning) return;
      setTurning(true);
      try {
        await options.mutateAsync({ ...here, answer_only: !answerOnly });
      } finally {
        setTurning(false);
      }
    }, "It could not be changed.");
  const only: AnswerOnlyProps | undefined = canChange ? { on: answerOnly, busy: turning, onPress: turn } : undefined;

  // ---- A task from a message ----

  const make = useMakeChatTask();
  const keys = useRef(new Map<number, string>());
  const making = useRef(new Set<number>());
  const makeTask = (seq: number) =>
    void act(async () => {
      if (making.current.has(seq)) return;
      making.current.add(seq);
      const key = keys.current.get(seq) ?? newChatKey();
      keys.current.set(seq, key);
      try {
        const { task } = await make.mutateAsync({ ...here, seq, key });
        keys.current.delete(seq);
        onSaid({ words: "It is a task now, and nobody has it yet.", button: `Task ${task.number}`, go: linkTo(go, `/tasks/${task.id}`) });
      } catch (error) {
        // Without an answer the task may be there. The same key then finds it.
        if (!isLost(error)) keys.current.delete(seq);
        throw error;
      } finally {
        making.current.delete(seq);
      }
    }, "The task could not be made.");

  // ---- Deleting the messages, and old chats ----

  const [sheet, setSheet] = useState<{ what: "clear"; generation: number } | { what: "old" } | null>(null);
  const clear = useClearChat();
  const create = useCreateThread();
  const close = () => setSheet(null);
  const some = wire?.some((entry) => entry.kind !== "reset") ?? false;
  const askClear = on && chat && some && chat.archived_at === undefined ? () => setSheet({ what: "clear", generation: chat.generation }) : undefined;

  const menu = (): readonly MenuChoice[] => [
    ...(canChange && chat && hasOwnChoice(chat)
      ? [{ id: "own", label: `Use ${name}’s own tool and model`, note: "This chat has a choice of its own", onPress: () => void act(tool.reset, "It could not be saved.") }]
      : []),
    ...(only
      ? [{ id: "only", label: answerOnly ? "Turn off Answer only" : "Answer only", note: answerOnly ? undefined : `${name} reads and answers, and changes nothing`, onPress: turn }]
      : []),
    ...(on && props.canStart ? [{ id: "old", label: "New thread from an old chat", onPress: () => setSheet({ what: "old" }) }] : []),
    ...(askClear ? [{ id: "clear", label: "Delete the messages", note: "Words and files, for good", onPress: askClear }] : []),
  ];

  const sheets = (
    <>
      <ConfirmSheet
        open={sheet?.what === "clear"}
        title="Delete the messages?"
        body={`Everything written here and every file sent here is gone for good. What ${name} does for this chat is stopped, and an open question is closed. What it cost stays in Spending, and ${name} keeps its own files and memory. Only threads you’ve written in keep their starting summaries.`}
        action="Delete the messages"
        calm
        onClose={close}
        onConfirm={async () => {
          if (sheet?.what !== "clear") return;
          await clear.mutateAsync({ ...here, generation: sheet.generation, confirm: true });
          // It answers a message that is gone.
          drafts().set(props.chatKey, { quote: undefined });
          close();
          onSaid({ words: "The messages are deleted." });
        }}
      />
      {sheet?.what === "old" && agent ? (
        <OldChatSheet
          companyId={companyId}
          bot={name}
          now={props.now}
          onClose={close}
          onStart={async (chat_id, key) => {
            const made = await create.mutateAsync({ company_id: companyId, agent_id: agent.id, key, from: { at: "old_chat", chat_id } });
            close();
            go(chatPath({ agentId: agent.id, taskId: made.chat.task_id, search: props.search }), { state: { focusBox: true } });
          }}
        />
      ) : null}
    </>
  );

  return {
    picker,
    /** Opens the choice, from the menu of a phone. */
    onPick: () => pick(true),
    /** The tool, where it is not the bot's own. */
    tool: on && !mineTool && chat?.adapter_override ? toolName(chat.adapter_override) : undefined,
    only,
    line: answerOnly ? <AnswerOnlyLine bot={name} busy={turning} onOff={canChange ? turn : undefined} /> : null,
    /** A message now would still be answered as it was before. */
    saving: tool.saving || turning,
    makeTask: on ? makeTask : undefined,
    onClear: askClear,
    menu,
    sheets,
  };
}
