import { useCallback, useEffect, useLayoutEffect, useState, type RefObject } from "react";

const MOBILE_QUERY = "(max-width: 639.98px)";

/** Returns true when viewport width is under 640px. Safely defaults to false in SSR/JSDOM. */
export function useIsMobile(): boolean {
  const [mobile, setMobile] = useState<boolean>(() => {
    if (typeof window === "undefined" || typeof window.matchMedia !== "function") {
      return false;
    }
    return window.matchMedia(MOBILE_QUERY).matches;
  });

  useEffect(() => {
    if (typeof window === "undefined" || typeof window.matchMedia !== "function") {
      return;
    }
    const mq = window.matchMedia(MOBILE_QUERY);
    setMobile(mq.matches);
    const onChange = (e: MediaQueryListEvent) => setMobile(e.matches);
    if (typeof mq.addEventListener === "function") {
      mq.addEventListener("change", onChange);
      return () => mq.removeEventListener("change", onChange);
    }
    return undefined;
  }, []);

  return mobile;
}

export type PopoverPlacement = "bottom" | "top";
export type PopoverAlign = "start" | "end";

export interface UseAnchoredPopoverOptions {
  open: boolean;
  onClose: () => void;
  triggerRef: RefObject<HTMLElement | null>;
  /** Optional specific button ref to return focus to on Escape (when triggerRef is a wrapper). */
  focusReturnRef?: RefObject<HTMLElement | null>;
  popoverRef: RefObject<HTMLElement | null>;
  /** Preferred popover width in px (used for horizontal flip calculation). */
  preferredWidth: number;
  /** Preferred max height in px (used for vertical flip calculation). */
  preferredMaxHeight: number;
  /** Preferred horizontal alignment relative to trigger. */
  align?: PopoverAlign;
  /** Disable desktop anchoring (e.g. while rendering as mobile bottom sheet). */
  disabled?: boolean;
  /** Changing this key forces re-evaluation (e.g. compact <-> full density switch). */
  sizeKey?: string;
}

/**
 * Finds the safest portal container for a popover. When opened inside a Radix Dialog,
 * portalling into that `[role="dialog"]` keeps focus-trap and pointer-events working while
 * escaping inner `overflow-y: auto` containers.
 */
function resolvePortalContainer(trigger: HTMLElement | null): HTMLElement | null {
  if (typeof document === "undefined") return null;
  const dialog = trigger?.closest<HTMLElement>('[role="dialog"]');
  return dialog ?? document.body;
}

const CONTAIN_FIXED_TOKENS = new Set(["paint", "layout", "strict", "content"]);
const WILL_CHANGE_FIXED_TOKENS = new Set([
  "transform",
  "translate",
  "scale",
  "rotate",
  "filter",
  "backdrop-filter",
  "perspective",
]);

function isNonNoneCssValue(value: string | undefined | null): boolean {
  if (!value) return false;
  const trimmed = value.trim().toLowerCase();
  return trimmed !== "" && trimmed !== "none";
}

/**
 * Detects whether `el` establishes a containing block for `position: fixed` descendants,
 * including Tailwind v4 independent transform properties (`translate`, `scale`, `rotate`),
 * `transform`, `filter`, `backdrop-filter`, `perspective`, `contain`, and `will-change`.
 */
export function hasFixedContainingBlock(el: HTMLElement): boolean {
  if (el === document.body || el === document.documentElement) return false;
  const style = window.getComputedStyle(el);
  if (
    isNonNoneCssValue(style.transform) ||
    isNonNoneCssValue(
      style.getPropertyValue("translate") ||
        (style as CSSStyleDeclaration & { translate?: string }).translate,
    ) ||
    isNonNoneCssValue(
      style.getPropertyValue("scale") ||
        (style as CSSStyleDeclaration & { scale?: string }).scale,
    ) ||
    isNonNoneCssValue(
      style.getPropertyValue("rotate") ||
        (style as CSSStyleDeclaration & { rotate?: string }).rotate,
    ) ||
    isNonNoneCssValue(style.filter) ||
    isNonNoneCssValue(style.perspective) ||
    isNonNoneCssValue(style.backdropFilter || style.getPropertyValue("-webkit-backdrop-filter"))
  ) {
    return true;
  }
  const contain = style.contain?.trim().toLowerCase() ?? "";
  if (contain && contain.split(/\s+/).some((token) => CONTAIN_FIXED_TOKENS.has(token))) {
    return true;
  }
  const willChange = style.willChange?.trim().toLowerCase() ?? "";
  if (
    willChange &&
    willChange
      .split(",")
      .map((t) => t.trim())
      .some((token) => WILL_CHANGE_FIXED_TOKENS.has(token))
  ) {
    return true;
  }
  return false;
}

/**
 * Walks upward from `portalContainer` to find the actual containing block for `position: fixed`
 * descendants (or `null` when fixed positioning is viewport-relative).
 */
