import { useLayoutEffect } from "react";

/**
 * A step of the dialog can take the button away that has the focus. Then it goes to the first
 * button of the next step, instead of to the dialog as a whole.
 */
export function useKeepFocus(step: string): void {
  useLayoutEffect(() => {
    const active = document.activeElement;
    if (active && active !== document.body && !active.matches(".tk")) return;
    document.querySelector<HTMLElement>(".tk-stub :is(a, button):not(:disabled)")?.focus();
  }, [step]);
}
