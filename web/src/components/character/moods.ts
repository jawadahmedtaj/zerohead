/** What a character acts out. Each is a pose of its own, with something in its paws where it helps. */
export type Mood =
  | "idle"
  | "listen"
  | "think"
  | "read"
  | "search"
  | "write"
  | "build"
  | "ask"
  | "needs"
  | "done"
  | "failed"
  | "tired"
  | "broke"
  | "sleep";

/** One pose. Places are in the character's own 100 by 100 box. */
export interface Pose {
  tilt: number;
  /** Stretched and moved as a whole. */
  sx: number;
  sy: number;
  dx: number;
  dy: number;
  /** Where it looks, -1 to 1. */
  lookX: number;
  lookY: number;
  eyeH: number;
  eyeW: number;
  /** How far the lid is down, and its slope: below 0 is sad, above is set on something. */
  lid: number;
  lidSlope: number;
  /** Eyes closed: 1 laughing, or 1 asleep. */
  laugh: number;
  asleep: number;
  brow: number;
  browY: number;
  browSlope: number;
  /** -1 a frown, 1 a wide smile. */
  smile: number;
  mouthW: number;
  mouthOpen: number;
  tongue: number;
  blush: number;
  /** The left and the right paw. */
  leftX: number;
  leftY: number;
  rightX: number;
  rightY: number;
}

const REST: Pose = {
  tilt: 0, sx: 1, sy: 1, dx: 0, dy: 0, lookX: 0, lookY: 0, eyeH: 1, eyeW: 1, lid: 0, lidSlope: 0,
  laugh: 0, asleep: 0, brow: 0, browY: 0, browSlope: 0, smile: 0.5, mouthW: 8, mouthOpen: 0,
  tongue: 0, blush: 0.3, leftX: 20, leftY: 91, rightX: 80, rightY: 91,
};

const { sin, abs, max } = Math;
/** 0 to 1, again and again, every `period` seconds. */
export const turn = (t: number, period: number) => (t % period) / period;
const during = (t: number, period: number, from: number, to: number) => t % period > from && t % period < to;