export function findFixedContainingBlock(portalContainer: HTMLElement | null): HTMLElement | null {
  let current: HTMLElement | null = portalContainer;
  while (current && current !== document.body && current !== document.documentElement) {
    if (hasFixedContainingBlock(current)) return current;
    current = current.parentElement;
  }
  return null;
}

/**
 * Resolves portal container and static CSS placement/alignment data attributes (`data-ems-placement`,
 * `data-ems-align`) for CSS Anchor Positioning with viewport-safe fallback — ZERO inline styles,
 * ZERO `element.style.*` writes, ZERO runtime `<style>` injection. Also handles outside-click and
 * window-capture Escape dismissal without closing parent Radix dialogs.
 */
export function useAnchoredPopover({
  open,
  onClose,
  triggerRef,
  focusReturnRef,
  popoverRef,
  preferredWidth,
  preferredMaxHeight,
  align = "start",
  disabled = false,
  sizeKey,
}: UseAnchoredPopoverOptions) {
  const [portalContainer, setPortalContainer] = useState<HTMLElement | null>(null);
  const [placement, setPlacement] = useState<PopoverPlacement>("bottom");
  const [resolvedAlign, setResolvedAlign] = useState<PopoverAlign>(align);
  const [inContainingBlock, setInContainingBlock] = useState(false);

  const updatePlacement = useCallback(() => {
    if (!open || disabled || typeof window === "undefined") return;
    const trigger = triggerRef.current;
    if (!trigger) return;

    const container = resolvePortalContainer(trigger);
    setPortalContainer(container);

    const containingBlock = findFixedContainingBlock(container);
    setInContainingBlock(containingBlock !== null);

    const rect = trigger.getBoundingClientRect();
    const bounds = containingBlock
      ? containingBlock.getBoundingClientRect()
      : {
          top: 0,
          left: 0,
          right: window.innerWidth || 1024,
          bottom: window.innerHeight || 768,
        };

    const margin = 8;
    const gap = 6;
    const spaceBelow = bounds.bottom - rect.bottom - gap - margin;
    const spaceAbove = rect.top - bounds.top - gap - margin;
    const neededHeight = Math.min(360, preferredMaxHeight);

    const nextPlacement: PopoverPlacement =
      spaceBelow < neededHeight && spaceAbove > spaceBelow ? "top" : "bottom";

    const spaceRight = bounds.right - rect.left - margin;
    const spaceLeft = rect.right - bounds.left - margin;
    let nextAlign: PopoverAlign = align;
    if (align === "start" && spaceRight < preferredWidth && spaceLeft > spaceRight) {
      nextAlign = "end";
    } else if (align === "end" && spaceLeft < preferredWidth && spaceRight > spaceLeft) {
      nextAlign = "start";
    }

    setPlacement(nextPlacement);
    setResolvedAlign(nextAlign);
  }, [open, disabled, triggerRef, preferredWidth, preferredMaxHeight, align]);

  useLayoutEffect(() => {
    if (!open || disabled) {
      setPortalContainer(null);
      return;
    }
    updatePlacement();
    const raf =
      typeof requestAnimationFrame === "function" ? requestAnimationFrame(updatePlacement) : 0;
    window.addEventListener("resize", updatePlacement);
    window.addEventListener("scroll", updatePlacement, true);
    return () => {
      if (raf && typeof cancelAnimationFrame === "function") cancelAnimationFrame(raf);
      window.removeEventListener("resize", updatePlacement);
      window.removeEventListener("scroll", updatePlacement, true);
    };
  }, [open, disabled, sizeKey, updatePlacement]);

  useEffect(() => {
    if (!open || disabled) return;

    function handlePointerDown(e: MouseEvent | PointerEvent) {
      const target = e.target as Node | null;
      if (!target) return;
      if (popoverRef.current?.contains(target)) return;
      if (triggerRef.current?.contains(target)) return;
      onClose();
    }

    function handleKeyDown(e: KeyboardEvent) {
      if (e.key === "Escape") {
        // If an inner control (e.g. EffortConsole slider) is mid-drag, let it cancel the drag first.
        if (popoverRef.current?.querySelector('[data-dragging="true"]')) {
          return;
        }
        // Intercept on window capture before Radix DismissableLayer (document listener) so
        // pressing Escape closes only this popover and never dismisses an enclosing dialog.
        e.preventDefault();
        e.stopPropagation();
        e.stopImmediatePropagation();
        onClose();
        const focusTarget =
          focusReturnRef?.current && focusReturnRef.current.isConnected
            ? focusReturnRef.current
            : triggerRef.current;
        focusTarget?.focus();
      }
    }

    window.addEventListener("mousedown", handlePointerDown, true);
    window.addEventListener("keydown", handleKeyDown, true);
    return () => {
      window.removeEventListener("mousedown", handlePointerDown, true);
      window.removeEventListener("keydown", handleKeyDown, true);
    };
  }, [open, disabled, onClose, popoverRef, triggerRef, focusReturnRef]);

  return {
    portalContainer,
    placement,
    resolvedAlign,
    inContainingBlock,
    updatePlacement,
  };
}
