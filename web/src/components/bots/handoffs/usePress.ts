import { useRef, useState } from "react";
import { formatErrorMessage } from "../../../lib/errors";

/**
 * One press, one call: while an answer is on its way, no other press of the same card counts. What
 * did not work is said and can be pressed again. A button that is waiting is marked with
 * `aria-disabled` and not `disabled`, so it keeps the keyboard's focus.
 */
export function usePress<K extends string>() {
  const going = useRef(false);
  const [busy, setBusy] = useState<K | null>(null);
  const [error, setError] = useState<string | null>(null);

  /** True when it worked. Something that only opens a dialog gives no promise and is never busy. */
  async function press(key: K, work: () => void | Promise<unknown>): Promise<boolean> {
    if (going.current) return false;
    setError(null);
    going.current = true;
    try {
      const answer = work();
      if (answer) {
        setBusy(key);
        await answer;
      }
      return true;
    } catch (err) {
      setError(formatErrorMessage(err, "That did not work. Try again."));
      return false;
    } finally {
      going.current = false;
      setBusy(null);
    }
  }
  return { busy, error, press };
}
