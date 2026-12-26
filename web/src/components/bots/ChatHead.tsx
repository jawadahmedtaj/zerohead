import { ArrowLeft, ChevronDown, MessageSquarePlus, PanelRight } from "lucide-react";
import type { ReactNode } from "react";
import { usePhone } from "../../lib/usePhone";
import { AgentFace } from "../AgentFace";
import { AnswerOnlySwitch, type AnswerOnlyProps } from "./AnswerOnly";
import { moodOfRow } from "./botList";
import type { BotLook } from "../../api/types";
import type { Mood } from "../character/moods";
import { ChatMenu } from "./ChatMenu";
import type { BotState, Go, MenuChoice } from "./types";
import "./bots.css";
import "./botChat.css";

export interface ChatHeadProps {
  bot: string;
  botId?: string;
  look?: BotLook;
  /** What its character acts out here. Unset: what `state` says. */
  mood?: Mood;
  /** Of what is shown: the bot, or the thread. */
  state: BotState;
  /** What it does or waits for, in words ("Waiting for Bo", "Done"). */
  doing: string;
  /** "Lead", "Research". Left out in a thread. */
  role?: string;
  /** The thread that is open, and the way to the main chat. */
  thread?: { title: string; main: Go };
  /** Model and thinking level of this chat, in words. The press opens the choice. */
  model: { name: string; effort?: string; onPress: () => void };
  /** The choice of tool, model and level itself, in place of the button for it. */
  picker?: ReactNode;
  /** The switch, where the computer has one. */
  only?: AnswerOnlyProps;
  /** The bot replies but changes nothing. Always said, because it changes what the bot can do. */
  answerOnly?: boolean;
  /** Left out where none can be started: in a thread, or with an archived bot. */
  onNewThread?: () => void;
  menu: () => readonly MenuChoice[];
  panelOpen: boolean;
  onPanel: () => void;
  /** Back to the list, on a phone. */
  onBack: () => void;
}

/** The top row of a chat (plan 51 §3 and §4.2): who it is, what it does now, and what applies here. */
export function ChatHead(props: ChatHeadProps) {
  const { bot, state, doing, role, thread, model, answerOnly, onNewThread } = props;
  const phone = usePhone();
  const only = answerOnly ? "Answer only · " : "";
  const modelWords = [model.name, model.effort].filter(Boolean).join(" · ");
  // The model has no room on a phone, so it is said in the line and chosen in the menu.
  const about = thread ? `${phone ? "With" : "Thread with"} ${bot}` : phone ? (answerOnly ? "" : model.name) : role;
  // Five buttons leave no room for the name on a phone.
  const threadInMenu = phone && Boolean(props.only);
  const items = (): readonly MenuChoice[] => [
    ...(threadInMenu && onNewThread ? [{ id: "new-thread", label: "New thread", onPress: onNewThread }] : []),
    ...(phone ? [{ id: "model", label: `Model: ${modelWords}`, onPress: model.onPress }] : []),
    ...(thread ? [{ id: "main", label: "Open the main chat", ...thread.main }] : []),
    ...props.menu(),
  ];
  return (
    <header className="chat-top">
      <button type="button" className="bot-square chat-back" aria-label="Back to chats" onClick={props.onBack}>
        <ArrowLeft className="icon" aria-hidden="true" />
      </button>
      <AgentFace id={props.botId ?? bot} name={bot} look={props.look} mood={moodOfRow({ state, mood: props.mood })} />
      <div className="chat-who">
        <h1 className="bots-cut" dir="auto">{thread?.title ?? bot}</h1>
        <p className="bots-cut" dir="auto">
          {phone ? only : ""}
          {[about, doing].filter(Boolean).join(" · ")}
        </p>
      </div>
      <div className="chat-top-end">
        {props.picker ?? (
          <button
            type="button"
            className="chat-model"
            aria-label={`Model: ${only}${modelWords}. Change`}
            onClick={model.onPress}
          >
            <span className="bots-cut">{only}{modelWords}</span>
            <ChevronDown className="icon" aria-hidden="true" />
          </button>
        )}
        {props.only ? <AnswerOnlySwitch {...props.only} /> : null}
        {onNewThread && !threadInMenu ? (
          <button type="button" className="bot-square" aria-label="New thread" title="New thread" onClick={onNewThread}>
            <MessageSquarePlus className="icon" aria-hidden="true" />
          </button>
        ) : null}
        <ChatMenu label={thread ? "More for this thread" : `More for ${bot}`} items={items} />
        <button
          type="button"
          className="bot-square"
          aria-label={`${bot}’s work and files`}
          aria-pressed={props.panelOpen}
          onClick={props.onPanel}
        >
          <PanelRight className="icon" aria-hidden="true" />
        </button>
      </div>
    </header>
  );
}
