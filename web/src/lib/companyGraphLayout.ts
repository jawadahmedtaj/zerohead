import type { CompanyGraph, GraphLink, GraphView, NodeKind } from "./companyGraph";

/**
 * Where each shown node and link is drawn. Pure and settled by the data alone, so the same company
 * always looks the same and a live change moves only what it must.
 *
 * Wide: the org grows to the right, with a column of tasks and a column of projects after it. A
 * task takes a row beside its assignee, so its line crosses nothing. Narrow (a phone): one
 * column, indented, with the links between tasks and projects in lanes on the right.
 */

export interface Placed {
  id: string;
  x: number;
  y: number;
  w: number;
  h: number;
}

export type EndDirection = "left" | "right" | "up";

export interface PlacedLink {
  link: GraphLink;
  d: string;
  /** The end at the node the link points to, and the way it faces there. */
  end: { x: number; y: number; facing: EndDirection };
}

export interface GraphLabel {
  text: string;
  x: number;
  y: number;
  w: number;
}

export interface GraphLayout {
  nodes: Placed[];
  at: Map<string, Placed>;
  links: PlacedLink[];
  labels: GraphLabel[];
  width: number;
  height: number;
}

const WIDE = {
  h: 48,
  row: 62,
  gutter: 42,
  width: { company: 156, team: 164, agent: 188, task: 244, project: 168 } as Record<NodeKind, number>,
  column: 188,
  label: 34,
  lanes: 6,
};
const NARROW = { h: 50, row: 60, indent: 22, deepest: 88, right: 306, label: 34, lanes: 5 };

const PAD = 16;

class Lanes {
  private ends: number[] = [];
  constructor(private readonly count: number) {}
  /** The first lane free over this stretch. When all are taken, the one that frees first. */
  take(a: number, b: number): number {
    const from = Math.min(a, b);
    const to = Math.max(a, b);
    for (let i = 0; i < this.count; i += 1) {
      if ((this.ends[i] ?? -Infinity) < from) {
        this.ends[i] = to;
        return i;
      }
    }
    const lane = this.ends.indexOf(Math.min(...this.ends));
    this.ends[lane] = Math.max(this.ends[lane]!, to);
    return lane;
  }
}

const n = (value: number) => Math.round(value * 10) / 10;

export function layoutGraph(graph: CompanyGraph, view: GraphView, narrow: boolean): GraphLayout {
  return narrow ? layoutNarrow(graph, view) : layoutWide(graph, view);
}

function finish(at: Map<string, Placed>, links: PlacedLink[], labels: GraphLabel[], extraRight: number): GraphLayout {
  const nodes = [...at.values()];
  let width = 0;
  let height = 0;
  for (const node of nodes) {
    width = Math.max(width, node.x + node.w);
    height = Math.max(height, node.y + node.h);
  }
  return { nodes, at, links, labels, width: width + extraRight + PAD, height: height + PAD };
}

