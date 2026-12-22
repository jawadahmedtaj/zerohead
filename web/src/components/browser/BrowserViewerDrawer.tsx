import {
  ArrowLeft,
  ArrowRight,
  ChevronDown,
  ChevronUp,
  Globe,
  Hand,
  RotateCw,
  Send,
  Square,
} from "lucide-react";
import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type FormEvent,
  type KeyboardEvent,
  type PointerEvent,
  type WheelEvent,
} from "react";
import {
  useBrowserHandback,
  useBrowserInput,
  useBrowserSessions,
  useBrowserStop,
  useBrowserTakeover,
} from "../../api/hooks";
import { useApi } from "../../api/provider";
import { hasManagedBrowser } from "../../api/serverInfo";
import type {
  Agent,
  BrowserInputEvent,
  BrowserMouseButton,
  BrowserSessionSummary,
  BrowserStreamProfile,
  CompanyId,
  TaskId,
} from "../../api/types";
import { formatErrorMessage } from "../../lib/errors";

const MODIFIER_ALT = 1;
const MODIFIER_CTRL = 2;
const MODIFIER_META = 4;
const MODIFIER_SHIFT = 8;

const DEFAULT_VIEWPORT_WIDTH = 1280;
const DEFAULT_VIEWPORT_HEIGHT = 720;

export interface BrowserViewerDrawerProps {
  companyId: CompanyId;
  /** Current task ID when mounted on a Task page. */
  taskId?: TaskId | null;
  /** Default agent name to attribute active browsing when takeover_agent_id is unset. */
  agentName?: string | null;
  /** Known agents for resolving `takeover_agent_id`. */
  agents?: readonly Agent[];
  /** Auto-expand the drawer (e.g. deep-linked from an Inbox takeover notification). */
  defaultOpen?: boolean;
}

function eventModifiers(e: {
  altKey: boolean;
  ctrlKey: boolean;
  metaKey: boolean;
  shiftKey: boolean;
}): number {
  let m = 0;
  if (e.altKey) m |= MODIFIER_ALT;
  if (e.ctrlKey) m |= MODIFIER_CTRL;
  if (e.metaKey) m |= MODIFIER_META;
  if (e.shiftKey) m |= MODIFIER_SHIFT;
  return m;
}

function mouseButtonOf(button: number): BrowserMouseButton {
  if (button === 1) return "middle";
  if (button === 2) return "right";
  return "left";
}

/**
 * Decodes base64 frame bytes into a Blob without ever constructing a `data:` URI,
 * preserving the strict `img-src 'self' blob:` Content-Security-Policy.
 */
export function decodeBase64ToBlob(base64: string, mimeType: string): Blob {
  const binary = atob(base64);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i += 1) {
    bytes[i] = binary.charCodeAt(i);
  }
  return new Blob([bytes], { type: mimeType || "image/jpeg" });
}

function formatHostPath(url: string | undefined): string {
  if (!url) return "about:blank";
  return url;
}

/**
 * Collapsible Live Browser Viewer & Human Takeover drawer for Task and Run pages (`plan/49`).
 * Renders nothing unless the server supports API level 62 and the company has an active browser
 * session or a pending/active human takeover.
 */
