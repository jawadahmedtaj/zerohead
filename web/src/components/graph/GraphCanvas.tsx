import { memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { KeyboardEvent, PointerEvent as ReactPointerEvent, ReactNode } from "react";
import { Maximize, Minus, Plus, RotateCcw } from "lucide-react";
import { KIND_WORDS, type CompanyGraph, type GraphNode, type GraphView } from "../../lib/companyGraph";
import {
  ZOOM_STEP,
  bringIn,
  cutText,
  fitWhole,
  layoutGraph,
  nextNode,
  startView,
  zoomAt,
  type Arrow,
  type Box,
  type GraphLayout,
  type Placed,
  type Viewport,
} from "../../lib/companyGraphLayout";
import { LinkEnd, NodeMark } from "./GraphMarks";

/** Below this width the graph is one indented column. */
export const NARROW_BELOW = 640;
const PAN_STEP = 60;
/** A press that moves less than this is a tap, not a pan. */
const TAP_SLOP = 5;

/** The second line of a node: for a task, whose it is comes first when no line shows it. */
function secondLine(graph: CompanyGraph, view: GraphView, node: GraphNode): string {
  if (node.kind !== "task") return node.status;
  if (node.assignment === "none") return node.open ? `Unassigned · ${node.status}` : node.status;
  if (node.assignment === "missing" || node.assignment === "unknown") return `Assignee not available · ${node.status}`;
  if (view.above.has(node.id)) return node.status;
  const to = graph.linksOf.get(node.id)?.find((l) => l.kind === "assigned")?.to;
  const name = to ? graph.nodes.get(to)?.name : undefined;
  return name ? `${name} · ${node.status}` : node.status;
}

export function nodeTitle(node: GraphNode): string {
  return node.number === null ? node.name : `#${node.number} ${node.name}`;
}

const NodeShape = memo(function NodeShape({
  node,
  placed,
  second,
  folded,
  selected,
  near,
  tabStop,
}: {
  node: GraphNode;
  placed: Placed;
  second: string;
  folded: number;
  selected: boolean;
  near: boolean;
  tabStop: boolean;
}) {
  const badge = folded > 0 ? `+${folded}` : "";
  const room = placed.w - 46 - (badge ? 40 : 10);
  const said = [
    `${KIND_WORDS[node.kind]} ${nodeTitle(node)}`,
    node.role && !second.endsWith(node.role) ? node.role : "",
    second,
    folded > 0 ? `${folded} folded below it` : "",
  ]
    .filter(Boolean)
    .map((part) => part.replace(/\.$/, ""))
    .join(". ");
  return (
    <g
      role="button"
      className="graph-node"
      transform={`translate(${placed.x} ${placed.y})`}
      tabIndex={tabStop ? 0 : -1}
      aria-pressed={selected}
      aria-label={said}
      data-node={node.id}
      data-kind={node.kind}
      data-near={near ? "true" : undefined}
    >
      <title>{nodeTitle(node)}</title>
      <rect className="graph-box" width={placed.w} height={placed.h} rx={node.kind === "agent" ? 24 : 7} />
      <g transform={`translate(${node.kind === "agent" ? 25 : 23} ${placed.h / 2})`}>
        <NodeMark node={node} />
      </g>
      <text className="graph-name" x={46} y={placed.h / 2 - 4}>
        {cutText(nodeTitle(node), room, 14)}
      </text>
      <text className="graph-second" data-tone={node.tone} x={46} y={placed.h / 2 + 13}>
        {cutText(node.alert ? `! ${second}` : second, room - (node.kind === "task" && node.tone !== "plain" ? 13 : 0), 12.5)}
      </text>
      {node.kind === "task" && node.tone !== "plain" ? (
        <circle className="graph-dot" data-tone={node.tone} cx={placed.w - 14} cy={placed.h / 2} r={4} />
      ) : null}
      {badge ? (
        <text className="graph-badge" x={placed.w - 14} y={placed.h / 2 + 4.5} textAnchor="end">
          {badge}
        </text>
      ) : null}
    </g>
  );
});

const Scene = memo(function Scene({
  graph,
  view,
  layout,
  narrow,
  selected,
  tabStop,
}: {
  graph: CompanyGraph;
  view: GraphView;
  layout: GraphLayout;
  narrow: boolean;
  selected: string | null;
  tabStop: string;
}) {
  const near = useMemo(() => {
    const ids = new Set<string>();
    if (selected) {
      for (const { link } of layout.links) {
        if (link.from === selected) ids.add(link.to);
        else if (link.to === selected) ids.add(link.from);
      }
    }
    return ids;
  }, [layout, selected]);
  // On a phone every project line shares a few lanes, so they are drawn for the picked node alone.
  const drawn = layout.links.filter(
    ({ link }) =>
      !narrow ||
      (link.kind !== "attached" && link.kind !== "in_project") ||
      link.from === selected ||
      link.to === selected,
  );
  const touches = (l: (typeof drawn)[number]) => l.link.from === selected || l.link.to === selected;
  const ordered = selected ? [...drawn].sort((a, b) => Number(touches(a)) - Number(touches(b))) : drawn;
  return (
    <>
      {layout.labels.map((label) => (
        <g key={label.text} className="graph-label" aria-hidden="true">
          <path d={`M${label.x} ${label.y + 7}h${label.w}`} />
          <text x={label.x} y={label.y}>
            {label.text}
          </text>
        </g>
      ))}
      <g aria-hidden="true">
        {ordered.map((placed) => (
          <g
            key={placed.link.id}
            className="graph-link"
            data-kind={placed.link.kind}
            data-link={placed.link.id}
            data-state={selected ? (touches(placed) ? "near" : "far") : undefined}
          >
            <path className="graph-line" d={placed.d} />
            <LinkEnd kind={placed.link.kind} {...placed.end} />
          </g>
        ))}
      </g>
      {layout.nodes.map((placed) => {
        const node = graph.nodes.get(placed.id)!;
        return (
          <NodeShape
            key={placed.id}
            node={node}
            placed={placed}
            second={secondLine(graph, view, node)}
            folded={view.foldedCount.get(placed.id) ?? 0}
            selected={placed.id === selected}
            near={near.has(placed.id)}
            tabStop={placed.id === tabStop}
          />
        );
      })}
    </>
  );
});

/**
 * A button of the map. Like the map, it acts when a still touch lifts, since a browser may send no
 * click right after a pinch. The mouse, the keyboard and assistive technology use the click.
 */
function MapButton({ label, onPress, children }: { label: string; onPress: () => void; children: ReactNode }) {
  const press = useRef<{ id: number; x: number; y: number } | null>(null);
  const tapped = useRef(false);
  return (
    <button
      type="button"
      aria-label={label}
      title={label}
      onPointerDown={(event) => {
        tapped.current = false;
        press.current =
          event.pointerType === "touch" && !press.current
            ? { id: event.pointerId, x: event.clientX, y: event.clientY }
            : null;
      }}
      onPointerUp={(event) => {
        const from = press.current;
        press.current = null;
        if (from?.id !== event.pointerId) return;
        if (Math.hypot(event.clientX - from.x, event.clientY - from.y) >= TAP_SLOP) return;
        tapped.current = true;
        onPress();
      }}
      onPointerCancel={() => {
        press.current = null;
      }}
      onTouchEnd={(event) => {
        if (tapped.current && event.cancelable) event.preventDefault();
      }}
      onClick={(event) => {
        if (event.detail > 0 && tapped.current) return;
        onPress();
      }}
    >
      {children}
    </button>
  );
}

export interface GraphCanvasProps {
  graph: CompanyGraph;
  view: GraphView;
  selected: string | null;
  onSelect: (id: string | null) => void;
  /** Back to how the graph opened: the filters, the picked node and the place. */
  onReset: () => void;
  /** Goes up when the owner changes what is shown, so the drawing is placed again. */
  placeKey: number;
}

export function GraphCanvas({ graph, view, selected, onSelect, onReset, placeKey }: GraphCanvasProps) {
  const boxRef = useRef<HTMLDivElement | null>(null);
  const svgRef = useRef<SVGSVGElement | null>(null);
  const [box, setBox] = useState<Box>({ width: 960, height: 600 });
  const narrow = box.width < NARROW_BELOW;
  const layout = useMemo(() => layoutGraph(graph, view, narrow), [graph, view, narrow]);
  const [viewport, setViewport] = useState<Viewport>(() => startView(layout, box, graph.root, narrow));
  const [active, setActive] = useState(graph.root);
  const tabStop = layout.at.has(active) ? active : graph.root;

  useEffect(() => {
    if (selected) setActive(selected);
  }, [selected]);

  // ---- The box ----
  useLayoutEffect(() => {
    const el = boxRef.current;
    if (!el) return;
    const measure = () => {
      const rect = el.getBoundingClientRect();
      if (rect.width < 1 || rect.height < 1) return;
      setBox((prev) =>
        prev.width === rect.width && prev.height === rect.height ? prev : { width: rect.width, height: rect.height },
      );
    };
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    return () => observer.disconnect();
  }, []);

  // ---- The place: set again when the owner changes what is shown, kept when the data changes ----
  const last = useRef<{ layout: GraphLayout; placeKey: number; narrow: boolean; box: Box; selected: string | null } | null>(null);
  const moved = useRef(false);
  useLayoutEffect(() => {
    const before = last.current;
    last.current = { layout, placeKey, narrow, box, selected };
    if (!before || before.placeKey !== placeKey || before.narrow !== narrow || (before.box !== box && !moved.current && !selected)) {
      moved.current = false;
      const start = startView(layout, box, graph.root, narrow);
      const node = selected ? layout.at.get(selected) : undefined;
      setViewport(node ? bringIn(start, node, box) : start);
      return;
    }
    setViewport((prev) => {
      let next = prev;
      if (before.layout !== layout) {
        // A live change: what the owner looks at stays where it is on the screen.
        const anchor = [selected, active, graph.root].find((id) => id && before.layout.at.has(id) && layout.at.has(id));
        if (anchor) {
          const was = before.layout.at.get(anchor)!;
          const is = layout.at.get(anchor)!;
          if (was.x !== is.x || was.y !== is.y) {
            next = { ...prev, x: prev.x + (was.x - is.x) * prev.k, y: prev.y + (was.y - is.y) * prev.k };
          }
        }
      }
      if (selected && (before.selected !== selected || before.box !== box)) {
        const node = layout.at.get(selected);
        if (node) next = bringIn(next, node, box);
      }
      return next;
    });
  }, [layout, placeKey, narrow, box, selected, active, graph.root]);

  const move = useCallback((change: (view: Viewport) => Viewport) => {
    moved.current = true;
    setViewport(change);
  }, []);
  const zoom = useCallback(
    (factor: number) =>
      move((v) => {
        const next = zoomAt(v, factor, { x: box.width / 2, y: box.height / 2 });
        // The picked node stays in sight, clear of these buttons.
        const node = selected ? layout.at.get(selected) : undefined;
        return node ? bringIn(next, node, box) : next;
      }),
    [move, box, layout, selected],
  );
  const fit = useCallback(() => move(() => fitWhole(layout, box)), [move, layout, box]);

  // ---- Wheel: pan, or zoom with Ctrl or a pinch on a trackpad ----
  useEffect(() => {
    const svg = svgRef.current;
    if (!svg) return;
    // React listens passively, and a passive listener cannot keep the page from zooming.
    const onWheel = (event: WheelEvent) => {
      event.preventDefault();
      const unit = event.deltaMode === 1 ? 16 : 1;
      if (event.ctrlKey || event.metaKey) {
        const rect = svg.getBoundingClientRect();
        const factor = Math.exp(Math.max(-60, Math.min(60, -event.deltaY * unit)) * 0.008);
        move((v) => zoomAt(v, factor, { x: event.clientX - rect.left, y: event.clientY - rect.top }));
      } else {
        const sideways = event.shiftKey && event.deltaX === 0;
        const dx = (sideways ? event.deltaY : event.deltaX) * unit;
        const dy = (sideways ? 0 : event.deltaY) * unit;
        move((v) => ({ ...v, x: v.x - dx, y: v.y - dy }));
      }
    };
    svg.addEventListener("wheel", onWheel, { passive: false });
    return () => svg.removeEventListener("wheel", onWheel);
  }, [move]);

  // ---- Pointers: one pans, two pinch, and one that stays put picks ----
  const pointers = useRef(new Map<number, { x: number; y: number }>());
  const press = useRef<{ x: number; y: number; dragged: boolean; tapped: boolean } | null>(null);
  const [panning, setPanning] = useState(false);

  function onPointerDown(event: ReactPointerEvent<SVGSVGElement>) {
    if (event.pointerType === "mouse" && event.button !== 0) return;
    const at = { x: event.clientX, y: event.clientY };
    if (pointers.current.size === 0) press.current = { ...at, dragged: false, tapped: false };
    else if (press.current) press.current.dragged = true;
    pointers.current.set(event.pointerId, at);
  }
  function onPointerMove(event: ReactPointerEvent<SVGSVGElement>) {
    const before = pointers.current.get(event.pointerId);
    const from = press.current;
    if (!before || !from) return;
    const now = { x: event.clientX, y: event.clientY };
    if (!from.dragged) {
      if (Math.hypot(now.x - from.x, now.y - from.y) < TAP_SLOP) return;
      from.dragged = true;
      setPanning(true);
    }
    // Keeps the drag when it leaves the box. Taken only now, so a tap still lands on its node.
    if (!event.currentTarget.hasPointerCapture?.(event.pointerId)) {
      event.currentTarget.setPointerCapture?.(event.pointerId);
    }
    const other = [...pointers.current].find(([id]) => id !== event.pointerId)?.[1];
    pointers.current.set(event.pointerId, now);
    if (!other) {
      move((v) => ({ ...v, x: v.x + now.x - before.x, y: v.y + now.y - before.y }));
      return;
    }
    const rect = event.currentTarget.getBoundingClientRect();
    const middle = (p: { x: number; y: number }) => ({ x: (p.x + other.x) / 2 - rect.left, y: (p.y + other.y) / 2 - rect.top });
    const apart = (p: { x: number; y: number }) => Math.max(1, Math.hypot(p.x - other.x, p.y - other.y));
    const a = middle(before);
    const b = middle(now);
    move((v) => zoomAt({ ...v, x: v.x + b.x - a.x, y: v.y + b.y - a.y }, apart(now) / apart(before), b));
  }
  function onPointerEnd(event: ReactPointerEvent<SVGSVGElement>) {
    pointers.current.delete(event.pointerId);
    if (pointers.current.size === 0) setPanning(false);
  }

  /** A touch that stayed put picks when it lifts: a browser may send no click for one that closely follows a pinch. */
  function onPointerUp(event: ReactPointerEvent<SVGSVGElement>) {
    const from = press.current;
    const tapped = event.pointerType === "touch" && from && !from.dragged && pointers.current.has(event.pointerId);
    onPointerEnd(event);
    if (!tapped) return;
    from.tapped = true;
    const el = (event.target as Element).closest<SVGGElement>("[data-node]");
    // What the click would have done to the focus.
    if (el) el.focus({ preventScroll: true });
    else if (document.activeElement instanceof HTMLElement) document.activeElement.blur();
    pick(el);
  }
  function pick(el: SVGGElement | null) {
    const id = el?.dataset.node ?? null;
    if (id) setActive(id);
    onSelect(id);
  }

  const focusNode = useCallback(
    (id: string) => {
      setActive(id);
      const node = layout.at.get(id);
      if (node) move((v) => bringIn(v, node, box));
      for (const el of Array.from(svgRef.current?.querySelectorAll<SVGGElement>("[data-node]") ?? [])) {
        if (el.dataset.node === id) el.focus({ preventScroll: true });
      }
    },
    [layout, box, move],
  );

  function onKeyDown(event: KeyboardEvent<SVGSVGElement>) {
    if (event.altKey || event.ctrlKey || event.metaKey) return;
    const at = (event.target as Element).closest<SVGGElement>("[data-node]")?.dataset.node ?? tabStop;
    switch (event.key) {
      case "ArrowUp":
      case "ArrowDown":
      case "ArrowLeft":
      case "ArrowRight": {
        event.preventDefault();
        if (event.shiftKey) {
          const dx = event.key === "ArrowLeft" ? PAN_STEP : event.key === "ArrowRight" ? -PAN_STEP : 0;
          const dy = event.key === "ArrowUp" ? PAN_STEP : event.key === "ArrowDown" ? -PAN_STEP : 0;
          move((v) => ({ ...v, x: v.x + dx, y: v.y + dy }));
          return;
        }
        const next = nextNode(layout, view, at, event.key as Arrow);
        if (next) focusNode(next);
        return;
      }
      case "Home":
        event.preventDefault();
        focusNode(graph.root);
        return;
      case "Enter":
      case " ":
        event.preventDefault();
        onSelect(at);
        return;
      case "Escape":
        if (selected) {
          event.preventDefault();
          onSelect(null);
        }
        return;
      case "+":
      case "=":
        event.preventDefault();
        zoom(ZOOM_STEP);
        return;
      case "-":
        event.preventDefault();
        zoom(1 / ZOOM_STEP);
        return;
      case "0":
        event.preventDefault();
        fit();
        return;
    }
  }

  return (
    <div className="graph-canvas" ref={boxRef} data-narrow={narrow ? "true" : undefined}>
      <svg
        ref={svgRef}
        className="graph-svg"
        role="group"
        aria-label={`Graph of ${graph.nodes.get(graph.root)?.name ?? "the company"}`}
        aria-describedby="graph-help"
        data-panning={panning ? "true" : undefined}
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={onPointerUp}
        onPointerCancel={(event) => {
          if (press.current) press.current.dragged = true;
          onPointerEnd(event);
        }}
        onTouchEnd={(event) => {
          // The tap has picked already. Its click would land on whatever has opened under the finger.
          if (press.current?.tapped && event.cancelable) event.preventDefault();
        }}
        onPointerLeave={(event) => {
          // A press let go of outside, before it became a pan, never says so here.
          if (!event.currentTarget.hasPointerCapture?.(event.pointerId)) onPointerEnd(event);
        }}
        onKeyDown={onKeyDown}
        onClick={(event) => {
          // The click that ends a pan or a tap. One from assistive technology has no detail and always picks.
          if (event.detail > 0 && (press.current?.dragged || press.current?.tapped)) return;
          pick((event.target as Element).closest<SVGGElement>("[data-node]"));
        }}
        onFocus={(event) => {
          const id = (event.target as Element).closest<SVGGElement>("[data-node]")?.dataset.node;
          if (id && id !== active) setActive(id);
        }}
      >
        <g transform={`translate(${viewport.x} ${viewport.y}) scale(${viewport.k})`} data-testid="graph-scene">
          <Scene graph={graph} view={view} layout={layout} narrow={narrow} selected={selected} tabStop={tabStop} />
        </g>
      </svg>
      <p id="graph-help" className="sr-only">
        Arrow keys move between items. Enter shows an item's details. Shift and an arrow key pans. Plus and minus zoom,
        zero fits everything, Escape clears the choice.
      </p>
      <div className="graph-zoom" role="group" aria-label="Zoom">
        <MapButton label="Zoom out" onPress={() => zoom(1 / ZOOM_STEP)}>
          <Minus className="icon" aria-hidden="true" />
        </MapButton>
        <span className="graph-zoom-now">
          <span className="sr-only">Zoom </span>
          {Math.round(viewport.k * 100)}%
        </span>
        <MapButton label="Zoom in" onPress={() => zoom(ZOOM_STEP)}>
          <Plus className="icon" aria-hidden="true" />
        </MapButton>
        <MapButton label="Fit everything" onPress={fit}>
          <Maximize className="icon" aria-hidden="true" />
        </MapButton>
        <MapButton label="Reset the graph" onPress={onReset}>
          <RotateCcw className="icon" aria-hidden="true" />
        </MapButton>
      </div>
    </div>
  );
}
