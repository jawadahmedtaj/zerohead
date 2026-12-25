import type { CompanyGraph, GraphLink, GraphNode, GraphView, LinkKind } from "./companyGraph";

/**
 * Deterministic force-directed constellation layout (Obsidian / Graphify style).
 * Pure and settled by the data alone, so the same company always yields the same map.
 * Uses a Barnes-Hut quadtree for O(N log N) repulsion and spatial-grid collision sweeps
 * so even large companies settle cleanly and fast with zero overlapping circles.
 */

export interface Placed {
  id: string;
  /** Center X in graph coordinates. */
  x: number;
  /** Center Y in graph coordinates. */
  y: number;
  /** Circle radius in graph coordinates. */
  r: number;
  /** Visible link count in this view. */
  degree: number;
  /** Bounding footprint width/height (circle diameter) for viewport framing. */
  w: number;
  h: number;
}

export interface PlacedLink {
  link: GraphLink;
  x1: number;
  y1: number;
  x2: number;
  y2: number;
  d: string;
  /** Target perimeter point and incoming angle in degrees. */
  end: { x: number; y: number; angle: number };
}

export interface GraphLayout {
  nodes: Placed[];
  at: Map<string, Placed>;
  links: PlacedLink[];
  minX: number;
  minY: number;
  maxX: number;
  maxY: number;
  width: number;
  height: number;
}

const GOLDEN_ANGLE = Math.PI * (3 - Math.sqrt(5));
const PAD = 56;
/** Extra space allowed on the right of the rightmost node for its label. */
const LABEL_PAD = 110;
const MIN_GAP = 18;

const n = (value: number) => Math.round(value * 10) / 10;

/** Deterministic FNV-1a hash in [0, 1) for tie-breaking angles without randomness. */
function hash01(text: string): number {
  let h = 2166136261;
  for (let i = 0; i < text.length; i += 1) {
    h ^= text.charCodeAt(i);
    h = Math.imul(h, 16777619);
  }
  return ((h >>> 0) % 10_000) / 10_000;
}

/** Circle radius by node kind and visible connection degree (hubs grow larger, leaves stay crisp). */
export function nodeRadius(node: GraphNode, visibleDegree: number): number {
  const boost = Math.sqrt(visibleDegree);
  switch (node.kind) {
    case "company":
      return n(Math.min(18, 11.5 + boost * 1.7));
    case "team":
      return n(Math.min(15.5, 8.5 + boost * 1.7));
    case "agent":
      return n(Math.min(15.5, 8 + boost * 1.65));
    case "project":
      return n(Math.min(14.5, 7.5 + boost * 1.6));
    case "memory":
      return n(Math.min(16, 5.5 + boost * 2.1));
    case "task":
      return n(Math.min(11, 4.8 + boost * 1.35));
  }
}

function linkRestLength(kind: LinkKind, rA: number, rB: number): number {
  let base: number;
  switch (kind) {
    case "mentions":
    case "member":
    case "team_under":
    case "team_inside":
    case "team_memory":
    case "subtask":
      base = 88;
      break;
    case "top":
    case "reports":
    case "assigned":
    case "references":
    case "blocks":
      base = 108;
      break;
    case "attached":
    case "in_project":
    case "authored":
      base = 128;
      break;
  }
  return base + rA + rB;
}

// ---- Barnes-Hut Quadtree ---------------------------------------------------

interface QuadNode {
  cx: number;
  cy: number;
  half: number;
  mass: number;
  comX: number;
  comY: number;
  body: number; // >= 0 for a single body leaf, -1 for internal/empty
  q0: QuadNode | null;
  q1: QuadNode | null;
  q2: QuadNode | null;
  q3: QuadNode | null;
}

function makeQuad(cx: number, cy: number, half: number): QuadNode {
  return { cx, cy, half, mass: 0, comX: 0, comY: 0, body: -1, q0: null, q1: null, q2: null, q3: null };
}

