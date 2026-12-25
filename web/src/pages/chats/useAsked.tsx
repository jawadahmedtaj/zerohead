import { useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { queryKeys } from "../../api/events";
import { useHandoff, useStopHandoff } from "../../api/handoffs";
import { useUpdateAgent } from "../../api/hooks";
import { useApi } from "../../api/provider";
import type { BotAsk, CompanyId } from "../../api/types";
import type { AskedAct } from "../../components/bots/handoffs/handoffTypes";
import { StopWorkSheet } from "../../components/bots/handoffs/StopWorkSheet";
import { stopReach, type Names } from "../../lib/botChats/handoffs";
import type { GoTo } from "./places";

/** What the owner can press on work one bot asked another for: in the chat, and where it is open. */
export function useAsked({ companyId, names, go }: { companyId: CompanyId; names: Names; go: GoTo }) {
  const { client } = useApi();
  const queryClient = useQueryClient();
  const updateAgent = useUpdateAgent();
  const [stopping, setStopping] = useState<BotAsk | null>(null);

  function onAct(act: AskedAct, ask: BotAsk | undefined): void | Promise<unknown> {
    if (!ask) return;
    switch (act.do) {
      case "stop":
        return setStopping(ask);
      case "continue": {
        if (ask.wait?.why !== "run_limit") return;
        const { root } = ask.wait;
        return client
          .rpc("roots.continue", {
            company_id: companyId,
            root_id: root.id,
            expected_revision: root.revision,
            // A second press of the same offer allows nothing more.
            request_id: `continue:${root.revision}`,
          })
          .finally(() => {
            void queryClient.invalidateQueries({ queryKey: queryKeys.handoffsAll(companyId) });
            void queryClient.invalidateQueries({ queryKey: queryKeys.botChatsAll(companyId) });
          });
      }
      case "raise_budget":
        return go("/budgets");
      case "resume":
        return updateAgent.mutateAsync({ company_id: companyId, agent_id: ask.bot, status: "active" });
    }
  }

  return {
    onAct,
    sheet: stopping ? <StopAsked companyId={companyId} ask={stopping} names={names} onClose={() => setStopping(null)} /> : null,
  };
}

/** Which bots stop with it is asked for when the question is opened, and not for every line. */
function StopAsked({ companyId, ask, names, onClose }: { companyId: CompanyId; ask: BotAsk; names: Names; onClose: () => void }) {
  const view = useHandoff(companyId, ask.id).data;
  const stop = useStopHandoff();
  return (
    <StopWorkSheet
      open
      reach={stopReach(view?.handoff ?? ask, view, names)}
      onClose={onClose}
      onStop={() => stop.mutateAsync({ company_id: companyId, handoff_id: ask.id })}
    />
  );
}
