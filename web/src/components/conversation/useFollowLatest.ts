import { useCallback, useEffect, useRef, type RefObject } from "react";

/** How close to the end still counts as reading the latest message. */
const NEAR_LATEST = 80;

/**
 * Keeps the latest message in view as messages arrive and grow, until the owner scrolls away from
 * it. It owns only whether to follow. The page owns the pane and says when to follow again (a new
 * conversation, a message sent). Never smooth: a streamed reply grows many times a second.
 */
export function useFollowLatest(
  paneRef: RefObject<HTMLElement | null>,
  messageCount: number,
  latestText: string,
) {
  /** Goes on an empty element after the last message. */
  const endRef = useRef<HTMLDivElement | null>(null);
  const following = useRef(true);

  useEffect(() => {
    if (!following.current) return;
    if (typeof endRef.current?.scrollIntoView === "function") {
      endRef.current.scrollIntoView({ behavior: "auto", block: "end" });
    }
  }, [messageCount, latestText]);

  const follow = useCallback(() => {
    following.current = true;
  }, []);

  /** Call on every scroll of the messages. */
  const onScroll = useCallback(() => {
    const pane = paneRef.current;
    if (!pane) return;
    following.current = pane.scrollHeight - pane.scrollTop - pane.clientHeight < NEAR_LATEST;
  }, [paneRef]);

  return { endRef, follow, onScroll };
}