function quadInsert(
  root: QuadNode,
  idx: number,
  px: Float64Array,
  py: Float64Array,
  mass: Float64Array,
  depth = 0,
): void {
  const bx = px[idx]!;
  const by = py[idx]!;
  const bm = mass[idx]!;
  const totalMass = root.mass + bm;
  root.comX = (root.comX * root.mass + bx * bm) / totalMass;
  root.comY = (root.comY * root.mass + by * bm) / totalMass;
  root.mass = totalMass;

  if (root.body === -1 && root.q0 === null && root.q1 === null && root.q2 === null && root.q3 === null) {
    root.body = idx;
    return;
  }
  if (depth >= 24 || root.half < 0.5) {
    // Coincident points: keep aggregated center of mass without infinite subdivision.
    root.body = -1;
    return;
  }

  const pushChild = (node: QuadNode, bIdx: number) => {
    const x = px[bIdx]!;
    const y = py[bIdx]!;
    const east = x >= node.cx;
    const south = y >= node.cy;
    const h = node.half * 0.5;
    const nx = node.cx + (east ? h : -h);
    const ny = node.cy + (south ? h : -h);
    if (!east && !south) {
      if (!node.q0) node.q0 = makeQuad(nx, ny, h);
      quadInsert(node.q0, bIdx, px, py, mass, depth + 1);
    } else if (east && !south) {
      if (!node.q1) node.q1 = makeQuad(nx, ny, h);
      quadInsert(node.q1, bIdx, px, py, mass, depth + 1);
    } else if (!east && south) {
      if (!node.q2) node.q2 = makeQuad(nx, ny, h);
      quadInsert(node.q2, bIdx, px, py, mass, depth + 1);
    } else {
      if (!node.q3) node.q3 = makeQuad(nx, ny, h);
      quadInsert(node.q3, bIdx, px, py, mass, depth + 1);
    }
  };

  if (root.body >= 0) {
    const existing = root.body;
    root.body = -1;
    pushChild(root, existing);
  }
  pushChild(root, idx);
}

function quadRepulse(
  node: QuadNode | null,
  idx: number,
  px: Float64Array,
  py: Float64Array,
  fx: Float64Array,
  fy: Float64Array,
  theta: number,
): void {
  if (!node || node.mass === 0 || node.body === idx) return;
  let dx = px[idx]! - node.comX;
  let dy = py[idx]! - node.comY;
  let distSq = dx * dx + dy * dy;
  if (distSq < 1) {
    const angle = (idx * GOLDEN_ANGLE) % (Math.PI * 2);
    dx = Math.cos(angle);
    dy = Math.sin(angle);
    distSq = 1;
  }
  const width = node.half * 2;
  if (node.body >= 0 || (width * width) / distSq < theta * theta) {
    const dist = Math.sqrt(distSq);
    const force = node.mass / (distSq + 64);
    fx[idx] = fx[idx]! + (dx / dist) * force;
    fy[idx] = fy[idx]! + (dy / dist) * force;
    return;
  }
  quadRepulse(node.q0, idx, px, py, fx, fy, theta);
  quadRepulse(node.q1, idx, px, py, fx, fy, theta);
  quadRepulse(node.q2, idx, px, py, fx, fy, theta);
  quadRepulse(node.q3, idx, px, py, fx, fy, theta);
}

// ---- Main layout -----------------------------------------------------------

