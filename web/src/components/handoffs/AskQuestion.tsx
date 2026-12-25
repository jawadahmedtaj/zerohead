import { useDecideAsk } from "../../api/handoffs";
import type { Agent, AgentId, Approval, CompanyId } from "../../api/types";
import { askQuestion } from "../../lib/botChats/handoffs";
import { useNow } from "../../lib/useNow";
import { HandoffPermission } from "../bots/handoffs/HandoffPermission";
import { questionSettled } from "../bots/handoffs/handoffWords";

/**
 * "Ada wants to ask Bo", wherever that approval stands (`plan/51` §5): in the chat, on Home, in the
 * Inbox, on Approvals and on a task. It is one request, so an answer in one place settles all of
 * them. Only this card answers it, never today's Approve.
 */
export function AskQuestion({
  companyId,
  approval,
  asker,
  agentsById,
  main = false,
  onAnswered,
}: {
  companyId: CompanyId;
  approval: Approval;
  /** The name of the bot that wants to ask. */
  asker: string;
  agentsById?: ReadonlyMap<AgentId, Agent>;
  /** It has the one main button of the screen. */
  main?: boolean;
  /** For a screen where the card goes away with the answer. */
  onAnswered?: (words: string) => void;
}) {
  const now = useNow(true, 30_000);
  const decide = useDecideAsk();
  const question = askQuestion(approval, asker, agentsById);
  if (!question) return null;
  return (
    <HandoffPermission
      {...question}
      now={now}
      main={main}
      onAnswer={async (decision) => {
        await decide.mutateAsync({ company_id: companyId, approval_id: approval.id, decision });
        onAnswered?.(questionSettled({ answer: decision }, asker, question.bot, now));
      }}
    />
  );
}