export function BrowserViewerDrawer({
  companyId,
  taskId = null,
  agentName = null,
  agents = [],
  defaultOpen = false,
}: BrowserViewerDrawerProps) {
  const { client, connection, hosted, isRemote } = useApi();
  const supported = hasManagedBrowser(connection.server);
  const sessionsQuery = useBrowserSessions(companyId, supported);
  const takeover = useBrowserTakeover();
  const handback = useBrowserHandback();
  const stopBrowser = useBrowserStop();
  const sendInput = useBrowserInput();

  const session: BrowserSessionSummary | null = useMemo(() => {
    const list = sessionsQuery.data ?? [];
    return (
      list.find(
        (s) =>
          s.company_id === companyId &&
          (s.active || s.takeover_state !== "none"),
      ) ?? null
    );
  }, [sessionsQuery.data, companyId]);

  const takeoverRequested = session?.takeover_state === "requested";
  const takeoverActive = session?.takeover_state === "active";
  const takeoverMatchesTask =
    !taskId || !session?.takeover_task_id || session.takeover_task_id === taskId;

  const [open, setOpen] = useState(defaultOpen);
  const [urlDraft, setUrlDraft] = useState("");
  const [editingUrl, setEditingUrl] = useState(false);
  const [typeDraft, setTypeDraft] = useState("");
  const [handbackNote, setHandbackNote] = useState("");
  const [confirmStop, setConfirmStop] = useState(false);
  const [actionError, setActionError] = useState<string | null>(null);
  const [streamMeta, setStreamMeta] = useState<{
    profile: BrowserStreamProfile;
    targetFps: number;
    quality: number;
  } | null>(null);
  const [frameInfo, setFrameInfo] = useState<{
    width: number;
    height: number;
    seq: number;
  } | null>(null);
  const [watching, setWatching] = useState(false);

  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const frameSizeRef = useRef({
    width: DEFAULT_VIEWPORT_WIDTH,
    height: DEFAULT_VIEWPORT_HEIGHT,
  });
  const latestSeqRef = useRef(0);
  const lastMoveAtRef = useRef(0);
  const lastWheelAtRef = useRef(0);

  // Auto-open when deep-linked or when takeover is requested/active for this task.
  useEffect(() => {
    if (defaultOpen) {
      setOpen(true);
    }
  }, [defaultOpen]);

  useEffect(() => {
    if ((takeoverRequested && takeoverMatchesTask) || takeoverActive) {
      setOpen(true);
    }
  }, [takeoverRequested, takeoverActive, takeoverMatchesTask]);

  // Keep URL bar in sync with active session URL unless the owner is typing in it.
  useEffect(() => {
    if (!editingUrl) {
      setUrlDraft(session?.url ?? "");
    }
  }, [session?.url, editingUrl]);

  // Reset frame state when switching companies or when the session becomes inactive.
  useEffect(() => {
    if (!session?.active) {
      latestSeqRef.current = 0;
      setFrameInfo(null);
    }
  }, [companyId, session?.active]);

  useEffect(() => {
    latestSeqRef.current = 0;
    setFrameInfo(null);
  }, [companyId]);

  // Subscribe to screencast frames only while the drawer is expanded and the session is active.
  useEffect(() => {
    if (!supported || !open || !session?.active) {
      setWatching(false);
      return;
    }

    let cancelled = false;
    latestSeqRef.current = 0;
    setActionError(null);

    const drawFrame = async (
      base64: string,
      mimeType: string,
      width: number,
      height: number,
      seq: number,
    ) => {
      if (cancelled || seq < latestSeqRef.current) return;
      latestSeqRef.current = seq;
      const w = width > 0 ? width : DEFAULT_VIEWPORT_WIDTH;
      const h = height > 0 ? height : DEFAULT_VIEWPORT_HEIGHT;
      frameSizeRef.current = { width: w, height: h };
      setFrameInfo({ width: w, height: h, seq });

      const canvas = canvasRef.current;
      if (!canvas) return;
      if (canvas.width !== w) canvas.width = w;
      if (canvas.height !== h) canvas.height = h;
      const ctx = canvas.getContext("2d");
      if (!ctx) return;

      try {
        const blob = decodeBase64ToBlob(base64, mimeType);
        if (typeof createImageBitmap === "function") {
          const bitmap = await createImageBitmap(blob);
          try {
            if (!cancelled && seq >= latestSeqRef.current) {
              ctx.drawImage(bitmap, 0, 0, w, h);
            }
          } finally {
            bitmap.close?.();
          }
          return;
        }
        if (typeof URL !== "undefined" && typeof URL.createObjectURL === "function") {
          const objectUrl = URL.createObjectURL(blob);
          await new Promise<void>((resolve) => {
            const img = new Image();
            img.onload = () => {
              if (!cancelled && seq >= latestSeqRef.current) {
                ctx.drawImage(img, 0, 0, w, h);
              }
              URL.revokeObjectURL(objectUrl);
              resolve();
            };
            img.onerror = () => {
              URL.revokeObjectURL(objectUrl);
              resolve();
            };
            img.src = objectUrl;
          });
        }
      } catch {
        // Ignore malformed or cancelled frame decodes; the next frame recovers automatically.
      }
    };

    const offInstall = client.onInstallEvent((frame) => {
      if (frame.event !== "browser.frame") return;
      if (frame.data.company_id !== companyId) return;
      void drawFrame(
        frame.data.data_base64,
        frame.data.mime_type,
        frame.data.width,
        frame.data.height,
        frame.data.seq,
      );
    });

    void client
      .rpc("browser.watch", { company_id: companyId })
      .then((res) => {
        if (cancelled) return;
        setWatching(true);
        setStreamMeta({
          profile: res.profile,
          targetFps: res.target_fps,
          quality: res.quality,
        });
      })
      .catch((err) => {
        if (cancelled) return;
        setWatching(false);
        setActionError(formatErrorMessage(err, "Could not start live browser stream."));
      });

    return () => {
      cancelled = true;
      offInstall();
      setWatching(false);
      void client.rpc("browser.unwatch", { company_id: companyId }).catch(() => {
        // Ignore unwatch errors during disconnect or session shutdown.
      });
    };
  }, [supported, open, session?.active, companyId, client]);

  const dispatchInput = useCallback(
    (event: BrowserInputEvent) => {
      if (!takeoverActive) return;
      setActionError(null);
      void sendInput
        .mutateAsync({ company_id: companyId, event })
        .then((res) => {
          if (res.url) {
            setUrlDraft(res.url);
            setEditingUrl(false);
          }
        })
        .catch((err) => {
          setActionError(formatErrorMessage(err, "Browser input failed."));
        });
    },
    [companyId, sendInput, takeoverActive],
  );

  const canvasCoords = useCallback((e: { clientX: number; clientY: number }) => {
    const canvas = canvasRef.current;
    const { width, height } = frameSizeRef.current;
    if (!canvas) return { x: 0, y: 0 };
    const rect = canvas.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) return { x: 0, y: 0 };
    const x = Math.max(0, Math.min(width, ((e.clientX - rect.left) / rect.width) * width));
    const y = Math.max(0, Math.min(height, ((e.clientY - rect.top) / rect.height) * height));
    return { x: Math.round(x), y: Math.round(y) };
  }, []);

  if (!supported || !session) return null;

  const controllerName = (() => {
    if (takeoverActive) return "You";
    if (session.takeover_agent_id) {
      return agents.find((a) => a.id === session.takeover_agent_id)?.name ?? agentName ?? "An agent";
    }
    return agentName ?? "An agent";
  })();

  const moveThrottleMs = hosted || isRemote ? 85 : 35;

  function onPointerDown(e: PointerEvent<HTMLCanvasElement>) {
    if (!takeoverActive) return;
    e.preventDefault();
    canvasRef.current?.focus();
    const { x, y } = canvasCoords(e);
    if (e.pointerType === "touch") {
      dispatchInput({ type: "click", x, y, button: "left", click_count: 1 });
      return;
    }
    dispatchInput({
      type: "mouse_down",
      x,
      y,
      button: mouseButtonOf(e.button),
      click_count: e.detail > 0 ? Math.min(3, e.detail) : 1,
      modifiers: eventModifiers(e),
    });
  }

  function onPointerUp(e: PointerEvent<HTMLCanvasElement>) {
    if (!takeoverActive || e.pointerType === "touch") return;
    e.preventDefault();
    const { x, y } = canvasCoords(e);
    dispatchInput({
      type: "mouse_up",
      x,
      y,
      button: mouseButtonOf(e.button),
      click_count: e.detail > 0 ? Math.min(3, e.detail) : 1,
      modifiers: eventModifiers(e),
    });
  }

  function onPointerMove(e: PointerEvent<HTMLCanvasElement>) {
    if (!takeoverActive || e.pointerType === "touch") return;
    const now = Date.now();
    if (now - lastMoveAtRef.current < moveThrottleMs) return;
    lastMoveAtRef.current = now;
    const { x, y } = canvasCoords(e);
    dispatchInput({
      type: "mouse_move",
      x,
      y,
      buttons: e.buttons,
      modifiers: eventModifiers(e),
    });
  }

  function onWheel(e: WheelEvent<HTMLCanvasElement>) {
    if (!takeoverActive) return;
    const now = Date.now();
    if (now - lastWheelAtRef.current < 50) return;
    lastWheelAtRef.current = now;
    const { x, y } = canvasCoords(e);
    dispatchInput({
      type: "wheel",
      x,
      y,
      delta_x: Math.round(e.deltaX),
      delta_y: Math.round(e.deltaY),
      modifiers: eventModifiers(e),
    });
  }

  function onCanvasKeyDown(e: KeyboardEvent<HTMLCanvasElement>) {
    if (!takeoverActive) return;
    if (e.key === "Escape") return;
    e.preventDefault();
    const mods = eventModifiers(e);
    const printable = e.key.length === 1 && !e.ctrlKey && !e.altKey && !e.metaKey ? e.key : undefined;
    dispatchInput({
      type: "key_down",
      key: e.key,
      code: e.code || undefined,
      text: printable,
      modifiers: mods,
    });
  }

  function onCanvasKeyUp(e: KeyboardEvent<HTMLCanvasElement>) {
    if (!takeoverActive) return;
    if (e.key === "Escape") return;
    e.preventDefault();
    dispatchInput({
      type: "key_up",
      key: e.key,
      code: e.code || undefined,
      modifiers: eventModifiers(e),
    });
  }

  function onNavigate(e: FormEvent) {
    e.preventDefault();
    const trimmed = urlDraft.trim();
    if (!trimmed) return;
    const normalized = /^[a-zA-Z][a-zA-Z0-9+.-]*:/.test(trimmed) ? trimmed : `https://${trimmed}`;
    setEditingUrl(false);
    dispatchInput({ type: "navigate", url: normalized });
  }

  function onTypeSubmit(e: FormEvent) {
    e.preventDefault();
    if (!typeDraft) return;
    const text = typeDraft;
    setTypeDraft("");
    dispatchInput({ type: "char", text });
  }

  async function handleTakeover() {
    setActionError(null);
    try {
      await takeover.mutateAsync({ company_id: companyId });
      setOpen(true);
    } catch (err) {
      setActionError(formatErrorMessage(err, "Could not take over the browser."));
    }
  }

  async function handleHandback(e?: FormEvent) {
    e?.preventDefault();
    setActionError(null);
    const note = handbackNote.trim();
    try {
      await handback.mutateAsync({
        company_id: companyId,
        ...(note ? { note } : {}),
      });
      setHandbackNote("");
    } catch (err) {
      setActionError(formatErrorMessage(err, "Could not hand back browser control."));
    }
  }

  async function handleStop() {
    setActionError(null);
    try {
      await stopBrowser.mutateAsync({ company_id: companyId });
      setConfirmStop(false);
      setOpen(false);
    } catch (err) {
      setActionError(formatErrorMessage(err, "Could not stop the browser."));
    }
  }

  const statusTone = takeoverRequested ? "you" : session.active ? "alive" : undefined;
  const statusText = takeoverRequested
    ? "Takeover requested"
    : takeoverActive
      ? "You have control"
      : "Managed browser active";

  return (
    <section
      id="browser-viewer"
      className="browser-drawer"
      data-testid="browser-viewer-drawer"
      data-takeover={session.takeover_state}
      aria-label="Live managed browser"
    >
      <div className="browser-drawer-head">
        <button
          type="button"
          className="browser-drawer-toggle"
          aria-expanded={open}
          aria-controls="browser-drawer-body"
          onClick={() => setOpen((prev) => !prev)}
        >
          <span className="browser-drawer-title">
            <span className="dot" data-tone={statusTone} aria-hidden="true" />
            <Globe size={16} strokeWidth={1.75} aria-hidden="true" />
            <span className={takeoverRequested ? "you-text" : undefined}>{statusText}</span>
            <span className="browser-drawer-meta">
              · {controllerName}
              {session.tabs.length > 0
                ? ` · ${session.tabs.length} ${session.tabs.length === 1 ? "tab" : "tabs"}`
                : ""}
            </span>
          </span>
          <span className="browser-drawer-url">{formatHostPath(session.url)}</span>
          {open ? (
            <ChevronUp className="fold-icon" aria-hidden="true" />
          ) : (
            <ChevronDown className="fold-icon" aria-hidden="true" />
          )}
        </button>

        <div className="browser-drawer-head-acts">
          {!takeoverActive ? (
            <button
              type="button"
              className={takeoverRequested ? "btn btn-main" : "btn"}
              disabled={takeover.isPending}
              onClick={() => void handleTakeover()}
            >
              <Hand size={15} strokeWidth={1.75} aria-hidden="true" />
              {takeover.isPending ? "Taking over…" : "Take over"}
            </button>
          ) : (
            <button
              type="button"
              className="btn"
              disabled={handback.isPending}
              onClick={() => void handleHandback()}
            >
              {handback.isPending ? "Handing back…" : "Hand back"}
            </button>
          )}
          <button
            type="button"
            className="btn btn-plain"
            disabled={stopBrowser.isPending}
            onClick={() => setConfirmStop((prev) => !prev)}
          >
            <Square size={14} strokeWidth={1.75} aria-hidden="true" />
            Stop browser
          </button>
        </div>
      </div>

      {takeoverRequested ? (
        <div className="browser-takeover-banner" data-testid="browser-takeover-banner">
          <p className="browser-takeover-say">
            <span className="dot" data-tone="you" aria-hidden="true" />
            <b>{controllerName}</b> requested human takeover
            {session.takeover_reason ? `: ${session.takeover_reason}` : "."}
          </p>
          <p className="browser-takeover-sub">
            Agent browser actions are paused until you take over and hand control back.
          </p>
        </div>
      ) : null}

      {confirmStop ? (
        <div className="browser-stop-confirm" role="region" aria-label="Confirm stop browser">
          <span>Stop this company&apos;s managed Chromium process now? Open tabs will close.</span>
          <div className="browser-stop-confirm-acts">
            <button
              type="button"
              className="btn"
              disabled={stopBrowser.isPending}
              onClick={() => void handleStop()}
            >
              {stopBrowser.isPending ? "Stopping…" : "Confirm stop"}
            </button>
            <button
              type="button"
              className="btn btn-plain"
              disabled={stopBrowser.isPending}
              onClick={() => setConfirmStop(false)}
            >
              Cancel
            </button>
          </div>
        </div>
      ) : null}

      {actionError ? (
        <p className="browser-drawer-error" role="alert">
          {actionError}
        </p>
      ) : null}

      {open ? (
        <div id="browser-drawer-body" className="browser-drawer-body">
          {session.tabs.length > 0 ? (
            <ul className="browser-tabs" aria-label="Open browser tabs">
              {session.tabs.map((tab, index) => (
                <li key={tab.tab_id} className="browser-tab-item">
                  <button
                    type="button"
                    className="browser-tab"
                    data-active={tab.active ? "true" : undefined}
                    title={tab.url}
                    onClick={() => {
                      if (takeoverActive && !tab.active && tab.url && /^https?:\/\//i.test(tab.url)) {
                        dispatchInput({ type: "navigate", url: tab.url });
                      }
                    }}
                  >
                    <span className="browser-tab-label">
                      {tab.title?.trim() || tab.url || `Tab ${index + 1}`}
                    </span>
                  </button>
                </li>
              ))}
            </ul>
          ) : null}

          {takeoverActive ? (
            <div className="browser-nav-bar" data-testid="browser-takeover-controls">
              <div className="browser-nav-buttons">
                <button
                  type="button"
                  className="btn btn-plain browser-icon-btn"
                  aria-label="Back"
                  onClick={() => dispatchInput({ type: "back" })}
                >
                  <ArrowLeft size={16} strokeWidth={1.75} aria-hidden="true" />
                </button>
                <button
                  type="button"
                  className="btn btn-plain browser-icon-btn"
                  aria-label="Forward"
                  onClick={() => dispatchInput({ type: "forward" })}
                >
                  <ArrowRight size={16} strokeWidth={1.75} aria-hidden="true" />
                </button>
                <button
                  type="button"
                  className="btn btn-plain browser-icon-btn"
                  aria-label="Reload"
                  onClick={() => dispatchInput({ type: "reload" })}
                >
                  <RotateCw size={15} strokeWidth={1.75} aria-hidden="true" />
                </button>
              </div>
              <form className="browser-url-form" onSubmit={onNavigate}>
                <label className="sr-only" htmlFor="browser-url-input">
                  Browser URL
                </label>
                <input
                  id="browser-url-input"
                  className="browser-url-input"
                  type="text"
                  autoComplete="off"
                  autoCapitalize="off"
                  spellCheck={false}
                  placeholder="https://example.com"
                  value={urlDraft}
                  onFocus={() => setEditingUrl(true)}
                  onBlur={() => setEditingUrl(false)}
                  onChange={(e) => setUrlDraft(e.target.value)}
                />
                <button type="submit" className="btn">
                  Go
                </button>
              </form>
            </div>
          ) : null}

          <div
            className="browser-stage"
            data-interactive={takeoverActive ? "true" : undefined}
          >
            <canvas
              ref={canvasRef}
              className="browser-canvas"
              width={frameInfo?.width ?? DEFAULT_VIEWPORT_WIDTH}
              height={frameInfo?.height ?? DEFAULT_VIEWPORT_HEIGHT}
              tabIndex={takeoverActive ? 0 : -1}
              aria-label={
                takeoverActive
                  ? "Interactive managed browser viewport. Click or type to control."
                  : "Live managed browser viewport"
              }
              onPointerDown={onPointerDown}
              onPointerUp={onPointerUp}
              onPointerMove={onPointerMove}
              onWheel={onWheel}
              onKeyDown={onCanvasKeyDown}
              onKeyUp={onCanvasKeyUp}
              onContextMenu={(e) => {
                if (takeoverActive) e.preventDefault();
              }}
            />
            {!frameInfo ? (
              <div className="browser-stage-empty">
                {session.active
                  ? watching
                    ? "Waiting for the next browser frame…"
                    : "Connecting to live browser stream…"
                  : "No active Chromium window is running for this session."}
              </div>
            ) : null}
          </div>

          {takeoverActive ? (
            <div className="browser-takeover-footer">
              <form className="browser-type-form" onSubmit={onTypeSubmit}>
                <label className="sr-only" htmlFor="browser-type-input">
                  Type text into the browser
                </label>
                <input
                  id="browser-type-input"
                  className="browser-url-input"
                  type="text"
                  placeholder="Type text into focused field (useful on mobile)…"
                  value={typeDraft}
                  onChange={(e) => setTypeDraft(e.target.value)}
                />
                <button type="submit" className="btn" disabled={!typeDraft}>
                  <Send size={14} strokeWidth={1.75} aria-hidden="true" />
                  Type
                </button>
                <button
                  type="button"
                  className="btn btn-plain"
                  onClick={() => dispatchInput({ type: "press", key: "Enter" })}
                >
                  Enter
                </button>
              </form>

              <form className="browser-handback-form" onSubmit={(e) => void handleHandback(e)}>
                <label className="sr-only" htmlFor="browser-handback-note">
                  Optional note for the agent on handback
                </label>
                <input
                  id="browser-handback-note"
                  className="browser-url-input"
                  type="text"
                  placeholder="Optional note for the agent (e.g. Signed in, continue)…"
                  value={handbackNote}
                  onChange={(e) => setHandbackNote(e.target.value)}
                />
                <button
                  type="submit"
                  className="btn btn-main"
                  disabled={handback.isPending}
                >
                  {handback.isPending ? "Handing back…" : "Hand back control"}
                </button>
              </form>
            </div>
          ) : null}

          <div className="browser-diagnostics" data-testid="browser-diagnostics">
            <span>
              {streamMeta
                ? `${streamMeta.profile === "remote" ? "Remote Connect" : "Local"} stream · up to ${streamMeta.targetFps} fps`
                : session.active
                  ? "Stream ready"
                  : "Session inactive"}
            </span>
            {frameInfo ? (
              <span>
                {frameInfo.width}×{frameInfo.height} · frame #{frameInfo.seq}
              </span>
            ) : null}
            <span>
              {session.watcher_count} {session.watcher_count === 1 ? "viewer" : "viewers"}
            </span>
            <span>Console &amp; failed-network traces recorded on session</span>
          </div>
        </div>
      ) : null}
    </section>
  );
}
