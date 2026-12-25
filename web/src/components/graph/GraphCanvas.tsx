import { memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { KeyboardEvent, PointerEvent as ReactPointerEvent, ReactNode } from "react";
import { Maximize, Minus, Plus, RotateCcw } from "lucide-react";
import { nodeKindWords, type CompanyGraph, type GraphNode, type GraphView } from "../../lib/companyGraph";
import {
  NARROW_BELOW,
  ZOOM_STEP,
  bringIn,
  fitWhole,
  hitRadius,
  layoutGraph,
  nextNode,
  routeLinks,
  startView,
  wrapLabel,
  zoomAt,
  type Arrow,
  type Box,
  type GraphLayout,
  type Placed,
  type PlacedLink,
  type Viewport,
} from "../../lib/companyGraphLayout";
import { agentInitial } from "../AgentFace";
import { LinkArrow } from "./GraphMarks";

const PAN_STEP = 60;
/** A press that moves less than this is a tap/click, not a pan or node drag. */
const TAP_SLOP = 5;

export function nodeTitle(node: GraphNode): string {
  return node.number === null ? node.name : `#${node.number} ${node.name}`;
}

/** Accessible second-line description of a node (used for screen readers and hover tooltips). */
function nodeSummary(graph: CompanyGraph, view: GraphView, node: GraphNode): string {
  if (node.kind !== "task") return node.status;
  if (node.assignment === "none") return node.open ? `Unassigned · ${node.status}` : node.status;
  if (node.assignment === "missing" || node.assignment === "unknown") return `Assignee not available · ${node.status}`;
  if (view.above.has(node.id)) return node.status;
  const to = graph.linksOf.get(node.id)?.find((l) => l.kind === "assigned")?.to;
  const name = to ? graph.nodes.get(to)?.name : undefined;
  return name ? `${name} · ${node.status}` : node.status;
}

type NodeVisualState = "spot" | "near" | "far" | "rest";

const NodeDot = memo(function NodeDot({
  node,
  placed,
  hit,
  summary,
  folded,
  selected,
  state,
  showLabel,
  tabStop,
  onHover,
}: {
  node: GraphNode;
  placed: Placed;
  hit: number;
  summary: string;
  folded: number;
  selected: boolean;
  state: NodeVisualState;
  showLabel: boolean;
  tabStop: boolean;
  onHover: (id: string | null) => void;
}) {
  const title = nodeTitle(node);
  const badge = folded > 0 ? ` +${folded}` : "";
  const lines = useMemo(() => wrapLabel(`${title}${badge}`, 18, 3), [title, badge]);
  const said = [
    `${nodeKindWords(node)} ${title}`,
    node.role && !summary.endsWith(node.role) ? node.role : "",
    summary,
    folded > 0 ? `${folded} folded below it` : "",
  ]
    .filter(Boolean)
    .map((part) => part.replace(/\.$/, ""))
    .join(". ");

  const r = placed.r;
  const labelX = r + 7;
  const lineHeight = 14;
  const firstDy = -((lines.length - 1) * lineHeight) / 2 + 4;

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
      data-folder={node.memoryFolder ?? undefined}
      data-tone={node.tone !== "plain" ? node.tone : undefined}
      data-state={state}
      onPointerEnter={(e) => {
        // Touch-only browsers can send a synthetic mouse enter when the map moves under a tap.
        if (e.pointerType !== "touch" && !window.matchMedia?.("(any-hover: none)").matches) onHover(node.id);
      }}
      onPointerLeave={(e) => {
        if (e.pointerType !== "touch") onHover(null);
      }}
    >
      <title>{summary ? `${title} — ${summary}` : title}</title>
      {/* Generous invisible hit ring so small dots are effortless to hover, click or drag. */}
      <circle className="graph-hit" r={hit} />

      {/* Outer halo for active spotlight, working/needs-you status, teams, or company root. */}
      {state === "spot" ? <circle className="graph-spot-ring" r={r + 5} /> : null}
      {node.kind === "agent" && node.tone !== "plain" ? (
        <circle className="graph-status-ring" data-tone={node.tone} r={r + 3.5} />
      ) : null}
      {node.kind === "team" ? <circle className="graph-team-ring" r={r + 3.5} /> : null}
      {node.kind === "company" ? <circle className="graph-root-ring" r={r + 4} /> : null}

      {/* Core constellation circle */}
      <circle className="graph-circle" r={r} />

      {/* Subtle center cues so kinds read at a glance without turning circles into boxes. */}
      {node.kind === "agent" && r >= 8 ? (
        <text className="graph-node-glyph" y={3.5} textAnchor="middle" aria-hidden="true">
          {agentInitial(node.name)}
        </text>
      ) : null}
      {node.kind === "company" ? (
        <g className="graph-peaks" transform="scale(0.68) translate(-11 -12)" aria-hidden="true">
          <path d="M1 18 7.5 6.5l3.5 6L14.5 5 21 18" />
        </g>
      ) : null}
      {node.kind === "project" ? (
        <rect
          className="graph-inner-mark"
          x={-2.5}
          y={-2.5}
          width={5}
          height={5}
          transform="rotate(45)"
          aria-hidden="true"
        />
      ) : null}
      {node.kind === "memory" && node.memoryFolder === "people" ? (
        <circle className="graph-inner-mark" r={Math.max(2, r * 0.28)} aria-hidden="true" />
      ) : null}

      {/* Multi-line label tucked cleanly to the right of the circle, Obsidian style. */}
      {showLabel ? (
        <text className="graph-node-label" x={labelX} y={firstDy}>
          {lines.map((line, i) => (
            <tspan key={i} x={labelX} dy={i === 0 ? 0 : lineHeight}>
              {line}
            </tspan>
          ))}
        </text>
      ) : null}
    </g>
  );
});

