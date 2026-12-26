import { turn, type Mood, type Pose } from "./moods";

/* What the characters hold and what stands around them. */

const TAU = Math.PI * 2;
const { sin, cos, max, min, abs, PI } = Math;
const INK = "#1d1a20";
const TEAR = "#7cc4ee";
const PAPER = "#fbf7ee";
const RULE = "#b9b0a2";
const CONFETTI = ["#f26b5b", "#f4b93e", "#4fb36b", "#3f9bf5", "#b07bf2"];

type G = CanvasRenderingContext2D;
type Prop = (g: G, t: number, p: Pose, text: string) => void;

function box(g: G, x: number, y: number, w: number, h: number, r: number) {
  g.beginPath();
  g.roundRect(x, y, w, h, r);
}

export function drop(g: CanvasRenderingContext2D, x: number, y: number, size: number): void {
  g.fillStyle = TEAR;
  g.beginPath();
  g.moveTo(x, y - 5.5 * size);
  g.quadraticCurveTo(x + 4.6 * size, y + 1.5, x, y + 3.4 * size);
  g.quadraticCurveTo(x - 4.6 * size, y + 1.5, x, y - 5.5 * size);
  g.fill();
}

/** A speech bubble whose point goes from `from` down to `to`. */
function bubble(g: G, x: number, y: number, w: number, h: number, from: number, to: number) {
  g.fillStyle = PAPER;
  g.strokeStyle = INK;
  g.lineWidth = 2;
  box(g, x, y, w, h, 8);
  g.fill();
  g.stroke();
  g.beginPath();
  g.moveTo(from, y + h - 1.2);
  g.lineTo(to, y + h + 6);
  g.lineTo(from + 7, y + h - 1.2);
  g.fill();
  g.stroke();
  g.fillRect(from + 0.6, y + h - 3, 6, 2.6);
}

/** Drawn before the paws, so the paws hold it. */
const BEHIND: Partial<Record<Mood, Prop>> = {
  think: (g, t) => {
    const spots = [[84, 22, 2.6], [92, 12, 4], [103, -1, 8]] as const;
    spots.forEach(([x, y, r], i) => {
      g.globalAlpha = max(0, min(1, turn(t, 3) * 5 - i));
      g.fillStyle = PAPER;
      g.strokeStyle = INK;
      g.lineWidth = 1.8;
      g.beginPath();
      g.arc(x, y + sin(t * 2 + i) * 1.2, r, 0, TAU);
      g.fill();
      g.stroke();
    });
  },
  read: (g, t) => {
    g.translate(50, 86);
    g.scale(1.18, 1.18);
    g.fillStyle = "#c9564a";
    box(g, -27, -13, 54, 26, 3);
    g.fill();
    g.fillStyle = PAPER;
    for (const side of [-1, 1]) {
      g.beginPath();
      g.moveTo(0, -10);
      g.quadraticCurveTo(side * 12, -17, side * 24, -12);
      g.lineTo(side * 24, 9);
      g.quadraticCurveTo(side * 12, 4, 0, 11);
      g.fill();
    }
    g.strokeStyle = RULE;
    g.lineWidth = 1.3;
    for (const side of [-1, 1]) {
      for (const y of [-7, -2, 3]) {
        g.beginPath();
        g.moveTo(side * 5, y);
        g.lineTo(side * 19, y - 1.5);
        g.stroke();
      }
    }
    // Now and then a page is turned.
    const at = turn(t, 3.4);
    if (at > 0.82) {
      const x = cos(((at - 0.82) / 0.18) * PI);
      g.fillStyle = "#fff";
      g.beginPath();
      g.moveTo(0, -10);
      g.quadraticCurveTo(x * 12, -21, x * 24, -14);
      g.lineTo(x * 24, 7);
      g.quadraticCurveTo(x * 12, 1, 0, 11);
      g.fill();
      g.stroke();
    }
  },
  write: (g, t) => {
    g.translate(52, 90);
    g.scale(1.25, 1.25);
    g.rotate(-0.05);
    g.fillStyle = PAPER;
    g.strokeStyle = "#cfc6b6";
    g.lineWidth = 1.2;
    box(g, -26, -11, 50, 19, 2);
    g.fill();
    g.stroke();
    g.strokeStyle = "#6b7bd6";
    g.lineWidth = 1.7;
    const lines = turn(t, 4) * 3;
    for (let i = 0; i < 3; i++) {
      const long = max(0, min(1, lines - i)) * 36;
      if (long === 0) continue;
      g.beginPath();
      g.moveTo(-20, -6 + i * 5);
      g.lineTo(-20 + long, -6 + i * 5);
      g.stroke();
    }
  },
  build: (g) => {
    g.translate(50, 88);
    g.scale(1.15, 1.15);
    g.fillStyle = "#cfd4dc";
    g.beginPath();
    g.moveTo(-24, -17);
    g.lineTo(24, -17);
    g.lineTo(27, 8);
    g.lineTo(-27, 8);
    g.fill();
    g.fillStyle = "#aab1bd";
    box(g, -31, 6, 62, 5, 2.5);
    g.fill();
    g.fillStyle = "#8d95a3";
    g.beginPath();
    g.arc(0, -5, 3.4, 0, TAU);
    g.fill();
  },
  tired: (g, t, _p, text) => {
    g.translate(94, 16);
    g.rotate(0.12);
    g.strokeStyle = text;
    g.fillStyle = text;
    g.lineWidth = 2.2;
    box(g, -13, -7, 24, 14, 3.5);
    g.stroke();
    box(g, 12, -3, 3, 6, 1);
    g.fill();
    if (sin(t * 4) <= -0.3) return;
    g.fillStyle = "#e5533d";
    box(g, -10, -4, 4.5, 8, 1);
    g.fill();
  },
  broke: (g) => {
    g.translate(50, 88);
    g.scale(1.15, 1.15);
    g.fillStyle = "#8a5a3c";
    g.beginPath();
    g.moveTo(-17, -10);
    g.quadraticCurveTo(-25, 12, 0, 13);
    g.quadraticCurveTo(25, 12, 17, -10);
    g.fill();
    g.fillStyle = "#5f3b26";
    g.beginPath();
    g.ellipse(0, -10, 17, 4.5, 0, 0, TAU);
    g.fill();
    g.fillStyle = "#e2b34a";
    g.beginPath();
    g.arc(0, 1, 2.6, 0, TAU);
    g.fill();
  },
};