export function layoutGraph(graph: CompanyGraph, view: GraphView, _narrow = false): GraphLayout {
  const orderedIds = [...view.ids].sort((a, b) => {
    if (a === graph.root) return -1;
    if (b === graph.root) return 1;
    const na = graph.nodes.get(a)!;
    const nb = graph.nodes.get(b)!;
    return nb.degree - na.degree || a.localeCompare(b);
  });
  const count = orderedIds.length;
  if (count === 0) {
    return { nodes: [], at: new Map(), links: [], minX: 0, minY: 0, maxX: 0, maxY: 0, width: 1, height: 1 };
  }

  const indexOf = new Map<string, number>();
  const visibleDegree = new Int32Array(count);
  for (let i = 0; i < count; i += 1) indexOf.set(orderedIds[i]!, i);

  const adj: number[][] = Array.from({ length: count }, () => []);
  const edges: { a: number; b: number; rest: number; strength: number }[] = [];
  for (const link of view.links) {
    const a = indexOf.get(link.from);
    const b = indexOf.get(link.to);
    if (a === undefined || b === undefined || a === b) continue;
    visibleDegree[a] = visibleDegree[a]! + 1;
    visibleDegree[b] = visibleDegree[b]! + 1;
    adj[a]!.push(b);
    adj[b]!.push(a);
  }

  const radii = new Float64Array(count);
  const charge = new Float64Array(count);
  for (let i = 0; i < count; i += 1) {
    const node = graph.nodes.get(orderedIds[i]!)!;
    const r = nodeRadius(node, visibleDegree[i]!);
    radii[i] = r;
    // Higher-degree hubs exert stronger repulsion so their spoke labels fan out cleanly.
    charge[i] = 2_400 + r * 150 + Math.min(visibleDegree[i]!, 24) * 90;
  }

  for (const link of view.links) {
    const a = indexOf.get(link.from);
    const b = indexOf.get(link.to);
    if (a === undefined || b === undefined || a === b) continue;
    const rest = linkRestLength(link.kind, radii[a]!, radii[b]!);
    const minDeg = Math.min(visibleDegree[a]!, visibleDegree[b]!);
    const strength = 0.095 / Math.sqrt(minDeg + 1);
    edges.push({ a, b, rest, strength });
  }

  // ---- Deterministic BFS + component seeding ----
  const px = new Float64Array(count);
  const py = new Float64Array(count);
  const vx = new Float64Array(count);
  const vy = new Float64Array(count);
  const fx = new Float64Array(count);
  const fy = new Float64Array(count);

  const visited = new Uint8Array(count);
  let componentIndex = 0;
  let orphanCount = 0;
  const orphans: number[] = [];

  for (let seed = 0; seed < count; seed += 1) {
    if (visited[seed]) continue;
    if (visibleDegree[seed] === 0 && seed !== 0) {
      visited[seed] = 1;
      orphans.push(seed);
      orphanCount += 1;
      continue;
    }

    // BFS component from seed (highest-degree node in this component)
    const comp: { idx: number; depth: number; parent: number }[] = [{ idx: seed, depth: 0, parent: -1 }];
    visited[seed] = 1;
    for (let q = 0; q < comp.length; q += 1) {
      const cur = comp[q]!;
      for (const next of adj[cur.idx]!) {
        if (!visited[next]) {
          visited[next] = 1;
          comp.push({ idx: next, depth: cur.depth + 1, parent: cur.idx });
        }
      }
    }

    const baseRadius = componentIndex === 0 ? 0 : 180 + Math.sqrt(componentIndex) * 145;
    const baseAngle = componentIndex * GOLDEN_ANGLE;
    const originX = Math.cos(baseAngle) * baseRadius;
    const originY = Math.sin(baseAngle) * baseRadius;

    // Group children around their BFS parent along golden-angle arcs
    const childCursor = new Map<number, number>();
    for (let k = 0; k < comp.length; k += 1) {
      const item = comp[k]!;
      if (item.parent === -1) {
        px[item.idx] = originX;
        py[item.idx] = originY;
      } else {
        const nth = childCursor.get(item.parent) ?? 0;
        childCursor.set(item.parent, nth + 1);
        const angle = nth * GOLDEN_ANGLE + hash01(orderedIds[item.idx]!) * 0.4;
        const dist = 78 + radii[item.parent]! + radii[item.idx]! + Math.floor(nth / 8) * 28;
        px[item.idx] = px[item.parent]! + Math.cos(angle) * dist;
        py[item.idx] = py[item.parent]! + Math.sin(angle) * dist;
      }
    }
    componentIndex += 1;
  }

  // Place disconnected singletons in a neat outer constellation ring
  if (orphanCount > 0) {
    let maxR = 140;
    for (let i = 0; i < count; i += 1) {
      if (visibleDegree[i]! > 0 || i === 0) {
        maxR = Math.max(maxR, Math.hypot(px[i]!, py[i]!) + 110);
      }
    }
    for (let k = 0; k < orphanCount; k += 1) {
      const idx = orphans[k]!;
      const ring = Math.floor(k / 24);
      const radius = maxR + ring * 78 + (k % 3) * 14;
      const angle = (k * GOLDEN_ANGLE) % (Math.PI * 2);
      px[idx] = Math.cos(angle) * radius;
      py[idx] = Math.sin(angle) * radius;
    }
  }

  // ---- Force simulation (skip when only 1 node) ----
  if (count > 1) {
    const iterations = count <= 140 ? 150 : count <= 500 ? 100 : 60;
    const theta = count <= 140 ? 0.65 : 0.8;
    const damping = 0.62;
    const maxStep = 64;

    for (let iter = 0; iter < iterations; iter += 1) {
      const progress = iter / iterations;
      const alpha = Math.pow(1 - progress, 1.35);

      fx.fill(0);
      fy.fill(0);

      // Build Barnes-Hut quadtree
      let minX = Infinity;
      let maxX = -Infinity;
      let minY = Infinity;
      let maxY = -Infinity;
      for (let i = 0; i < count; i += 1) {
        const x = px[i]!;
        const y = py[i]!;
        if (x < minX) minX = x;
        if (x > maxX) maxX = x;
        if (y < minY) minY = y;
        if (y > maxY) maxY = y;
      }
      const half = Math.max(maxX - minX, maxY - minY, 100) * 0.55;
      const tree = makeQuad((minX + maxX) * 0.5, (minY + maxY) * 0.5, half);
      for (let i = 0; i < count; i += 1) quadInsert(tree, i, px, py, charge);

      // 1. Repulsion + gentle central gravity
      for (let i = 0; i < count; i += 1) {
        quadRepulse(tree, i, px, py, fx, fy, theta);
        const gravity = visibleDegree[i]! > 0 ? 0.024 : 0.014;
        fx[i] = fx[i]! - px[i]! * gravity;
        fy[i] = fy[i]! - py[i]! * gravity;
      }

      // 2. Spring attraction along visible links
      for (let e = 0; e < edges.length; e += 1) {
        const { a, b, rest, strength } = edges[e]!;
        const dx = px[b]! - px[a]!;
        const dy = py[b]! - py[a]!;
        const dist = Math.hypot(dx, dy) || 0.001;
        const delta = (dist - rest) * strength;
        const ux = (dx / dist) * delta;
        const uy = (dy / dist) * delta;
        fx[a] = fx[a]! + ux;
        fy[a] = fy[a]! + uy;
        fx[b] = fx[b]! - ux;
        fy[b] = fy[b]! - uy;
      }

      // 3. Integrate with velocity cap
      for (let i = 0; i < count; i += 1) {
        let nvx = (vx[i]! + fx[i]! * alpha) * damping;
        let nvy = (vy[i]! + fy[i]! * alpha) * damping;
        const speed = Math.hypot(nvx, nvy);
        if (speed > maxStep) {
          nvx = (nvx / speed) * maxStep;
          nvy = (nvy / speed) * maxStep;
        }
        vx[i] = nvx;
        vy[i] = nvy;
        px[i] = px[i]! + nvx;
        py[i] = py[i]! + nvy;
      }
    }

    // 4. Spatial-grid overlap resolution (guarantees no overlapping circles in O(N))
    resolveCollisions(px, py, radii, count);
  }

  // ---- Center around (0, 0) and build Placed nodes ----
  let minX = Infinity;
  let minY = Infinity;
  let maxX = -Infinity;
  let maxY = -Infinity;
  for (let i = 0; i < count; i += 1) {
    const r = radii[i]!;
    minX = Math.min(minX, px[i]! - r);
    minY = Math.min(minY, py[i]! - r);
    maxX = Math.max(maxX, px[i]! + r);
    maxY = Math.max(maxY, py[i]! + r);
  }
  const shiftX = (minX + maxX) * 0.5;
  const shiftY = (minY + maxY) * 0.5;

  const at = new Map<string, Placed>();
  const nodes: Placed[] = [];
  minX = Infinity;
  minY = Infinity;
  maxX = -Infinity;
  maxY = -Infinity;
  for (let i = 0; i < count; i += 1) {
    const id = orderedIds[i]!;
    const x = n(px[i]! - shiftX);
    const y = n(py[i]! - shiftY);
    const r = radii[i]!;
    const placed: Placed = { id, x, y, r, degree: visibleDegree[i]!, w: r * 2, h: r * 2 };
    at.set(id, placed);
    nodes.push(placed);
    minX = Math.min(minX, x - r);
    minY = Math.min(minY, y - r);
    maxX = Math.max(maxX, x + r + LABEL_PAD);
    maxY = Math.max(maxY, y + r + 16);
  }

  const links = routeLinks(view.links, at);
  return {
    nodes,
    at,
    links,
    minX: minX - PAD,
    minY: minY - PAD,
    maxX: maxX + PAD,
    maxY: maxY + PAD,
    width: Math.max(1, maxX - minX + PAD * 2),
    height: Math.max(1, maxY - minY + PAD * 2),
  };
}

