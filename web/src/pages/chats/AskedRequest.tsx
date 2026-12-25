import { useMemo, type ReactNode } from "react";
import { useApproval, useApprovals, useBrowserSessions, useInbox } from "../../api/hooks";
import { useApi } from "../../api/provider";
import { hasManagedBrowser } from "../../api/serverInfo";
import type { Agent, AgentId, Approval, BotAsk, CompanyId, InboxItem } from "../../api/types";
import { GoTo as GoLink } from "../../components/bots/GoTo";
import { StateDot } from "../../components/bots/ThreadCards";
import { AskedOutsideCard, askedLine } from "../../components/handoffs/AskedOutside";
import { AskQuestion } from "../../components/handoffs/AskQuestion";
import { NeedCard } from "../../components/handoffs/NeedCard";
import { approvalClosed } from "../../lib/botChats/entries";
import { isAskedOutside, nameIn, openNeed, type Names } from "../../lib/botChats/handoffs";
import { useChatPaths } from "../../lib/botChats/links";
import { inboxTargetLink } from "../../lib/inbox";
import { linkTo, type GoTo } from "./places";

/*
 * What waits for the owner in a chat, drawn with everything the computer knows of it (`plan/51` §5):
 * the question whether one bot may ask another, a step outside in such work, and what the bot that
 * was asked needs. Each card reads its own request, and the pending ones are loaded by the shell.
 */

export interface AskedRequestProps {
  companyId: CompanyId;
  names: Names;
  agentsById?: ReadonlyMap<AgentId, Agent>;
  now: number;
  main: boolean;
  go: GoTo;
  /** Opens today's confirmation. */
  onApprove: (approvalId: string) => void;
}

/** An approval in a chat. `plain` is today's card, for one that is about nothing of this. */
export function ApprovalCard({
  id,
  title,
  known,
  plain,
  ...props
}: AskedRequestProps & { id: string; title: string; /** As the entry of the chat has it. */ known?: Approval; plain?: ReactNode }) {
  const { companyId, names, agentsById, now, main, go, onApprove } = props;
  const list = useApprovals(companyId, "pending");
  const pending = list.data?.find((one) => one.id === id);
  const alone = !pending && !known && !list.isPending;
  const query = useApproval(alone ? companyId : null, alone ? id : null);
  const approval = pending ?? known ?? query.data;
  const look = linkTo(go, `/approvals/${id}`);
  if (!approval) {
    // Until it is known what it asks, there is nothing to approve here.
    return (
      <section className="chat-card" aria-label={title}>
        <p className="chat-card-title">
          <StateDot tone="needs" />
          <b dir="auto">{title}</b>
        </p>
        <p className="chat-small" role={query.isError ? "alert" : "status"}>
          {query.isError ? "This request could not be loaded." : "Loading…"}
        </p>
        <div className="chat-card-acts">
          {query.isError ? <button type="button" className="btn" onClick={() => void query.refetch()}>Try again</button> : null}
          <GoLink go={look} className="btn btn-plain">Look first</GoLink>
        </div>
      </section>
    );
  }
  const bot = nameIn(names, approval.agent_id);
  if (approval.ask) {
    return <AskQuestion companyId={companyId} approval={approval} asker={bot} agentsById={agentsById} main={main} />;
  }
  if (isAskedOutside(approval)) {
    return (
      <AskedOutsideCard companyId={companyId} approval={approval} bot={bot} main={main} onApprove={() => onApprove(id)} look={look} />
    );
  }
  const closed = approvalClosed(approval, bot, now);
  if (closed) return <p className="chat-note" dir="auto">{closed}</p>;
  if (plain) return plain;
  const about = askedLine(approval, bot);
  return (
    <section className="chat-card" aria-label={approval.title}>
      <p className="chat-card-title">
        <StateDot tone="needs" />
        <b dir="auto">{approval.title.trim() || `${bot} asks for your approval`}</b>
      </p>
      <p className="chat-small" dir="auto">{about ?? `${bot} asks this.`}</p>
      <div className="chat-card-acts">
        <button type="button" className={main ? "btn btn-main" : "btn"} onClick={() => onApprove(id)}>Approve</button>
        <GoLink go={look} className="btn btn-plain">Look first</GoLink>
      </div>
    </section>
  );
}

/** What a bot that was asked needs: an approval with its card, a question, or the way to the rest. */
export function NeedOf({ item, bot, ...props }: AskedRequestProps & { item: InboxItem; bot: string }) {
  const { companyId, go } = props;
  const { connection } = useApi();
  const chatPaths = useChatPaths(companyId);
  const takeover = item.kind === "action_needed" && hasManagedBrowser(connection.server);
  const sessions = useBrowserSessions(companyId, takeover).data;
  if (item.approval_id) return <ApprovalCard {...props} id={item.approval_id} title={item.title.trim() || `${bot} asks for your approval`} />;
  const target = inboxTargetLink(item, chatPaths, false, sessions?.find((one) => one.company_id === companyId));
  return <NeedCard companyId={companyId} item={item} bot={bot} look={target ? { ...linkTo(go, target.to), label: target.label } : undefined} />;
}

export interface Need {
  item: InboxItem;
  bot: string;
  ask: BotAsk;
}

/** What each of these hand-offs waits for from the owner. The Inbox is loaded by the shell. */
export function useNeeds(companyId: CompanyId, asks: readonly BotAsk[], names: Names, enabled: boolean): readonly Need[] {
  const items = useInbox(enabled ? companyId : null).data?.items;
  return useMemo(
    () =>
      asks.flatMap((ask) => {
        const item = openNeed(ask, items);
        return item ? [{ item, bot: nameIn(names, item.agent_id ?? ask.bot), ask }] : [];
      }),
    [asks, items, names],
  );
}
