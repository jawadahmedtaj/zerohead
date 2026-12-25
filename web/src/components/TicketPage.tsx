import { useMemo, useState, type ReactNode } from "react";
import { SheetSlotContext } from "./sheetSlot";

/** The ticket of `Sheet`, in the page instead of over it, for the first start. */
export function TicketPage({ title, lead, children }: { title: string; lead: ReactNode; children: ReactNode }) {
  const [stub, setStub] = useState<HTMLElement | null>(null);
  const slot = useMemo(() => ({ stub }), [stub]);
  return (
    <div className="tk tk-page" data-paper="ticket" data-tone="big">
      <div className="tk-top">
        <div className="tk-sky" aria-hidden="true" />
        <div className="tk-body">
          <h1 className="tk-title">{title}</h1>
          <div className="tk-lead">{lead}</div>
          <SheetSlotContext.Provider value={slot}>{children}</SheetSlotContext.Provider>
        </div>
      </div>
      <div className="tk-stub" ref={setStub} />
    </div>
  );
}
