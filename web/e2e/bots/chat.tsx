import { useEffect, useRef, useState } from "react";
import { Mic } from "lucide-react";
import { BotTranscript } from "../../src/components/bots/BotTranscript";
import { BringOverSheet } from "../../src/components/bots/BringOverSheet";
import { ChatComposer, type ComposerFiles, type FieldProps } from "../../src/components/bots/ChatComposer";
import { ChatHead } from "../../src/components/bots/ChatHead";
import type { ChatEntry, ChatStatus, Quote, ThreadStart } from "../../src/components/bots/chatTypes";
import { hasOpenRequest } from "../../src/components/bots/chatWords";
import { FileCard } from "../../src/components/bots/Entry";
import { Results } from "../../src/components/bots/Results";
import type { BotState, MenuChoice } from "../../src/components/bots/types";
import { NOW } from "../../src/test/bots";
import {
  ADA_CHAT,
  EMAIL_CHAT,
  EMAIL_START,
  EVERY_KIND,
  HARD_CHAT,
  PARTY_CHAT,
  PARTY_START,
  RESULT_ROWS,
  longChat,
} from "../../src/test/botChat";
// The styles of the field it stands in for.
import "../../src/styles/slash.css";
import "../../src/components/voice/voice.css";
import { usePhone } from "../../src/lib/usePhone";
import { useReadingMode } from "../../src/lib/useReadingMode";

/*
 * One chat of the test page: ?chat=main | email | party | printer | failed-thread | new | rule |
 * every | hard | long | paged | middle | unread | hello | loading | error | results. With &status=, &bring=,
 * &quote, &file and &at=. It plays the screen's part: it keeps the draft, sends, and loads pages.
 */

const params = new URLSearchParams(location.search);
const PAGE = 50;

interface Scene {
  entries?: ChatEntry[];
  title?: string;
  start?: ThreadStart;
  state?: BotState;
  doing?: string;
  status?: ChatStatus;
  read?: number;
  bot?: string;
}

const dee: ChatEntry[] = [
  { seq: 1, kind: "owner", created_at: new Date(2026, 11, 22, 14, 10).getTime(), body: "Always sign replies with my name, not the company’s." },
  { seq: 2, kind: "reply", state: "done", created_at: new Date(2026, 11, 22, 14, 10).getTime(), body: "I can add that to my rules. It then counts for every reply." },
  { seq: 3, kind: "request", created_at: new Date(2026, 11, 22, 14, 10).getTime(), id: "c", request: { type: "change", file: "soul.md", added: "Sign every reply with the owner’s name." } },
];

const SCENES: Record<string, Scene> = {
  main: { entries: ADA_CHAT, doing: "Waiting for Bo" },
  email: { entries: EMAIL_CHAT, title: "Launch email", start: EMAIL_START, doing: "Done", status: { is: "stays" }, read: 2 },
  party: { entries: PARTY_CHAT, title: "Party for the launch", start: PARTY_START, state: "needs", doing: "Waiting on you" },
  printer: {
    entries: [{ seq: 1, kind: "reply", state: "done", created_at: NOW - 33 * 60_000, body: "I have a list of five printers. Now I compare their prices.", seconds: 40, steps: ["Searched the web"], cost_e7: 500_000 }],
    title: "Find a printer",
    start: { from: "bot", brief: "Find the cheapest printer.", task_number: 43 },
    state: "working",
    doing: "Answering",
    status: { is: "working", step: "Comparing the prices of five printers" },
  },
  "failed-thread": {
    entries: [{ seq: 1, kind: "owner", created_at: NOW - 67 * 60_000, body: "Does the sign-up form work on an old iPhone?" }],
    title: "Test the form on Safari",
    start: { from: "main", state: "failed", up_to: NOW - 75 * 60_000, error: "Claude Code lost its connection." },
    state: "needs",
    doing: "Failed",
    status: { is: "failed", error: "Claude Code lost its connection." },
    bot: "Cy",
  },
  new: { entries: [], title: "New thread", start: { from: "main", state: "unsent", up_to: NOW - 4 * 60_000 }, doing: "Not sent" },
  rule: { entries: dee, state: "needs", doing: "Waiting on you", read: 2, bot: "Dee" },
  every: { entries: EVERY_KIND, state: "working", doing: "Checking the prices", status: { is: "working", step: "Checking the prices" } },
  hard: { entries: HARD_CHAT, title: "Donaudampfschifffahrtselektrizitätenhauptbetriebswerk", doing: "تم الانتهاء" },
  long: { entries: longChat(Number(params.get("count") ?? 2000)), doing: "Idle" },
  paged: { entries: longChat(300), doing: "Idle" },
  /** Opened at an old message: 50 of 300 are loaded, with more on both sides. */
  middle: { entries: longChat(300), doing: "Idle" },
  unread: { entries: longChat(120), doing: "Idle", read: 96 },
  hello: { entries: [], doing: "Idle" },
  loading: { doing: "Idle" },
  error: { doing: "Idle" },
};

