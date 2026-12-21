import { Loader2, Mic, Settings, Square, X } from "lucide-react";
import {
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type RefObject,
} from "react";
import { createPortal } from "react-dom";
import { Link } from "react-router";
import { useOptionalApi } from "../../api/provider";
import type { CaptureAudioFinishResult, CompanyId } from "../../api/types";
import { insertDictatedText } from "../../lib/insertDictatedText";
import { VOICE_SETTINGS_PATH } from "../../lib/settings";
import { useVoiceDictation } from "../../lib/useVoiceDictation";
import "./voice.css";

export type DictatableElement = HTMLInputElement | HTMLTextAreaElement;

export interface VoiceDictateButtonProps {
  /** Ref to the target controlled <input> or <textarea> for cursor-aware insertion and focus restoration. */
  inputRef?: RefObject<DictatableElement | null>;
  /** Current controlled field value (paired with `onChange` for cursor-aware insertion). */
  value?: string;
  /** Called with the updated string after inserting dictated text. */
  onChange?: (nextValue: string) => void;
  /** Optional raw transcript callback (for custom insertion or side effects). */
  onTranscript?: (transcript: string, result: CaptureAudioFinishResult) => void;
  /** Company scope; omit for zero-company install-wide surfaces (Standalone Chat, Personal Skills). */
  companyId?: CompanyId | null;
  /** Disable dictation (e.g. while submitting or field is read-only). */
  disabled?: boolean;
  /** Visual density: "composer" (default 34px icon button) or "field" (compact inline beside field labels). */
  variant?: "composer" | "field";
  /** Accessible label for the microphone trigger (default: "Dictate"). */
  label?: string;
  /** Additional CSS class on the root container. */
  className?: string;
  /** Optional callback when the user opens Voice settings from the setup popover. */
  onOpenSettings?: () => void;
}

interface PopoverPosition {
  position: "fixed" | "absolute";
  top: number;
  left: number;
}

function computePopoverPosition(
  trigger: HTMLElement,
  popover: HTMLElement | null,
  portalHost: HTMLElement,
): PopoverPosition {
  const triggerRect = trigger.getBoundingClientRect();
  const popWidth = popover?.offsetWidth || 304;
  const popHeight = popover?.offsetHeight || 156;
  const margin = 12;
  const gap = 8;
  const vw = window.innerWidth || 1024;
  const vh = window.innerHeight || 768;

  const fitsAbove = triggerRect.top >= popHeight + gap + margin;
  const fitsBelow = vh - triggerRect.bottom >= popHeight + gap + margin;
  const viewportTop =
    fitsBelow || !fitsAbove
      ? Math.min(vh - popHeight - margin, Math.max(margin, triggerRect.bottom + gap))
      : Math.max(margin, triggerRect.top - popHeight - gap);

  const preferredLeft = triggerRect.right - popWidth;
  const viewportLeft = Math.max(margin, Math.min(vw - popWidth - margin, preferredLeft));

  if (portalHost !== document.body) {
    const hostRect = portalHost.getBoundingClientRect();
    return {
      position: "absolute",
      top: viewportTop - hostRect.top,
      left: viewportLeft - hostRect.left,
    };
  }
  return {
    position: "fixed",
    top: viewportTop,
    left: viewportLeft,
  };
}

export function VoiceDictateButton(props: VoiceDictateButtonProps) {
  const api = useOptionalApi();
  if (!api) return null;
  return <VoiceDictateButtonInner {...props} />;
}

