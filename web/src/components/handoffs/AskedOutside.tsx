import { useState } from "react";
import { useApprovalPayload } from "../../api/handoffs";
import { useApi } from "../../api/provider";
import { hasHandoffs } from "../../api/serverInfo";
import type { Approval, CompanyId } from "../../api/types";
import { isAskedOutside, outsideAction, outsideAnswer } from "../../lib/botChats/handoffs";
import { useNow } from "../../lib/useNow";
import type { OutsideAction } from "../bots/handoffs/handoffTypes";
import { outsideAsker, outsideTask } from "../bots/handoffs/handoffWords";
import { OutsideActionCard, OutsideDetails } from "../bots/handoffs/OutsideActionCard";
import type { Go } from "../bots/types";
import type { Fact } from "../ticket";

/**
 * A step outside in work another bot asked for, with its exact words from `approvals.payload`: the
 * beginning at once, all of it on a press. Null for every other approval, which asks for nothing.
 */
export function useOutsideAction(companyId: CompanyId, approval: Approval, bot: string): OutsideAction | null {
  const { server } = useApi().connection;
  // While the connection is gone it stays closed, and never falls back to a card with less on it.
  const asked = isAskedOutside(approval) && (!server || hasHandoffs(server));
  const [whole, setWhole] = useState(false);
  const first = useApprovalPayload(asked ? companyId : null, asked ? approval.id : null);
  const all = useApprovalPayload(asked && whole ? companyId : null, asked ? approval.id : null, true);
  if (!asked) return null;
  const payload = all.data ?? first.data;
  const again = whole && all.isError ? all.refetch : first.refetch;
  return outsideAction(approval, bot, payload, {
    state: payload ? "ready" : first.isError && !first.isFetching ? "failed" : "loading",
    onRetry: () => void again(),
    ...(payload?.more
      ? {
          more: {
            chars: payload.chars,
            busy: whole && all.isFetching,
            failed: whole && all.isError && !all.isFetching,
            onShow: () => (whole ? void all.refetch() : setWhole(true)),
          },
        }
      : {}),
  });
}

/** Who asked and for which task, for a request in such work that sends nothing outside. */
export function askedFacts(approval: Approval, bot: string): Fact[] | null {
  const { handoff } = approval;
  if (!handoff) return null;
  return [
    { label: "Asked by", value: <span dir="auto">{outsideAsker({ bot, for: handoff.asked_by.map(({ name }) => name) })}</span> },
    { label: "For", value: <span dir="auto">{outsideTask({ task: handoff.task_title, task_number: handoff.task_number })}</span> },
  ];
}

/** "Bo, for Ada. Task 41, Check the prices. Goes to Google Drive." on a list. */
export function askedLine(approval: Approval, bot: string): string | null {
  const { handoff } = approval;
  if (!handoff) return null;
  return [
    outsideAsker({ bot, for: handoff.asked_by.map(({ name }) => name) }),
    outsideTask({ task: handoff.task_title, task_number: handoff.task_number }),
    handoff.destination && `Goes to ${handoff.destination}`,
  ]
    .filter(Boolean)
    .map((part) => `${String(part).replace(/[.!?]$/, "")}.`)
    .join(" ");
}

/** The card with **Approve**, which only opens the confirmation. */
export function AskedOutsideCard({
  companyId,
  approval,
  bot,
  main,
  onApprove,
  look,
}: {
  companyId: CompanyId;
  approval: Approval;
  bot: string;
  main?: boolean;
  onApprove: () => void;
  look?: Go;
}) {
  const now = useNow(true, 30_000);
  const action = useOutsideAction(companyId, approval, bot);
  if (!action) return null;
  return <OutsideActionCard action={action} now={now} main={main} settled={outsideAnswer(approval)} onApprove={onApprove} look={look} />;
}

/** Only the facts and the exact words, for a place with buttons of its own. */
export function AskedOutsideDetails({ companyId, approval, bot }: { companyId: CompanyId; approval: Approval; bot: string }) {
  const action = useOutsideAction(companyId, approval, bot);
  return action ? <OutsideDetails action={action} /> : null;
}