function layoutWide(graph: CompanyGraph, view: GraphView): GraphLayout {
  const at = new Map<string, Placed>();
  const labels: GraphLabel[] = [];
  const kindOf = (id: string) => graph.nodes.get(id)!.kind;
  const columnX = (depth: number) =>
    depth === 0 ? PAD : PAD + WIDE.width.company + WIDE.gutter + (depth - 1) * (WIDE.column + WIDE.gutter);

  // The task column starts after the deepest column of the org.
  const depthOf = new Map<string, number>([[graph.root, 0]]);
  let deepest = 0;
  for (const id of graph.order) {
    if (!view.ids.has(id)) continue;
    const parent = view.above.get(id);
    const depth = parent === undefined ? 1 : (depthOf.get(parent) ?? 0) + 1;
    depthOf.set(id, depth);
    deepest = Math.max(deepest, depth);
  }
  const orgRight = deepest === 0 ? PAD + WIDE.width.company : columnX(deepest) + WIDE.column;
  const taskX = orgRight + WIDE.gutter + 8;

  let cursor = PAD;
  const put = (id: string, x: number, y: number) => {
    at.set(id, { id, x, y, w: WIDE.width[kindOf(id)], h: WIDE.h });
  };
  const place = (id: string): number => {
    const rows: number[] = [];
    let hadBranch = false;
    for (const child of view.below.get(id) ?? []) {
      if (kindOf(child) === "task") {
        put(child, taskX, cursor);
        rows.push(cursor);
        cursor += WIDE.row;
      } else {
        const branch = (view.below.get(child)?.length ?? 0) > 0;
        // A little air between branches, so each reads as one group.
        if (rows.length > 0 && (branch || hadBranch)) cursor += 12;
        rows.push(place(child));
        hadBranch = branch;
      }
    }
    let y: number;
    if (rows.length === 0) {
      y = cursor;
      cursor += WIDE.row;
    } else {
      y = (rows[0]! + rows[rows.length - 1]!) / 2;
    }
    put(id, columnX(depthOf.get(id) ?? 1), y);
    return y;
  };

  for (const group of view.groups) {
    if (group.key === "attached" || group.key === "unattached") continue;
    const ofTasks = group.ids.every((id) => kindOf(id) === "task");
    if (group.label) {
      cursor += 14;
      const x = ofTasks ? taskX : columnX(1);
      labels.push({ text: group.label, x, y: cursor + 14, w: ofTasks ? WIDE.width.task : WIDE.column });
      cursor += WIDE.label - 6;
    }
    for (const id of group.ids) {
      if (ofTasks) {
        put(id, taskX, cursor);
        cursor += WIDE.row;
      } else place(id);
    }
  }

  const hasTasks = [...at.keys()].some((id) => kindOf(id) === "task");
  const projectX = hasTasks ? taskX + WIDE.width.task + 96 : orgRight + 96;
  placeProjects(graph, view, at, labels, projectX, cursor);

  const lanes = new Lanes(WIDE.lanes);
  const sorted = [...view.links].sort((a, b) => span(at, a) - span(at, b));
  const links = sorted.flatMap((link) => {
    const made = routeWide(link, at, view, lanes);
    return made ? [made] : [];
  });
  return finish(at, links, labels, hasTasks && !view.groups.some((g) => g.key === "attached" || g.key === "unattached") ? 70 : 0);
}

function span(at: Map<string, Placed>, link: GraphLink): number {
  return Math.abs((at.get(link.from)?.y ?? 0) - (at.get(link.to)?.y ?? 0));
}

/** Projects sit level with what they are linked to, pushed apart until none overlap. */
function placeProjects(
  graph: CompanyGraph,
  view: GraphView,
  at: Map<string, Placed>,
  labels: GraphLabel[],
  x: number,
  bottom: number,
) {
  let next = PAD;
  for (const key of ["attached", "unattached"] as const) {
    const group = view.groups.find((g) => g.key === key);
    if (!group) continue;
    const wanted = group.ids.map((id) => {
      const ys = (graph.linksOf.get(id) ?? []).flatMap((l) => {
        const other = at.get(l.from === id ? l.to : l.from);
        return other ? [other.y] : [];
      });
      return { id, y: ys.length > 0 ? ys.reduce((a, b) => a + b, 0) / ys.length : null };
    });
    wanted.sort((a, b) => (a.y ?? bottom) - (b.y ?? bottom));
    let y = next;
    const ys = wanted.map((w) => {
      y = Math.max(y, group.label ? next : (w.y ?? y));
      const mine = y;
      y += WIDE.row;
      return mine;
    });
    // Pull the stack back up by as much as it was pushed down on average.
    const pushed = wanted.map((w, i) => (w.y === null || group.label ? 0 : ys[i]! - w.y));
    const mean = pushed.reduce((a, b) => a + b, 0) / Math.max(1, pushed.length);
    let shift = Math.max(0, Math.min(mean, (ys[0] ?? next) - next));
    if (group.label) {
      labels.push({ text: group.label, x, y: next + 14, w: WIDE.width.project });
      shift = -(WIDE.label - 6);
    }
    wanted.forEach((w, i) => {
      at.set(w.id, { id: w.id, x, y: ys[i]! - shift, w: WIDE.width.project, h: WIDE.h });
      next = ys[i]! - shift + WIDE.row;
    });
    next += 14;
  }
}

const ORG = new Set(["top", "reports", "member", "team_under", "team_inside"]);

