import { useEffect, useId, useRef, useState, type FormEvent, type ReactNode } from "react";
import type { LucideIcon } from "lucide-react";
import { useInstanceSettings, useUpdateInstanceSettings } from "../api/hooks";
import { useApi } from "../api/provider";
import type { InstanceSettings, InstanceSettingsUpdateParams, MaxRunsSource } from "../api/types";
import { refusalWords } from "./UpdatesCard";
import { Button, Card, Input } from "./ui";

/** One run limit of the install as the card needs it. */
export interface RunLimit {
  value: number;
  defaultValue: number;
  min: number;
  max: number;
  source: MaxRunsSource;
}

interface RunLimitCardProps {
  /** The card's anchor; its test ids start with it. */
  id: string;
  icon: LucideIcon;
  title: string;
  label: string;
  /** What lowering or raising it does. */
  note: string;
  flag: string;
  variable: string;
  describe: (value: number) => string;
  read: (settings: InstanceSettings) => RunLimit;
  params: (value: number) => InstanceSettingsUpdateParams;
  /** What is used of the limit in effect, drawn under the editor. */
  usage?: (limit: number) => ReactNode;
}

/**
 * One install-wide run limit in Settings → General. Remote sessions (hosted Connect or a remembered
 * computer) and servers started with the limit's flag or variable see it read-only.
 */
export function RunLimitCard({
  id,
  icon: Icon,
  title,
  label,
  note,
  flag,
  variable,
  describe,
  read,
  params,
  usage,
}: RunLimitCardProps) {
  const { hosted, isRemote } = useApi();
  const settings = useInstanceSettings();
  const update = useUpdateInstanceSettings();
  const inputId = useId();
  const hintId = useId();
  const errorId = useId();
  const lock = useRef(false);
  const [draft, setDraft] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);

  const current = settings.data ? read(settings.data) : undefined;
  useEffect(() => {
    setDraft(null);
    setProblem(null);
  }, [current?.value, current?.source]);

  const mayChange = !hosted && !isRemote;
  const overriddenBy =
    current?.source === "flag"
      ? `${flag} flag`
      : current?.source === "env"
        ? `${variable} environment variable`
        : null;
  const readOnly = !mayChange || overriddenBy !== null;
  const value = draft ?? (current ? String(current.value) : "");
  const isUnchanged = current !== undefined && value.trim() === String(current.value);

  async function handleSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!current || readOnly || lock.current) return;

    const trimmed = value.trim();
    if (!/^\d+$/.test(trimmed)) {
      setProblem(
        `Enter a whole number from ${current.min} to ${current.max}.`,
      );
      return;
    }
    const parsed = Number(trimmed);
    if (
      !Number.isSafeInteger(parsed) ||
      parsed < current.min ||
      parsed > current.max
    ) {
      setProblem(
        `Enter a whole number from ${current.min} to ${current.max}.`,
      );
      return;
    }
    if (parsed === current.value) return;

    lock.current = true;
    setBusy(true);
    setProblem(null);
    try {
      await update.mutateAsync(params(parsed));
      setDraft(null);
    } catch (error) {
      setProblem(refusalWords(error));
    } finally {
      lock.current = false;
      setBusy(false);
    }
  }

  return (
    <Card id={id} className="space-y-3 p-4" data-testid={`${id}-card`}>
      <h2 className="flex items-center gap-2 text-sm font-semibold text-[var(--text)]">
        <Icon className="h-4 w-4 text-[var(--text-muted)]" aria-hidden="true" />
        {title}
      </h2>
      {current ? (
        readOnly ? (
          <>
            <p className="text-sm text-[var(--text)]" data-testid={`${id}-value`}>
              {describe(current.value)}
              {current.source === "default" ? " (default)" : ""}
              {current.source === "setting" ? " (saved)" : ""}
            </p>
            <p className="text-xs text-[var(--text-secondary)]">
              Default is {current.defaultValue} (allowed range: {current.min}–
              {current.max}). {note}
            </p>
            {overriddenBy ? (
              <p
                className="text-xs text-[var(--text-secondary)]"
                data-testid={`${id}-override`}
              >
                Overridden by the {overriddenBy} for this server process. The saved setting cannot
                be changed while this override is active.
              </p>
            ) : null}
            {!mayChange ? (
              <p className="text-xs text-[var(--text-secondary)]" data-testid={`${id}-remote`}>
                Change this on the computer itself.
              </p>
            ) : null}
          </>
        ) : (
          <form onSubmit={(event) => void handleSubmit(event)} className="space-y-2.5" noValidate>
            <div className="space-y-1.5">
              <label htmlFor={inputId} className="block text-sm text-[var(--text)]">
                {label}
              </label>
              <div className="flex flex-wrap items-center gap-2">
                <Input
                  id={inputId}
                  type="number"
                  inputMode="numeric"
                  min={current.min}
                  max={current.max}
                  step={1}
                  value={value}
                  disabled={busy}
                  aria-invalid={problem ? true : undefined}
                  aria-describedby={problem ? `${hintId} ${errorId}` : hintId}
                  onChange={(event) => {
                    setDraft(event.target.value);
                    if (problem) setProblem(null);
                  }}
                  className="w-28"
                />
                <Button type="submit" variant="primary" size="sm" disabled={busy || isUnchanged}>
                  {busy ? "Saving…" : "Save"}
                </Button>
              </div>
            </div>
            <p id={hintId} className="text-xs text-[var(--text-secondary)]">
              Default is {current.defaultValue} ({current.min}–{current.max}). {note}
            </p>
            {problem ? (
              <p
                id={errorId}
                role="alert"
                className="text-xs text-[var(--text)]"
                data-testid={`${id}-problem`}
              >
                {problem}
              </p>
            ) : null}
          </form>
        )
      ) : (
        <p className="text-xs text-[var(--text-secondary)]">
          {settings.isError ? "Could not read this setting." : "Loading this setting."}
        </p>
      )}
      {current && usage ? usage(current.value) : null}
    </Card>
  );
}