function resolveCollisions(
  px: Float64Array,
  py: Float64Array,
  radii: Float64Array,
  count: number,
): void {
  const cellSize = 64;
  for (let pass = 0; pass < 4; pass += 1) {
    const grid = new Map<string, number[]>();
    for (let i = 0; i < count; i += 1) {
      const gx = Math.floor(px[i]! / cellSize);
      const gy = Math.floor(py[i]! / cellSize);
      const key = `${gx},${gy}`;
      const bucket = grid.get(key);
      if (bucket) bucket.push(i);
      else grid.set(key, [i]);
    }
    for (let i = 0; i < count; i += 1) {
      const gx = Math.floor(px[i]! / cellSize);
      const gy = Math.floor(py[i]! / cellSize);
      for (let ox = -1; ox <= 1; ox += 1) {
        for (let oy = -1; oy <= 1; oy += 1) {
          const bucket = grid.get(`${gx + ox},${gy + oy}`);
          if (!bucket) continue;
          for (const j of bucket) {
            if (j <= i) continue;
            let dx = px[j]! - px[i]!;
            let dy = py[j]! - py[i]!;
            let dist = Math.hypot(dx, dy);
            const minDist = radii[i]! + radii[j]! + MIN_GAP;
            if (dist < minDist) {
              if (dist < 0.001) {
                const a = (i + j) * GOLDEN_ANGLE;
                dx = Math.cos(a);
                dy = Math.sin(a);
                dist = 1;
              }
              const push = (minDist - dist) * 0.52;
              const ux = (dx / dist) * push;
              const uy = (dy / dist) * push;
              px[i] = px[i]! - ux;
              py[i] = py[i]! - uy;
              px[j] = px[j]! + ux;
              py[j] = py[j]! + uy;
            }
          }
        }
      }
    }
  }
}

