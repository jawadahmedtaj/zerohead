import type { BotColor, BotLook, BotShape } from "../../api/types";
import { FUR } from "./look";
import { poseOf, turn, type Mood, type Pose } from "./moods";
import { drawProp, drop } from "./props";

/*
 * The characters, drawn on a canvas. A body stands in a box of 100 by 100 and the canvas shows 136 of
 * them, so ears, a hop and what it holds have room. The fur is painted once for each body, colour and
 * size, and then only placed, so that many of them cost little.
 */

const VIEW = 136;
const LEFT = 18;
const TOP = 19;
const TAU = Math.PI * 2;
const { sin, cos, abs } = Math;

const round = (x: number, y: number, rx: number, ry = rx) =>
  `M${x - rx} ${y}a${rx} ${ry} 0 1 1 ${2 * rx} 0a${rx} ${ry} 0 1 1 ${-2 * rx} 0Z`;

const BODIES: Record<BotShape | "paw", { paths: readonly string[]; eyes: number }> = {
  puff: { paths: [round(50, 54, 38)], eyes: 52 },
  bear: { paths: [round(50, 59, 37, 34), round(21, 25, 11.5), round(79, 25, 11.5)], eyes: 57 },
  cat: {
    paths: [
      round(50, 57, 38, 34),
      "M15 48L13 9Q14 3 19 6L46 27Z",
      "M85 48L87 9Q86 3 81 6L54 27Z",
    ],
    eyes: 56,
  },
  bunny: { paths: [round(50, 62, 34, 31), round(35, 20, 8.5, 24), round(65, 20, 8.5, 24)], eyes: 60 },
  cloud: { paths: [round(27, 64, 23), round(50, 46, 29), round(75, 63, 22), round(50, 68, 30, 23)], eyes: 56 },
  ghost: {
    paths: ["M50 12C74 12 87 30 87 52V86Q86 94 78 89L69 83 59 91Q50 97 41 91L31 83 22 89Q14 94 13 86V52C13 30 26 12 50 12Z"],
    eyes: 44,
  },
  loaf: { paths: ["M30 18H70Q88 18 88 38V72Q88 92 68 92H32Q12 92 12 72V38Q12 18 30 18Z"], eyes: 50 },
  drop: { paths: ["M53 5C52 20 88 36 88 62C88 81 71 93 50 93S12 81 12 62C12 40 40 28 53 5Z"], eyes: 58 },
  paw: { paths: [round(50, 50, 9.5, 8.6)], eyes: 0 },
};

