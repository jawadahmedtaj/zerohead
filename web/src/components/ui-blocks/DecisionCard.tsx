import { useId, useMemo, useState } from "react";
import type { FormEvent } from "react";
import { ChevronRight } from "lucide-react";
import {
  useResolveStandaloneChatUiBlock,
  useResolveUiBlock,
} from "../../api/hooks";
import type {
  CompanyId,
  DecisionAnswer,
  DecisionAnswers,
  DecisionField,
  StandaloneChatId,
  StandaloneChatUiBlockRecord,
  UiBlockPayload,
  UiBlockRecord,
} from "../../api/types";
import { agoWords } from "../../lib/agentsState";
import { formatErrorMessage } from "../../lib/errors";
import { formatDecisionAnswerValue, summarizeDecisionAnswers } from "./format";

export type UiBlockScope =
  | { kind: "company"; companyId: CompanyId }
  | { kind: "standalone_chat"; chatId: StandaloneChatId };

type DecisionPayload = Extract<UiBlockPayload, { kind: "decision_card" }>;

export interface DecisionCardProps {
  block: UiBlockRecord | StandaloneChatUiBlockRecord;
  payload: DecisionPayload;
  scope: UiBlockScope;
  now: number;
}

const DEFAULT_TEXT_MAX_LEN = 2000;

function initialValues(fields: ReadonlyArray<DecisionField>): Record<string, DecisionAnswer> {
  const init: Record<string, DecisionAnswer> = {};
  for (const field of fields) {
    switch (field.input) {
      case "single_choice":
        init[field.key] = field.default_value ?? "";
        break;
      case "multi_choice":
        init[field.key] = [];
        break;
      case "text":
        init[field.key] = "";
        break;
      case "toggle":
        init[field.key] = field.default_value;
        break;
    }
  }
  return init;
}

