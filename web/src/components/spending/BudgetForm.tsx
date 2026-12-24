import { useId, useState, type FormEvent } from "react";
import { useDeleteBudget, useSetBudget } from "../../api/hooks";
import type { AgentId, Budget, CompanyId, TeamId } from "../../api/types";
import { formatErrorMessage } from "../../lib/errors";
import { formatMoneyE7, formatPlainDollars, parseDollarsToE7 } from "../../lib/money";
import { SheetStub } from "../Sheet";
import { Check } from "../ticket";
import { Button, Field, Input, intoView } from "../ui";

interface FieldErrors {
  limit?: string;
  warn?: string;
  reservation?: string;
}

/**
 * Sets, changes or removes one monthly budget. Everything typed stays in the form until the
 * save works, so a failed save never loses it.
 */
export function BudgetForm({
  companyId,
  scope,
  agentId,
  teamId,
  subject,
  budget,
  onDone,
}: {
  companyId: CompanyId;
  scope: "company" | "agent" | "team";
  agentId?: AgentId;
  teamId?: TeamId;
  /** Who the budget is for, e.g. "the company" or "Ada". */
  subject: string;
  budget: Budget | undefined;
  onDone: () => void;
}) {
  const setBudget = useSetBudget();
  const deleteBudget = useDeleteBudget();

  const [limit, setLimit] = useState(budget ? formatPlainDollars(budget.limit_e7) : "");
  const [warn, setWarn] = useState(String(budget?.warn_percent ?? 80));
  const [hardStop, setHardStop] = useState(budget?.hard_stop ?? true);
  const [reservation, setReservation] = useState(
    budget ? formatPlainDollars(budget.reservation_e7) : "0.50",
  );
  const [errors, setErrors] = useState<FieldErrors>({});
  const [formError, setFormError] = useState<string | null>(null);
  const [confirmRemove, setConfirmRemove] = useState(false);

  const formId = useId();
  const removeNoteId = useId();
  const busy = setBudget.isPending || deleteBudget.isPending;

  async function onSubmit(event: FormEvent) {
    event.preventDefault();
    setFormError(null);
    const next: FieldErrors = {};

    const parsedLimit = parseDollarsToE7(limit);
    if (!parsedLimit.ok) next.limit = parsedLimit.error;

    const parsedReservation = parseDollarsToE7(reservation);
    if (!parsedReservation.ok) next.reservation = parsedReservation.error;

    const warnText = warn.trim();
    const warnPercent = /^\d{1,3}$/.test(warnText) ? Number(warnText) : NaN;
    if (!(warnPercent >= 1 && warnPercent <= 100)) {
      next.warn = "Enter a whole number from 1 to 100.";
    }

    setErrors(next);
    if (!parsedLimit.ok || !parsedReservation.ok || next.warn) return;

    try {
      await setBudget.mutateAsync({
        company_id: companyId,
        scope,
        ...(scope === "agent" && agentId ? { agent_id: agentId } : {}),
        ...(scope === "team" && teamId ? { team_id: teamId } : {}),
        limit_e7: parsedLimit.e7,
        warn_percent: warnPercent,
        hard_stop: hardStop,
        reservation_e7: parsedReservation.e7,
      });
      onDone();
    } catch (err) {
      setFormError(
        `${formatErrorMessage(err, "Could not save the budget.")} Nothing was changed; what you typed is still here.`,
      );
    }
  }

  async function onRemove() {
    if (!budget) return;
    setFormError(null);
    try {
      await deleteBudget.mutateAsync({ company_id: companyId, budget_id: budget.id });
      onDone();
    } catch (err) {
      setFormError(
        `${formatErrorMessage(err, "Could not remove the budget.")} The budget is unchanged.`,
      );
    }
  }

  return (
    <form id={formId} onSubmit={(e) => void onSubmit(e)} noValidate>
      <p className="tk-lead">
        A monthly limit on what {subject} may spend. Months start and end at 00:00 UTC.
        {budget ? ` Now: ${formatMoneyE7(budget.limit_e7)} a month.` : ""}
      </p>

      <Field
        label="Monthly limit (dollars)"
        htmlFor="budget-limit"
        hint="Only priced usage counts. Usage with no price reported is never added in."
        error={errors.limit}
      >
        <Input
          id="budget-limit"
          inputMode="decimal"
          autoComplete="off"
          placeholder="25.00"
          value={limit}
          onChange={(e) => {
            setLimit(e.target.value);
            setErrors((prev) => ({ ...prev, limit: undefined }));
          }}
          aria-invalid={Boolean(errors.limit)}
          disabled={busy}
        />
      </Field>

      <Field
        label="Warn at (percent of the limit)"
        htmlFor="budget-warn"
        hint="One warning is recorded and you get a notification when spend reaches this point."
        error={errors.warn}
      >
        <Input
          id="budget-warn"
          inputMode="numeric"
          autoComplete="off"
          value={warn}
          onChange={(e) => {
            setWarn(e.target.value);
            setErrors((prev) => ({ ...prev, warn: undefined }));
          }}
          aria-invalid={Boolean(errors.warn)}
          disabled={busy}
        />
      </Field>

      <Check
        label="Stop runs when the limit is reached"
        hint={
          hardStop
            ? "Agents under this budget are held and start no new run until the month rolls over or you raise the limit. A run already going finishes."
            : "Off: reaching the limit only warns. Nothing is held."
        }
        checked={hardStop}
        onChange={(e) => setHardStop(e.target.checked)}
        disabled={busy}
      />

      <Field
        label="Held back per run (dollars)"
        htmlFor="budget-reservation"
        hint="A run starts only if spend so far plus this amount still fits under the limit. It is a safety margin, not a charge."
        error={errors.reservation}
      >
        <Input
          id="budget-reservation"
          inputMode="decimal"
          autoComplete="off"
          value={reservation}
          onChange={(e) => {
            setReservation(e.target.value);
            setErrors((prev) => ({ ...prev, reservation: undefined }));
          }}
          aria-invalid={Boolean(errors.reservation)}
          disabled={busy}
        />
      </Field>

      {confirmRemove ? (
        <>
          <p id={removeNoteId} ref={intoView} className="tk-say">
            This removes the monthly limit on what {subject} may spend. Agents it holds can run
            again. Any other budget still applies.
          </p>
          <SheetStub
            key="remove"
            error={formError}
            out={
              <Button
                variant="ghost"
                autoFocus
                aria-describedby={removeNoteId}
                disabled={busy}
                onClick={() => setConfirmRemove(false)}
              >
                Keep budget
              </Button>
            }
          >
            <Button
              variant="danger"
              aria-describedby={removeNoteId}
              disabled={busy}
              onClick={() => void onRemove()}
            >
              {deleteBudget.isPending ? "Removing…" : "Confirm remove"}
            </Button>
          </SheetStub>
        </>
      ) : (
        <SheetStub
          key="save"
          error={formError}
          out={
            <Button variant="ghost" disabled={busy} onClick={onDone}>
              Cancel
            </Button>
          }
          more={
            budget ? (
              <Button variant="ghost" disabled={busy} onClick={() => setConfirmRemove(true)}>
                Remove budget
              </Button>
            ) : null
          }
        >
          <Button type="submit" form={formId} variant="primary" disabled={busy}>
            {setBudget.isPending ? "Saving…" : budget ? "Save budget" : "Set budget"}
          </Button>
        </SheetStub>
      )}
    </form>
  );
}
