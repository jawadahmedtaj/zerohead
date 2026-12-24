import type { AdapterKind } from "../../api/types";
import { ADAPTER_LABELS } from "../../lib/format";
import { formatMoneyE7 } from "../../lib/money";

function tokenWords(total: number): string | null {
  if (total <= 0) return null;
  return total >= 1000 ? `${(total / 1000).toFixed(1)}k tokens` : `${total} tokens`;
}

/** The line under a reply: tool, model, tokens and cost. A price that is unknown or zero is left out, never shown as $0. */
export function replyMeta(reply: {
  adapter: AdapterKind | null;
  model: string | null;
  input_tokens: number | null;
  output_tokens: number | null;
  cost_e7: number | null;
}): string | null {
  const parts = [
    reply.adapter && (ADAPTER_LABELS[reply.adapter] ?? reply.adapter),
    reply.model,
    tokenWords((reply.input_tokens ?? 0) + (reply.output_tokens ?? 0)),
    reply.cost_e7 != null && reply.cost_e7 > 0 ? formatMoneyE7(reply.cost_e7) : null,
  ].filter(Boolean);
  return parts.length > 0 ? parts.join(" · ") : null;
}