export function DecisionCard({ block, payload, scope, now }: DecisionCardProps) {
  const idPrefix = useId();
  const resolveCompany = useResolveUiBlock();
  const resolveChat = useResolveStandaloneChatUiBlock();
  const [values, setValues] = useState<Record<string, DecisionAnswer>>(() =>
    initialValues(payload.fields),
  );
  const [error, setError] = useState<string | null>(null);

  const pending = resolveCompany.isPending || resolveChat.isPending;
  const isActive = block.status === "active";

  const submittedAnswers = useMemo<DecisionAnswers | undefined>(() => {
    if (block.resolution?.action === "submit") {
      return block.resolution.answers;
    }
    return undefined;
  }, [block.resolution]);

  if (!isActive) {
    const stamp = block.resolved_at ? agoWords(block.resolved_at, now) : null;
    const summaryLabel =
      block.status === "resolved"
        ? summarizeDecisionAnswers(payload.fields, submittedAnswers)
        : block.status === "dismissed"
          ? "Dismissed"
          : "Expired";
    const oneLine = stamp ? `${summaryLabel} · ${stamp}` : summaryLabel;

    return (
      <article
        className="ui-block-card"
        data-kind="decision_card"
        data-status={block.status}
        data-collapsed="true"
        data-testid={`ui-block-${block.id}`}
      >
        <div className="ui-block-collapsed-row">
          <p className="ui-block-collapsed-text">{oneLine}</p>
        </div>
        <details className="ui-block-details ui-block-details-inline">
          <summary>
            <ChevronRight className="h-3.5 w-3.5" aria-hidden="true" />
            <span>Details</span>
          </summary>
          <div className="ui-block-details-body">
            <strong>{payload.title}</strong>
            {payload.summary ? <p className="ui-block-summary">{payload.summary}</p> : null}
            {submittedAnswers ? (
              <dl className="ui-block-answer-dl">
                {payload.fields.map((field) => (
                  <div key={field.key} className="ui-block-answer-row">
                    <dt>{field.label}</dt>
                    <dd>{formatDecisionAnswerValue(field, submittedAnswers[field.key])}</dd>
                  </div>
                ))}
              </dl>
            ) : null}
          </div>
        </details>
      </article>
    );
  }

  function validateAndBuildAnswers(): { ok: true; answers: DecisionAnswers } | { ok: false; message: string } {
    const answers: DecisionAnswers = {};
    for (const field of payload.fields) {
      const raw = values[field.key];
      switch (field.input) {
        case "single_choice": {
          const picked = typeof raw === "string" ? raw.trim() : "";
          if (!picked) {
            if (field.required) {
              return { ok: false, message: `Choose an option for “${field.label}”.` };
            }
            continue;
          }
          answers[field.key] = picked;
          break;
        }
        case "multi_choice": {
          const picked = Array.isArray(raw) ? raw : [];
          if (picked.length === 0) {
            if (field.required) {
              return { ok: false, message: `Select at least one option for “${field.label}”.` };
            }
            continue;
          }
          answers[field.key] = picked;
          break;
        }
        case "text": {
          const text = typeof raw === "string" ? raw : "";
          const trimmed = text.trim();
          const cap = field.max_len ?? DEFAULT_TEXT_MAX_LEN;
          if (!trimmed) {
            if (field.required) {
              return { ok: false, message: `Enter a response for “${field.label}”.` };
            }
            continue;
          }
          if (text.length > cap) {
            return {
              ok: false,
              message: `“${field.label}” must be ${cap} characters or fewer.`,
            };
          }
          answers[field.key] = trimmed;
          break;
        }
        case "toggle": {
          answers[field.key] = raw === true;
          break;
        }
      }
    }
    return { ok: true, answers };
  }

  async function handleSubmit(e: FormEvent) {
    e.preventDefault();
    if (pending) return;
    const validated = validateAndBuildAnswers();
    if (!validated.ok) {
      setError(validated.message);
      return;
    }
    setError(null);
    try {
      if (scope.kind === "company") {
        await resolveCompany.mutateAsync({
          company_id: scope.companyId,
          block_id: block.id,
          action: "submit",
          answers: validated.answers,
        });
      } else {
        await resolveChat.mutateAsync({
          chat_id: scope.chatId,
          block_id: block.id,
          action: "submit",
          answers: validated.answers,
        });
      }
    } catch (err) {
      setError(formatErrorMessage(err, "Could not send your answer."));
    }
  }

  async function handleDismiss() {
    if (pending) return;
    setError(null);
    try {
      if (scope.kind === "company") {
        await resolveCompany.mutateAsync({
          company_id: scope.companyId,
          block_id: block.id,
          action: "dismiss",
        });
      } else {
        await resolveChat.mutateAsync({
          chat_id: scope.chatId,
          block_id: block.id,
          action: "dismiss",
        });
      }
    } catch (err) {
      setError(formatErrorMessage(err, "Could not dismiss this card."));
    }
  }

  function setFieldValue(key: string, next: DecisionAnswer) {
    setValues((prev) => ({ ...prev, [key]: next }));
    if (error) setError(null);
  }

  function toggleMultiChoice(key: string, optionValue: string) {
    setValues((prev) => {
      const current = Array.isArray(prev[key]) ? (prev[key] as string[]) : [];
      const exists = current.includes(optionValue);
      return {
        ...prev,
        [key]: exists ? current.filter((v) => v !== optionValue) : [...current, optionValue],
      };
    });
    if (error) setError(null);
  }

  return (
    <article
      className="ui-block-card"
      data-kind="decision_card"
      data-status={block.status}
      data-waiting="true"
      data-testid={`ui-block-${block.id}`}
    >
      <div className="ui-block-head">
        <span className="ui-block-eyebrow">
          <span className="ui-block-dot" data-tone="waiting" aria-hidden="true" />
          Decision needed
        </span>
        <h3 className="ui-block-title">{payload.title}</h3>
        {payload.summary ? <p className="ui-block-summary">{payload.summary}</p> : null}
      </div>

      <form className="ui-block-fields" onSubmit={(e) => void handleSubmit(e)} noValidate>
        {payload.fields.map((field) => {
          const fieldId = `${idPrefix}-${field.key}`;
          if (field.input === "single_choice") {
            const current = typeof values[field.key] === "string" ? (values[field.key] as string) : "";
            return (
              <fieldset key={field.key} className="ui-block-fieldset">
                <legend className="ui-block-field-label">
                  <span>{field.label}</span>
                  {field.required ? <span className="ui-block-required">Required</span> : null}
                </legend>
                <div className="ui-block-options">
                  {field.options.map((opt) => {
                    const checked = current === opt.value;
                    return (
                      <label
                        key={opt.value}
                        className="ui-block-option"
                        data-checked={checked ? "true" : undefined}
                      >
                        <input
                          type="radio"
                          name={fieldId}
                          value={opt.value}
                          checked={checked}
                          disabled={pending}
                          onChange={() => setFieldValue(field.key, opt.value)}
                        />
                        <span className="ui-block-option-copy">
                          <span className="ui-block-option-label">{opt.label}</span>
                          {opt.hint ? <span className="ui-block-option-hint">{opt.hint}</span> : null}
                        </span>
                      </label>
                    );
                  })}
                </div>
              </fieldset>
            );
          }

          if (field.input === "multi_choice") {
            const current = Array.isArray(values[field.key]) ? (values[field.key] as string[]) : [];
            return (
              <fieldset key={field.key} className="ui-block-fieldset">
                <legend className="ui-block-field-label">
                  <span>{field.label}</span>
                  {field.required ? <span className="ui-block-required">Required</span> : null}
                </legend>
                <div className="ui-block-options">
                  {field.options.map((opt) => {
                    const checked = current.includes(opt.value);
                    return (
                      <label
                        key={opt.value}
                        className="ui-block-option"
                        data-checked={checked ? "true" : undefined}
                      >
                        <input
                          type="checkbox"
                          value={opt.value}
                          checked={checked}
                          disabled={pending}
                          onChange={() => toggleMultiChoice(field.key, opt.value)}
                        />
                        <span className="ui-block-option-copy">
                          <span className="ui-block-option-label">{opt.label}</span>
                          {opt.hint ? <span className="ui-block-option-hint">{opt.hint}</span> : null}
                        </span>
                      </label>
                    );
                  })}
                </div>
              </fieldset>
            );
          }

          if (field.input === "text") {
            const textVal = typeof values[field.key] === "string" ? (values[field.key] as string) : "";
            const cap = field.max_len ?? DEFAULT_TEXT_MAX_LEN;
            return (
              <div key={field.key} className="ui-block-fieldset">
                <label className="ui-block-field-label" htmlFor={fieldId}>
                  <span>{field.label}</span>
                  {field.required ? <span className="ui-block-required">Required</span> : null}
                </label>
                {field.multiline ? (
                  <textarea
                    id={fieldId}
                    className="ui-block-textarea"
                    rows={3}
                    maxLength={cap}
                    placeholder={field.placeholder ?? undefined}
                    value={textVal}
                    disabled={pending}
                    onChange={(e) => setFieldValue(field.key, e.target.value)}
                  />
                ) : (
                  <input
                    id={fieldId}
                    type="text"
                    className="ui-block-input"
                    maxLength={cap}
                    placeholder={field.placeholder ?? undefined}
                    value={textVal}
                    disabled={pending}
                    onChange={(e) => setFieldValue(field.key, e.target.value)}
                  />
                )}
                <span className="ui-block-char-count" aria-live="polite">
                  {textVal.length} / {cap}
                </span>
              </div>
            );
          }

          const checked = values[field.key] === true;
          return (
            <label key={field.key} className="ui-block-toggle-row" htmlFor={fieldId}>
              <span className="ui-block-option-label">{field.label}</span>
              <input
                id={fieldId}
                type="checkbox"
                checked={checked}
                disabled={pending}
                onChange={(e) => setFieldValue(field.key, e.target.checked)}
              />
            </label>
          );
        })}

        {error ? (
          <p className="ui-block-error" role="alert">
            {error}
          </p>
        ) : null}

        <div className="ui-block-actions">
          <button type="submit" className="btn btn-main" disabled={pending}>
            {pending ? "Sending…" : payload.submit_label || "Send answer"}
          </button>
          <button
            type="button"
            className="btn btn-plain"
            disabled={pending}
            onClick={() => void handleDismiss()}
          >
            Dismiss
          </button>
        </div>
      </form>
    </article>
  );
}