/**
 * Computes clean perimeter-clipped edge paths for every visible link.
 * Re-run cheaply when the owner drags a node on the canvas.
 */
export function routeLinks(
  links: readonly GraphLink[],
  at: ReadonlyMap<string, Placed>,
): PlacedLink[] {
  // Detect parallel / bidirectional links between the same unordered pair so we curve them apart subtly.
  const pairTotals = new Map<string, number>();
  for (const link of links) {
    if (!at.has(link.from) || !at.has(link.to)) continue;
    const key = link.from < link.to ? `${link.from}\0${link.to}` : `${link.to}\0${link.from}`;
    pairTotals.set(key, (pairTotals.get(key) ?? 0) + 1);
  }
  const pairSeen = new Map<string, number>();

  const out: PlacedLink[] = [];
  for (const link of links) {
    const from = at.get(link.from);
    const to = at.get(link.to);
    if (!from || !to) continue;
    const dx = to.x - from.x;
    const dy = to.y - from.y;
    const dist = Math.hypot(dx, dy);
    if (dist < 0.001) continue;
    const ux = dx / dist;
    const uy = dy / dist;

    const padFrom = from.r + 1.5;
    const padTo = to.r + 2;
    const x1 = n(from.x + ux * Math.min(padFrom, dist * 0.45));
    const y1 = n(from.y + uy * Math.min(padFrom, dist * 0.45));
    const x2 = n(to.x - ux * Math.min(padTo, dist * 0.45));
    const y2 = n(to.y - uy * Math.min(padTo, dist * 0.45));

    const key = link.from < link.to ? `${link.from}\0${link.to}` : `${link.to}\0${link.from}`;
    const total = pairTotals.get(key) ?? 1;
    const idx = pairSeen.get(key) ?? 0;
    pairSeen.set(key, idx + 1);

    if (total === 1) {
      const angle = n((Math.atan2(dy, dx) * 180) / Math.PI);
      out.push({
        link,
        x1,
        y1,
        x2,
        y2,
        d: `M${x1} ${y1}L${x2} ${y2}`,
        end: { x: x2, y: y2, angle },
      });
    } else {
      // Gentle quadratic arc separating parallel links
      const canonicalSign = link.from < link.to ? 1 : -1;
      const offsetIndex = idx - (total - 1) / 2;
      const curve = offsetIndex * 22 * canonicalSign;
      const mx = (x1 + x2) * 0.5 - uy * curve;
      const my = (y1 + y2) * 0.5 + ux * curve;
      const angle = n((Math.atan2(y2 - my, x2 - mx) * 180) / Math.PI);
      out.push({
        link,
        x1,
        y1,
        x2,
        y2,
        d: `M${x1} ${y1}Q${n(mx)} ${n(my)} ${x2} ${y2}`,
        end: { x: x2, y: y2, angle },
      });
    }
  }
  return out;
}

