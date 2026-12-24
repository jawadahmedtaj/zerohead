import { useMemo } from "react";
import { useTasks } from "../api/hooks";
import type { Agent, CompanyId, HarnessInfo, Run, Task } from "../api/types";
import { agentLine, type AgentLine, type AgentsStateResult } from "./agentsState";
import { pendingByAgent } from "./governance";
import { waitingFor } from "./harness";
import { useAgentsState } from "./useAgentsState";
import { useNow } from "./useNow";

export interface AgentRowData {
  agent: Agent;
  line: AgentLine;
}

/**
 * What each agent does now (plan/07 §3, "Words"): the sidebar, Team and one agent's page all say
 * it with this one rule, so the three never disagree.
 */
export function useAgentRows(
  agents: Agent[],
  result: AgentsStateResult | null,
  pending: ReturnType<typeof pendingByAgent>,
  tasks: readonly Task[] | undefined,
  now: number,
  harnesses: readonly HarnessInfo[] | undefined,
): AgentRowData[] {
  return useMemo(() => {
    const runsBy = new Map<string, Run[]>();
    for (const run of result?.running ?? []) {
      const list = runsBy.get(run.agent_id);
      if (list) list.push(run);
      else runsBy.set(run.agent_id, [run]);
    }
    const tasksById = new Map((tasks ?? []).map((task) => [task.id as string, task]));
    const taskOf = (id: string | null) => (id ? (tasksById.get(id) ?? null) : null);
    const filesBy = new Map(
      (result?.needs ?? []).flatMap((need) =>
        need.kind === "agent_files" ? [[need.agent.id, need.questions] as const] : [],
      ),
    );
    return agents.map((agent) => ({
      agent,
      line: agentLine(agent, {
        runs: runsBy.get(agent.id) ?? [],
        taskOf,
        pendingApprovals: pending.get(agent.id) ?? 0,
        now,
        waitingFor: agent.status === "active" ? waitingFor(agent, harnesses) : null,
        fileQuestions: filesBy.get(agent.id) ?? [],
      }),
    }));
  }, [agents, result, pending, tasks, now, harnesses]);
}

/** The same lines for a screen that is not the shell: it asks the (shared, cached) queries itself. */
export function useAgentLines(companyId: CompanyId | null) {
  const state = useAgentsState(companyId);
  const tasks = useTasks(companyId);
  const now = useNow(true, 30_000);
  const pending = useMemo(() => pendingByAgent(state.approvals), [state.approvals]);
  const rows = useAgentRows(state.agents, state.result, pending, tasks.data, now, state.harnesses);
  return { state, rows, now, tasks: tasks.data };
}