const BEFORE: Partial<Record<Mood, Prop>> = {
  search: (g, _t, p) => {
    const x = p.rightX + 3;
    const y = p.rightY - 13;
    g.strokeStyle = "#7a4b2c";
    g.lineWidth = 5;
    g.beginPath();
    g.moveTo(x, y + 10);
    g.lineTo(x - 1, y + 3);
    g.stroke();
    g.fillStyle = "rgba(210, 235, 255, 0.42)";
    g.strokeStyle = "#4a4f5c";
    g.lineWidth = 3.6;
    g.beginPath();
    g.arc(x - 2, y - 9, 12.5, 0, TAU);
    g.fill();
    g.stroke();
    g.strokeStyle = "rgba(255, 255, 255, 0.9)";
    g.lineWidth = 2;
    g.beginPath();
    g.arc(x - 2, y - 9, 8.5, 3.5, 4.5);
    g.stroke();
  },
  write: (g, _t, p) => {
    g.translate(p.rightX - 3, p.rightY + 2);
    g.rotate(0.62);
    g.fillStyle = "#f2b533";
    g.fillRect(-2.6, -27, 5.2, 22);
    g.fillStyle = "#ef7f8f";
    box(g, -2.6, -31, 5.2, 5, 1.5);
    g.fill();
    g.fillStyle = "#f3dcb4";
    g.beginPath();
    g.moveTo(-2.6, -5);
    g.lineTo(2.6, -5);
    g.lineTo(0, 2);
    g.fill();
  },
  ask: (g, t) => {
    bubble(g, 84, -6, 32, 20, 90, 87);
    g.fillStyle = INK;
    for (let i = 0; i < 3; i++) {
      g.beginPath();
      g.arc(92 + i * 8, 4 - max(0, sin(t * 7 - i)) * 2.6, 2, 0, TAU);
      g.fill();
    }
  },
  needs: (g, t) => {
    const size = 1 + sin(t * 5) * 0.07;
    g.translate(18, 4);
    g.scale(size, size);
    g.rotate(-0.1);
    bubble(g, -20, -15, 25, 24, -6, 6);
    g.fillStyle = "#c8462f";
    g.font = "800 19px system-ui, sans-serif";
    g.textAlign = "center";
    g.textBaseline = "middle";
    g.fillText("?", -7.5, -2.2);
  },
  done: (g, t) => {
    for (let i = 0; i < 14; i++) {
      const at = (turn(t, 2.2) + i * 0.071) % 1;
      g.save();
      g.globalAlpha = 1 - at;
      g.translate(50 + cos(i * 2.4) * (16 + at * 48), 16 + sin(i * 2.4) * 20 - at * 22 + at * at * 66);
      g.rotate(t * 4 + i);
      g.fillStyle = CONFETTI[i % CONFETTI.length]!;
      g.fillRect(-2.6, -1.6, 5.2, 3.2);
      g.restore();
    }
  },
  tired: (g, t) => {
    const at = turn(t, 1.9);
    g.globalAlpha = 1 - at * 0.8;
    drop(g, 22 - at * 3, 26 + at * 22, 1.05);
  },
  // A moth out of the empty purse.
  broke: (g, t) => {
    const wing = abs(sin(t * 22));
    g.translate(54 + sin(t * 1.7) * 32, 20 + sin(t * 2.9) * 9);
    g.fillStyle = "#b7a58c";
    for (const side of [-1, 1]) {
      g.beginPath();
      g.ellipse(side * 4.4 * (0.35 + wing * 0.65), -1, 5 * (0.3 + wing * 0.7), 3.8, side * 0.5, 0, TAU);
      g.fill();
    }
    g.fillStyle = "#6d5c47";
    box(g, -1.2, -4, 2.4, 8, 1.2);
    g.fill();
  },
  sleep: (g, t, _p, text) => {
    g.fillStyle = text;
    for (let i = 0; i < 3; i++) {
      const at = (turn(t, 3.6) + i / 3) % 1;
      g.globalAlpha = sin(at * PI);
      g.font = `800 ${9 + at * 10}px system-ui, sans-serif`;
      g.fillText("z", 82 + at * 18 + sin(at * 7) * 2, 26 - at * 34);
    }
  },
};

export function drawProp(g: G, mood: Mood, t: number, pose: Pose, before: boolean, text: string): void {
  const prop = (before ? BEFORE : BEHIND)[mood];
  if (!prop) return;
  g.save();
  g.lineCap = "round";
  g.lineJoin = "round";
  prop(g, t, pose, text);
  g.restore();
}
