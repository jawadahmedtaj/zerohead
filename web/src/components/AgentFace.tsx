import { createContext, useContext } from "react";
import type { BotLook } from "../api/types";
import type { FaceRing } from "../lib/agentsState";
import { Character } from "./character/Character";
import { lookOf } from "./character/look";
import type { Mood } from "./character/moods";

export function agentInitial(name: string): string {
  const first = Array.from(name.trim())[0];
  return first ? first.toUpperCase() : "?";
}

/** What is known of each bot: the look its owner chose, and what it acts out now. */
export type Cast = ReadonlyMap<string, { look?: BotLook; mood: Mood }>;

/** Filled once by the shell, so that a bot looks the same on every screen. */
export const CastContext = createContext<Cast>(new Map());

/** What a row says of its agent wins over what the bot does elsewhere. */
function moodIn(ring: FaceRing, known: Mood | undefined): Mood {
  if (ring === "you") return known === "broke" || known === "failed" ? known : "needs";
  const working = known !== undefined && ["think", "read", "search", "write", "build", "ask"].includes(known);
  if (ring === "working") return working ? known : "build";
  return known && !working && known !== "needs" ? known : "idle";
}

/**
 * An agent's face: its character, acting out what it does. The state is always said in words next to
 * it, so the face itself is hidden from screen readers. Without an ID, for a team or somebody who is
 * not known any more, it is a circle with an initial.
 */
export function AgentFace({
  id,
  name,
  ring = null,
  mood,
  look,
  small = false,
}: {
  id?: string | null;
  name: string;
  ring?: FaceRing;
  /** What it acts out, where the screen knows better. */
  mood?: Mood;
  look?: BotLook;
  /** 22 px, for a line of text (the task's header). */
  small?: boolean;
}) {
  const known = useContext(CastContext).get(id ?? "");
  const size = small ? "face face-sm" : "face";
  if (!id) {
    return <span className={size} aria-hidden="true">{agentInitial(name)}</span>;
  }
  return (
    <span className={`${size} face-character`} aria-hidden="true">
      <Character look={look ?? known?.look ?? lookOf(id)} mood={mood ?? moodIn(ring, known?.mood)} small />
    </span>
  );
}