function routeWide(link: GraphLink, at: Map<string, Placed>, view: GraphView, lanes: Lanes): PlacedLink | null {
  const from = at.get(link.from);
  const to = at.get(link.to);
  if (!from || !to) return null;
  const fy = from.y + from.h / 2;
  const ty = to.y + to.h / 2;
  const fr = from.x + from.w;
  const tr = to.x + to.w;

  if (link.kind === "assigned" && to.x < from.x) {
    const port = ty - 13;
    const bend = tr + 11;
    return { link, d: `M${from.x} ${n(fy)}H${bend}V${n(port)}H${tr}`, end: { x: tr, y: port, facing: "left" } };
  }
  if (ORG.has(link.kind) && view.above.get(link.from) === link.to && to.x < from.x) {
    const bend = tr + 22;
    return { link, d: `M${from.x} ${n(fy)}H${bend}V${n(ty)}H${tr}`, end: { x: tr, y: ty, facing: "left" } };
  }
  if (link.kind === "reports" && to.x < from.x) {
    // Through its team: under each team on the way up, to the manager.
    const between: Placed[] = [];
    let step = view.above.get(link.from);
    while (step && step !== link.to) {
      const placed = at.get(step);
      if (placed) between.push(placed);
      step = view.above.get(step);
    }
    if (step === link.to) {
      let d = `M${from.x} ${n(fy + 13)}H${from.x - 13}`;
      for (const team of between) d += `V${n(team.y + team.h + 7)}H${team.x - 13}`;
      d += `V${n(ty + 13)}H${tr}`;
      return { link, d, end: { x: tr, y: ty + 13, facing: "left" } };
    }
  }
  if (from.x === to.x) {
    // Side by side in one column: a lane of its own to the right.
    const a = link.kind === "blocks" ? fy - 10 : fy + 10;
    const b = link.kind === "blocks" ? ty - 10 : ty + 10;
    const bend = Math.max(fr, tr) + 20 + lanes.take(a, b) * 8;
    return { link, d: `M${fr} ${n(a)}H${bend}V${n(b)}H${tr}`, end: { x: tr, y: b, facing: "left" } };
  }
  if (from.x < to.x) {
    const reach = Math.min(90, (to.x - fr) / 2);
    return {
      link,
      d: `M${fr} ${n(fy)}C${n(fr + reach)} ${n(fy)} ${n(to.x - reach)} ${n(ty)} ${to.x} ${n(ty)}`,
      end: { x: to.x, y: ty, facing: "right" },
    };
  }
  const reach = Math.min(90, (from.x - tr) / 2);
  return {
    link,
    d: `M${from.x} ${n(fy)}C${n(from.x - reach)} ${n(fy)} ${n(tr + reach)} ${n(ty)} ${tr} ${n(ty)}`,
    end: { x: tr, y: ty, facing: "left" },
  };
}

function layoutNarrow(graph: CompanyGraph, view: GraphView): GraphLayout {
  const at = new Map<string, Placed>();
  const labels: GraphLabel[] = [];
  let deepest = 1;
  const depthOf = new Map<string, number>([[graph.root, 0]]);
  for (const id of [...graph.order, ...graph.tasks]) {
    const parent = view.above.get(id);
    if (!view.ids.has(id) || !parent) continue;
    const depth = (depthOf.get(parent) ?? 0) + 1;
    depthOf.set(id, depth);
    deepest = Math.max(deepest, depth);
  }
  // Deep trees indent less, so the names keep their room.
  const indent = Math.min(NARROW.indent, NARROW.deepest / deepest);

  let cursor = PAD;
  const place = (id: string) => {
    const x = PAD + (depthOf.get(id) ?? 0) * indent;
    at.set(id, { id, x, y: cursor, w: PAD + NARROW.right - x, h: NARROW.h });
    cursor += NARROW.row;
    for (const child of view.below.get(id) ?? []) place(child);
  };
  for (const group of view.groups) {
    if (group.label || group.key === "attached") {
      cursor += 10;
      labels.push({ text: group.label || "Projects", x: PAD, y: cursor + 14, w: NARROW.right });
      cursor += WIDE.label - 8;
    }
    for (const id of group.ids) place(id);
  }

  const lanes = new Lanes(NARROW.lanes);
  const byTop = (l: GraphLink) => Math.min(at.get(l.from)?.y ?? 0, at.get(l.to)?.y ?? 0);
  const links = [...view.links]
    .sort((a, b) => byTop(a) - byTop(b))
    .flatMap((link): PlacedLink[] => {
      const from = at.get(link.from);
      const to = at.get(link.to);
      if (!from || !to) return [];
      const fy = from.y + from.h / 2;
      let step = view.above.get(link.from);
      const hangs = step === link.to;
      while (step && step !== link.to) step = view.above.get(step);
      if (step === link.to && link.kind !== "subtask" && link.kind !== "blocks") {
        const share = hangs ? (link.kind === "assigned" ? 0.42 : 0.68) : 0.2;
        const bend = n(to.x + indent * share);
        const start = hangs ? fy : fy + 11;
        const y = to.y + to.h;
        return [{ link, d: `M${n(from.x)} ${n(start)}H${bend}V${n(y)}`, end: { x: bend, y, facing: "up" } }];
      }
      const right = PAD + NARROW.right;
      const a = fy + 6;
      const b = to.y + to.h / 2 - 6;
      const bend = right + 12 + lanes.take(a, b) * 7;
      return [{ link, d: `M${right} ${n(a)}H${bend}V${n(b)}H${right}`, end: { x: right, y: b, facing: "left" } }];
    });
  return finish(at, links, labels, 12 + NARROW.lanes * 7);
}

