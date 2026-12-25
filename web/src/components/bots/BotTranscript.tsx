import { ArrowDown } from "lucide-react";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type RefObject } from "react";
import type { useReadingMode } from "../../lib/useReadingMode";
import { OlderMessages, Transcript } from "../conversation/Transcript";
import type { ChatEntry, ThreadStart } from "./chatTypes";
import { chatLines, countNew, firstUnread, mainRequest, newWords, spokenWords } from "./chatWords";
import { Entry, type EntryTools } from "./Entry";
import { StartCard } from "./ThreadCards";
import { useKeptPlace } from "./useKeptPlace";
import "./bots.css";
import "./botChat.css";

/** Entries drawn at first, and with each step toward the ones that are not drawn yet. */
const DRAWN = 80;
const STEP = 40;
/** More than these are never drawn at once: those far from what is being read go again. */
const MOST = 240;
/** Closer to an end than this, the next entries are fetched or drawn. */
const AHEAD_PX = 900;

/** The entries on one side of those that are loaded. */
export interface More {
  loading: boolean;
  failed?: boolean;
  onLoad: () => void;
}

export interface BotTranscriptProps extends Omit<EntryTools, "onQuote"> {
  /** The task of the conversation. Another one starts afresh. */
  chatId: string;
  /** Oldest first. Unset: they are on their way. */
  entries?: readonly ChatEntry[];
  failed?: { onRetry: () => void };
  now: number;
  /** The last entry the owner had read when he opened the chat. "New" stands after it. */
  readThrough?: number | null;
  /** The card at the top of a thread. */
  start?: ThreadStart;
  onSavePoints?: (points: string[]) => Promise<void>;
  /** Set while there are older entries than those given. */
  older?: More;
  /**
   * Set while there are newer ones, as after opening an old message. `onNewest` gives the newest
   * page in their place and unsets it, and so does the screen when he sends.
   */
  newer?: More & { onNewest: () => void };
  /** Opens at this entry and marks it. Give it together with entries that have it. A new object goes there again. */
  target?: { seq: number };
  /** Where he was in this chat, when he comes back to it, and who is told where he is. */
  kept?: { begin: { seq: number; top: number } | null | undefined; note: (place: { seq: number; top: number } | null) => void };
  /** Raise it when the owner sends: the chat goes to its end. */
  sent?: number;
  /** The newest entry the owner has seen. Called with a higher one each time. */
  onRead?: (seq: number) => void;
  /** A quoted message that is not among the entries. The screen loads around it and sets `target`. */
  onFind?: (seq: number) => void;
  paneRef?: RefObject<HTMLDivElement | null>;
  /** On a phone, `useReadingMode` with the same `paneRef`. */
  reading?: Pick<ReturnType<typeof useReadingMode>, "onScroll" | "inputProps">;
}

/**
 * The messages of a bot's main chat or of a thread (plan 51 §3). It owns what depends on the scroll
 * position and nothing else: the place being read, how many entries are drawn, and the count of new
 * messages. Everything it shows and does comes from the screen.
 */
export function BotTranscript(props: BotTranscriptProps) {
  const { entries, failed, bot } = props;
  if (!entries) {
    return (
      <div className="bot-transcript">
        <Transcript>
          {failed ? (
            <div className="chat-wait" role="alert">
              <p>This chat could not be loaded.</p>
              <button type="button" className="btn" onClick={failed.onRetry}>Try again</button>
            </div>
          ) : (
            <p className="chat-wait" role="status">Loading the chat with {bot}…</p>
          )}
        </Transcript>
      </div>
    );
  }
  return <Messages key={props.chatId} {...props} entries={entries} />;
}

/** The drawn part of the entries, by `seq`. Without `to` it goes to the end and grows with it. */
interface Span {
  from: number;
  to: number | null;
}

function endSpan(entries: readonly ChatEntry[]): Span {
  return { from: entries.at(-DRAWN)?.seq ?? entries[0]?.seq ?? 0, to: null };
}

function spanAround(entries: readonly ChatEntry[], seq: number): Span {
  const at = Math.max(0, entries.findIndex((entry) => entry.seq >= seq));
  const to = at + DRAWN / 2;
  return { from: entries[Math.max(0, at - DRAWN / 2)]?.seq ?? 0, to: to < entries.length ? entries[to]!.seq : null };
}

