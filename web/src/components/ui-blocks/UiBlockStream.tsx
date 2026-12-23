import type { StandaloneChatUiBlockRecord, UiBlockRecord } from "../../api/types";
import { useNow } from "../../lib/useNow";
import { ActionProposalCard, type ActionProposalHandlers } from "./ActionProposalCard";
import { ChecklistCard } from "./ChecklistCard";
import { DecisionCard, type UiBlockScope } from "./DecisionCard";
import { EntitySnapshotCard } from "./EntitySnapshotCard";
import { MetricTableCard } from "./MetricTableCard";

export interface UiBlockStreamProps {
  blocks: ReadonlyArray<UiBlockRecord | StandaloneChatUiBlockRecord>;
  scope: UiBlockScope;
  now?: number;
  className?: string;
  /** Optional override for applying/dismissing ActionProposal blocks (e.g. Operator plans). */
  proposalHandlers?: ActionProposalHandlers;
}

function isCompanyBlock(
  block: UiBlockRecord | StandaloneChatUiBlockRecord,
): block is UiBlockRecord {
  return "company_id" in block;
}

export function UiBlockStream({
  blocks,
  scope,
  now: providedNow,
  className,
  proposalHandlers,
}: UiBlockStreamProps) {
  const liveNow = useNow(providedNow === undefined, 30_000);
  const now = providedNow ?? liveNow;

  if (blocks.length === 0) return null;

  const sorted = [...blocks].sort(
    (a, b) => a.created_at - b.created_at || a.id.localeCompare(b.id),
  );

  return (
    <div
      className={className ? `ui-block-stream ${className}` : "ui-block-stream"}
      data-testid="ui-block-stream"
    >
      {sorted.map((block) => {
        const { payload } = block;
        switch (payload.kind) {
          case "decision_card":
            return (
              <DecisionCard
                key={block.id}
                block={block}
                payload={payload}
                scope={scope}
                now={now}
              />
            );
          case "action_proposal":
            if (scope.kind !== "company" || !isCompanyBlock(block)) return null;
            return (
              <ActionProposalCard
                key={block.id}
                block={block}
                payload={payload}
                companyId={scope.companyId}
                now={now}
                proposalHandlers={proposalHandlers}
              />
            );
          case "entity_snapshot":
            if (scope.kind !== "company" || !isCompanyBlock(block)) return null;
            return (
              <EntitySnapshotCard
                key={block.id}
                block={block}
                payload={payload}
                companyId={scope.companyId}
              />
            );
          case "metric_table":
            return <MetricTableCard key={block.id} block={block} payload={payload} />;
          case "checklist_card":
            return (
              <ChecklistCard
                key={block.id}
                block={block}
                payload={payload}
                scope={scope}
              />
            );
        }
      })}
    </div>
  );
}
