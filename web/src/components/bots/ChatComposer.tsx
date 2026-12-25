import { ArrowUp, Paperclip, X } from "lucide-react";
import { useId, useRef, type ComponentProps, type ReactNode, type Ref } from "react";
import { MEDIA_ACCEPT, VISUAL_MEDIA_ACCEPT } from "../../lib/attachmentUpload";
import { formatAttachmentBytes } from "../../lib/useAttachmentMedia";
import type { useMediaUploads } from "../attachments/MediaUploads";
import { Composer, sendOnEnter } from "../conversation/Composer";
import type { ChatAct, ChatPlace, ChatStatus, Quote } from "./chatTypes";
import { MESSAGE_LIMIT, charCount, grouped, holdWords } from "./chatWords";
import { GoTo } from "./GoTo";
import { StateDot } from "./ThreadCards";
import type { LineTone } from "./botList";
import type { Go } from "./types";
import "./bots.css";
import "./botChat.css";

/** What `useMediaUploads` returns, as it is. */
export type ComposerFiles = Pick<
  ReturnType<typeof useMediaUploads>,
  "enabled" | "audio" | "files" | "errors" | "progress" | "add" | "cancel" | "remove" | "mediaTarget"
>;

/** For the text field, with the names `SlashComposer` uses, which brings the slash menu and dictation. */
export interface FieldProps {
  value: string;
  onValueChange: (text: string) => void;
  onKeyDown: NonNullable<ComponentProps<"textarea">["onKeyDown"]>;
  placeholder: string;
  "aria-label": string;
  "aria-describedby"?: string;
  rows: number;
  disabled: boolean;
  readOnly: boolean;
  className: string;
}

export interface ChatComposerProps {
  ref?: Ref<HTMLDivElement>;
  bot: string;
  now: number;
  /** It writes in a thread and not in the main chat. */
  inThread?: boolean;
  /** The screen keeps it per chat, so nothing written is lost. */
  draft: string;
  onDraft: (text: string) => void;
  onSend: () => void;
  /** On its way: one press sends one message. */
  sending?: boolean;
  /** Why the last one could not be sent. The draft is still there. */
  error?: string | null;
  /** Why this one cannot be sent, as when the tool takes no message of this length. */
  problem?: string | null;
  /** Says how long the message is when it comes close to the most. */
  counted?: boolean;
  quote?: Quote | null;
  onNoQuote?: () => void;
  files?: ComposerFiles;
  /** Draws the field. Without it a plain one, with no slash menu and no dictation. */
  field?: (props: FieldProps) => ReactNode;
  status?: ChatStatus | null;
  /** Something in the chat waits for the owner (`hasOpenRequest`): Send is a plain button. */
  plainSend?: boolean;
  onAct: (act: ChatAct) => void;
  link: (place: ChatPlace) => Go;
  /** A phone's reading mode (`useReadingMode`). */
  reading?: boolean;
  onShow?: (byKeyboard: boolean) => void;
}

/** This close to the most a message may have, its length is said. */
const NEAR = 4_000;

/**
 * The message box of a chat (plan 51 §3 and §4.1): one line that says what goes on or why there is
 * no answer, the quote and the files, then the box. It owns no state. While the bot answers, the
 * owner can write and send on.
 */