function Messages(props: BotTranscriptProps & { entries: readonly ChatEntry[] }) {
  const { bot, entries, now, readThrough = null, start, older, newer, target, sent = 0, onRead, reading } = props;
  const ownPane = useRef<HTMLDivElement>(null);
  const paneRef = props.paneRef ?? ownPane;
  const last = entries.at(-1)?.seq ?? 0;
  const [begin] = useState(() => {
    const place = props.kept?.begin;
    return !target && place && entries.some((entry) => entry.seq === place.seq) ? place : null;
  });

  // Where unread started. Reading does not take the line away. Sending does.
  const [firstNew, setFirstNew] = useState(() => (readThrough === null ? undefined : firstUnread(entries, readThrough)));
  const [span, setSpan] = useState<Span>(() =>
    target ? spanAround(entries, target.seq) : begin ? spanAround(entries, begin.seq) : firstNew !== undefined ? spanAround(entries, firstNew) : endSpan(entries),
  );
  const [marked, setMarked] = useState<number | null>(null);
  const [atEnd, setAtEnd] = useState(true);
  /** The newest entry when the owner was last at the end. */
  const [seen, setSeen] = useState(last);
  /** He has been at the end since the "New" line was drawn, so what comes later may move it. */
  const [readAll, setReadAll] = useState(false);
  /** Where the next layout brings the owner, once it is drawn. */
  const goingTo = useRef<{ how: "marked" | "new"; seq: number } | { how: "kept"; seq: number; top: number } | { how: "end" } | null>(
    target ? { seq: target.seq, how: "marked" } : begin ? { ...begin, how: "kept" } : firstNew !== undefined ? { seq: firstNew, how: "new" } : null,
  );
  /** He asked for the newest message, or sent one. */
  const [wantsEnd, setWantsEnd] = useState(false);
  const askedFor = useRef({ older: NaN, newer: NaN });

  const wholeEnd = span.to === null && !newer;
  const place = useKeptPlace(paneRef, wholeEnd, look);

  /** After a scroll or a change: more entries when an end is near, and what has been read. */
  function look() {
    const pane = paneRef.current;
    if (!pane) return;
    const end = place.isFollowing();
    if (end !== atEnd) setAtEnd(end);
    if (end && seen !== last) setSeen(last);
    if (end && !readAll && document.visibilityState === "visible") setReadAll(true);
    // Not laid out: a test, or a chat that is hidden.
    if (pane.clientHeight === 0) return;
    if (!goingTo.current) props.kept?.note(place.current());
    if (pane.scrollTop < AHEAD_PX) {
      const first = entries.findIndex((entry) => entry.seq >= span.from);
      if (first > 0) {
        const from = Math.max(0, first - STEP);
        const to = from + MOST - 1;
        setSpan({
          from: entries[from]!.seq,
          to: to < entries.length && (span.to === null || entries[to]!.seq < span.to) ? entries[to]!.seq : span.to,
        });
      }
      else if (older && !older.loading && !older.failed && entries[0] && askedFor.current.older !== entries[0].seq) {
        askedFor.current.older = entries[0].seq;
        older.onLoad();
      }
    }
    if (pane.scrollHeight - pane.clientHeight - pane.scrollTop < AHEAD_PX) {
      if (span.to !== null) {
        const after = entries.findIndex((entry) => entry.seq > span.to!);
        const to = after < 0 ? entries.length : after + STEP;
        setSpan({
          from: Math.max(span.from, entries[Math.max(0, to - MOST)]?.seq ?? 0),
          to: to < entries.length ? entries[to]!.seq : null,
        });
      } else if (newer && !newer.loading && !newer.failed && askedFor.current.newer !== last) {
        askedFor.current.newer = last;
        newer.onLoad();
      }
    }
    noteRead(pane);
  }

  const readTo = useRef(readThrough ?? -1);
  /** The last entry that begins in view, while the page is looked at. */
  function noteRead(pane: HTMLElement) {
    if (!onRead || document.visibilityState !== "visible" || last <= readTo.current) return;
    const bottom = pane.getBoundingClientRect().bottom;
    for (let el = pane.firstElementChild?.lastElementChild; el; el = el.previousElementSibling) {
      const seq = Number((el as HTMLElement).dataset.seq ?? NaN);
      if (seq <= readTo.current) return;
      if (seq > readTo.current && el.getBoundingClientRect().top < bottom - 24) {
        readTo.current = seq;
        return onRead(seq);
      }
    }
  }

  function goTo(seq: number) {
    if (!entries.some((entry) => entry.seq === seq)) return props.onFind?.(seq);
    goingTo.current = { seq, how: "marked" };
    setSpan(spanAround(entries, seq));
    // Also when it is marked already: the press must bring the owner there again.
    setMarked(null);
  }

  function toNewest() {
    if (newer) {
      setWantsEnd(true);
      return newer.onNewest();
    }
    // The first new one stands at the top when they do not all fit.
    const first = firstUnread(entries, seen);
    goingTo.current = first === undefined ? { how: "end" } : { how: "new", seq: first };
    setSpan(first === undefined ? endSpan(entries) : spanAround(entries, first));
    setMarked(null);
    setSeen(last);
    paneRef.current?.focus({ preventScroll: true });
  }

  // The same object again is the same wish.
  const [wished, setWished] = useState(target);
  if (target !== wished) {
    setWished(target);
    if (target) {
      setSpan(spanAround(entries, target.seq));
      setMarked(null);
      goingTo.current = { seq: target.seq, how: "marked" };
    }
  }
  const [sentBefore, setSentBefore] = useState(sent);
  if (sent !== sentBefore) {
    setSentBefore(sent);
    setFirstNew(undefined);
    setMarked(null);
    setWantsEnd(true);
  }
  // The newest entries may still have to be loaded, and take the place of those that are here.
  if (wantsEnd && !newer) {
    setWantsEnd(false);
    setSpan(endSpan(entries));
    goingTo.current = { how: "end" };
  }
  // What arrives while the owner reads back or is away gets the line. What he sees arrive does not.
  const [lastBefore, setLastBefore] = useState(last);
  if (last !== lastBefore) {
    setLastBefore(last);
    const away = !atEnd || document.visibilityState !== "visible";
    if (away && (firstNew === undefined || readAll)) {
      const first = firstUnread(entries, Math.max(seen, lastBefore));
      if (first !== undefined) {
        setFirstNew(first);
        setReadAll(false);
      }
    }
  }

  // After the place was kept (`useKeptPlace`), because these move it on purpose.
  useLayoutEffect(() => {
    const going = goingTo.current;
    if (going?.how === "end") {
      if (wholeEnd) {
        goingTo.current = null;
        place.toEnd();
      }
    } else if (going) {
      const el = paneRef.current?.querySelector(`[data-seq="${going.seq}"]`);
      if (el instanceof HTMLElement) {
        goingTo.current = null;
        if (going.how === "kept") {
          place.toPlace(el, going.top);
          return look();
        }
        const line = el.previousElementSibling;
        place.toElement(going.how === "new" && line?.classList.contains("chat-new") ? line : el, going.how === "new" ? "top" : "middle");
        if (going.how === "marked") setMarked(going.seq);
      }
    }
    look();
  });

  useEffect(() => {
    if (marked === null) return;
    paneRef.current?.querySelector<HTMLElement>(`[data-seq="${marked}"]`)?.focus({ preventScroll: true });
  }, [marked, paneRef]);

  // Coming back to the page reads what is in view.
  const lookNow = useRef(look);
  lookNow.current = look;
  useEffect(() => {
    const visible = () => lookNow.current();
    document.addEventListener("visibilitychange", visible);
    return () => document.removeEventListener("visibilitychange", visible);
  }, []);

  const tools = useStableTools(props, goTo);
  const drawn = entries.filter((entry) => entry.seq >= span.from && (span.to === null || entry.seq <= span.to));
  const main = mainRequest(entries);
  const fresh = atEnd ? 0 : countNew(entries, seen);
  const top = drawn[0] === entries[0] && !older;

  return (
    <div className="bot-transcript">
      <Transcript
        ref={paneRef}
        role="region"
        aria-label={`Messages with ${bot}`}
        tabIndex={0}
        {...reading?.inputProps}
        onScroll={() => {
          place.onScroll();
          look();
          reading?.onScroll();
        }}
        onClickCapture={(event) => place.onPress(event.target)}
      >
        {older ? (
          older.failed ? (
            <div className="chat-wait" role="alert">
              <p>Older messages could not be loaded.</p>
              <button type="button" className="btn" onClick={older.onLoad}>Try again</button>
            </div>
          ) : (
            <OlderMessages loading={older.loading} onLoad={older.onLoad} />
          )
        ) : null}
        {start && top ? (
          <StartCard
            start={start}
            bot={bot}
            now={now}
            onAct={tools.onAct}
            link={tools.link}
            onSavePoints={props.onSavePoints ?? (async () => {})}
          />
        ) : null}
        {entries.length === 0 && !start ? (
          <p className="chat-note">Say hello to {bot}. Nothing runs until you write.</p>
        ) : null}
        {chatLines(drawn, firstNew, now).flatMap(({ entry, day, first_new }) => [
          day ? <p key={`${entry.seq}-day`} className="chat-day">{day}</p> : null,
          first_new ? <p key={`${entry.seq}-new`} className="chat-new"><span>New</span></p> : null,
          <Entry
            // A group keeps its place on the screen while it grows.
            key={(entry.kind === "handoff" && entry.seqs?.[0]) || entry.seq}
            entry={entry}
            tools={tools}
            main={entry.kind === "request" && entry.id === main}
            marked={entry.seq === marked}
            now={entry.kind === "work" || entry.kind === "handoff" ? now : 0}
          />,
        ])}
        {newer?.failed ? (
          <div className="chat-wait" role="alert">
            <p>Newer messages could not be loaded.</p>
            <button type="button" className="btn" onClick={newer.onLoad}>Try again</button>
          </div>
        ) : null}
      </Transcript>
      {fresh > 0 || newer ? (
        <button type="button" className="btn chat-jump" onClick={toNewest}>
          {fresh > 0 && !newer ? newWords(fresh) : "Go to the newest messages"}
          <ArrowDown className="icon" aria-hidden="true" />
        </button>
      ) : null}
      <NewSpoken entries={entries} bot={bot} />
    </div>
  );
}

