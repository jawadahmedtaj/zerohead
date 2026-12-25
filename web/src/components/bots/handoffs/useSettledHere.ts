import { useEffect, useRef, useState } from "react";
import type { Settled } from "./handoffTypes";

/**
 * What a request became. An answer given on this card shows at once and takes the focus the pressed
 * button had. What the screen says about it later wins, also when it was answered elsewhere first.
 */
export function useSettledHere<A extends string>(settled: Settled<A> | undefined) {
  const [here, setHere] = useState<Settled<A> | null>(null);
  const ref = useRef<HTMLParagraphElement>(null);
  useEffect(() => {
    if (here && (document.activeElement === document.body || !document.activeElement)) {
      ref.current?.focus({ preventScroll: true });
    }
  }, [here]);
  return { shown: settled ?? here, settle: setHere, ref };
}
