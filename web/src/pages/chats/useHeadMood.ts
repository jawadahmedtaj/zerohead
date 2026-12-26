import { useEffect, useRef, useState } from "react";
import type { Mood } from "../../components/character/moods";

/** How long it is glad about an answer it just gave. */
const GLAD_MS = 4_000;

/**
 * What the character above a chat acts out: it listens while the owner writes and is glad for a
 * moment when its answer is done. Whatever waits for him or goes on wins.
 */
export function useHeadMood(mood: Mood, replying: boolean, writing: boolean): Mood {
  const [glad, setGlad] = useState(false);
  const was = useRef(replying);
  useEffect(() => {
    const ended = was.current && !replying;
    was.current = replying;
    if (!ended) return setGlad(false);
    setGlad(true);
    const timer = setTimeout(() => setGlad(false), GLAD_MS);
    return () => clearTimeout(timer);
  }, [replying]);
  if (mood !== "idle" && mood !== "done") return mood;
  if (writing) return "listen";
  // What is unread elsewhere is read here, so it is not glad for ever.
  return glad ? "done" : "idle";
}