/** The same numbers each time, so a bot keeps its fur. */
function numbers(seed: number): () => number {
  let state = seed;
  return () => {
    state = (state + 0x6d2b79f5) | 0;
    let t = Math.imul(state ^ (state >>> 15), 1 | state);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

type Fur = readonly HTMLCanvasElement[];
const furs = new Map<string, Fur>();
const FURS_KEPT = 90;

interface Hair {
  x: number;
  y: number;
  /** Which way it lies. */
  dx: number;
  dy: number;
  length: number;
  shade: number;
  sway: number;
}

function hairs(paths: readonly Path2D[], paw: boolean, px: number, probe: CanvasRenderingContext2D): Hair[] {
  const inside = (x: number, y: number) => paths.some((path) => probe.isPointInPath(path, x, y));
  const next = numbers(paw ? 100 : 7);
  const middle = paw ? 50 : 54;
  const radius = paw ? 9.5 : 40;
  const wanted = paw ? Math.min(900, 160 + px * 1.6) : Math.min(15_000, 900 + (px * px) / 11);
  const found: Hair[] = [];
  while (found.length < wanted) {
    const x = paw ? 36 + next() * 28 : next() * 100;
    const y = paw ? 36 + next() * 28 : next() * 102 - 2;
    if (!inside(x, y)) continue;
    const outX = (x - 50) / radius;
    const outY = (y - middle) / radius;
    // More of them at the edge, where they are seen.
    const many = inside(x + outX * 5, y + outY * 5) ? 1 : 3;
    for (let i = 0; i < many; i++) {
      found.push({
        x,
        y,
        dx: outX + (next() - 0.5) * 0.75,
        dy: outY * 0.95 + 0.22 + (next() - 0.5) * 0.75,
        length: (paw ? 2.6 : 3.6) + next() * 3.2,
        shade: next(),
        sway: next(),
      });
    }
  }
  return found.sort((a, b) => b.y - a.y);
}

/** Three times the same fur, each lying a little differently. */
function paintFur(shape: BotShape | "paw", color: BotColor, px: number): Fur {
  const paw = shape === "paw";
  const [hue, saturation, base] = FUR[color];
  // Paws stand out from the body.
  const light = paw ? base + (base > 80 ? -9 : 9) : base;
  const paths = BODIES[shape].paths.map((path) => new Path2D(path));
  const scale = px / VIEW;
  const middle = paw ? 50 : 54;
  const radius = paw ? 9.5 : 40;
  const probe = document.createElement("canvas").getContext("2d")!;
  const all = hairs(paths, paw, px, probe);
  return [0, 1, 2].map((frame) => {
    const canvas = document.createElement("canvas");
    canvas.width = canvas.height = px;
    const g = canvas.getContext("2d")!;
    g.scale(scale, scale);
    g.translate(LEFT, TOP);
    g.fillStyle = `hsl(${hue} ${saturation}% ${light - 15}%)`;
    for (const path of paths) g.fill(path);
    g.lineCap = "round";
    for (const { x, y, dx, dy, length, shade, sway } of all) {
      const far = Math.hypot(dx, dy) || 1;
      const lit = (-(y - middle) / radius) * 0.62 - ((x - 50) / radius) * 0.28;
      const tone = Math.max(8, Math.min(97, light + lit * 13 + (shade - 0.5) * 13));
      g.strokeStyle = `hsl(${hue + (shade - 0.5) * 7} ${saturation}% ${tone}%)`;
      g.lineWidth = Math.max(0.8 / scale, 0.55 + sway * 0.55);
      g.beginPath();
      g.moveTo(x, y);
      g.quadraticCurveTo(
        x + (dx / far) * length * 0.55,
        y + (dy / far) * length * 0.55,
        x + (dx / far) * length + sin(sway * TAU + frame * 2.1) * 0.9,
        y + (dy / far) * length + 0.8,
      );
      g.stroke();
    }
    return canvas;
  });
}

const keyOf = (shape: BotShape | "paw", color: BotColor, px: number) => `${shape} ${color} ${px}`;

/** Whether the fur for this one is painted. Painting takes some milliseconds, so it is asked for. */
export function hasFur({ shape, color }: BotLook, px: number): boolean {
  return furs.has(keyOf(shape, color, px)) && furs.has(keyOf("paw", color, px));
}

export function makeFur({ shape, color }: BotLook, px: number): void {
  for (const part of [shape, "paw"] as const) {
    const key = keyOf(part, color, px);
    if (furs.has(key)) continue;
    if (furs.size >= FURS_KEPT) furs.delete(furs.keys().next().value!);
    furs.set(key, paintFur(part, color, px));
  }
}

const INK = "#1d1a20";
const MOUTH = "#5a1f2a";
const TONGUE = "#f28b95";
const HAT = "#5566c9";
const HAT_FUR = "#fbf7ee";

export interface Scene {
  look: BotLook;
  mood: Mood;
  pose: Pose;
  /** Seconds. */
  t: number;
  px: number;
  /** In a list: the face is drawn a little larger, or it could not be read. */
  small: boolean;
  /** 1 open, 0 closed. */
  blink: number;
  still: boolean;
  /** The colour of the text around it, for what has no colour of its own. */
  text: string;
}

export function drawCharacter(g: CanvasRenderingContext2D, scene: Scene): void {
  const { look, mood, pose: p, t, px, small, blink, still, text } = scene;
  const frame = still ? 0 : Math.floor(t * 5) % 3;
  const body = furs.get(keyOf(look.shape, look.color, px))?.[frame];
  const paw = furs.get(keyOf("paw", look.color, px))?.[frame];
  g.setTransform(1, 0, 0, 1, 0, 0);
  g.clearRect(0, 0, px, px);
  if (!body || !paw) return;
  const scale = px / VIEW;
  g.setTransform(scale, 0, 0, scale, LEFT * scale, TOP * scale);
  const [hue, saturation, light] = FUR[look.color];
  const big = small ? 1.3 : 1;

  g.save();
  g.globalAlpha = 0.13;
  g.fillStyle = "#000";
  g.beginPath();
  g.ellipse(50 + p.dx, 98, Math.max(4, 31 + p.dy * 0.7), 3.6, 0, 0, TAU);
  g.fill();
  g.restore();

  g.save();
  g.translate(50 + p.dx, 94 + p.dy);
  g.rotate((p.tilt * Math.PI) / 180);
  const breath = still ? 0 : sin(t * 2.1) * 0.012;
  g.scale(p.sx - breath * 0.5, p.sy + breath);
  g.translate(-50, -94);
  g.drawImage(body, -LEFT, -TOP, VIEW, VIEW);

  const eyeY = BODIES[look.shape].eyes + p.lookY * 9;
  const brow = `hsl(${hue} ${saturation}% ${light - 34}%)`;
  g.lineCap = "round";
  for (const side of [-1, 1]) drawEye(g, p, side, eyeY, big, blink, brow);
  drawMouth(g, p, eyeY, big, small);
  if (mood === "sleep") drawHat(g, look.shape);
  if (mood === "failed") {
    const fall = turn(t, 2.4);
    g.globalAlpha = fall < 0.85 ? 1 : (1 - fall) / 0.15;
    drop(g, 50 + sin(-0.34 + p.lookX * 0.42) * 39 - 3, eyeY + 7 + fall * 22, big);
  }
  g.restore();

  drawProp(g, mood, t, p, false, text);
  const size = small ? 1.12 : 1;
  for (const [x, y] of [[p.leftX, p.leftY], [p.rightX, p.rightY]] as const) {
    g.save();
    g.translate(x + p.dx, y + p.dy * 0.9);
    g.scale(size, size);
    g.drawImage(paw, -50 - LEFT, -50 - TOP, VIEW, VIEW);
    g.restore();
  }
  drawProp(g, mood, t, p, true, text);
}

/** The eyes sit on a ball: turned away they move to its side and get narrower. */
function drawEye(g: CanvasRenderingContext2D, p: Pose, side: number, y: number, big: number, blink: number, brow: string) {
  const angle = side * 0.34 + p.lookX * 0.42;
  const x = 50 + sin(angle) * 39;
  const turned = cos(angle);
  const rx = 5 * big * p.eyeW * turned;
  const ry = Math.max(0.9, 7.6 * big * p.eyeH * blink);

  g.fillStyle = `hsla(350, 85%, 68%, ${p.blush * 0.55})`;
  g.beginPath();
  g.ellipse(50 + sin(angle * 1.75) * 38, y + 12, abs(6 * turned), 3.8, 0, 0, TAU);
  g.fill();

  if (p.laugh > 0.5 || p.asleep > 0.5) {
    const bow = p.laugh > 0.5 ? -7 * big : 5 * big;
    const wide = 6 * big * turned;
    g.strokeStyle = INK;
    g.lineWidth = 3.2 * big;
    g.beginPath();
    g.moveTo(x - wide, y - bow * 0.35);
    g.quadraticCurveTo(x, y + bow * 0.95, x + wide, y - bow * 0.35);
    g.stroke();
  } else {
    g.save();
    const lid = y - ry + p.lid * 2 * ry;
    const slope = -p.lidSlope * side * 20;
    g.beginPath();
    g.moveTo(x - 20, lid - slope);
    g.lineTo(x + 20, lid + slope);
    g.lineTo(x + 20, y + 30);
    g.lineTo(x - 20, y + 30);
    g.clip();
    g.fillStyle = INK;
    g.beginPath();
    g.ellipse(x, y, rx, ry, 0, 0, TAU);
    g.fill();
    if (ry > 3) {
      g.fillStyle = "#fff";
      g.beginPath();
      g.ellipse(x - rx * 0.28 + p.lookX * 1.4, y - ry * 0.36 + p.lookY * 1.5, rx * 0.34, ry * 0.25, 0, 0, TAU);
      g.fill();
      g.globalAlpha = 0.6;
      g.beginPath();
      g.arc(x + rx * 0.32 + p.lookX, y + ry * 0.42, rx * 0.17, 0, TAU);
      g.fill();
    }
    g.restore();
  }

  if (p.brow > 0.05) {
    g.save();
    g.globalAlpha = Math.min(1, p.brow);
    g.translate(x, y - 12.5 * big + p.browY);
    g.rotate(-p.browSlope * side);
    g.strokeStyle = brow;
    g.lineWidth = 3.4 * big;
    g.beginPath();
    g.moveTo(-5.4 * big * turned, 0.8);
    g.quadraticCurveTo(0, -1.6, 5.4 * big * turned, 0.8);
    g.stroke();
    g.restore();
  }
}

function drawMouth(g: CanvasRenderingContext2D, p: Pose, eyeY: number, big: number, small: boolean) {
  const x = 50 + sin(p.lookX * 0.42) * 39;
  const y = eyeY + 14.5 * (small ? 1.1 : 1);
  const wide = p.mouthW * 0.72 * big;
  if (p.mouthOpen > 0.12) {
    const deep = p.mouthOpen * big;
    g.fillStyle = MOUTH;
    g.beginPath();
    g.moveTo(x - wide, y);
    g.quadraticCurveTo(x, y - 2 - (p.smile < 0 ? 4 : 0), x + wide, y);
    g.quadraticCurveTo(x + wide * 0.9, y + 9 * deep, x, y + 10 * deep);
    g.quadraticCurveTo(x - wide * 0.9, y + 9 * deep, x - wide, y);
    g.fill();
    g.save();
    g.clip();
    g.fillStyle = TONGUE;
    g.beginPath();
    g.ellipse(x, y + 10 * deep, wide * 0.62, 4.4 * deep, 0, 0, TAU);
    g.fill();
    g.restore();
  } else {
    g.strokeStyle = INK;
    g.lineWidth = 2.5 * big;
    g.beginPath();
    g.moveTo(x - wide, y - p.smile * 1.6);
    g.quadraticCurveTo(x, y + p.smile * 6.4 * big, x + wide, y - p.smile * 1.6);
    g.stroke();
  }
  if (p.tongue > 0.5) {
    g.fillStyle = TONGUE;
    g.beginPath();
    g.ellipse(x + wide * 0.55, y + 3.2, 2.9 * big, 3.8 * big, -0.25, 0, TAU);
    g.fill();
  }
}

const HAT_Y: Record<BotShape, number> = { puff: 20, bear: 28, cat: 26, bunny: 33, cloud: 17, ghost: 17, loaf: 20, drop: 26 };

function drawHat(g: CanvasRenderingContext2D, shape: BotShape) {
  g.save();
  g.translate(shape === "bunny" ? 50 : 46, HAT_Y[shape]);
  g.rotate(-0.14);
  g.fillStyle = HAT;
  g.beginPath();
  g.moveTo(-23, 3);
  g.quadraticCurveTo(-8, -34, 34, -13);
  g.quadraticCurveTo(15, -13, 21, 3);
  g.fill();
  g.fillStyle = HAT_FUR;
  g.beginPath();
  g.roundRect(-26, 0, 51, 7, 3.5);
  g.fill();
  g.beginPath();
  g.arc(35, -11, 5, 0, TAU);
  g.fill();
  g.restore();
}

/** Paws and hops go to their place faster than the rest. */
const QUICK: ReadonlySet<string> = new Set(["mouthOpen", "leftX", "leftY", "rightX", "rightY", "dy"]);

/** One pose going over into the next, as on springs. */
export class Moving {
  pose: Pose;
  private speed: Partial<Record<keyof Pose, number>> = {};

  constructor(mood: Mood, t: number) {
    this.pose = poseOf(mood, t);
  }

  step(mood: Mood, t: number, dt: number): void {
    const to = poseOf(mood, t);
    // Two short steps: one long one would let the quick springs run away.
    for (let i = 0; i < 2; i++) {
      for (const key of Object.keys(to) as (keyof Pose)[]) {
        const [pull, brake] = QUICK.has(key) ? [420, 30] : [130, 15];
        const speed = this.speed[key] ?? 0;
        const next = speed + ((to[key] - this.pose[key]) * pull - speed * brake) * (dt / 2);
        this.speed[key] = next;
        this.pose[key] += next * (dt / 2);
      }
    }
  }
}