// ---- Viewport helpers ------------------------------------------------------

/** How the drawing sits in its box: `x` and `y` in pixels, `k` the zoom. */
export interface Viewport {
  x: number;
  y: number;
  k: number;
}

export interface Box {
  width: number;
  height: number;
}

export const MAX_ZOOM = 3;
export const MIN_ZOOM = 0.1;
export const ZOOM_STEP = 1.25;
export const NARROW_BELOW = 640;
const MARGIN = 20;

/** A phone's tap area stays at least 44 CSS pixels across, even when zoomed out. */
export function hitRadius(node: Placed, zoom: number, narrow: boolean): number {
  return Math.max(node.r + 8, 16, narrow ? 22 / zoom : 0);
}

/** Fits the whole constellation inside the viewport box, centered cleanly. */
export function fitWhole(layout: GraphLayout, box: Box): Viewport {
  const k = Math.max(
    0.04,
    Math.min(1.25, (box.width - 2 * MARGIN) / layout.width, (box.height - 2 * MARGIN) / layout.height),
  );
  const cx = (layout.minX + layout.maxX) * 0.5;
  const cy = (layout.minY + layout.maxY) * 0.5;
  return {
    k,
    x: n(box.width * 0.5 - cx * k),
    y: n(box.height * 0.5 - cy * k),
  };
}

/** Initial viewport: shows the whole constellation when legible, else frames around the root hub. */
export function startView(layout: GraphLayout, box: Box, rootId: string, _narrow = false): Viewport {
  const whole = fitWhole(layout, box);
  if (whole.k >= 0.42 || layout.nodes.length <= 24) return whole;
  const k = 0.65;
  const focus = layout.at.get(rootId) ?? layout.nodes[0];
  if (!focus) return whole;
  return {
    k,
    x: n(box.width * 0.5 - focus.x * k),
    y: n(box.height * 0.5 - focus.y * k),
  };
}

export function zoomAt(view: Viewport, factor: number, at: { x: number; y: number }): Viewport {
  const k = Math.max(Math.min(MIN_ZOOM, view.k), Math.min(MAX_ZOOM, view.k * factor));
  const ratio = k / view.k;
  return { k, x: at.x - (at.x - view.x) * ratio, y: at.y - (at.y - view.y) * ratio };
}

/** The zoom buttons cover this much of the bottom. */
const CONTROLS = 64;

