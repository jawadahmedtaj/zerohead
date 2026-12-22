import * as Dialog from "@radix-ui/react-dialog";
import { ChevronDown, ChevronRight, X } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import type { EffortLevel } from "../../api/types";
import { effortLabel, shortModelLabel } from "../../lib/models";
import { EffortConsole, EffortMicroMeter } from "./EffortConsole";
import { useAnchoredPopover, useIsMobile } from "./useAnchoredPopover";

export interface EffortSliderPopoverProps {
  /** Current effort value (`""` or `null` means Default). */
  value: EffortLevel | string | null;
  /** Supported effort levels for the active model, in ascending order. Empty means unsupported. */
  levels: readonly EffortLevel[];
  /** The model's built-in default effort level, if known. */
  defaultEffort?: EffortLevel | null;
  /** Label shown when effort is unset/default (e.g. `"Default"` or `"Follow Ada"`). */
  defaultLabel?: string;
  /** Optional inherited effort that is incompatible with this model's supported `levels`. */
  incompatibleInheritedEffort?: EffortLevel | string | null;
  /** Human-readable name of the active model. */
  modelName: string;
  /** Called with the chosen effort level, or `null` when reset to default. */
  onChange: (next: EffortLevel | null) => void;
  /** Optional callback when clicking `Switch model ›` to open the full model sheet. */
  onSelectModelClick?: () => void;
  disabled?: boolean;
  /** Visual trigger style: compact chip or full-width hairline form field. */
  variant?: "chip" | "field";
  /** Optional alignment of the desktop popover relative to the trigger. */
  align?: "start" | "end";
  /** Form control id (used by `<label htmlFor={id}>`). */
  id?: string;
  /** Explicit aria-label for triggers without a separate `<label htmlFor>`. */
  ariaLabel?: string;
  /** Optional controlled open state. */
  open?: boolean;
  onOpenChange?: (open: boolean) => void;
}

/**
 * Compact Tuning Popover wrapping the Calibrated Effort Console + Micro-Meter trigger.
 * Used by standalone Effort form fields in Agent Settings, Fallback Chain, and Task Overrides.
 */
