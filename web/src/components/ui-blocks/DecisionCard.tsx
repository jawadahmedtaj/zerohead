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
import { formatDecisionAnswerValue, summarizeDecisionAnswers, unicodeCharCount } from "./format";

export type UiBlockScope =
  | { kind: "old_chat" }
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

function initialValues(fields: ReadonlyArray<DecisionField>): Map<string, DecisionAnswer> {
  const init = new Map<string, DecisionAnswer>();
  for (const field of fields) {
    switch (field.input) {
      case "single_choice":
        if (field.default_value !== null && field.default_value !== undefined) {
          init.set(field.key, field.default_value);
        }
        break;
      case "multi_choice":
        init.set(field.key, []);
        break;
      case "text":
        init.set(field.key, "");
        break;
      case "toggle":
        init.set(field.key, field.default_value);
        break;
    }
  }
  return init;
}

function setAnswerProp(target: DecisionAnswers, key: string, value: DecisionAnswer): void {
  Object.defineProperty(target, key, {
    value,
    enumerable: true,
    writable: true,
    configurable: true,
  });
}

export function DecisionCard({ block, payload, scope, now }: DecisionCardProps) {
  const idPrefix = useId();
  const resolveCompany = useResolveUiBlock();
  const resolveChat = useResolveStandaloneChatUiBlock();
  const [values, setValues] = useState<Map<string, DecisionAnswer>>(() =>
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
                {payload.fields.map((field, idx) => (
                  <div key={`${idx}-${field.key}`} className="ui-block-answer-row">
                    <dt>{field.label}</dt>
                    <dd>
                      {formatDecisionAnswerValue(
                        field,
                        Object.prototype.hasOwnProperty.call(submittedAnswers, field.key)
                          ? submittedAnswers[field.key]
                          : undefined,
                      )}
                    </dd>
                  </div>
                ))}
              </dl>
            ) : null}
          </div>
        </details>
      </article>
    );
  }

  if (scope.kind === "old_chat") {
    return (
      <article className="ui-block-card" data-kind="decision_card" data-testid={`ui-block-${block.id}`}>
        <h3 className="ui-block-title">{payload.title}</h3>
        {payload.summary && <p className="ui-block-summary">{payload.summary}</p>}
        {payload.fields.map((field) => (
          <p key={field.key}>
            {field.label}
            {"options" in field && ` — ${field.options.map((option) => option.label).join(", ")}`}
          </p>
        ))}
        <p className="ui-block-meta">Unanswered</p>
      </article>
    );
  }

  function validateAndBuildAnswers(): { ok: true; answers: DecisionAnswers } | { ok: false; message: string } {
    const answers: DecisionAnswers = {};
    for (const field of payload.fields) {
      const raw = values.get(field.key);
      switch (field.input) {
        case "single_choice": {
          const picked = typeof raw === "string" ? raw : undefined;
          if (picked === undefined || !field.options.some((opt) => opt.value === picked)) {
            if (field.required) {
              return { ok: false, message: `Choose an option for “${field.label}”.` };
            }
            continue;
          }
          // Preserve opaque option value verbatim (e.g. leading/trailing whitespace).
          setAnswerProp(answers, field.key, picked);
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
          setAnswerProp(answers, field.key, picked);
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
          if (unicodeCharCount(text) > cap) {
            return {
              ok: false,
              message: `“${field.label}” must be ${cap} characters or fewer.`,
            };
          }
          setAnswerProp(answers, field.key, trimmed);
          break;
        }
        case "toggle": {
          setAnswerProp(answers, field.key, raw === true);
          break;
        }
      }
    }
    return { ok: true, answers };
  }

  async function handleSubmit(e: FormEvent) {
    e.preventDefault();
    if (pending || scope.kind === "old_chat") return;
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
    if (pending || scope.kind === "old_chat") return;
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
    setValues((prev) => {
      const updated = new Map(prev);
      updated.set(key, next);
      return updated;
    });
    if (error) setError(null);
  }

  function toggleMultiChoice(key: string, optionValue: string) {
    setValues((prev) => {
      const updated = new Map(prev);
      const raw = prev.get(key);
      const current = Array.isArray(raw) ? (raw as string[]) : [];
      const exists = current.includes(optionValue);
      updated.set(
        key,
        exists ? current.filter((v) => v !== optionValue) : [...current, optionValue],
      );
      return updated;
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
        {payload.fields.map((field, fieldIndex) => {
          const fieldId = `${idPrefix}-f${fieldIndex}`;
          if (field.input === "single_choice") {
            const raw = values.get(field.key);
            const current = typeof raw === "string" ? raw : undefined;
            return (
              <fieldset key={`${fieldIndex}-${field.key}`} className="ui-block-fieldset">
                <legend className="ui-block-field-label">
                  <span>{field.label}</span>
                  {field.required ? <span className="ui-block-required">Required</span> : null}
                </legend>
                <div className="ui-block-options">
                  {field.options.map((opt, optIndex) => {
                    const checked = current === opt.value;
                    return (
                      <label
                        key={`${optIndex}-${opt.value}`}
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
            const raw = values.get(field.key);
            const current = Array.isArray(raw) ? (raw as string[]) : [];
            return (
              <fieldset key={`${fieldIndex}-${field.key}`} className="ui-block-fieldset">
                <legend className="ui-block-field-label">
                  <span>{field.label}</span>
                  {field.required ? <span className="ui-block-required">Required</span> : null}
                </legend>
                <div className="ui-block-options">
                  {field.options.map((opt, optIndex) => {
                    const checked = current.includes(opt.value);
                    return (
                      <label
                        key={`${optIndex}-${opt.value}`}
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
            const raw = values.get(field.key);
            const textVal = typeof raw === "string" ? raw : "";
            const cap = field.max_len ?? DEFAULT_TEXT_MAX_LEN;
            const charCount = unicodeCharCount(textVal);
            return (
              <div key={`${fieldIndex}-${field.key}`} className="ui-block-fieldset">
                <label className="ui-block-field-label" htmlFor={fieldId}>
                  <span>{field.label}</span>
                  {field.required ? <span className="ui-block-required">Required</span> : null}
                </label>
                {field.multiline ? (
                  <textarea
                    id={fieldId}
                    className="ui-block-textarea"
                    rows={3}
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
                    placeholder={field.placeholder ?? undefined}
                    value={textVal}
                    disabled={pending}
                    onChange={(e) => setFieldValue(field.key, e.target.value)}
                  />
                )}
                <span className="ui-block-char-count" aria-live="polite">
                  {charCount} / {cap}
                </span>
              </div>
            );
          }

          const checked = values.get(field.key) === true;
          return (
            <label key={`${fieldIndex}-${field.key}`} className="ui-block-toggle-row" htmlFor={fieldId}>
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