const POSES: Record<Mood, (t: number) => Partial<Pose>> = {
  // Looks left, looks right, hums a little.
  idle: (t) => {
    const at = t % 13;
    if (at < 3) return {};
    if (at < 5) return { lookX: -0.8, lookY: -0.1, tilt: -4 };
    if (at < 7) return { lookX: 0.8, lookY: -0.5, tilt: 4, brow: 0.8, browY: -3 };
    if (at < 10) return { laugh: 1, tilt: sin(t * 4) * 6, dy: -abs(sin(t * 4)) * 2, smile: 0.8, blush: 0.6 };
    return { lookX: 0.2, lookY: 0.3 };
  },
  listen: (t) => ({
    sx: 1.03, sy: 1.04, dy: -1, lookY: 0.35, eyeH: 1.2, eyeW: 1.08, brow: 1, browY: -4,
    tilt: sin(t * 1.3) * 7, smile: 0.4, mouthW: 6,
  }),
  think: (t) => ({
    lookX: 0.65, lookY: -0.85, tilt: 7, brow: 1, browY: sin(t * 2) > 0 ? -5 : -2, browSlope: -0.15, lid: 0.18,
    smile: -0.15, mouthW: 6, rightX: 64, rightY: 80 + sin(t * 5) * 1.6, sx: 0.99,
  }),
  read: (t) => ({
    lookX: -0.55 + turn(t, 1.7) * 1.1, lookY: 0.75, lid: 0.22, tilt: sin(t * 0.8) * 3, smile: 0.25, mouthW: 6,
    leftX: 17, leftY: 88, rightX: 83, rightY: 88,
  }),
  search: (t) => {
    const x = sin(t * 1.5);
    return {
      lookX: x * 0.85, lookY: 0.15 + sin(t * 3) * 0.15, eyeH: 1.12, tilt: x * 7, dx: x * 4, brow: 1, browY: -4,
      browSlope: 0.12 * x, smile: 0.1, mouthW: 5, mouthOpen: 0.2, rightX: 62 + x * 17, rightY: 82,
    };
  },
  write: (t) => ({
    lookX: 0.25 + sin(t * 3) * 0.2, lookY: 0.85, lid: 0.2, lidSlope: 0.12, brow: 0.9, browY: 1, browSlope: 0.18,
    tongue: 1, smile: 0.35, mouthW: 7, tilt: 5, leftX: 18, leftY: 93,
    rightX: 70 + sin(t * 3) * 7, rightY: 86 + sin(t * 19) * 1.8,
  }),
  build: (t) => ({
    lookX: sin(t * 1.7) * 0.3, lookY: 0.6, lid: 0.22, lidSlope: 0.22, brow: 1, browY: 1.5, browSlope: 0.3,
    smile: 0.15, mouthW: 7, dy: -abs(sin(t * 13)) * 0.8,
    leftX: 18, leftY: 90 - max(0, sin(t * 17)) * 7, rightX: 82, rightY: 90 - max(0, sin(t * 17 + 2.6)) * 6,
  }),
  ask: (t) => ({
    lookX: 0.9, lookY: -0.05, tilt: 5, dx: -4, smile: 0.7, mouthOpen: max(0, sin(t * 9)) * 0.75, brow: 0.8,
    browY: -3 + sin(t * 4) * 1.5, rightX: 86, rightY: 74 + sin(t * 6) * 4,
  }),
  // Hops and waves until he looks.
  needs: (t) => {
    const hop = max(0, sin(t * 5));
    return {
      dy: -hop * 7, sy: 1 + hop * 0.05, sx: 1 - hop * 0.03, eyeH: 1.32, eyeW: 1.22, brow: 1, browY: -6,
      browSlope: -0.32, smile: 0.55, mouthOpen: 0.45, mouthW: 7, tilt: sin(t * 2.5) * 5,
      rightX: 93 + sin(t * 12) * 5, rightY: 34, blush: 0.6,
    };
  },
  done: (t) => {
    const hop = abs(sin(t * 3.6));
    return {
      dy: -hop * 13, sy: 0.94 + hop * 0.1, sx: 1.05 - hop * 0.07, laugh: 1, smile: 1, mouthOpen: 0.9, mouthW: 11,
      blush: 0.9, tilt: sin(t * 3.6) * 7, leftX: 7, leftY: 40 - hop * 6, rightX: 93, rightY: 40 - hop * 6,
    };
  },
  failed: (t) => ({
    sy: 0.9, sx: 1.05, dy: 3, lookX: sin(t * 0.9) * 0.25, lookY: 0.6, lid: 0.24, lidSlope: -0.42, brow: 1,
    browY: -2, browSlope: -0.55, smile: -0.95, mouthW: 9, tilt: -5 + (during(t, 4, 2.6, 3.2) ? sin(t * 30) * 2 : 0),
    blush: 0.1, leftX: 32, leftY: 95, rightX: 68, rightY: 95,
  }),
  tired: (t) => ({
    sy: 0.93 + sin(t * 5) * 0.03, sx: 1.04, dy: 3, lid: 0.52, lidSlope: -0.12, smile: -0.1, mouthOpen: 0.5,
    tilt: 4 + sin(t * 1.2) * 3, lookY: 0.25, brow: 0.7, browSlope: -0.25, leftX: 14, leftY: 96, rightX: 72, rightY: 92,
  }),
  broke: (t) => ({
    lookX: 0.6 * sin(t * 1.7), lookY: -0.3 + 0.3 * sin(t * 2.9), brow: 1, browY: -3, browSlope: -0.35, smile: -0.45,
    mouthW: 7, eyeH: 1.1, leftX: 24, leftY: 90, rightX: 76, rightY: 90, tilt: sin(t * 1.7) * 3,
  }),
  sleep: (t) => ({
    asleep: 1, sy: 0.93 + sin(t * 1.6) * 0.045, sx: 1.03 - sin(t * 1.6) * 0.02, dy: 3, tilt: 8, smile: 0.25,
    mouthW: 5, mouthOpen: 0.15 + max(0, sin(t * 1.6)) * 0.25, blush: 0.5, leftX: 35, leftY: 92, rightX: 65, rightY: 92,
  }),
};

export const poseOf = (mood: Mood, t: number): Pose => ({ ...REST, ...POSES[mood](t) });

/** A calm mood is drawn less often. */
export const isCalm = (mood: Mood) => mood === "idle" || mood === "sleep" || mood === "tired";