const STATUS: Record<string, ChatStatus> = {
  budget: { is: "held", hold: { why: "budget" } },
  usage: { is: "held", hold: { why: "usage", tool: "Claude Code", resets_at: NOW + 4 * 3_600_000 } },
  limit: { is: "held", hold: { why: "limit", runs: 12 } },
  room: { is: "held", hold: { why: "room", limit: "computer" } },
  archived: { is: "held", hold: { why: "archived" } },
  always: { is: "always" },
};

const messageMenu = (entry: ChatEntry): MenuChoice[] => [
  { id: "reply", label: "Reply", onPress: () => window.dispatchEvent(new CustomEvent("quote", { detail: entry })) },
  { id: "thread", label: "Start a thread here", note: "It starts from a short summary", onPress: () => {} },
  { id: "task", label: "Turn into a task", onPress: () => {} },
  { id: "star", label: entry.starred ? "Remove star" : "Star", note: "Starred messages are in Results", onPress: () => {} },
];

/** A field with a microphone, as `SlashComposer` draws it, without the computer it asks. */
function TestField({ onValueChange, ...props }: FieldProps) {
  return (
    <div className="slash-field">
      <textarea {...props} onChange={(event) => onValueChange(event.target.value)} />
      <span className="voice-dictate">
        <button type="button" className="voice-dictate-btn" aria-label="Dictate" disabled={props.disabled}>
          <Mic size={17} strokeWidth={1.75} aria-hidden="true" />
        </button>
      </span>
    </div>
  );
}

declare global {
  interface Window {
    chat: { arrive: (count: number) => void; write: (text: string, done?: boolean) => void; grow: (seq: number) => void; go: (seq: number) => void; read: number[]; loads: number };
  }
}