export function ChatComposer(props: ChatComposerProps) {
  const { bot, now, inThread, draft, quote, files, status, sending = false } = props;
  const picker = useRef<HTMLInputElement>(null);
  const hold = status?.is === "held" ? holdWords(status.hold, bot, now) : null;
  const closed = hold?.closed ?? false;
  const count = charCount(draft);
  const over = count - MESSAGE_LIMIT;
  const near = props.counted && over <= 0 && over > -NEAR;
  const countId = useId();
  const problem =
    props.problem ||
    (over > 0
      ? `This message is ${grouped(over)} ${over === 1 ? "character" : "characters"} too long. The most is ${grouped(MESSAGE_LIMIT)}.`
      : null);
  const busy = sending || Boolean(files?.progress);
  const empty = !draft.trim() && !files?.files.length;
  const canSend = !closed && !busy && !empty && !problem;
  const name = inThread ? "Write in this thread" : `Message ${bot}`;

  function send() {
    if (canSend) props.onSend();
  }

  const field: FieldProps = {
    value: draft,
    onValueChange: props.onDraft,
    onKeyDown: (event) => sendOnEnter(event, send),
    placeholder: closed ? "You can’t write here" : name,
    "aria-label": name,
    ...(near ? { "aria-describedby": countId } : {}),
    rows: 1,
    disabled: closed,
    readOnly: busy,
    className: "chat-field",
  };

  return (
    <Composer
      ref={props.ref}
      className="bot-composer"
      reading={props.reading}
      onShow={props.onShow}
      {...files?.mediaTarget(closed || busy)}
      above={
        <>
          <StatusLine {...props} hold={hold} />
          {props.error ? <p className="chat-problem" role="alert">{props.error}</p> : null}
          {problem ? <p className="chat-problem" role="alert">{problem}</p> : null}
          {near ? <p id={countId} className="chat-small">{grouped(count)} of {grouped(MESSAGE_LIMIT)} characters</p> : null}
          {files?.errors.map((error, i) => <p key={i} className="chat-problem" role="alert">{error}</p>)}
          {quote || files?.files.length || files?.progress ? (
            <ul className="chat-chips" aria-label="Goes with your message">
              {quote ? (
                <Chip label="Remove the quote" onRemove={props.onNoQuote}>
                  Reply to {quote.from === "owner" ? "yourself" : bot}: <span dir="auto">{quote.text}</span>
                </Chip>
              ) : null}
              {files?.progress ? (
                <Chip label="Cancel the upload" onRemove={files.cancel}>
                  <span role="status">{files.progress.file.name} · {files.progress.percent}%</span>
                </Chip>
              ) : (
                files?.files.map((file, i) => (
                  <Chip key={i} label={`Remove ${file.name}`} onRemove={() => files.remove(i)}>
                    {file.name} · {formatAttachmentBytes(file.size)}
                  </Chip>
                ))
              )}
            </ul>
          ) : null}
        </>
      }
      field={
        <>
          {files?.enabled ? (
            <>
              <input
                ref={picker}
                hidden
                type="file"
                multiple
                accept={files.audio ? MEDIA_ACCEPT : VISUAL_MEDIA_ACCEPT}
                aria-label="Files to add"
                onChange={(event) => {
                  if (event.target.files) files.add(event.target.files);
                  event.target.value = "";
                }}
              />
              <button
                type="button"
                className="bot-square"
                aria-label="Add files"
                title={files.audio ? "Add pictures, video or audio" : "Add pictures or video"}
                disabled={closed || busy}
                onClick={() => picker.current?.click()}
              >
                <Paperclip className="icon" aria-hidden="true" />
              </button>
            </>
          ) : null}
          {props.field ? props.field(field) : <PlainField {...field} />}
        </>
      }
      action={
        <button
          type="button"
          className={`btn chat-send ${props.plainSend ? "" : "btn-main"}`.trimEnd()}
          aria-label="Send"
          disabled={!canSend}
          onClick={send}
        >
          <ArrowUp className="icon" aria-hidden="true" />
        </button>
      }
    />
  );
}

function PlainField({ onValueChange, ...props }: FieldProps) {
  return <textarea {...props} dir="auto" onChange={(event) => onValueChange(event.target.value)} />;
}

function Chip({ label, onRemove, children }: { label: string; onRemove?: () => void; children: ReactNode }) {
  return (
    <li className="chat-chip">
      <span className="bots-cut">{children}</span>
      {onRemove ? (
        <button type="button" className="bot-square" aria-label={label} onClick={onRemove}>
          <X className="icon" aria-hidden="true" />
        </button>
      ) : null}
    </li>
  );
}

function StatusLine({
  bot,
  status,
  hold,
  onAct,
  link,
}: ChatComposerProps & { hold: ReturnType<typeof holdWords> | null }) {
  if (!status) return null;
  const line = ((): { tone?: LineTone; words: string; button?: string; act?: ChatAct; place?: ChatPlace } => {
    switch (status.is) {
      case "working":
        return {
          tone: "working",
          words: `${status.step ?? `${bot} is answering`}. You can keep writing.`,
          button: "Stop",
          act: { do: "stop_reply" },
        };
      case "failed":
        return {
          tone: "needs",
          words: `Failed: ${status.error.replace(/\.$/, "")}. Your message is kept.`,
          button: "Retry",
          act: { do: "retry_reply" },
        };
      case "stays":
        return { words: "This stays in the thread.", button: "Bring over", act: { do: "bring" } };
      case "always":
        return {
          words: "The final answer goes to the main chat by itself.",
          button: "Turn off",
          act: { do: "always_off" },
        };
      case "held":
        return { ...hold!, tone: hold!.needs_you ? "needs" : undefined };
    }
  })();
  return (
    <div className="chat-status">
      {line.tone ? <StateDot tone={line.tone} /> : null}
      {/* A step changes every few seconds, so only a reason is said aloud. */}
      <span role={status.is === "held" || status.is === "failed" ? "status" : undefined} dir="auto">{line.words}</span>
      {line.act ? (
        <button type="button" className="btn btn-plain" onClick={() => onAct(line.act!)}>{line.button}</button>
      ) : line.place ? (
        <GoTo go={link(line.place)} className="btn btn-plain">{line.button}</GoTo>
      ) : null}
    </div>
  );
}
