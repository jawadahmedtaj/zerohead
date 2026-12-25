import { useEffect, useRef, useState, type Ref } from "react";
import { newChatKey } from "../../api/botChats";
import type { Agent, BotConversation, CompanyId } from "../../api/types";
import { useMediaUploads } from "../../components/attachments/MediaUploads";
import { ChatComposer } from "../../components/bots/ChatComposer";
import type { ChatAct, ChatPlace, ChatStatus } from "../../components/bots/chatTypes";
import type { Go } from "../../components/bots/types";
import { SlashComposer } from "../../components/slash/SlashComposer";
import type { Outbox } from "../../lib/botChats/outbox";
import { drafts, heldFiles, useDraft, useOutMessages } from "../../lib/botChats/useStores";
import type { BotModel } from "./useBotModel";

export interface ChatBoxProps {
  ref?: Ref<HTMLDivElement>;
  companyId: CompanyId;
  agentId: string;
  agent?: Agent;
  bot: string;
  /** Unset while the conversation loads: then it can be written in and not sent. */
  chat?: BotConversation;
  /** Its name in the drafts and the outbox. */
  chatKey: string;
  outbox: Outbox;
  now: number;
  status: ChatStatus | null;
  plainSend: boolean;
  onSent: () => void;
  /** `/thread` opens a thread here. */
  onThread?: () => void;
  onAct: (act: ChatAct) => void;
  link: (place: ChatPlace) => Go;
  reading: boolean;
  onShow: (byKeyboard: boolean) => void;
  /** Files that were dropped on the chat, or that a message brings back. A new list is added once. */
  added?: readonly File[];
  /** From API level 77: a refused message comes back into the box, and its length is counted. */
  parity?: boolean;
  /** What this chat answers with, for the choices of `/model` and `/effort`. */
  model?: BotModel;
  /** Its tool or Answer only is being saved. */
  saving?: boolean;
  /** `/clear` asks before it deletes the messages. */
  onClear?: () => void;
}

/**
 * The message box with its draft and files. They live here and nowhere above, so a press of a key
 * draws neither the messages nor the list.
 */
export function ChatBox(props: ChatBoxProps) {
  const { companyId, agentId, agent, bot, chat, chatKey, outbox } = props;
  const draft = useDraft(chatKey);
  const queue = useMediaUploads({ companyId });

  // Files stay with their conversation when another one is opened and this one again.
  const files = useRef(queue.files);
  files.current = queue.files;
  const { add } = queue;
  const addFiles = useRef(add);
  addFiles.current = add;
  useEffect(() => {
    const held = heldFiles.get(chatKey);
    heldFiles.delete(chatKey);
    if (held?.length) addFiles.current(held);
    return () => {
      if (files.current.length > 0) heldFiles.set(chatKey, [...files.current]);
    };
  }, [chatKey]);
  const { added } = props;
  useEffect(() => {
    if (added?.length) addFiles.current([...added]);
  }, [added]);

  // Nothing of a refused message is on the computer, so it is his again. It comes back once, and only
  // into an empty box. Else it stays in the chat with its reason.
  const [error, setError] = useState<string | null>(null);
  const out = useOutMessages(outbox, chatKey);
  const refused = props.parity ? out.find((message) => message.refused) : undefined;
  const seen = useRef(new Set<string>());
  const empty = !draft.text.trim() && !draft.quote && queue.files.length === 0;
  useEffect(() => {
    if (!refused || seen.current.has(refused.key)) return;
    seen.current.add(refused.key);
    if (!empty) return;
    outbox.take(refused.key);
    drafts().putBack(chatKey, refused.body, refused.quote);
    if (refused.files.length > 0) addFiles.current([...refused.files]);
    setError(refused.error ?? "It could not be sent.");
  }, [chatKey, empty, outbox, refused]);

  function send(text: string) {
    if (!chat || props.saving) return;
    const body = text.trim();
    if (body === "/clear" && props.parity) {
      drafts().set(chatKey, { text: "" });
      if (!props.onClear) return setError("There are no messages to delete.");
      return props.onClear();
    }
    if (body === "/thread" && props.onThread) {
      drafts().clear(chatKey);
      return props.onThread();
    }
    outbox.add({
      key: newChatKey(),
      chat: chatKey,
      company_id: companyId,
      task_id: chat.task_id,
      generation: chat.generation,
      body,
      ...(draft.quote ? { quote: draft.quote } : {}),
      files: queue.files,
      at: Date.now(),
      after: chat.last_seq,
    });
    drafts().clear(chatKey);
    setError(null);
    // From the end, because each one that goes moves those after it.
    for (let i = queue.files.length - 1; i >= 0; i--) queue.remove(i);
    props.onSent();
  }

  return (
    <ChatComposer
      ref={props.ref}
      bot={bot}
      now={props.now}
      inThread={chat ? !chat.is_main : false}
      draft={draft.text}
      onDraft={(text) => {
        drafts().set(chatKey, { text });
        setError(null);
      }}
      onSend={() => send(draft.text)}
      quote={draft.quote ?? null}
      onNoQuote={() => drafts().set(chatKey, { quote: undefined })}
      files={queue}
      error={error}
      counted={props.parity}
      sending={props.saving}
      field={({ className, ...field }) => (
        <SlashComposer
          {...field}
          className={className}
          dir="auto"
          context={{ surface: "assistants", agent_id: agentId, company_id: companyId }}
          agent={props.model?.agent ?? agent}
          model={props.model ? props.model.id || null : undefined}
          onRun={send}
        />
      )}
      status={props.status}
      plainSend={props.plainSend}
      onAct={props.onAct}
      link={props.link}
      reading={props.reading}
      onShow={props.onShow}
    />
  );
}