export function TestChat({ panel, onPanel }: { panel: boolean; onPanel: () => void }) {
  const name = params.get("chat")!;
  const scene = SCENES[name] ?? SCENES.main!;
  const bot = scene.bot ?? "Ada";
  const phone = usePhone();
  const all = useRef(scene.entries ?? []);
  const [entries, setEntries] = useState<ChatEntry[] | undefined>(() =>
    name === "paged" ? all.current.slice(-PAGE) : name === "middle" ? all.current.slice(100, 100 + PAGE) : scene.entries,
  );
  const [loading, setLoading] = useState(false);
  const [loadingNewer, setLoadingNewer] = useState(false);
  const [draft, setDraft] = useState(params.get("draft") ?? "");
  const [sent, setSent] = useState(0);
  const [target, setTarget] = useState<{ seq: number } | undefined>(() =>
    params.has("at") ? { seq: Number(params.get("at")) } : undefined,
  );
  const [quote, setQuote] = useState<Quote | null>(params.has("quote") ? { seq: 3, from: "owner", text: "Write the launch email and find a printer. Do both at once." } : null);
  const [files, setFiles] = useState<File[]>(() => (params.has("file") ? [new File(["x".repeat(48_000)], "shop-front.jpg")] : []));
  const [bring, setBring] = useState(params.has("bring"));
  const paneRef = useRef<HTMLDivElement>(null);
  const composerRef = useRef<HTMLDivElement>(null);
  const reading = useReadingMode({
    enabled: phone && Boolean(entries),
    blocked: false,
    paneRef,
    composerRef,
    chromeAbove: () => [document.querySelector<HTMLElement>(".chat-top")],
  });

  useEffect(() => {
    const onQuote = (event: Event) => {
      const entry = (event as CustomEvent<ChatEntry>).detail;
      setQuote({ seq: entry.seq, from: entry.kind === "owner" ? "owner" : "bot", text: "body" in entry ? entry.body : "" });
      composerRef.current?.querySelector("textarea")?.focus();
    };
    window.addEventListener("quote", onQuote);
    const lastSeq = (list: ChatEntry[]) => list.at(-1)?.seq ?? 0;
    window.chat = {
      read: [],
      loads: 0,
      arrive: (count) => setEntries((old = []) => [...old, ...longChat(count, lastSeq(old) + 1).map((e): ChatEntry => ({ seq: e.seq, kind: "reply", state: "done", created_at: NOW, body: `New answer ${e.seq}` }))]),
      write: (text, end) => setEntries((old = []) => {
        const last = old.at(-1);
        const open = last?.kind === "reply" && last.state === "writing";
        const seq = open ? last.seq : lastSeq(old) + 1;
        return [...(open ? old.slice(0, -1) : old), { seq, kind: "reply", state: end ? "done" : "writing", created_at: NOW, body: text }];
      }),
      grow: (seq) => setEntries((old) => old?.map((e) => (e.seq === seq && "body" in e ? { ...e, body: `${e.body}\n\n${"More text came. ".repeat(80)}` } as ChatEntry : e))),
      go: (seq) => setTarget({ seq }),
    };
    return () => window.removeEventListener("quote", onQuote);
  }, []);

  if (name === "results") {
    return (
      <section className="page-chat page-results">
        <Results bot="Ada" rows={RESULT_ROWS} now={NOW} more={{ loading: false, onLoad: () => {} }} />
      </section>
    );
  }

  const first = entries?.[0]?.seq ?? 0;
  const last = entries?.at(-1)?.seq ?? 0;
  const newer = name === "middle" && last < 300
    ? {
        loading: loadingNewer,
        onLoad: () => {
          setLoadingNewer(true);
          setTimeout(() => {
            setEntries((old = []) => [...old, ...all.current.slice(last, last + PAGE)]);
            setLoadingNewer(false);
          }, 300);
        },
        onNewest: () => void setTimeout(() => setEntries(all.current.slice(-PAGE)), 300),
      }
    : undefined;
  const older = (name === "paged" || name === "middle") && first > 1
    ? {
        loading,
        onLoad: () => {
          window.chat.loads++;
          setLoading(true);
          setTimeout(() => {
            setEntries((old = []) => [...all.current.slice(Math.max(0, first - 1 - PAGE), first - 1), ...old]);
            setLoading(false);
          }, 700);
        },
      }
    : undefined;
  const queue: ComposerFiles = {
    enabled: true,
    audio: true,
    files,
    errors: [],
    progress: null,
    add: (list) => setFiles((old) => [...old, ...list]),
    cancel: () => {},
    remove: (i) => setFiles((old) => old.filter((_, n) => n !== i)),
    mediaTarget: () => ({}),
  };
  const link = () => ({ onPress: () => {} });
  const text = params.get("bring") === "long" ? "A long answer. ".repeat(160) : "The launch email has the subject “Your prints, ready to hang” and is planned for Friday at 9:00.";

  return (
    <section className="page-chat bot-chat" data-reading={reading.reading || undefined} aria-label={scene.title ? `Thread ${scene.title} with ${bot}` : `Chat with ${bot}`}>
      <ChatHead
        bot={bot}
        state={scene.state ?? "idle"}
        doing={scene.doing ?? ""}
        botId={bot.toLowerCase()}
        role={bot === "Ada" ? "Lead" : undefined}
        thread={scene.title ? { title: scene.title, main: link() } : undefined}
        model={{ name: "Opus 5.6", effort: "High", onPress: () => {} }}
        answerOnly={params.has("only")}
        onNewThread={scene.title ? undefined : () => {}}
        menu={() => [
          ...(scene.title ? [{ id: "rename", label: "Rename", onPress: () => {} }, { id: "archive", label: "Archive thread", note: `You find it in the menu of ${bot}’s chat`, onPress: () => {} }] : [{ id: "fresh", label: "Start fresh", note: `${bot} forgets this chat. You keep the messages.`, onPress: () => {} }, { id: "pin", label: "Pin", note: "Stays at the top", onPress: () => {} }]),
        ]}
        panelOpen={panel}
        onPanel={onPanel}
        onBack={() => {}}
      />
      <BotTranscript
        chatId={name}
        bot={bot}
        entries={entries}
        failed={name === "error" ? { onRetry: () => {} } : undefined}
        now={NOW}
        readThrough={scene.read ?? null}
        start={scene.start}
        onSavePoints={async () => {}}
        older={older}
        newer={newer}
        target={target}
        sent={sent}
        onRead={(seq) => window.chat?.read.push(seq)}
        onAct={(act) => act.do === "bring" && setBring(true)}
        link={link}
        messageMenu={messageMenu}
        files={(entry) => (name === "main" && entry.seq === 2 ? <FileCard title="Launch plan" go={link()} /> : null)}
        paneRef={paneRef}
        reading={reading}
      />
      <ChatComposer
        ref={composerRef}
        bot={bot}
        now={NOW}
        inThread={Boolean(scene.title)}
        draft={draft}
        onDraft={setDraft}
        onSend={() => {
          setEntries((now = []) => {
            // From the middle of a chat the newest page takes the place of what is loaded.
            const old = newer ? all.current.slice(-PAGE) : now;
            return [...old, { seq: (old.at(-1)?.seq ?? 0) + 1, kind: "owner", created_at: NOW, body: draft, ...(quote ? { quote } : {}) }];
          });
          setDraft("");
          setQuote(null);
          setFiles([]);
          setSent(sent + 1);
        }}
        quote={quote}
        onNoQuote={() => setQuote(null)}
        files={queue}
        field={(props) => <TestField {...props} />}
        status={STATUS[params.get("status") ?? ""] ?? scene.status}
        plainSend={hasOpenRequest(entries ?? [])}
        onAct={(act) => act.do === "bring" && setBring(true)}
        link={link}
        reading={reading.reading}
        onShow={reading.restore}
      />
      <BringOverSheet open={bring} onOpenChange={setBring} bot={bot} text={text} byBot={params.get("bring") !== "own"} onBring={async () => {}} />
    </section>
  );
}
