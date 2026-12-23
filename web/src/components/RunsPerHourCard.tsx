import { Timer } from "lucide-react";
import { useApi } from "../api/provider";
import { hasRunsPerHour, hasRunUsage } from "../api/serverInfo";
import { RunLimitCard } from "./RunLimitCard";
import { RunUsageBars } from "./RunUsageBars";

/**
 * Settings → General → Runs per agent per hour (API level 69): how many runs one agent may start in
 * a rolling hour (`runs_per_hour`). Raising it lifts the hold of agents now below the limit.
 */
export function RunsPerHourCard() {
  const { connection } = useApi();
  if (!hasRunsPerHour(connection.server)) return null;
  return (
    <RunLimitCard
      id="runs-per-hour"
      icon={Timer}
      title="Runs per agent per hour"
      label="Maximum runs each agent starts in an hour"
      note="At the limit an agent's work waits. Each run spends your subscription or budget."
      flag="--runs-per-hour"
      variable="ZEROHEAD_RUNS_PER_HOUR"
      describe={(value) => `${value} ${value === 1 ? "run" : "runs"} per agent per hour`}
      read={(settings) => ({
        value: settings.runs_per_hour,
        defaultValue: settings.default_runs_per_hour,
        min: settings.min_runs_per_hour,
        max: settings.max_runs_per_hour,
        source: settings.runs_per_hour_source,
      })}
      params={(runs_per_hour) => ({ runs_per_hour })}
      usage={hasRunUsage(connection.server) ? (limit) => <RunUsageBars limit={limit} /> : undefined}
    />
  );
}
