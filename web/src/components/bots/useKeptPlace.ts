import { useCallback, useEffect, useLayoutEffect, useRef, type RefObject } from "react";

/** How close to the end still counts as reading the newest message (as in `useFollowLatest`). */
const NEAR_END = 80;
/** How long after a press a change of height counts as its answer. */
const PRESS_MS = 500;
/** An entry the owner is brought to stands this far under the top. */
const UNDER_TOP = 44;

/**
 * Keeps the line being read where it is, whatever changes around it: older messages above it, a
 * picture that loads, a reply that grows, a wider window. At the end it follows the newest message
 * instead. It remembers the first entry in view and its place on the screen, and after each change
 * it scrolls by as much as that entry moved without the owner.
 *
 * The browser moves the page before it tells us, so a scroll of his and a change of ours can be seen
 * together. What he scrolled is therefore always taken apart from what the content moved. Without
 * that, a reply that is being written would hold his wheel back.
 *
 * The browser's own scroll anchoring is off (botChat.css): Safari has none, and two of them would
 * move the text twice. Places are those on the screen and not in the pane, so it agrees with
 * `useReadingMode`, which moves the pane itself.
 */
export function useKeptPlace(paneRef: RefObject<HTMLElement | null>, canFollow: boolean, changed: () => void) {
  const following = useRef(true);
  const place = useRef<{ el: Element; top: number } | null>(null);
  /** The pane when the place was read. */
  const was = useRef({ top: 0, height: 0 });
  const pressed = useRef<{ el: Element; top: number; at: number } | null>(null);
  const mayFollow = useRef(canFollow);
  mayFollow.current = canFollow;

  /** Reads where he is now. */
  const note = useCallback(() => {
    const pane = paneRef.current;
    if (!pane) return;
    const el = firstInView(pane);
    place.current = el && { el, top: el.getBoundingClientRect().top };
    was.current = { top: pane.scrollTop, height: pane.scrollHeight };
  }, [paneRef]);

  /** After a scroll or a change: takes in what he scrolled, and puts back what moved without him. */
  const hold = useCallback(() => {
    const pane = paneRef.current;
    if (!pane) return;
    const press = pressed.current;
    if (press && press.el.isConnected && performance.now() - press.at < PRESS_MS) {
      // What he opened or closed stays under his finger, also at the end.
      pane.scrollTop += press.el.getBoundingClientRect().top - press.top;
      following.current = mayFollow.current && fromEnd(pane) < 1;
      note();
      return;
    }
    let scrolled = pane.scrollTop - was.current.top;
    // Shorter content pulls the page up by itself.
    if (scrolled < 0 && pane.scrollHeight < was.current.height && fromEnd(pane) < 1) scrolled = 0;

    // Any scroll up is reading back. Only going down to the end follows again.
    if (!mayFollow.current || scrolled < -1) following.current = false;
    else if (fromEnd(pane) < (scrolled > 0 ? NEAR_END : 1)) following.current = true;

    if (following.current) pane.scrollTop = pane.scrollHeight;
    else if (place.current?.el.isConnected) {
      const moved = place.current.el.getBoundingClientRect().top - place.current.top;
      // Not moved at all: somebody else kept the place already.
      if (Math.abs(moved) >= 0.5 && Math.abs(moved + scrolled) >= 0.5) pane.scrollTop += moved + scrolled;
    }
    note();
  }, [paneRef, note]);

  const change = useRef(changed);
  change.current = changed;
  // Pictures, cards and fonts change the height without a render of ours. Before it is painted.
  useEffect(() => {
    const pane = paneRef.current;
    if (!pane || typeof ResizeObserver === "undefined") return;
    const sizes = new ResizeObserver(() => {
      hold();
      change.current();
    });
    sizes.observe(pane);
    if (pane.firstElementChild) sizes.observe(pane.firstElementChild);
    return () => sizes.disconnect();
  }, [paneRef, hold]);

  useLayoutEffect(hold);

  return {
    /** Call on every scroll of the messages. */
    onScroll() {
      pressed.current = null;
      hold();
    },
    /** True while the newest message is in view and new ones are followed. */
    isFollowing: () => following.current && mayFollow.current,
    toEnd() {
      following.current = true;
      pressed.current = null;
      const pane = paneRef.current;
      if (pane) pane.scrollTop = pane.scrollHeight;
      note();
    },
    /** Brings an element into view, near the top or in the middle, and stays there. */
    toElement(el: Element, where: "top" | "middle") {
      const pane = paneRef.current;
      if (!pane) return;
      const box = el.getBoundingClientRect();
      const area = pane.getBoundingClientRect();
      const free = where === "top" ? UNDER_TOP : Math.max(UNDER_TOP, (pane.clientHeight - box.height) / 2);
      pressed.current = null;
      pane.scrollTop += box.top - area.top - free;
      following.current = mayFollow.current && fromEnd(pane) < 1;
      note();
    },
    /** The entry he reads and how far it stands under the top, or null at the end. */
    current(): { seq: number; top: number } | null {
      const at = place.current;
      const pane = paneRef.current;
      if (!pane || (following.current && mayFollow.current) || !(at?.el instanceof HTMLElement)) return null;
      return { seq: Number(at.el.dataset.seq), top: at.top - pane.getBoundingClientRect().top };
    },
    /** Puts an entry back where it stood. */
    toPlace(el: Element, top: number) {
      const pane = paneRef.current;
      if (!pane) return;
      pressed.current = null;
      pane.scrollTop += el.getBoundingClientRect().top - pane.getBoundingClientRect().top - top;
      following.current = mayFollow.current && fromEnd(pane) < 1;
      note();
    },
    /** For presses in the messages: a fold or a card that opens in place. */
    onPress(target: EventTarget) {
      const el = target instanceof Element ? target.closest("summary, [aria-expanded]") : null;
      pressed.current = el && { el, top: el.getBoundingClientRect().top, at: performance.now() };
    },
  };
}

const fromEnd = (pane: HTMLElement) => pane.scrollHeight - pane.clientHeight - pane.scrollTop;

/** The first entry that begins in view, or the one that fills it. They stand in order, so it halves. */
function firstInView(pane: HTMLElement): Element | null {
  const all = pane.firstElementChild?.children;
  if (!all) return null;
  const top = pane.getBoundingClientRect().top;
  const bottom = top + pane.clientHeight;
  let low = 0;
  let high = all.length;
  while (low < high) {
    const middle = (low + high) >> 1;
    if (all[middle]!.getBoundingClientRect().top < top) low = middle + 1;
    else high = middle;
  }
  // Only entries: a row such as "Load earlier messages" goes when it did its work.
  for (let i = low; i < all.length; i++) {
    const el = all[i]!;
    if (!(el instanceof HTMLElement) || !el.dataset.seq) continue;
    if (el.getBoundingClientRect().top < bottom) return el;
    break;
  }
  for (let i = Math.min(low, all.length) - 1; i >= 0; i--) {
    const el = all[i]!;
    if (el instanceof HTMLElement && el.dataset.seq) return el;
  }
  return null;
}