const Scene = memo(function Scene({
  graph,
  view,
  nodes,
  links,
  selected,
  spotlight,
  zoom,
  narrow,
  tabStop,
  onHover,
}: {
  graph: CompanyGraph;
  view: GraphView;
  nodes: readonly Placed[];
  links: readonly PlacedLink[];
  selected: string | null;
  spotlight: string | null;
  zoom: number;
  narrow: boolean;
  tabStop: string;
  onHover: (id: string | null) => void;
}) {
  const near = useMemo(() => {
    const ids = new Set<string>();
    if (spotlight) {
      for (const { link } of links) {
        if (link.from === spotlight) ids.add(link.to);
        else if (link.to === spotlight) ids.add(link.from);
      }
    }
    return ids;
  }, [links, spotlight]);

  const touches = (l: PlacedLink) => l.link.from === spotlight || l.link.to === spotlight;

  // Partition links & nodes so spotlighted edges and nodes always render crisp on top.
  const { farLinks, nearLinks } = useMemo(() => {
    if (!spotlight) return { farLinks: links, nearLinks: [] as PlacedLink[] };
    const far: PlacedLink[] = [];
    const active: PlacedLink[] = [];
    for (const l of links) {
      if (touches(l)) active.push(l);
      else far.push(l);
    }
    return { farLinks: far, nearLinks: active };
  }, [links, spotlight]);

  const orderedNodes = useMemo(() => {
    if (!spotlight) return nodes;
    const rank = (id: string) => (id === spotlight ? 2 : near.has(id) ? 1 : 0);
    return [...nodes].sort((a, b) => rank(a.id) - rank(b.id));
  }, [nodes, spotlight, near]);

  // At very wide zoom-out on huge graphs, keep hub + spotlight labels crisp and hide tiny distant leaf labels.
  const dense = nodes.length > 60;
  const shouldShowLabel = (placed: Placed, node: GraphNode, state: NodeVisualState): boolean => {
    if (state === "spot" || state === "near") return true;
    if (!dense || zoom >= 0.55) return true;
    if (node.kind === "company" || node.kind === "team") return true;
    return placed.degree >= 3 || zoom >= 0.4;
  };

  return (
    <>
      <g className="graph-links-far" aria-hidden="true">
        {farLinks.map((placed) => (
          <g
            key={placed.link.id}
            className="graph-link"
            data-kind={placed.link.kind}
            data-link={placed.link.id}
            data-state={spotlight ? "far" : "rest"}
          >
            <path className="graph-line" d={placed.d} />
          </g>
        ))}
      </g>

      <g className="graph-links-near" aria-hidden="true">
        {nearLinks.map((placed) => (
          <g
            key={placed.link.id}
            className="graph-link"
            data-kind={placed.link.kind}
            data-link={placed.link.id}
            data-state="near"
          >
            <path className="graph-line" d={placed.d} />
            <LinkArrow {...placed.end} />
          </g>
        ))}
      </g>

      <g className="graph-nodes">
        {orderedNodes.map((placed) => {
          const node = graph.nodes.get(placed.id)!;
          const state: NodeVisualState = !spotlight
            ? "rest"
            : placed.id === spotlight
              ? "spot"
              : near.has(placed.id)
                ? "near"
                : "far";
          return (
            <NodeDot
              key={placed.id}
              node={node}
              placed={placed}
              hit={hitRadius(placed, zoom, narrow)}
              summary={nodeSummary(graph, view, node)}
              folded={view.foldedCount.get(placed.id) ?? 0}
              selected={placed.id === selected}
              state={state}
              showLabel={shouldShowLabel(placed, node, state)}
              tabStop={placed.id === tabStop}
              onHover={onHover}
            />
          );
        })}
      </g>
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
  /** Back to how the graph opened: the filters, the picked node, dragged nodes and the place. */
  onReset: () => void;
  /** Goes up when the owner changes what is shown, so the drawing is placed again. */
  placeKey: number;
}

export function GraphCanvas({ graph, view, selected, onSelect, onReset, placeKey }: GraphCanvasProps) {
  const boxRef = useRef<HTMLDivElement | null>(null);
  const svgRef = useRef<SVGSVGElement | null>(null);
  const [box, setBox] = useState<Box>({ width: 960, height: 600 });
  const narrow = box.width < NARROW_BELOW;
  const baseLayout = useMemo(() => layoutGraph(graph, view, narrow), [graph, view, narrow]);

  // Manual node positions from dragging; reset whenever the owner changes filters or clicks Reset.
  const [draggedPos, setDraggedPos] = useState<ReadonlyMap<string, { x: number; y: number }>>(() => new Map());
  useEffect(() => {
    setDraggedPos(new Map());
  }, [placeKey]);

  const layout = useMemo<GraphLayout>(() => {
    if (draggedPos.size === 0) return baseLayout;
    const at = new Map<string, Placed>();
    const nodes = baseLayout.nodes.map((p) => {
      const moved = draggedPos.get(p.id);
      const next = moved ? { ...p, x: moved.x, y: moved.y } : p;
      at.set(next.id, next);
      return next;
    });
    const links = routeLinks(view.links, at);
    return { ...baseLayout, nodes, at, links };
  }, [baseLayout, draggedPos, view.links]);

  const [viewport, setViewport] = useState<Viewport>(() => startView(baseLayout, box, graph.root, narrow));
  const [active, setActive] = useState(graph.root);
  const [hovered, setHovered] = useState<string | null>(null);
  const tabStop = layout.at.has(active) ? active : (layout.nodes[0]?.id ?? graph.root);

  // Clear hover if that node disappears from the live view.
  const liveHover = hovered && layout.at.has(hovered) ? hovered : null;
  const spotlight = liveHover ?? (selected && layout.at.has(selected) ? selected : null);

  useEffect(() => {
    if (selected) setActive(selected);
  }, [selected]);

  // ---- Measure box ----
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

  // Only the picked label needs measuring. Its SVG box is local to the dot, independent of zoom.
  const selectedLabel = () =>
    svgRef.current?.querySelector<SVGTextElement>('[data-node][aria-pressed="true"] .graph-node-label')?.getBBox?.();

  // Lists arrive separately. Keep fitting the opening view until the owner takes control.
  const last = useRef<{ layout: GraphLayout; placeKey: number; box: Box; selected: string | null } | null>(null);
  const moved = useRef(false);
  useLayoutEffect(() => {
    const before = last.current;
    last.current = { layout: baseLayout, placeKey, box, selected };
    const untouched = !moved.current && !selected;
    if (!before || before.placeKey !== placeKey || (untouched && (before.box !== box || before.layout !== baseLayout))) {
      moved.current = false;
      const start = startView(baseLayout, box, graph.root, narrow);
      const node = selected ? baseLayout.at.get(selected) : undefined;
      setViewport(node ? bringIn(start, node, box, selectedLabel()) : start);
      return;
    }
    const reveal = selected && (before.selected !== selected || before.box !== box) ? layout.at.get(selected) : undefined;
    const label = reveal ? selectedLabel() : undefined;
    setViewport((prev) => {
      let next = prev;
      if (before.layout !== baseLayout) {
        const anchor = [selected, active, graph.root].find(
          (id) => id && before.layout.at.has(id) && baseLayout.at.has(id),
        );
        if (anchor) {
          const was = before.layout.at.get(anchor)!;
          const is = baseLayout.at.get(anchor)!;
          if (was.x !== is.x || was.y !== is.y) {
            next = { ...prev, x: prev.x + (was.x - is.x) * prev.k, y: prev.y + (was.y - is.y) * prev.k };
          }
        }
      }
      return reveal ? bringIn(next, reveal, box, label) : next;
    });
  }, [baseLayout, layout, placeKey, narrow, box, selected, active, graph.root]);

  const move = useCallback((change: (view: Viewport) => Viewport) => {
    moved.current = true;
    setViewport(change);
  }, []);
  const zoom = useCallback(
    (factor: number) => {
      const label = selected ? selectedLabel() : undefined;
      move((v) => {
        const next = zoomAt(v, factor, { x: box.width / 2, y: box.height / 2 });
        const node = selected ? layout.at.get(selected) : undefined;
        return node ? bringIn(next, node, box, label) : next;
      });
    },
    [move, box, layout, selected],
  );
  const fit = useCallback(() => move(() => fitWhole(layout, box)), [move, layout, box]);

  // ---- Wheel: zoom directly with Ctrl/pinch or scroll-zoom, pan with two-finger trackpad scroll ----
  useEffect(() => {
    const svg = svgRef.current;
    if (!svg) return;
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

  // ---- Pointers: drag empty space to pan, drag a node to reposition it, pinch to zoom, still press to pick ----
  const pointers = useRef(new Map<number, { x: number; y: number }>());
  const press = useRef<{
    x: number;
    y: number;
    dragged: boolean;
    tapped: boolean;
    nodeId: string | null;
    nodeStartX: number;
    nodeStartY: number;
  } | null>(null);
  const [panning, setPanning] = useState(false);
  const [draggingNode, setDraggingNode] = useState(false);

  function onPointerDown(event: ReactPointerEvent<SVGSVGElement>) {
    if (event.pointerType === "mouse" && event.button !== 0) return;
    const at = { x: event.clientX, y: event.clientY };
    if (pointers.current.size === 0) {
      const nodeEl = (event.target as Element).closest<SVGGElement>("[data-node]");
      // Drag nodes with mouse/pen (touch single-finger always pans so scrolling/panning on phones never snags).
      const dragId = event.pointerType !== "touch" ? (nodeEl?.dataset.node ?? null) : null;
      const placed = dragId ? layout.at.get(dragId) : undefined;
      press.current = {
        ...at,
        dragged: false,
        tapped: false,
        nodeId: placed ? dragId : null,
        nodeStartX: placed?.x ?? 0,
        nodeStartY: placed?.y ?? 0,
      };
    } else if (press.current) {
      press.current.dragged = true;
      press.current.nodeId = null;
      setDraggingNode(false);
    }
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
      if (from.nodeId) setDraggingNode(true);
      else setPanning(true);
    }
    if (!event.currentTarget.hasPointerCapture?.(event.pointerId)) {
      event.currentTarget.setPointerCapture?.(event.pointerId);
    }
    const other = [...pointers.current].find(([id]) => id !== event.pointerId)?.[1];
    pointers.current.set(event.pointerId, now);

    if (!other && from.nodeId) {
      moved.current = true;
      const nx = Math.round((from.nodeStartX + (now.x - from.x) / viewport.k) * 10) / 10;
      const ny = Math.round((from.nodeStartY + (now.y - from.y) / viewport.k) * 10) / 10;
      const id = from.nodeId;
      setDraggedPos((prev) => {
        const next = new Map(prev);
        next.set(id, { x: nx, y: ny });
        return next;
      });
      return;
    }

    if (!other) {
      move((v) => ({ ...v, x: v.x + now.x - before.x, y: v.y + now.y - before.y }));
      return;
    }
    const rect = event.currentTarget.getBoundingClientRect();
    const middle = (p: { x: number; y: number }) => ({
      x: (p.x + other.x) / 2 - rect.left,
      y: (p.y + other.y) / 2 - rect.top,
    });
    const apart = (p: { x: number; y: number }) => Math.max(1, Math.hypot(p.x - other.x, p.y - other.y));
    const a = middle(before);
    const b = middle(now);
    move((v) => zoomAt({ ...v, x: v.x + b.x - a.x, y: v.y + b.y - a.y }, apart(now) / apart(before), b));
  }

  function onPointerEnd(event: ReactPointerEvent<SVGSVGElement>) {
    pointers.current.delete(event.pointerId);
    if (pointers.current.size === 0) {
      setPanning(false);
      setDraggingNode(false);
    }
  }

  function onPointerUp(event: ReactPointerEvent<SVGSVGElement>) {
    const from = press.current;
    const tapped = from && !from.dragged && pointers.current.has(event.pointerId);
    onPointerEnd(event);
    if (!tapped) return;
    // The enlarged tap areas can overlap when zoomed out. A visible dot or name wins.
    let target = event.target as Element;
    if (event.pointerType === "touch" && target.matches(".graph-hit")) {
      const under = document.elementsFromPoint(event.clientX, event.clientY);
      target = under.find((part) => part.matches(".graph-circle, .graph-node-label, .graph-node-label tspan")) ?? target;
    }
    const el = target.closest<SVGGElement>("[data-node]");
    // Raising the hovered node changes SVG paint order between down and up. Chromium can
    // then omit the mouse click, even though both events landed on the same node.
    if (event.pointerType !== "touch" && (!el || from.nodeId !== el.dataset.node)) return;
    from.tapped = true;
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
      for (const el of Array.from(svgRef.current?.querySelectorAll<SVGGElement>("[data-node]") ?? [])) {
        if (el.dataset.node !== id) continue;
        const label = el.querySelector<SVGTextElement>(".graph-node-label")?.getBBox?.();
        if (node) move((v) => bringIn(v, node, box, label));
        el.focus({ preventScroll: true });
        break;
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
        if (layout.at.has(graph.root)) focusNode(graph.root);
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
        data-panning={panning || draggingNode ? "true" : undefined}
        data-spotlight={spotlight ? "true" : undefined}
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={onPointerUp}
        onPointerCancel={(event) => {
          if (press.current) press.current.dragged = true;
          onPointerEnd(event);
        }}
        onTouchEnd={(event) => {
          if (press.current?.tapped && event.cancelable) event.preventDefault();
        }}
        onPointerLeave={(event) => {
          setHovered(null);
          if (!event.currentTarget.hasPointerCapture?.(event.pointerId)) onPointerEnd(event);
        }}
        onKeyDown={onKeyDown}
        onClick={(event) => {
          if (event.detail > 0 && (press.current?.dragged || press.current?.tapped)) return;
          pick((event.target as Element).closest<SVGGElement>("[data-node]"));
        }}
        onFocus={(event) => {
          const id = (event.target as Element).closest<SVGGElement>("[data-node]")?.dataset.node;
          if (id && id !== active) setActive(id);
        }}
      >
        <g transform={`translate(${viewport.x} ${viewport.y}) scale(${viewport.k})`} data-testid="graph-scene">
          <Scene
            graph={graph}
            view={view}
            nodes={layout.nodes}
            links={layout.links}
            selected={selected}
            spotlight={spotlight}
            zoom={viewport.k}
            narrow={narrow}
            tabStop={tabStop}
            onHover={setHovered}
          />
        </g>
      </svg>
      <p id="graph-help" className="sr-only">
        Hover or pick an item to highlight its links. Drag any item to reposition it, or drag empty space to pan.
        Arrow keys move between items. Enter shows details. Shift and an arrow key pans. Plus and minus zoom,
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