export function EffortSliderPopover({
  value,
  levels,
  defaultEffort = null,
  defaultLabel = "Default",
  incompatibleInheritedEffort = null,
  modelName,
  onChange,
  onSelectModelClick,
  disabled = false,
  variant = "field",
  align = "start",
  id,
  ariaLabel,
  open: controlledOpen,
  onOpenChange,
}: EffortSliderPopoverProps) {
  const [uncontrolledOpen, setUncontrolledOpen] = useState(false);
  const open = controlledOpen ?? uncontrolledOpen;
  const setOpen = useCallback(
    (next: boolean) => {
      if (controlledOpen === undefined) setUncontrolledOpen(next);
      onOpenChange?.(next);
    },
    [controlledOpen, onOpenChange],
  );

  useEffect(() => {
    if (disabled && open) {
      setOpen(false);
    }
  }, [disabled, open, setOpen]);

  const isMobile = useIsMobile();
  const triggerRef = useRef<HTMLButtonElement>(null);
  const popoverRef = useRef<HTMLDivElement>(null);

  const close = useCallback(() => setOpen(false), [setOpen]);
  const { portalContainer, placement, resolvedAlign, inContainingBlock } = useAnchoredPopover({
    open,
    onClose: close,
    triggerRef,
    popoverRef,
    preferredWidth: 360,
    preferredMaxHeight: 340,
    align,
    disabled: isMobile,
  });

  const desktopPopoverMounted = open && !isMobile && Boolean(portalContainer);
  const normalizedValue = value && value.trim() !== "" ? value : null;
  const triggerText = normalizedValue ? effortLabel(normalizedValue) : defaultLabel;

  const safeChange = useCallback(
    (next: EffortLevel | null) => {
      if (disabled) return;
      onChange(next);
    },
    [disabled, onChange],
  );

  const compactBody = (
    <div className="ems-compact-shell">
      <div className="ems-compact-head">
        <span className="ems-compact-model" title={modelName}>
          {shortModelLabel(modelName)}
        </span>
        {onSelectModelClick ? (
          <button
            type="button"
            className="ems-compact-switch"
            aria-label={`Switch model (${modelName})`}
            onClick={() => {
              close();
              onSelectModelClick();
            }}
          >
            <span>Switch model</span>
            <ChevronRight className="ems-icon-sm" strokeWidth={1.75} aria-hidden="true" />
          </button>
        ) : null}
      </div>

      <EffortConsole
        value={normalizedValue}
        levels={levels}
        defaultEffort={defaultEffort}
        defaultLabel={defaultLabel}
        incompatibleInheritedEffort={incompatibleInheritedEffort}
        autoFocusSlider={desktopPopoverMounted}
        disabled={disabled}
        onChange={safeChange}
      />
    </div>
  );

  return (
    <>
      {variant === "chip" ? (
        <button
          ref={triggerRef}
          id={id}
          type="button"
          className="ems-effort-standalone-chip"
          data-ems-anchor={open && !isMobile ? "active" : undefined}
          aria-label={ariaLabel ?? `Effort: ${triggerText}`}
          aria-haspopup="dialog"
          aria-expanded={open}
          disabled={disabled}
          onClick={() => setOpen(!open)}
        >
          <EffortMicroMeter levels={levels} value={normalizedValue} defaultEffort={defaultEffort} />
          <span>{triggerText}</span>
          <ChevronDown className="ems-icon-sm" strokeWidth={1.75} aria-hidden="true" />
        </button>
      ) : (
        <button
          ref={triggerRef}
          id={id}
          type="button"
          className="ems-field-trigger"
          data-ems-anchor={open && !isMobile ? "active" : undefined}
          aria-label={ariaLabel}
          aria-haspopup="dialog"
          aria-expanded={open}
          disabled={disabled}
          onClick={() => setOpen(!open)}
        >
          <span className="ems-field-trigger-left">
            <EffortMicroMeter
              levels={levels}
              value={normalizedValue}
              defaultEffort={defaultEffort}
            />
            <span
              className={
                normalizedValue === null
                  ? "ems-field-trigger-text ems-field-trigger-quiet"
                  : "ems-field-trigger-text"
              }
            >
              {triggerText}
            </span>
          </span>
          <ChevronDown className="ems-field-trigger-chevron" strokeWidth={1.75} aria-hidden="true" />
        </button>
      )}

      {isMobile ? (
        <Dialog.Root
          open={open}
          onOpenChange={(next) => {
            if (!next) close();
          }}
        >
          <Dialog.Portal>
            <Dialog.Overlay className="ems-sheet-overlay" />
            <Dialog.Content
              className="ems-sheet"
              onCloseAutoFocus={(e) => {
                e.preventDefault();
                triggerRef.current?.focus();
              }}
            >
              <div className="ems-sheet-handle" aria-hidden="true" />
              <div className="ems-sheet-head">
                <Dialog.Title className="ems-sheet-title">Reasoning effort</Dialog.Title>
                <Dialog.Description className="sr-only">
                  Adjust reasoning effort for {modelName}
                </Dialog.Description>
                <Dialog.Close asChild>
                  <button type="button" className="ems-sheet-close" aria-label="Close">
                    <X className="ems-icon-md" strokeWidth={1.75} aria-hidden="true" />
                  </button>
                </Dialog.Close>
              </div>
              {compactBody}
            </Dialog.Content>
          </Dialog.Portal>
        </Dialog.Root>
      ) : null}

      {desktopPopoverMounted && portalContainer
        ? createPortal(
            <div
              ref={popoverRef}
              role="dialog"
              aria-label="Reasoning effort"
              data-ums-popover="true"
              data-ems-density="compact"
              data-ems-placement={placement}
              data-ems-align={resolvedAlign}
              data-ems-contained={inContainingBlock ? "true" : undefined}
              className="ems-popover"
            >
              {compactBody}
            </div>,
            portalContainer,
          )
        : null}
    </>
  );
}
