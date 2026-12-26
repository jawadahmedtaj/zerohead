import { useRef, useState, type KeyboardEvent, type PointerEvent } from "react";

const WIDTH = "zerohead.bot_panel_width";
const MIN = 264;
const MAX = 720;
/** What the chat keeps. The same number is in chats.css. */
const CHAT = 380;
const STEP = 24;

/** How wide the panel is on this device, or null for its own width. */
export function usePanelWidth(): [number | null, (width: number | null) => void] {
  const [width, setWidth] = useState<number | null>(() => {
    try {
      const kept = Number(localStorage.getItem(WIDTH));
      return kept >= MIN && kept <= MAX ? kept : null;
    } catch {
      return null;
    }
  });
  return [
    width,
    (next) => {
      setWidth(next);
      try {
        if (next === null) localStorage.removeItem(WIDTH);
        else localStorage.setItem(WIDTH, String(next));
      } catch {
        // The width then lasts as long as the page.
      }
    },
  ];
}

/** The edge between the chat and what stands beside it. Drag it, or use the arrow keys. */
export function PanelEdge({ width, onWidth }: { width: number | null; onWidth: (width: number | null) => void }) {
  const edge = useRef<HTMLDivElement>(null);
  /** Where in the edge he took it, and the width it has now. */
  const drag = useRef<{ from: number; off: number; width: number | null } | null>(null);

  const main = () => edge.current!.parentElement!;
  const most = () => Math.max(MIN, Math.min(MAX, main().clientWidth - CHAT));
  const fit = (to: number) => Math.round(Math.min(most(), Math.max(MIN, to)));
  const now = () => (edge.current!.nextElementSibling as HTMLElement | null)?.offsetWidth ?? MIN;

  /** Straight to the page: drawing the whole chat for each step would make it stick. */
  function show(to: number | null) {
    if (to === null) {
      main().style.removeProperty("--panel-width");
      delete main().dataset.sized;
    } else {
      main().style.setProperty("--panel-width", `${to}px`);
      main().dataset.sized = "";
    }
  }
  function start(event: PointerEvent<HTMLDivElement>) {
    if (event.button !== 0) return;
    event.preventDefault();
    edge.current!.focus({ preventScroll: true });
    edge.current!.setPointerCapture(event.pointerId);
    drag.current = { from: event.clientX, off: main().getBoundingClientRect().right - now() - event.clientX, width: null };
  }
  function move(event: PointerEvent<HTMLDivElement>) {
    if (!drag.current) return;
    drag.current.width = fit(main().getBoundingClientRect().right - drag.current.off - event.clientX);
    show(drag.current.width);
  }
  function end(event: PointerEvent<HTMLDivElement>) {
    // He can let go further on than the last move that was told. A press alone changes nothing.
    if (event.clientX !== drag.current?.from) move(event);
    const to = drag.current?.width ?? null;
    drag.current = null;
    if (to !== null) onWidth(to);
  }
  /** Taken away from him, so it goes back to what it was. */
  function cancel() {
    if (!drag.current) return;
    drag.current = null;
    show(width);
  }
  function key(event: KeyboardEvent) {
    const to = { ArrowLeft: now() + STEP, ArrowRight: now() - STEP, Home: MAX, End: MIN }[event.key];
    if (to === undefined || event.altKey || event.ctrlKey || event.metaKey) return;
    event.preventDefault();
    onWidth(fit(to));
  }
  return (
    <div
      ref={edge}
      className="panel-edge"
      role="separator"
      aria-orientation="vertical"
      aria-label="Width of the panel"
      aria-valuemin={MIN}
      aria-valuemax={MAX}
      aria-valuenow={width ?? MIN}
      aria-valuetext={`${width ?? MIN} pixels`}
      tabIndex={0}
      title="Drag to change the width. Double-click to reset it."
      onPointerDown={start}
      onPointerMove={move}
      onPointerUp={end}
      onPointerCancel={cancel}
      onDoubleClick={() => onWidth(null)}
      onKeyDown={key}
    />
  );
}
