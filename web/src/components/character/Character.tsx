import { useEffect, useRef } from "react";
import type { BotLook } from "../../api/types";
import { drawCharacter, hasFur, makeFur, Moving } from "./draw";
import { isCalm, type Mood } from "./moods";
import "./character.css";

const REDUCED = "(prefers-reduced-motion: reduce)";
/** A second in which each pose says what it is, for one that stands still. */
const STILL_AT = 1.6;

interface Actor {
  canvas: HTMLCanvasElement;
  look: BotLook;
  mood: Mood;
  small: boolean;
  seen: boolean;
  /** So that two beside each other do not move alike. */
  off: number;
  moving?: Moving;
  drawnAt: number;
  blinkAt: number;
  text: string;
  textAt: number;
  /** What a still one shows now. */
  drawn?: string;
}

/* One clock for all of them. It rests while none is on the screen, and in a hidden tab. */
const actors = new Set<Actor>();
let frame = 0;

function resize({ canvas }: Actor): number {
  const px = Math.round(canvas.clientWidth * Math.min(2, window.devicePixelRatio || 1));
  // Both sides: an empty canvas is 300 by 150.
  if (px > 0 && (canvas.width !== px || canvas.height !== px)) canvas.width = canvas.height = px;
  return px;
}

function draw(actor: Actor, now: number, still: boolean): void {
  const g = actor.canvas.getContext("2d");
  const px = resize(actor);
  if (!g || px === 0 || !hasFur(actor.look, px)) return;
  if (now - actor.textAt > 1) {
    actor.text = getComputedStyle(actor.canvas).color;
    actor.textAt = now;
  }
  const { look, mood, small, text } = actor;
  if (still) {
    const drawn = `${look.shape} ${look.color} ${mood} ${px} ${text}`;
    if (actor.drawn === drawn) return;
    actor.drawn = drawn;
    drawCharacter(g, { look, mood, small, text, px, still, t: STILL_AT, blink: 1, pose: new Moving(mood, STILL_AT).pose });
    return;
  }
  actor.drawn = undefined;
  const t = now + actor.off;
  const dt = Math.min(0.05, now - actor.drawnAt);
  actor.drawnAt = now;
  actor.moving ??= new Moving(mood, t);
  actor.moving.step(mood, t, dt);
  if (now > actor.blinkAt + 0.16) actor.blinkAt = now + 2 + Math.random() * 3.5;
  const blink = now > actor.blinkAt ? Math.abs(((now - actor.blinkAt) / 0.16) * 2 - 1) : 1;
  drawCharacter(g, { look, mood, small, text, px, still, t, blink, pose: actor.moving.pose });
}

function tick(ms: number): void {
  frame = 0;
  const now = ms / 1000;
  const still = window.matchMedia(REDUCED).matches;
  let painted = false;
  for (const actor of actors) {
    if (!actor.seen) continue;
    // One new fur in a frame, so that a long list does not hold up the page.
    if (!painted) {
      const px = resize(actor);
      if (px > 0 && !hasFur(actor.look, px)) {
        makeFur(actor.look, px);
        painted = true;
      }
    }
    const every = still ? 0 : actor.small && isCalm(actor.mood) ? 1 / 12 : 1 / 32;
    if (now - actor.drawnAt >= every) draw(actor, now, still);
  }
  // Those that stand still are only looked at now and then, for another colour of the text.
  if (still && !painted) setTimeout(wake, 400);
  else wake();
}

function wake(): void {
  if (frame === 0 && [...actors].some((actor) => actor.seen)) frame = requestAnimationFrame(tick);
}

let watcher: IntersectionObserver | undefined;
const byCanvas = new WeakMap<Element, Actor>();

function watch(actor: Actor): () => void {
  watcher ??= new IntersectionObserver((entries) => {
    for (const entry of entries) {
      const found = byCanvas.get(entry.target);
      if (found) found.seen = entry.isIntersecting;
    }
    wake();
  });
  byCanvas.set(actor.canvas, actor);
  actors.add(actor);
  watcher.observe(actor.canvas);
  return () => {
    actors.delete(actor);
    watcher?.unobserve(actor.canvas);
  };
}

/**
 * A bot's character. What it does is always said in words beside it, so it is hidden from screen
 * readers. With reduced motion it stands still in the pose of what it does.
 */
export function Character({ look, mood = "idle", small = false }: { look: BotLook; mood?: Mood; small?: boolean }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const actor = useRef<Actor>(undefined);
  useEffect(() => {
    // Nothing to draw with, as in a test.
    if (typeof Path2D === "undefined" || typeof IntersectionObserver === "undefined") return;
    actor.current = {
      canvas: canvas.current!,
      look,
      mood,
      small,
      seen: false,
      off: Math.random() * 13,
      drawnAt: 0,
      blinkAt: 0,
      text: "",
      textAt: -2,
    };
    return watch(actor.current);
    // The next effect keeps it in step.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  useEffect(() => {
    if (!actor.current) return;
    Object.assign(actor.current, { look, mood, small });
    wake();
  }, [look, mood, small]);
  return <canvas ref={canvas} className="character" data-mood={mood} aria-hidden="true" />;
}
