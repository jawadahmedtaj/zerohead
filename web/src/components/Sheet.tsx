import * as Dialog from "@radix-ui/react-dialog";
import { useContext, useMemo, useRef, useState } from "react";
import type { ComponentPropsWithoutRef, ReactNode } from "react";
import { createPortal } from "react-dom";
import { useIsMobile } from "./model/useAnchoredPopover";
import { SheetSlotContext } from "./sheetSlot";
import { InlineAlert } from "./ui";
import { useKeyboardInset } from "./useKeyboardInset";

/**
 * The picture follows the stakes: `big` for the first start, `calm` (lower, without the sun) for
 * stopping, deleting, removing, archiving, revoking or discarding, `normal` for the rest.
 */
export type SheetTone = "big" | "normal" | "calm";

export interface SheetProps {
  open: boolean;
  busy?: boolean;
  onOpenChange: (open: boolean) => void;
  title: string;
  description?: ReactNode;
  tone?: SheetTone;
  size?: "md" | "lg";
  onEscapeKeyDown?: ComponentPropsWithoutRef<typeof Dialog.Content>["onEscapeKeyDown"];
  children: ReactNode;
}

/** What has the focus now, or the button of its menu: the menu is gone when the dialog closes. */
function focusedOpener(): Element | null {
  const active = document.activeElement;
  const menuButton = active?.closest('[role="menu"]')?.getAttribute("aria-labelledby");
  return (menuButton && document.getElementById(menuButton)) || active;
}

/**
 * Gives the focus back to what opened the dialog. It is read while rendering, because a field or
 * button with `autoFocus` takes the focus before any effect runs.
 */
function useOpener(open: boolean) {
  const opener = useRef<Element | null>(null);
  const wasOpen = useRef(false);
  if (open !== wasOpen.current) {
    wasOpen.current = open;
    const active = open ? focusedOpener() : null;
    // A dialog that opens again in place of another one keeps the opener it had.
    if (active && !(active.closest(".tk") && opener.current?.isConnected)) opener.current = active;
  }
  return (event: Event) => {
    const el = opener.current;
    if (!(el instanceof HTMLElement) || !el.isConnected || el === document.body) return;
    event.preventDefault();
    // Another dialog may have taken this one's place.
    if (!document.querySelector(".tk") || el.closest(".tk")) el.focus({ preventScroll: true });
  };
}

/** A longer title is set smaller, so it never pushes the line under it out of a small window. */
const LONG_TITLE_CHARS = 90;

/**
 * The app's one dialog, a ticket (DESIGN.md, "Dialogs"): the ridge on top, what it is about, a
 * dotted tear line, and the decision on the stub. The middle scrolls and the stub never does, so
 * every dialog puts its buttons in a `SheetStub`.
 */
export function Sheet({
  open,
  busy = false,
  onOpenChange,
  title,
  description,
  tone = "normal",
  size = "md",
  onEscapeKeyDown,
  children,
}: SheetProps) {
  const [ticket, setTicket] = useState<HTMLElement | null>(null);
  const [stub, setStub] = useState<HTMLElement | null>(null);
  const returnFocus = useOpener(open);
  const slot = useMemo(() => ({ stub }), [stub]);
  useKeyboardInset(ticket);
  return (
    <Dialog.Root open={open} onOpenChange={(next) => { if (next || !busy) onOpenChange(next); }}>
      <Dialog.Portal>
        <Dialog.Overlay className="tk-shade" />
        <Dialog.Content
          ref={setTicket}
          onEscapeKeyDown={(event) => {
            if (busy) event.preventDefault();
            else onEscapeKeyDown?.(event);
          }}
          onPointerDownOutside={(event) => { if (busy) event.preventDefault(); }}
          onCloseAutoFocus={returnFocus}
          className="tk"
          data-paper="ticket"
          data-tone={tone}
          data-size={size}
        >
          <div className="tk-top">
            <div className="tk-sky" aria-hidden="true" />
            <div className="tk-body">
              <Dialog.Title className="tk-title" data-long={title.length > LONG_TITLE_CHARS || undefined}>
                {title}
              </Dialog.Title>
              <Dialog.Description className={description ? "tk-lead" : "sr-only"}>
                {description ?? title}
              </Dialog.Description>
              <SheetSlotContext.Provider value={slot}>{children}</SheetSlotContext.Provider>
            </div>
          </div>
          <div className="tk-stub" ref={setStub} />
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

/**
 * The buttons of a dialog, drawn on its stub wherever this sits in the tree, so a form can keep
 * its state and its buttons together. A submit button is outside its `<form>` in the page: give it
 * the form's id (`form={id}`). Outside a dialog the buttons stay in place.
 */
export function SheetStub({
  out,
  more,
  error,
  stacked = false,
  children,
}: {
  /** The way out, on the left. */
  out?: ReactNode;
  /** A quieter action beside the main one. On a phone it is the last line above the stub. */
  more?: ReactNode;
  /** Why the action did not work. Said above the buttons, so it is never scrolled out of view. */
  error?: ReactNode;
  /** Long actions under each other, for two choices that do not fit beside each other. */
  stacked?: boolean;
  /** The main button, last on the right. */
  children?: ReactNode;
}) {
  const slot = useContext(SheetSlotContext);
  const phone = useIsMobile();
  if (!slot) {
    return (
      <>
        {error ? <InlineAlert>{error}</InlineAlert> : null}
        <div className="flex flex-wrap justify-end gap-2">
          {out}
          {more}
          {children}
        </div>
      </>
    );
  }
  return (
    <>
      {more && phone ? <div className="tk-more">{more}</div> : null}
      {slot.stub
        ? createPortal(
            <>
              {error ? <InlineAlert className="tk-error">{error}</InlineAlert> : null}
              <div className="tk-acts" data-stacked={stacked || undefined}>
                {out}
                <div className="tk-acts-main">
                  {more && !phone ? more : null}
                  {children}
                </div>
              </div>
            </>,
            slot.stub,
          )
        : null}
    </>
  );
}