function VoiceDictateButtonInner({
  inputRef,
  value,
  onChange,
  onTranscript,
  companyId,
  disabled = false,
  variant = "composer",
  label = "Dictate",
  className = "",
  onOpenSettings,
}: VoiceDictateButtonProps) {
  const popoverId = useId();
  const triggerRef = useRef<HTMLButtonElement>(null);
  const popoverRef = useRef<HTMLDivElement>(null);
  const [popoverOpen, setPopoverOpen] = useState(false);
  const [portalHost, setPortalHost] = useState<HTMLElement | null>(null);
  const [popoverPos, setPopoverPos] = useState<PopoverPosition | null>(null);
  const [announcement, setAnnouncement] = useState("");

  // Track latest controlled value and callbacks in refs so async transcription completions
  // always insert into current text without stale closures.
  const valueRef = useRef(value);
  valueRef.current = value;
  const onChangeRef = useRef(onChange);
  onChangeRef.current = onChange;
  const onTranscriptRef = useRef(onTranscript);
  onTranscriptRef.current = onTranscript;

  // Remember the target element's last active selection so clicking the mic button preserves
  // caret position, while never-focused pre-filled fields append cleanly at the end.
  const selectionRef = useRef<{ start: number; end: number; active: boolean }>({
    start: 0,
    end: 0,
    active: false,
  });

  useEffect(() => {
    const el = inputRef?.current;
    if (!el) return;
    const syncSelection = () => {
      selectionRef.current = {
        start: el.selectionStart ?? el.value.length,
        end: el.selectionEnd ?? el.value.length,
        active: true,
      };
    };
    el.addEventListener("focus", syncSelection);
    el.addEventListener("select", syncSelection);
    el.addEventListener("keyup", syncSelection);
    el.addEventListener("mouseup", syncSelection);
    el.addEventListener("input", syncSelection);
    return () => {
      el.removeEventListener("focus", syncSelection);
      el.removeEventListener("select", syncSelection);
      el.removeEventListener("keyup", syncSelection);
      el.removeEventListener("mouseup", syncSelection);
      el.removeEventListener("input", syncSelection);
    };
  }, [inputRef]);

  const handleTranscript = useCallback(
    (transcript: string, result: CaptureAudioFinishResult) => {
      const trimmed = transcript.trim();
      if (!trimmed) return;
      if (onChangeRef.current) {
        const current = valueRef.current ?? inputRef?.current?.value ?? "";
        const sel = selectionRef.current;
        const next = insertDictatedText({
          current,
          transcript: trimmed,
          selectionStart: sel.active ? sel.start : null,
          selectionEnd: sel.active ? sel.end : null,
        });
        onChangeRef.current(next.value);
        selectionRef.current = { start: next.caret, end: next.caret, active: true };
        if (inputRef?.current) {
          const caret = next.caret;
          const restore = () => {
            const target = inputRef.current;
            if (!target) return;
            target.focus();
            if (typeof target.setSelectionRange === "function") {
              try {
                target.setSelectionRange(caret, caret);
              } catch {
                // Non-selectable input types ignore setSelectionRange.
              }
            }
          };
          if (typeof window !== "undefined" && typeof window.requestAnimationFrame === "function") {
            window.requestAnimationFrame(restore);
          } else {
            restore();
          }
        }
      }
      onTranscriptRef.current?.(trimmed, result);
      setAnnouncement("Dictated text inserted.");
    },
    [inputRef],
  );

  const dictation = useVoiceDictation({
    companyId,
    onTranscript: handleTranscript,
  });

  const { voice } = dictation;
  const zeroCompanyBlocked = !companyId && !voice.supportsZeroCompany;
  const canRecord = voice.ready && !zeroCompanyBlocked;

  // Close the setup popover automatically if voice becomes ready via `voice.changed`.
  useEffect(() => {
    if (canRecord && popoverOpen) {
      setPopoverOpen(false);
    }
  }, [canRecord, popoverOpen]);

  // Announce state transitions politely to assistive technology.
  const prevStateRef = useRef(dictation.state);
  useEffect(() => {
    const prev = prevStateRef.current;
    prevStateRef.current = dictation.state;
    if (dictation.state === "recording" && prev !== "recording") {
      setAnnouncement("Recording started.");
    } else if (dictation.state === "transcribing" && prev !== "transcribing") {
      setAnnouncement("Transcribing recording.");
    }
  }, [dictation.state]);

  const updatePopoverPosition = useCallback(() => {
    const trigger = triggerRef.current;
    if (!trigger || !portalHost) return;
    setPopoverPos(computePopoverPosition(trigger, popoverRef.current, portalHost));
  }, [portalHost]);

  useLayoutEffect(() => {
    if (!popoverOpen) return;
    updatePopoverPosition();
  }, [popoverOpen, updatePopoverPosition, voice.summary.title, voice.summary.detail]);

  useEffect(() => {
    if (!popoverOpen) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        setPopoverOpen(false);
        triggerRef.current?.focus();
      }
    };
    const onPointerDown = (event: PointerEvent) => {
      const target = event.target as Node | null;
      if (!target) return;
      if (popoverRef.current?.contains(target) || triggerRef.current?.contains(target)) return;
      setPopoverOpen(false);
    };
    const onReposition = () => updatePopoverPosition();
    window.addEventListener("keydown", onKeyDown, true);
    window.addEventListener("pointerdown", onPointerDown, true);
    window.addEventListener("resize", onReposition);
    window.addEventListener("scroll", onReposition, true);
    return () => {
      window.removeEventListener("keydown", onKeyDown, true);
      window.removeEventListener("pointerdown", onPointerDown, true);
      window.removeEventListener("resize", onReposition);
      window.removeEventListener("scroll", onReposition, true);
    };
  }, [popoverOpen, updatePopoverPosition]);

  // Hide completely on older servers that have no voice/capture API (< API level 53).
  if (!voice.supported) return null;

  function snapshotSelectionBeforeFocusShift() {
    const el = inputRef?.current;
    if (!el) return;
    if (document.activeElement === el) {
      selectionRef.current = {
        start: el.selectionStart ?? el.value.length,
        end: el.selectionEnd ?? el.value.length,
        active: true,
      };
    }
  }

  function handleTriggerClick() {
    if (disabled) return;
    if (!canRecord) {
      if (popoverOpen) {
        setPopoverOpen(false);
        return;
      }
      const host =
        (triggerRef.current?.closest('[role="dialog"]') as HTMLElement | null) ?? document.body;
      setPortalHost(host);
      setPopoverOpen(true);
      return;
    }
    setPopoverOpen(false);
    dictation.start();
  }

  function handleCancel() {
    dictation.cancel();
    setAnnouncement("Dictation cancelled.");
    triggerRef.current?.focus();
  }

  const iconSize = variant === "field" ? 15 : 17;

  const popoverTitle = zeroCompanyBlocked
    ? "Update zerohead to dictate here"
    : voice.summary.title;
  const popoverDetail = zeroCompanyBlocked
    ? "Zero-company voice dictation requires a newer zerohead version on your computer. You can still dictate inside any company."
    : voice.summary.detail;

  return (
    <span
      className={`voice-dictate ${className}`.trim()}
      data-variant={variant}
      data-state={dictation.state}
    >
      <span className="sr-only" role="status" aria-live="polite">
        {announcement}
      </span>

      {dictation.state === "recording" ? (
        <span className="voice-dictate-pill" role="group" aria-label="Voice dictation active">
          <span className="voice-dictate-dot" aria-hidden="true" />
          <span className="voice-dictate-timer" role="timer" aria-label="Recording duration">
            {dictation.elapsedText}
          </span>
          <button
            type="button"
            className="voice-dictate-ctrl"
            aria-label="Stop dictation"
            title="Stop and insert transcript"
            onClick={dictation.stop}
          >
            <Square size={12} strokeWidth={2} aria-hidden="true" />
            <span>Stop</span>
          </button>
          <button
            type="button"
            className="voice-dictate-ctrl"
            data-kind="cancel"
            aria-label="Cancel dictation"
            title="Cancel recording"
            onClick={handleCancel}
          >
            <X size={14} strokeWidth={1.75} aria-hidden="true" />
          </button>
        </span>
      ) : dictation.state === "transcribing" ? (
        <span className="voice-dictate-pill" role="status" aria-live="polite">
          <span className="voice-dictate-status">
            <Loader2
              size={14}
              strokeWidth={1.75}
              className="voice-dictate-spinner animate-spin"
              aria-hidden="true"
            />
            <span>{dictation.label || "Transcribing…"}</span>
          </span>
          <button
            type="button"
            className="voice-dictate-ctrl"
            data-kind="cancel"
            aria-label="Cancel transcription"
            title="Cancel"
            onClick={handleCancel}
          >
            <X size={14} strokeWidth={1.75} aria-hidden="true" />
          </button>
        </span>
      ) : (
        <>
          <button
            ref={triggerRef}
            type="button"
            className="voice-dictate-btn"
            aria-label={label}
            title={canRecord ? label : `${popoverTitle} — open Voice settings`}
            aria-haspopup={!canRecord ? "dialog" : undefined}
            aria-expanded={!canRecord ? popoverOpen : undefined}
            aria-controls={!canRecord && popoverOpen ? popoverId : undefined}
            data-voice-ready={canRecord ? "true" : "false"}
            disabled={disabled}
            onPointerDown={snapshotSelectionBeforeFocusShift}
            onClick={handleTriggerClick}
          >
            <Mic size={iconSize} strokeWidth={1.75} aria-hidden="true" />
          </button>

          {dictation.state === "error" && dictation.error ? (
            <span className="voice-dictate-error" role="alert">
              <span className="voice-dictate-error-text">{dictation.error}</span>
              <button
                type="button"
                className="voice-dictate-ctrl"
                data-kind="cancel"
                aria-label="Dismiss dictation error"
                onClick={dictation.clearError}
              >
                <X size={14} strokeWidth={1.75} aria-hidden="true" />
              </button>
            </span>
          ) : null}
        </>
      )}

      {popoverOpen && portalHost
        ? createPortal(
            <div
              ref={popoverRef}
              id={popoverId}
              role="dialog"
              aria-label="Voice dictation setup"
              className="voice-popover"
              style={
                popoverPos
                  ? {
                      position: popoverPos.position,
                      top: `${popoverPos.top}px`,
                      left: `${popoverPos.left}px`,
                    }
                  : { position: "fixed", top: "12px", left: "12px" }
              }
            >
              <div className="voice-popover-head">
                <p className="voice-popover-title">{popoverTitle}</p>
                <button
                  type="button"
                  className="voice-popover-close"
                  aria-label="Close voice setup notice"
                  onClick={() => {
                    setPopoverOpen(false);
                    triggerRef.current?.focus();
                  }}
                >
                  <X size={15} strokeWidth={1.75} aria-hidden="true" />
                </button>
              </div>
              <p className="voice-popover-body">{popoverDetail}</p>
              <div className="voice-popover-foot">
                <Link
                  to={VOICE_SETTINGS_PATH}
                  className="voice-popover-link"
                  onClick={() => {
                    setPopoverOpen(false);
                    onOpenSettings?.();
                  }}
                >
                  <Settings size={14} strokeWidth={1.75} aria-hidden="true" />
                  <span>Voice settings</span>
                </Link>
              </div>
            </div>,
            portalHost,
          )
        : null}
    </span>
  );
}
