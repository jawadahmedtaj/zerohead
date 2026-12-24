import { useEffect, useRef, type Ref } from "react";
import { newChatKey } from "../../api/botChats";
import type { Agent, BotConversation, CompanyId } from "../../api/types";
import { useMediaUploads } from "../../components/attachments/MediaUploads";
import { ChatComposer } from "../../components/bots/ChatComposer";
import type { ChatAct, ChatPlace, ChatStatus } from "../../components/bots/chatTypes";
import type { Go } from "../../components/bots/types";
import { SlashComposer } from "../../components/slash/SlashComposer";
import type { Outbox } from "../../lib/botChats/outbox";
import { drafts, heldFiles, useDraft } from "../../lib/botChats/useStores";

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

  function send(text: string) {
    if (!chat) return;
    const body = text.trim();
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
      onDraft={(text) => drafts().set(chatKey, { text })}
      onSend={() => send(draft.text)}
      quote={draft.quote ?? null}
      onNoQuote={() => drafts().set(chatKey, { quote: undefined })}
      files={queue}
      field={({ className, ...field }) => (
        <SlashComposer
          {...field}
          className={className}
          dir="auto"
          context={{ surface: "assistants", agent_id: agentId, company_id: companyId }}
          agent={agent}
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
