import { Gauge } from "lucide-react";
import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent,
  type PointerEvent,
} from "react";
import type { EffortLevel } from "../../api/types";
import {
  effortDescription,
  effortLabel,
  effortShortLabel,
  isPeakEffort,
  shortModelLabel,
} from "../../lib/models";

export interface EffortMicroMeterProps {
  /** Supported effort levels for the active model. */
  levels: readonly EffortLevel[];
  /** Currently active effort value (`null` / `""` means default). */
  value: EffortLevel | string | null;
  /** Model's built-in default effort level, if known. */
  defaultEffort?: EffortLevel | null;
}

/**
 * Calibrated Micro-Meter: crisp architectural rectangular step ticks showing the active effort
 * level out of the model's exact supported levels. Zero circles, zero inline styles.
 */
export function EffortMicroMeter({
  levels,
  value,
  defaultEffort = null,
}: EffortMicroMeterProps) {
  if (levels.length === 0) return null;
  const normalized = value && value.trim() !== "" ? value : null;
  const explicitIdx = normalized !== null ? levels.indexOf(normalized as EffortLevel) : -1;
  // Never fabricate Medium or a midpoint when defaultEffort is unknown: stay neutral until chosen.
  const defaultIdx =
    defaultEffort && levels.includes(defaultEffort) ? levels.indexOf(defaultEffort) : -1;
  const activeIdx = explicitIdx >= 0 ? explicitIdx : defaultIdx;
  const isOverridden = explicitIdx >= 0;

  return (
    <span
      className="ems-meter"
      data-overridden={isOverridden ? "true" : undefined}
      aria-hidden="true"
    >
      {levels.map((lvl, idx) => {
        const state =
          activeIdx < 0
            ? "empty"
            : idx === activeIdx
              ? isOverridden
                ? "active"
                : "default-active"
              : idx < activeIdx
                ? "filled"
                : "empty";
        return <span key={lvl} className="ems-meter-tick" data-state={state} />;
      })}
    </span>
  );
}

export interface EffortConsoleProps {
  /** Current effort value (`""` or `null` means Default). */
  value: EffortLevel | string | null;
  /** Supported effort levels for the previewed/active model. Empty means unsupported. */
  levels: readonly EffortLevel[];
  /** The model's built-in default effort level (or compatible inherited effort), if known. */
  defaultEffort?: EffortLevel | null;
  /** Label shown when effort is unset/default (e.g. `"Default"` or `"Follow Ada"`). */
  defaultLabel?: string;
  /**
   * When an inherited effort (e.g. from the task's assignee) is incompatible with the
   * previewed/selected model's supported `levels`, surface it explicitly.
   */
  incompatibleInheritedEffort?: EffortLevel | string | null;
  /** Optional model name shown quietly in the console header (e.g. while previewing a model). */
  modelName?: string;
  /** Whether to auto-focus the slider track on mount (used in desktop Compact Tuning Mode). */
  autoFocusSlider?: boolean;
  /** Disabled state (e.g. while a chat run is in progress). */
  disabled?: boolean;
  /** Called with the chosen effort level, or `null` when reset to default. */
  onChange: (next: EffortLevel | null) => void;
  /** Optional pointer enter callback (used by parent sheet to cancel pending downward hover switches). */
  onConsolePointerEnter?: () => void;
}

/**
 * Docked Instrument Footer — The Calibrated Effort Console.
 * Sits on a stepped `--side` surface separated by a 1px `--line` hairline (zero shadow, zero amber).
 * Uses a discrete architectural segmented step bar (`role="slider"`) with release-only drag commit.
 */
