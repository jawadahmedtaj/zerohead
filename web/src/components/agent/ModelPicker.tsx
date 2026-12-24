import { useMemo } from "react";
import type { AdapterKind, EffortLevel, ModelOption } from "../../api/types";
import { resolveModelOption } from "../../lib/models";
import { UnifiedModelSelector } from "../model/UnifiedModelSelector";

export interface ModelPickerValue {
  value: string;
  other: string | null;
}

export interface ModelPickerProps {
  /** The field for a model of the owner's own: a boxed one unless the caller's fields have no box. */
  otherClassName?: string;
  id: string;
  label: string;
  models: readonly ModelOption[];
  draft: ModelPickerValue;
  onChange: (next: ModelPickerValue) => void;
  /** Harness this catalog belongs to (used for descriptions and favorites persistence). */
  harness?: AdapterKind;
  /** Whether this picker represents OpenRouter models. */
  openrouter?: boolean;
  /** Whether a blank/"Default" option is offered (true for harness models, false for OpenRouter). */
  allowDefault?: boolean;
  /** Optional custom label for the Default option. */
  defaultLabel?: string;
  placeholder?: string;
  disabled?: boolean;
  /** Quiet caption under the picker (e.g. subscription source + updated time, or fallback notice). */
  caption?: string;
  onRefresh?: () => void;
  refreshing?: boolean;
  /** Optional filter for options that the server would refuse (e.g. Pi + OpenRouter). */
  filterOption?: (id: string) => boolean;
  /** Optional paired effort state for docked Effort Console. */
  effort?: EffortLevel | string | null;
  showEffortPane?: boolean;
  onEffortChange?: (next: EffortLevel | null) => void;
  /** Atomic combined callback when the user commits (model, effort) in one click from the docked Effort Console. */
  onModelAndEffortChange?: (next: ModelPickerValue, effort: EffortLevel | null) => void;
  ariaInvalid?: boolean;
  ariaDescribedBy?: string;
}

/**
 * Unified model selector for agent creation, agent settings, and fallback chains.
 * Uses `UnifiedModelSelector` for all catalog sizes with descriptions, instant search,
 * favorites, `Older models ›` disclosure, `Other model…`, and catalog caption + Refresh.
 */
export function ModelPicker({
  id,
  label,
  models,
  draft,
  onChange,
  harness = "claude_code",
  openrouter = false,
  allowDefault = true,
  defaultLabel,
  placeholder,
  disabled = false,
  caption,
  onRefresh,
  refreshing = false,
  filterOption,
  effort,
  showEffortPane = false,
  onEffortChange,
  onModelAndEffortChange,
  ariaInvalid,
  ariaDescribedBy,
  otherClassName = "line-input line-mono",
}: ModelPickerProps) {
  const visibleModels = useMemo(
    () => (filterOption ? models.filter((m) => filterOption(m.id)) : [...models]),
    [models, filterOption],
  );

  const isCustomValue = useMemo(
    () => draft.value !== "" && resolveModelOption(draft.value, visibleModels) === null,
    [draft.value, visibleModels],
  );

  const otherInput =
    draft.other !== null ? (
      <>
        <label className="line-sub" htmlFor={`${id}-other`}>
          Other model
        </label>
        <input
          id={`${id}-other`}
          className={otherClassName}
          type="text"
          placeholder={placeholder}
          autoComplete="off"
          autoCapitalize="off"
          spellCheck={false}
          autoFocus
          value={draft.other}
          onChange={(e) => onChange({ ...draft, other: e.target.value })}
          disabled={disabled}
        />
      </>
    ) : null;

  const captionRow =
    caption || onRefresh ? (
      <div className="model-caption">
        {caption ? <span>{caption}</span> : null}
        {onRefresh ? (
          <button
            type="button"
            className="line-link"
            onClick={onRefresh}
            disabled={disabled || refreshing}
          >
            {refreshing ? "Refreshing…" : "Refresh"}
          </button>
        ) : null}
      </div>
    ) : null;

  const effectiveDraftValue = draft.other !== null ? draft.other : draft.value;

  return (
    <div className="model-combo">
      <UnifiedModelSelector
        id={id}
        label={label}
        harness={harness}
        models={visibleModels}
        value={effectiveDraftValue}
        isOther={draft.other !== null}
        effort={effort}
        showEffortPane={showEffortPane}
        allowDefault={allowDefault}
        defaultLabel={defaultLabel}
        allowOther
        openrouter={openrouter}
        disabled={disabled}
        variant="field"
        align="start"
        ariaInvalid={ariaInvalid}
        ariaDescribedBy={ariaDescribedBy}
        onEffortChange={
          onModelAndEffortChange || onEffortChange
            ? (nextEffort) => {
                if (onModelAndEffortChange) {
                  onModelAndEffortChange(draft, nextEffort);
                } else {
                  onEffortChange?.(nextEffort);
                }
              }
            : undefined
        }
        onSelect={(selection) => {
          if (selection.other) {
            onChange({
              value: draft.value,
              other: draft.other !== null ? draft.other : isCustomValue ? draft.value : "",
            });
            return;
          }
          const nextDraft: ModelPickerValue = { value: selection.modelId, other: null };
          if (selection.effort !== undefined && onModelAndEffortChange) {
            onModelAndEffortChange(nextDraft, selection.effort);
            return;
          }
          onChange(nextDraft);
          if (selection.effort !== undefined && onEffortChange) {
            onEffortChange(selection.effort);
          }
        }}
      />
      {otherInput}
      {captionRow}
    </div>
  );
}