// ---- The view of it ------------------------------------------------------------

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

export const MAX_ZOOM = 2;
export const MIN_ZOOM = 0.1;
export const ZOOM_STEP = 1.25;
const MARGIN = 12;

/** The whole graph in the box, never larger than life. */
export function fitWhole(layout: GraphLayout, box: Box): Viewport {
  const k = Math.max(
    0.02,
    Math.min(1, (box.width - 2 * MARGIN) / layout.width, (box.height - 2 * MARGIN) / layout.height),
  );
  return { k, x: (box.width - layout.width * k) / 2, y: (box.height - layout.height * k) / 2 };
}

/** Where the graph starts: whole when that is legible, else at a legible size from the company. */
export function startView(layout: GraphLayout, box: Box, rootId: string, narrow: boolean): Viewport {
  const whole = fitWhole(layout, box);
  if (whole.k >= 0.7) return whole;
  if (narrow) {
    const k = Math.max(0.72, Math.min(1, box.width / layout.width));
    return { k, x: Math.min(0, (box.width - layout.width * k) / 2), y: 0 };
  }
  const k = 0.8;
  const root = layout.at.get(rootId);
  const middle = root ? (root.y + root.h / 2) * k : 0;
  const height = layout.height * k;
  const y =
    height <= box.height
      ? (box.height - height) / 2
      : Math.max(box.height - height, Math.min(0, box.height / 2 - middle));
  const width = layout.width * k;
  return { k, x: width <= box.width ? (box.width - width) / 2 : 0, y };
}

export function zoomAt(view: Viewport, factor: number, at: { x: number; y: number }): Viewport {
  // Fitting a very large graph can go below the usual limit. Zooming never jumps back up to it.
  const k = Math.max(Math.min(MIN_ZOOM, view.k), Math.min(MAX_ZOOM, view.k * factor));
  const ratio = k / view.k;
  return { k, x: at.x - (at.x - view.x) * ratio, y: at.y - (at.y - view.y) * ratio };
}

/** The zoom buttons cover this much of the bottom. */
const CONTROLS = 60;

/** Moves the least that brings the node into the box, clear of the zoom buttons. */
export function bringIn(view: Viewport, node: Placed, box: Box): Viewport {
  const shift = (start: number, size: number, room: number) => {
    const margin = Math.min(20, Math.max(0, (room - size) / 2));
    if (start < margin) return margin - start;
    if (start + size > room - margin) return room - margin - start - size;
    return 0;
  };
  const dx = shift(view.x + node.x * view.k, node.w * view.k, box.width);
  const dy = shift(view.y + node.y * view.k, node.h * view.k, box.height > 160 ? box.height - CONTROLS : box.height);
  return dx === 0 && dy === 0 ? view : { ...view, x: view.x + dx, y: view.y + dy };
}

export type Arrow = "ArrowUp" | "ArrowDown" | "ArrowLeft" | "ArrowRight";

/** The node an arrow key goes to: the closest one that way, or the one it hangs from or holds. */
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
    // Going across means leaving the column. An indent is not another column.
    if (ahead <= (upright ? 0 : 100)) continue;
    const aside = upright
      ? Math.abs(node.x - here.x)
      : Math.abs(node.y + node.h / 2 - here.y - here.h / 2);
    const score = ahead + aside * (upright ? 4 : 2);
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
