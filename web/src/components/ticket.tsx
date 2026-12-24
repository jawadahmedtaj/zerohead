import { ChevronDown } from "lucide-react";
import { useEffect, useId, useRef } from "react";
import type { InputHTMLAttributes, MouseEvent, ReactNode, SelectHTMLAttributes } from "react";
import { Ticked } from "./ui";

/*
 * What a ticket says and asks (DESIGN.md, "Dialogs"): facts, choices and checks. A text field is
 * `Field` with `Input` or `Textarea` from `ui.tsx`, which have no box inside a `Sheet`.
 */

export interface Fact {
  label: string;
  value: ReactNode;
  /** A sentence or more: under its label instead of at the end of the line. */
  long?: boolean;
}

/** Label, dotted leader, value: one line per fact. */
export function Facts({ facts }: { facts: readonly Fact[] }) {
  return (
    <dl className="tk-facts">
      {facts.map((fact) => (
        <div key={fact.label} className={fact.long ? "tk-fact-long" : "tk-fact"}>
          <dt>{fact.label}</dt>
          <dd>{fact.value}</dd>
        </div>
      ))}
    </dl>
  );
}

function isListOpen(select: HTMLSelectElement | null): boolean {
  try {
    return select?.matches(":open") ?? false;
  } catch {
    // A browser that does not know `:open` draws the list itself and keeps its keys.
    return false;
  }
}

function openList(event: MouseEvent<HTMLDivElement>) {
  const select = event.currentTarget.querySelector("select");
  if (!select || select.disabled || select.contains(event.target as Node)) return;
  event.preventDefault();
  select.focus();
  try {
    select.showPicker?.();
  } catch {
    // Not allowed here: the list still has the focus and opens with the keyboard.
  }
}

/** A choice, on a line like the facts. The arrow follows the word, and the whole line opens it. */
export function PickRow({
  label,
  hint,
  id,
  children,
  ...select
}: SelectHTMLAttributes<HTMLSelectElement> & { label: string; hint?: string }) {
  const ownId = useId();
  const selectId = id ?? ownId;
  // A press closes an open list by itself, so the click after it must not open it again.
  const wasOpen = useRef(false);
  return (
    <div className="tk-choice">
      <div
        className="tk-row"
        data-pick=""
        data-disabled={select.disabled || undefined}
        onPointerDown={(e) => {
          wasOpen.current = isListOpen(e.currentTarget.querySelector("select"));
        }}
        onClick={(e) => {
          if (wasOpen.current) e.preventDefault();
          else openList(e);
          wasOpen.current = false;
        }}
      >
        <label htmlFor={selectId}>{label}</label>
        <PickSelect id={selectId} {...select}>
          {children}
        </PickSelect>
      </div>
      {hint ? (
        <p className="tk-hint">
          <Ticked text={hint} />
        </p>
      ) : null}
    </div>
  );
}

/** The select of a choice on its own, for a list whose line already names it. */
export function PickSelect(props: SelectHTMLAttributes<HTMLSelectElement>) {
  const ref = useRef<HTMLSelectElement>(null);
  // Esc closes the open list and nothing else. The dialog listens on the document, so this is
  // heard before it, on the window, and the browser still closes the list.
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape" && isListOpen(ref.current)) event.stopPropagation();
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, []);
  return (
    <span className="tk-pick">
      <select ref={ref} {...props} />
      <ChevronDown aria-hidden="true" />
    </span>
  );
}

/** Another control at the end of a line like the facts: a picker's own button, or a time. */
export function ControlRow({
  label,
  htmlFor,
  children,
}: {
  label: string;
  htmlFor: string;
  children: ReactNode;
}) {
  return (
    <div className="tk-row">
      <label htmlFor={htmlFor}>{label}</label>
      <div className="tk-control">{children}</div>
    </div>
  );
}

export function Check({
  label,
  hint,
  ...input
}: InputHTMLAttributes<HTMLInputElement> & { label: ReactNode; hint?: string }) {
  return (
    <div className="tk-choice">
      <label className="tk-check">
        <input type="checkbox" {...input} />
        <span>{label}</span>
      </label>
      {hint ? <p className="tk-hint tk-check-hint">{hint}</p> : null}
    </div>
  );
}
