import { createContext, useContext } from "react";

/** The open ticket's stub, or null while it is not mounted yet. No context: not inside a ticket. */
export interface SheetSlot {
  stub: HTMLElement | null;
}

export const SheetSlotContext = createContext<SheetSlot | null>(null);

/** True inside a `Sheet`, where fields have no box and buttons use the ticket's look. */
export function useInSheet(): boolean {
  return useContext(SheetSlotContext) !== null;
}
