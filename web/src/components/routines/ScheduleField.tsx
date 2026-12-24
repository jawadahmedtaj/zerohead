import type { Weekday } from "../../api/types";
import { WEEKDAYS, WEEKDAY_WORDS, type ScheduleDraft } from "../../lib/routines";
import { Pick } from "../agent/AgentLines";
import { Check, ControlRow, PickRow } from "../ticket";

const KINDS: { value: ScheduleDraft["kind"]; label: string }[] = [
  { value: "daily", label: "Every day" },
  { value: "weekdays", label: "On the days I choose" },
  { value: "every_hours", label: "Every few hours" },
];

/**
 * When a routine is due: how often, then the time, the days or the hours. `id` names the first
 * field. With a `label` it is drawn as lines of a dialog.
 */
export function ScheduleField({
  id,
  label,
  draft,
  set,
  busy,
}: {
  id: string;
  label?: string;
  draft: ScheduleDraft;
  set: (draft: ScheduleDraft) => void;
  busy: boolean;
}) {
  const toggle = (day: Weekday) =>
    set({
      ...draft,
      days: draft.days.includes(day) ? draft.days.filter((d) => d !== day) : [...draft.days, day],
    });
  const kinds = KINDS.map((k) => (
    <option key={k.value} value={k.value}>
      {k.label}
    </option>
  ));
  const setKind = (value: string) => set({ ...draft, kind: value as ScheduleDraft["kind"] });
  if (label) {
    return (
      <>
        <PickRow
          label={label}
          id={id}
          aria-label="How often"
          value={draft.kind}
          onChange={(e) => setKind(e.target.value)}
          disabled={busy}
        >
          {kinds}
        </PickRow>
        {draft.kind === "weekdays" ? (
          <fieldset className="tk-days" disabled={busy}>
            <legend className="sr-only">Days</legend>
            {WEEKDAYS.map((day) => (
              <Check
                key={day}
                label={WEEKDAY_WORDS[day]}
                checked={draft.days.includes(day)}
                onChange={() => toggle(day)}
              />
            ))}
          </fieldset>
        ) : null}
        {draft.kind === "every_hours" ? (
          <ControlRow label="Every" htmlFor={`${id}-hours`}>
            <input
              id={`${id}-hours`}
              className="tk-line tk-short"
              type="number"
              inputMode="numeric"
              min={1}
              max={24}
              step={1}
              aria-label="Hours"
              value={draft.hours}
              onChange={(e) => set({ ...draft, hours: e.target.value })}
              disabled={busy}
            />
            hours
          </ControlRow>
        ) : (
          <ControlRow label="At" htmlFor={`${id}-time`}>
            <input
              id={`${id}-time`}
              className="tk-line"
              type="time"
              aria-label="Time"
              value={draft.at}
              onChange={(e) => set({ ...draft, at: e.target.value })}
              disabled={busy}
            />
          </ControlRow>
        )}
      </>
    );
  }
  return (
    <div className="sched">
      <Pick
        id={id}
        aria-label="How often"
        value={draft.kind}
        onChange={(e) => setKind(e.target.value)}
        disabled={busy}
      >
        {kinds}
      </Pick>
      {draft.kind === "weekdays" ? (
        <fieldset className="sched-days" disabled={busy}>
          <legend className="sr-only">Days</legend>
          {WEEKDAYS.map((day) => (
            <label key={day} className="sched-day">
              <input type="checkbox" checked={draft.days.includes(day)} onChange={() => toggle(day)} />
              {WEEKDAY_WORDS[day]}
            </label>
          ))}
        </fieldset>
      ) : null}
      {draft.kind === "every_hours" ? (
        <label className="sched-at">
          Every
          <input
            className="line-input sched-hours"
            type="number"
            inputMode="numeric"
            min={1}
            max={24}
            step={1}
            aria-label="Hours"
            value={draft.hours}
            onChange={(e) => set({ ...draft, hours: e.target.value })}
            disabled={busy}
          />
          hours
        </label>
      ) : (
        <label className="sched-at">
          At
          <input
            className="line-input sched-time"
            type="time"
            aria-label="Time"
            value={draft.at}
            onChange={(e) => set({ ...draft, at: e.target.value })}
            disabled={busy}
          />
        </label>
      )}
    </div>
  );
}
