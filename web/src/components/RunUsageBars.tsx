import { useState } from "react";
import { useRunUsage } from "../api/hooks";
import type { AgentRunUsage } from "../api/types";
import { formatTimestamp } from "../lib/format";
import { Button } from "./ui";

/** How many agents show before "Show all". */
const SHOWN = 5;

function UsageRow({
  agent,
  limit,
  withCompany,
}: {
  agent: AgentRunUsage;
  limit: number;
  withCompany: boolean;
}) {
  const full = agent.runs >= limit;
  const fill = full ? 100 : (agent.runs / limit) * 100;
  const name = withCompany ? `${agent.agent_name} (${agent.company_name})` : agent.agent_name;
  return (
    <li className="space-y-1">
      <div className="flex items-baseline justify-between gap-3 text-xs">
        <span className="min-w-0 break-words text-[var(--text)]">{name}</span>
        <span className="shrink-0 tabular-nums text-[var(--text-secondary)]">
          {agent.runs} of {limit} used
        </span>
      </div>
      <div
        role="progressbar"
        aria-label={`${name}: runs used in the last hour`}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={Math.round(fill)}
        aria-valuetext={`${agent.runs} of ${limit} used`}
        className="h-2 w-full overflow-hidden rounded-full border border-[var(--border-strong)] bg-[var(--surface-subtle)]"
      >
        <div
          className={`h-full ${full ? "bg-[var(--text)]" : "bg-[var(--text-muted)]"}`}
          style={{ width: `${fill}%` }}
        />
      </div>
      {full ? (
        <p className="text-xs text-[var(--text)]">
          At the limit.
          {agent.next_start_at !== null
            ? ` Its next run can start at ${formatTimestamp(agent.next_start_at)}.`
            : " It starts no runs."}
        </p>
      ) : null}
    </li>
  );
}

/**
 * How much of the hourly run limit each agent has used (API level 70), the most used first. The
 * limit is each agent's own, so each has its own bar. A full one lifts by itself: it is not amber.
 */
export function RunUsageBars({ limit }: { limit: number }) {
  const usage = useRunUsage(limit);
  const [all, setAll] = useState(false);
  const agents = usage.data;
  const withCompany = new Set(agents?.map((agent) => agent.company_id)).size > 1;
  return (
    <section
      aria-label="Used in the last hour"
      className="space-y-2.5 border-t border-[var(--border)] pt-3"
      data-testid="run-usage"
    >
      <h3 className="text-xs font-medium text-[var(--text)]">Used in the last hour</h3>
      {agents === undefined ? (
        <p className="text-xs text-[var(--text-secondary)]">
          {usage.isError ? "Could not read what is used." : "Loading what is used."}
        </p>
      ) : agents.length === 0 ? (
        <p className="text-xs text-[var(--text-secondary)]">
          No agent has started a run in the last hour.
        </p>
      ) : (
        <ul className="space-y-3">
          {(all ? agents : agents.slice(0, SHOWN)).map((agent) => (
            <UsageRow key={agent.agent_id} agent={agent} limit={limit} withCompany={withCompany} />
          ))}
        </ul>
      )}
      {agents && agents.length > SHOWN ? (
        <Button size="sm" aria-expanded={all} onClick={() => setAll(!all)}>
          {all ? "Show fewer" : `Show all ${agents.length} agents`}
        </Button>
      ) : null}
    </section>
  );
}
