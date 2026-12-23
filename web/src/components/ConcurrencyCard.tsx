import { Layers } from "lucide-react";
import { useApi } from "../api/provider";
import { hasInstanceSettings } from "../api/serverInfo";
import { RunLimitCard } from "./RunLimitCard";

/**
 * Settings → General → Runs at once (API level 60): the install-wide concurrent agent run limit
 * (`max_runs`). Lowering never stops active runs; raising lets queued work start immediately.
 */
export function ConcurrencyCard() {
  const { connection } = useApi();
  if (!hasInstanceSettings(connection.server)) return null;
  return (
    <RunLimitCard
      id="concurrency"
      icon={Layers}
      title="Runs at once"
      label="Maximum concurrent runs"
      note="Lowering this does not stop running agents."
      flag="--max-runs"
      variable="ZEROHEAD_MAX_RUNS"
      describe={(value) => `${value} ${value === 1 ? "run" : "runs"} at once`}
      read={(settings) => ({
        value: settings.max_runs,
        defaultValue: settings.default_max_runs,
        min: settings.min_max_runs,
        max: settings.max_max_runs,
        source: settings.max_runs_source,
      })}
      params={(max_runs) => ({ max_runs })}
    />
  );
}
