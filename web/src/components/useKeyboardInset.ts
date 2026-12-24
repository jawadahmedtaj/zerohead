import { useEffect } from "react";

/** Smaller differences are the browser's own bars, not a keyboard. */
const KEYBOARD_MIN_PX = 120;

/**
 * Keeps an element inside what an on-screen keyboard leaves visible. The keyboard does not change
 * `dvh`, so the covered part is set on the element as `--tk-top` and `--tk-bottom`, and
 * `data-keyboard` lets the picture go.
 */
export function useKeyboardInset(el: HTMLElement | null) {
  useEffect(() => {
    const view = window.visualViewport;
    if (!el || !view) return;
    const update = () => {
      // A pinch zoom also shrinks the visual viewport, and it is not a keyboard.
      const covered = view.scale > 1.01 ? 0 : window.innerHeight - view.height;
      if (covered < KEYBOARD_MIN_PX) {
        delete el.dataset.keyboard;
        el.style.removeProperty("--tk-top");
        el.style.removeProperty("--tk-bottom");
        return;
      }
      el.dataset.keyboard = "open";
      el.style.setProperty("--tk-top", `${Math.round(view.offsetTop)}px`);
      el.style.setProperty("--tk-bottom", `${Math.round(Math.max(0, covered - view.offsetTop))}px`);
    };
    update();
    view.addEventListener("resize", update);
    view.addEventListener("scroll", update);
    return () => {
      view.removeEventListener("resize", update);
      view.removeEventListener("scroll", update);
    };
  }, [el]);
}
