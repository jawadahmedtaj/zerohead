import * as Dialog from "@radix-ui/react-dialog";
import { X } from "lucide-react";
import {
  useEffect,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  type MouseEvent,
  type ReactNode,
  type RefObject,
  type SyntheticEvent,
} from "react";

interface MobileSheetDialogProps {
  open: boolean;
  onClose: () => void;
  title: string;
  description: string;
  /** Reference element inside the host tree used to detect nested parent dialogs. */
  anchorRef?: RefObject<HTMLElement | null>;
  /** Called once the modal dialog closes so callers can restore focus to trigger or custom input. */
  onAfterClose?: () => void;
  /** Optional focus hook run right after `showModal()` opens the dialog. */
  onOpenFocus?: (dialogEl: HTMLDialogElement) => void;
  children: ReactNode;
}

function MobileSheetModal({
  titleId,
  descriptionId,
  title,
  description,
  onClose,
  onOpenFocus,
  onAfterCloseRef,
  parentUnmountingRef,
  children,
}: {
  titleId: string;
  descriptionId: string;
  title: string;
  description: string;
  onClose: () => void;
  onOpenFocus?: (dialogEl: HTMLDialogElement) => void;
  onAfterCloseRef: RefObject<(() => void) | undefined>;
  parentUnmountingRef: RefObject<boolean>;
  children: ReactNode;
}) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const onCloseRef = useRef(onClose);
  onCloseRef.current = onClose;
  const onOpenFocusRef = useRef(onOpenFocus);
  onOpenFocusRef.current = onOpenFocus;

  useLayoutEffect(() => {
    const el = dialogRef.current;
    if (!el) return;
    if (typeof el.showModal === "function") {
      if (!el.open) {
        el.showModal();
      }
    } else {
      el.setAttribute("open", "");
    }
    onOpenFocusRef.current?.(el);
    return () => {
      if (typeof el.close === "function") {
        if (el.open) el.close();
      } else {
        el.removeAttribute("open");
      }
      if (!parentUnmountingRef.current) {
        // Restore focus on the microtask after el.close() and the full React commit complete,
        // so newly-mounted sibling inputs (e.g. Other model) exist, detached triggers are already
        // disconnected, and native dialog.close() focus steps have finished.
        queueMicrotask(() => {
          if (!parentUnmountingRef.current) {
            onAfterCloseRef.current?.();
          }
        });
      }
    };
  }, [onAfterCloseRef, parentUnmountingRef]);

  // Intercept Escape in capture phase so a nested mobile sheet inside a parent Radix Dialog
  // closes only itself without letting the parent DismissableLayer discard unsaved work.
  useEffect(() => {
    function onKeyDown(e: KeyboardEvent) {
      if (e.key !== "Escape") return;
      e.preventDefault();
      e.stopPropagation();
      e.stopImmediatePropagation();
      onCloseRef.current();
    }
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, []);

  function handleCancel(e: SyntheticEvent<HTMLDialogElement>) {
    e.preventDefault();
    onClose();
  }

  function handleBackdropClick(e: MouseEvent<HTMLDialogElement>) {
    const el = dialogRef.current;
    if (!el || e.target !== el) return;
    const rect = el.getBoundingClientRect();
    const inside =
      e.clientX >= rect.left &&
      e.clientX <= rect.right &&
      e.clientY >= rect.top &&
      e.clientY <= rect.bottom;
    if (!inside) {
      onClose();
    }
  }

  return (
    <dialog
      ref={dialogRef}
      className="ems-sheet"
      aria-modal="true"
      aria-labelledby={titleId}
      aria-describedby={descriptionId}
      onCancel={handleCancel}
      onClick={handleBackdropClick}
    >
      <div className="ems-sheet-handle" aria-hidden="true" />
      <div className="ems-sheet-head">
        <Dialog.Title id={titleId} className="ems-sheet-title">
          {title}
        </Dialog.Title>
        <Dialog.Description id={descriptionId} className="sr-only">
          {description}
        </Dialog.Description>
        <Dialog.Close asChild>
          <button type="button" className="ems-sheet-close" aria-label="Close">
            <X className="ems-icon-md" strokeWidth={1.75} aria-hidden="true" />
          </button>
        </Dialog.Close>
      </div>
      {children}
    </dialog>
  );
}

/**
 * Mobile bottom sheet composing `@radix-ui/react-dialog` (`Root`, `Portal`, `Title`,
 * `Description`, `Close`) with a native `<dialog>.showModal()` surface and static CSS
 * (`::backdrop` + `:has(dialog.ems-sheet:modal)` scroll lock). Keeps full modal semantics,
 * focus trapping, and nested-dialog safety with zero runtime `<style>` tag injection and zero
 * inline `[style]` mutations.
 */
export function MobileSheetDialog({
  open,
  onClose,
  title,
  description,
  anchorRef,
  onAfterClose,
  onOpenFocus,
  children,
}: MobileSheetDialogProps) {
  const titleId = useId();
  const descriptionId = useId();
  const parentUnmountingRef = useRef(false);
  const onAfterCloseRef = useRef(onAfterClose);
  onAfterCloseRef.current = onAfterClose;

  useEffect(() => {
    parentUnmountingRef.current = false;
    return () => {
      parentUnmountingRef.current = true;
    };
  }, []);

  // When opened inside an ancestor dialog (e.g. TaskCreateSheet or NewAgentDialog), portal into
  // that ancestor dialog so pointer/focus events remain logically inside the parent layer while
  // native `showModal()` still promotes this sheet to the browser top layer.
  const portalContainer = useMemo<HTMLElement | undefined>(() => {
    if (!open || typeof document === "undefined") return undefined;
    const anchor = anchorRef?.current;
    const parentDialog = anchor?.closest<HTMLElement>('[role="dialog"]');
    return parentDialog ?? document.body;
  }, [open, anchorRef]);

  return (
    <Dialog.Root
      open={open}
      modal={false}
      onOpenChange={(next) => {
        if (!next) onClose();
      }}
    >
      <Dialog.Portal container={portalContainer}>
        <MobileSheetModal
          titleId={titleId}
          descriptionId={descriptionId}
          title={title}
          description={description}
          onClose={onClose}
          onOpenFocus={onOpenFocus}
          onAfterCloseRef={onAfterCloseRef}
          parentUnmountingRef={parentUnmountingRef}
        >
          {children}
        </MobileSheetModal>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