/**
 * The same object for every entry, however often the screen hands over new functions, so a press of
 * a key in the message box does not draw a long chat again. It always calls the newest ones.
 */
function useStableTools(props: BotTranscriptProps, onQuote: (seq: number) => void): EntryTools {
  const latest = useRef({ props, onQuote });
  latest.current = { props, onQuote };
  const { bot } = props;
  const has = {
    menu: Boolean(props.messageMenu),
    files: Boolean(props.files),
    cards: Boolean(props.cards),
    steps: Boolean(props.steps),
    request: Boolean(props.request),
  };
  const link = useCallback<EntryTools["link"]>((to) => {
    const go = latest.current.props.link(to);
    return go.onPress ? { href: go.href, onPress: () => latest.current.props.link(to).onPress?.() } : go;
  }, []);
  return useMemo(
    () => ({
      bot,
      link,
      onAct: (act) => latest.current.props.onAct(act),
      onQuote: (seq) => latest.current.onQuote(seq),
      messageMenu: has.menu ? (entry) => latest.current.props.messageMenu?.(entry) ?? [] : undefined,
      files: has.files ? (entry) => latest.current.props.files?.(entry) : undefined,
      cards: has.cards ? (entry) => latest.current.props.cards?.(entry) : undefined,
      steps: has.steps ? (entry) => latest.current.props.steps?.(entry) : undefined,
      request: has.request ? (entry, main, plain) => latest.current.props.request?.(entry, main, plain) : undefined,
    }),
    [bot, link, has.menu, has.files, has.cards, has.steps, has.request],
  );
}

/**
 * Says each new message once, when it is finished, to a screen reader. The messages themselves are
 * no live region, because a reply that is being written would be read in pieces.
 */
function NewSpoken({ entries, bot }: { entries: readonly ChatEntry[]; bot: string }) {
  const [words, setWords] = useState("");
  const said = useRef<{ through: number; open: Set<number> } | null>(null);
  useEffect(() => {
    const last = entries.at(-1)?.seq ?? 0;
    const before = said.current;
    const writing = entries.filter((entry) => entry.kind === "reply" && entry.state === "writing").map((entry) => entry.seq);
    said.current = { through: Math.max(last, before?.through ?? 0), open: new Set(writing) };
    if (!before) return;
    const fresh = entries.filter((entry) => entry.seq > before.through || before.open.has(entry.seq));
    const spoken = fresh.map((entry) => spokenWords(entry, bot)).filter(Boolean).join(" ");
    if (spoken) setWords(spoken);
  }, [entries, bot]);
  return <p className="sr-only" role="status">{words}</p>;
}