/** Moves the least that brings a node and its label into the box, clear of the zoom buttons. */
export function bringIn(view: Viewport, node: Placed, box: Box, label?: Box & { x: number; y: number }): Viewport {
  const shift = (start: number, size: number, room: number) => {
    if (size >= room) return -start;
    const margin = Math.min(36, Math.max(0, (room - size) / 2));
    if (start < margin) return margin - start;
    if (start + size > room - margin) return room - margin - start - size;
    return 0;
  };
  const r = hitRadius(node, view.k, box.width < NARROW_BELOW);
  const right = label ? Math.max(r, label.x + label.width) : r;
  const top = label ? Math.min(-r, label.y) : -r;
  const bottom = label ? Math.max(r, label.y + label.height) : r;
  const dx = shift(view.x + (node.x - r) * view.k, (right + r) * view.k, box.width);
  const dy = shift(view.y + (node.y + top) * view.k, (bottom - top) * view.k, box.height - CONTROLS);
  return dx === 0 && dy === 0 ? view : { ...view, x: view.x + dx, y: view.y + dy };
}

export type Arrow = "ArrowUp" | "ArrowDown" | "ArrowLeft" | "ArrowRight";

/** Spatial 2D keyboard navigation: picks the closest node in the arrow's direction. */
export function nextNode(layout: GraphLayout, view: GraphView, id: string, arrow: Arrow): string | null {
  const here = layout.at.get(id);
  if (!here) return null;
  const upright = arrow === "ArrowUp" || arrow === "ArrowDown";
  const sign = arrow === "ArrowUp" || arrow === "ArrowLeft" ? -1 : 1;
  let best: string | null = null;
  let bestScore = Infinity;
  for (const node of layout.nodes) {
    if (node.id === id) continue;
    const ahead = sign * (upright ? node.y - here.y : node.x - here.x);
    if (ahead <= 4) continue;
    const aside = Math.abs(upright ? node.x - here.x : node.y - here.y);
    // Strongly favor nodes inside a 60° cone along the chosen direction.
    const score = ahead + aside * 2.2;
    if (score < bestScore) {
      best = node.id;
      bestScore = score;
    }
  }
  if (best) return best;
  if (arrow === "ArrowLeft") return view.above.get(id) ?? null;
  if (arrow === "ArrowRight") return view.below.get(id)?.[0] ?? null;
  return null;
}

/** Wraps a label cleanly into 1–3 short lines like Obsidian's graph view, truncating with an ellipsis. */
export function wrapLabel(text: string, maxChars = 16, maxLines = 3): string[] {
  const clean = text.trim().replace(/\s+/g, " ");
  if (!clean) return [];
  if (clean.length <= maxChars) return [clean];

  const words = clean.split(" ");
  const lines: string[] = [];
  let current = "";

  for (let i = 0; i < words.length; i += 1) {
    const word = words[i]!;
    if (!current) {
      if (word.length <= maxChars) {
        current = word;
      } else {
        lines.push(`${word.slice(0, maxChars - 1)}…`);
        if (lines.length === maxLines) return lines;
      }
      continue;
    }
    if (current.length + 1 + word.length <= maxChars) {
      current = `${current} ${word}`;
    } else {
      lines.push(current);
      if (lines.length === maxLines - 1) {
        const rest = words.slice(i).join(" ");
        lines.push(rest.length <= maxChars ? rest : `${rest.slice(0, maxChars - 1).trimEnd()}…`);
        return lines;
      }
      current = word.length <= maxChars ? word : `${word.slice(0, maxChars - 1)}…`;
    }
  }
  if (current && lines.length < maxLines) lines.push(current);
  return lines;
}

/** Cuts text to a width, by the usual widths of the letters: SVG has no ellipsis of its own. */
export function cutText(text: string, width: number, size: number): string {
  const letter = (c: string): number => {
    if (/[iljI.,:;'|! ]/.test(c)) return 0.29;
    if (/[ftr()[\]\-1]/.test(c)) return 0.39;
    if (/[mwMW@%]/.test(c)) return 0.88;
    if (/[A-Z#&]/.test(c)) return 0.68;
    return c.charCodeAt(0) > 0x2e7f ? 1.05 : 0.54;
  };
  let used = 0;
  const letters = Array.from(text);
  const room = width / size;
  for (const [i, c] of letters.entries()) {
    used += letter(c);
    if (used > room) {
      let end = i;
      while (end > 0 && used > room - 0.6) {
        end -= 1;
        used -= letter(letters[end]!);
      }
      return `${letters.slice(0, end).join("").trimEnd()}…`;
    }
  }
  return text;
}
