import { useSyncExternalStore } from "react";

/** The shell's phone layout (`shell.css`): no sidebar, the sections in a bar at the bottom. */
const PHONE = "(max-width: 599.98px)";

function query(): MediaQueryList | null {
  return typeof window !== "undefined" && typeof window.matchMedia === "function"
    ? window.matchMedia(PHONE)
    : null;
}

function subscribe(changed: () => void): () => void {
  const media = query();
  media?.addEventListener?.("change", changed);
  return () => media?.removeEventListener?.("change", changed);
}

export function usePhone(): boolean {
  return useSyncExternalStore(subscribe, () => query()?.matches ?? false, () => false);
}