export function EffortConsole({
  value,
  levels,
  defaultEffort = null,
  defaultLabel = "Default",
  incompatibleInheritedEffort = null,
  modelName,
  autoFocusSlider = false,
  disabled = false,
  onChange,
  onConsolePointerEnter,
}: EffortConsoleProps) {
  const trackRef = useRef<HTMLDivElement>(null);
  const resetBtnRef = useRef<HTMLButtonElement>(null);
  const draggingRef = useRef(false);
  const dragLevelRef = useRef<EffortLevel | null>(null);
  const suppressNextClickRef = useRef(false);
  const suppressTimerRef = useRef<number | null>(null);
  const [dragLevel, setDragLevel] = useState<EffortLevel | null>(null);

  const supportedLevels = useMemo<EffortLevel[]>(() => [...levels], [levels]);
  const hasLevels = supportedLevels.length > 0;
  const maxIndex = Math.max(0, supportedLevels.length - 1);

  const scheduleSuppressReset = useCallback(() => {
    if (suppressTimerRef.current !== null) {
      window.clearTimeout(suppressTimerRef.current);
    }
    suppressTimerRef.current = window.setTimeout(() => {
      suppressTimerRef.current = null;
      suppressNextClickRef.current = false;
    }, 0);
  }, []);

  useEffect(() => {
    return () => {
      if (suppressTimerRef.current !== null) {
        window.clearTimeout(suppressTimerRef.current);
        suppressTimerRef.current = null;
      }
    };
  }, []);

  useEffect(() => {
    if (!autoFocusSlider) return;
    if (hasLevels && trackRef.current) {
      trackRef.current.focus();
    } else if (resetBtnRef.current && !resetBtnRef.current.disabled) {
      resetBtnRef.current.focus();
    }
  }, [autoFocusSlider, hasLevels]);

  useEffect(() => {
    return () => {
      draggingRef.current = false;
      dragLevelRef.current = null;
    };
  }, [levels]);

  // Never fabricate Medium or a midpoint when defaultEffort is unknown (-1 keeps meter/console neutral).
  const defaultIndex = useMemo(() => {
    if (!hasLevels || !defaultEffort) return -1;
    return supportedLevels.indexOf(defaultEffort);
  }, [hasLevels, defaultEffort, supportedLevels]);

  const normalizedValue = value && value.trim() !== "" ? value : null;
  const displayedValue = dragLevel ?? normalizedValue;
  const isDefault = displayedValue === null;
  const explicitIndex =
    displayedValue !== null ? supportedLevels.indexOf(displayedValue as EffortLevel) : -1;
  const isOutOfCatalog =
    normalizedValue !== null && !supportedLevels.includes(normalizedValue as EffortLevel);
  const activeIndex = explicitIndex >= 0 ? explicitIndex : defaultIndex;

  const defaultEffortText = defaultEffort ? effortLabel(defaultEffort) : null;

  const activeHeadingText = isDefault
    ? (defaultEffortText ?? defaultLabel)
    : effortLabel(displayedValue);

  const valueText = isDefault
    ? defaultEffortText && !defaultLabel.toLowerCase().includes(defaultEffortText.toLowerCase())
      ? `${defaultLabel} (${defaultEffortText})`
      : defaultLabel
    : effortLabel(displayedValue);

  const microCopyLevel: EffortLevel | null =
    displayedValue !== null && supportedLevels.includes(displayedValue as EffortLevel)
      ? (displayedValue as EffortLevel)
      : null;
  const microCopy = effortDescription(microCopyLevel, defaultEffort);
  const peakEffort = displayedValue !== null && isPeakEffort(displayedValue);

  const levelFromPoint = useCallback(
    (clientX: number, clientY: number): EffortLevel | null => {
      const track = trackRef.current;
      if (!track || supportedLevels.length === 0) return null;

      // Prefer actual rendered stop hit boxes (including Y for wrapped mobile rows).
      const buttons = Array.from(track.querySelectorAll<HTMLElement>(".ems-seg"));
      let hasMeasuredStops = false;
      let nearestIdx = -1;
      let nearestDistSq = Number.POSITIVE_INFINITY;

      for (let idx = 0; idx < buttons.length && idx < supportedLevels.length; idx += 1) {
        const rect = buttons[idx]!.getBoundingClientRect();
        if (rect.width <= 0 && rect.height <= 0) continue;
        hasMeasuredStops = true;
        if (
          clientX >= rect.left &&
          clientX <= rect.right &&
          clientY >= rect.top &&
          clientY <= rect.bottom
        ) {
          return supportedLevels[idx] ?? null;
        }
        const dx = clientX < rect.left ? rect.left - clientX : clientX > rect.right ? clientX - rect.right : 0;
        const dy = clientY < rect.top ? rect.top - clientY : clientY > rect.bottom ? clientY - rect.bottom : 0;
        // Weight vertical distance higher so horizontal drags stay on the active wrapped row
        // until the pointer clearly crosses into another row.
        const distSq = dx * dx + dy * dy * 4;
        if (distSq < nearestDistSq) {
          nearestDistSq = distSq;
          nearestIdx = idx;
        }
      }

      if (hasMeasuredStops && nearestIdx >= 0) {
        return supportedLevels[nearestIdx] ?? null;
      }

      // Fallback for synthetic/test environments where only the track rect is mocked.
      const rect = track.getBoundingClientRect();
      if (rect.width <= 0) return null;
      const clamped = Math.max(0, Math.min(rect.width - 1, clientX - rect.left));
      const idx = Math.min(
        maxIndex,
        Math.floor((clamped / rect.width) * supportedLevels.length),
      );
      return supportedLevels[idx] ?? null;
    },
    [supportedLevels, maxIndex],
  );

  function targetSegmentLevel(target: EventTarget | null): EffortLevel | null {
    if (!(target instanceof Element)) return null;
    const raw = target.closest<HTMLElement>(".ems-seg")?.dataset.level;
    if (!raw) return null;
    return supportedLevels.includes(raw as EffortLevel) ? (raw as EffortLevel) : null;
  }

  function cancelDrag() {
    draggingRef.current = false;
    dragLevelRef.current = null;
    setDragLevel(null);
    suppressNextClickRef.current = true;
    scheduleSuppressReset();
  }

  function handlePointerDown(e: PointerEvent<HTMLDivElement>) {
    if (disabled || !hasLevels) return;
    if (e.button !== 0 && e.pointerType === "mouse") return;
    suppressNextClickRef.current = false;
    draggingRef.current = true;
    if (typeof e.currentTarget.setPointerCapture === "function") {
      try {
        e.currentTarget.setPointerCapture(e.pointerId);
      } catch {
        // Ignore in synthetic test environments.
      }
    }
    e.currentTarget.focus();
    const preview = targetSegmentLevel(e.target) ?? levelFromPoint(e.clientX, e.clientY);
    dragLevelRef.current = preview;
    setDragLevel(preview);
  }

  function handlePointerMove(e: PointerEvent<HTMLDivElement>) {
    if (!draggingRef.current) return;
    const preview = levelFromPoint(e.clientX, e.clientY);
    if (preview !== null) {
      dragLevelRef.current = preview;
      setDragLevel(preview);
    }
  }

  function handlePointerUp(e: PointerEvent<HTMLDivElement>) {
    if (!draggingRef.current) return;
    const finalLevel =
      levelFromPoint(e.clientX, e.clientY) ??
      targetSegmentLevel(e.target) ??
      dragLevelRef.current;
    draggingRef.current = false;
    dragLevelRef.current = null;
    setDragLevel(null);
    if (typeof e.currentTarget.releasePointerCapture === "function") {
      try {
        e.currentTarget.releasePointerCapture(e.pointerId);
      } catch {
        // Ignore.
      }
    }
    if (finalLevel) {
      suppressNextClickRef.current = true;
      scheduleSuppressReset();
      if (!disabled && finalLevel !== normalizedValue) {
        onChange(finalLevel);
      }
    }
  }

  function handlePointerCancel(e: PointerEvent<HTMLDivElement>) {
    if (!draggingRef.current) return;
    if (typeof e.currentTarget.releasePointerCapture === "function") {
      try {
        e.currentTarget.releasePointerCapture(e.pointerId);
      } catch {
        // Ignore.
      }
    }
    cancelDrag();
  }

  function handleSliderKeyDown(e: KeyboardEvent<HTMLDivElement>) {
    if (e.key === "Escape" && draggingRef.current) {
      e.preventDefault();
      e.stopPropagation();
      cancelDrag();
      return;
    }
    if (disabled || !hasLevels) return;
    const hasUnknownDefaultPos = defaultIndex < 0;
    const minVal = hasUnknownDefaultPos ? -1 : 0;
    const currentVal = activeIndex >= 0 ? activeIndex : minVal;
    let nextIdx: number | null = null;
    if (e.key === "ArrowRight" || e.key === "ArrowUp") {
      nextIdx = Math.min(maxIndex, currentVal + 1);
    } else if (e.key === "ArrowLeft" || e.key === "ArrowDown") {
      nextIdx = Math.max(minVal, currentVal - 1);
    } else if (e.key === "Home") {
      nextIdx = minVal;
    } else if (e.key === "End") {
      nextIdx = maxIndex;
    }
    if (nextIdx === null) return;
    e.preventDefault();
    e.stopPropagation();
    if (nextIdx < 0) {
      onChange(null);
      return;
    }
    const chosen = supportedLevels[nextIdx];
    if (chosen) onChange(chosen);
  }

  const shortName = modelName ? shortModelLabel(modelName) : null;

  return (
    <section
      className="ems-console"
      aria-label="Reasoning effort"
      onPointerEnter={onConsolePointerEnter}
    >
      <div className="ems-console-head">
        <span className="ems-console-title">
          <span>Reasoning</span>
          {shortName ? <span className="ems-console-model">{shortName}</span> : null}
        </span>

        <span className="ems-console-status">
          <strong className="ems-console-value" data-testid="effort-console-active-label">
            {activeHeadingText}
          </strong>
          {normalizedValue === null ? (
            !activeHeadingText.toLowerCase().includes("default") ? (
              <span className="ems-console-tag">Default</span>
            ) : null
          ) : (
            <button
              ref={resetBtnRef}
              type="button"
              className="ems-console-reset"
              aria-label="Reset effort to default"
              disabled={disabled}
              onClick={() => {
                if (!disabled) onChange(null);
              }}
            >
              Reset
            </button>
          )}
        </span>
      </div>

      {isOutOfCatalog && normalizedValue ? (
        <div className="ems-console-unsupported" role="status">
          <p className="ems-console-copy">
            Saved effort <strong>{effortLabel(normalizedValue)}</strong> is not supported by this
            model.
          </p>
          <button
            ref={!hasLevels ? resetBtnRef : undefined}
            type="button"
            className="ems-inline-link"
            disabled={disabled}
            onClick={() => {
              if (!disabled) onChange(null);
            }}
          >
            Reset to default
          </button>
        </div>
      ) : null}

      {normalizedValue === null && incompatibleInheritedEffort ? (
        <div className="ems-console-unsupported" role="status">
          <p className="ems-console-copy">
            Inherited effort <strong>{effortLabel(incompatibleInheritedEffort)}</strong> is not
            supported by this model
            {hasLevels
              ? " — the agent's configured effort remains active and may be rejected unless you pick a supported effort."
              : " — the agent's configured effort remains active and may be rejected on this model."}
          </p>
        </div>
      ) : null}

      {hasLevels ? (
        <>
          <div
            ref={trackRef}
            role="slider"
            tabIndex={disabled ? -1 : 0}
            aria-label="Reasoning effort"
            aria-valuemin={defaultIndex < 0 ? -1 : 0}
            aria-valuemax={maxIndex}
            aria-valuenow={activeIndex >= 0 ? activeIndex : -1}
            aria-valuetext={valueText}
            aria-disabled={disabled || undefined}
            className="ems-segbar"
            data-dragging={dragLevel !== null ? "true" : undefined}
            onPointerDown={handlePointerDown}
            onPointerMove={handlePointerMove}
            onPointerUp={handlePointerUp}
            onPointerCancel={handlePointerCancel}
            onKeyDown={handleSliderKeyDown}
          >
            {supportedLevels.map((lvl, idx) => {
              const isSelected = activeIndex >= 0 && idx === activeIndex;
              const isFilled = activeIndex >= 0 && idx < activeIndex;
              const state = isSelected
                ? normalizedValue !== null || dragLevel !== null
                  ? "active"
                  : "default-active"
                : isFilled
                  ? "filled"
                  : "empty";
              return (
                <button
                  key={lvl}
                  type="button"
                  tabIndex={-1}
                  className="ems-seg"
                  data-level={lvl}
                  data-state={state}
                  aria-label={effortLabel(lvl)}
                  aria-pressed={isSelected}
                  disabled={disabled}
                  onClick={() => {
                    if (suppressNextClickRef.current) {
                      suppressNextClickRef.current = false;
                      return;
                    }
                    if (!disabled && lvl !== normalizedValue) onChange(lvl);
                  }}
                >
                  <span className="ems-seg-bar" aria-hidden="true" />
                  <span className="ems-seg-label" aria-hidden="true">
                    {effortShortLabel(lvl)}
                  </span>
                </button>
              );
            })}
          </div>

          <p
            className="ems-console-copy"
            data-peak={peakEffort ? "true" : undefined}
          >
            {peakEffort ? (
              <Gauge className="ems-console-copy-icon" strokeWidth={1.75} aria-hidden="true" />
            ) : null}
            <span>{microCopy}</span>
          </p>
        </>
      ) : (
        <p className="ems-console-copy">This model does not support effort levels.</p>
      )}
    </section>
  );
}
