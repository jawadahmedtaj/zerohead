import { useCallback, useEffect, useRef, useState, type RefObject } from "react";
import { flushSync } from "react-dom";

/** How long after a wheel, touch or key a scroll still counts as the owner's (it covers momentum). */
const INTENT_MS = 300;
/** Upward travel that starts reading, so a tap that slips a few pixels does not. */
const START_TRAVEL = 24;
/** After the owner asked for the controls back it takes a deliberate scroll to hide them again. */
const RESTART_TRAVEL = 160;
/** How far from the latest message reading starts, measured once the composer is gone. */
const START_DISTANCE = 80;
/** The latest message counts as reached within the padding under it. */
const AT_LATEST = 32;
const SCROLL_KEYS = new Set(["ArrowUp", "ArrowDown", "PageUp", "PageDown", "Home", "End", " "]);

const fromLatest = (el: HTMLElement) => el.scrollHeight - el.clientHeight - el.scrollTop;

interface Options {
  /** Only a phone's open conversation has a reading mode. */
  enabled: boolean;
  /** Something is being typed in the controls that would be hidden, so leave them. */
  blocked: boolean;
  /** The scrolling message area. Its first child holds all the messages. */
  paneRef: RefObject<HTMLElement | null>;
  composerRef: RefObject<HTMLElement | null>;
  /** The elements above the messages that reading hides. */
  chromeAbove: (pane: HTMLElement) => Iterable<HTMLElement | null>;
}

/**
 * Hides the controls around a conversation while the owner reads back through it.
 *
 * Only a scroll that follows the owner's own wheel, touch or key starts it: resizes, new messages
 * and our own scrolling never do. It waits until there is room to give the space to the messages
 * without moving them, so the text under the finger stays where it is and the scroll position
 * cannot land back at the latest message by itself.
 */
export function useReadingMode({ enabled, blocked, paneRef, composerRef, chromeAbove }: Options) {
  const [on, setOn] = useState(false);
  const reading = on && enabled;
  const intentUntil = useRef(0);
  const last = useRef({ top: 0, width: 0, height: 0 });
  const travel = useRef(0);
  const waitingForRoom = useRef(false);
  const restarting = useRef(false);
  const wasWriting = useRef(false);

  const remember = useCallback((pane: HTMLElement) => {
    last.current = { top: pane.scrollTop, width: pane.clientWidth, height: pane.clientHeight };
  }, []);

  /** Applies a layout change around the messages, leaving them where they are on the screen. */
  const keepPlace = useCallback((change: () => void) => {
    const pane = paneRef.current;
    const messages = pane?.firstElementChild;
    if (!pane || !messages) return change();
    const latest = fromLatest(pane) <= AT_LATEST;
    const before = messages.getBoundingClientRect().top;
    flushSync(change);
    if (latest) pane.scrollTop = pane.scrollHeight;
    else pane.scrollTop += messages.getBoundingClientRect().top - before;
    travel.current = 0;
    waitingForRoom.current = false;
    remember(pane);
  }, [paneRef, remember]);

  const reset = useCallback(() => {
    setOn(false);
    intentUntil.current = 0;
    travel.current = 0;
    waitingForRoom.current = false;
    restarting.current = false;
    wasWriting.current = false;
  }, []);

  useEffect(() => {
    if (!enabled) reset();
  }, [enabled, reset]);

  function composerField() {
    return composerRef.current?.querySelector("textarea") ?? null;
  }

  function noteInput() {
    intentUntil.current = performance.now() + INTENT_MS;
  }

  function hasRoom(pane: HTMLElement): boolean {
    let above = 0;
    for (const el of chromeAbove(pane)) above += el?.offsetHeight ?? 0;
    const below = composerRef.current?.offsetHeight ?? 0;
    return pane.scrollTop >= above && fromLatest(pane) >= below + START_DISTANCE;
  }

  /** Call on every scroll of the messages. */
  function onScroll() {
    const pane = paneRef.current;
    if (!pane) return;
    const previous = last.current;
    remember(pane);
    if (!enabled) return;
    // A keyboard, a rotation or a growing composer moves the scroll position too.
    if (previous.width !== pane.clientWidth || previous.height !== pane.clientHeight) return;
    const moved = pane.scrollTop - previous.top;

    if (reading) {
      if (moved > 0 && fromLatest(pane) <= AT_LATEST) {
        keepPlace(() => setOn(false));
        restarting.current = false;
        const nothingFocused = document.activeElement === document.body;
        const touch = window.matchMedia("(pointer: coarse)").matches;
        // On a touch screen this would open the keyboard over the latest message.
        if (wasWriting.current && nothingFocused && !touch) composerField()?.focus({ preventScroll: true });
      }
      return;
    }

    if (fromLatest(pane) <= AT_LATEST) {
      restarting.current = false;
      waitingForRoom.current = false;
      travel.current = 0;
      return;
    }
    if (performance.now() > intentUntil.current) {
      travel.current = 0;
      return;
    }
    noteInput();
    if (moved < 0) travel.current -= moved;
    // A jump to the very top leaves no room to hold the messages still: start on the way down.
    else if (!waitingForRoom.current) travel.current = 0;
    const writing = document.activeElement !== null && document.activeElement === composerField();
    if (blocked || (restarting.current && writing)) return;
    if (travel.current < (restarting.current ? RESTART_TRAVEL : START_TRAVEL)) return;
    waitingForRoom.current = !hasRoom(pane);
    if (waitingForRoom.current) return;
    wasWriting.current = writing;
    keepPlace(() => setOn(true));
  }

  /** The owner asked for the controls while still in the history. */
  function restore(byKeyboard: boolean) {
    keepPlace(() => setOn(false));
    restarting.current = true;
    // The button that had the focus is gone.
    if (byKeyboard || wasWriting.current) composerField()?.focus({ preventScroll: true });
  }

  return {
    reading,
    reset,
    restore,
    keepPlace,
    onScroll,
    inputProps: {
      onWheel: noteInput,
      onTouchMove: noteInput,
      onKeyDown: (e: { key: string }) => {
        if (SCROLL_KEYS.has(e.key)) noteInput();
      },
      onPointerDown: (e: { target: EventTarget; currentTarget: EventTarget }) => {
        // The scrollbar.
        if (e.target === e.currentTarget) noteInput();
      },
    },
  };
}
