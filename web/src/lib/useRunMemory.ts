import { useMemo } from "react";
import { useAgentMemoryPages, useMemoryPages } from "../api/hooks";
import { useApi } from "../api/provider";
import { hasBotFiles, hasIndependentAgents } from "../api/serverInfo";
import type { Agent, CompanyId, MemoryPageInfo } from "../api/types";
import { isBotFile } from "./botFiles";
import { agentMemoryBase } from "./memoryScope";
import type { PageBase } from "./memory";

/**
 * The memory pages the runs of an agent read and write: their titles, and where each one opens.
 * From API level 72 an agent can use two memories and its log names a page by its path alone, so
 * the page is looked for where the agent itself looks first: company memory for an agent in the
 * team, its own for one that works on its own (`plan/14`).
 */
export function useRunMemory(
  companyId: CompanyId | null,
  agent: Agent | null | undefined,
): { pages: MemoryPageInfo[] | undefined; base: PageBase } {
  const { connection } = useApi();
  const two = hasBotFiles(connection.server) && agent != null && agent.deleted_at == null;
  const independent = hasIndependentAgents(connection.server) && Boolean(agent?.independent);
  const own = useAgentMemoryPages(companyId, agent?.id ?? null, two || independent).data;
  const company = useMemoryPages(two || !independent ? companyId : null).data;
  const ownBase = agent ? agentMemoryBase(agent.id) : "/memory";
  return useMemo(() => {
    const first = independent ? own : company;
    const firstBase = independent ? ownBase : "/memory";
    if (!two) return { pages: first, base: firstBase };
    const second = independent ? company : own;
    const inFirst = new Set(first?.map((page) => page.path));
    const inSecond = new Set(second?.map((page) => page.path));
    return {
      // The first memory's title wins, so it comes last.
      pages: first || second ? [...(second ?? []), ...(first ?? [])] : undefined,
      base: (path: string) => {
        if (isBotFile(path)) return ownBase;
        return !inFirst.has(path) && inSecond.has(path) ? (independent ? "/memory" : ownBase) : firstBase;
      },
    };
  }, [two, independent, own, company, ownBase]);
}
