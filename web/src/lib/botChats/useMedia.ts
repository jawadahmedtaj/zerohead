import { useCallback, useSyncExternalStore } from "react";

/** Whether the window fits a media query, as in the stylesheets. */
export function useMedia(query: string): boolean {
  const list = () =>
    typeof window !== "undefined" && typeof window.matchMedia === "function" ? window.matchMedia(query) : null;
  const subscribe = useCallback(
    (changed: () => void) => {
      const media = list();
      media?.addEventListener?.("change", changed);
      return () => media?.removeEventListener?.("change", changed);
    },
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [query],
  );
  return useSyncExternalStore(subscribe, () => list()?.matches ?? false, () => false);
}
