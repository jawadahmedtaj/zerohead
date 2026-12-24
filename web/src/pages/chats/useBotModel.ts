import { useMemo } from "react";
import { useHarnessModels, useOpenRouterModels } from "../../api/hooks";
import type { Agent, ModelOption } from "../../api/types";
import { getAdapterConfigRecord } from "../../lib/format";
import {
  agentConfiguredModel,
  effortLabel,
  fallbackHarnessCatalog,
  modelLabel,
  savedEffortValue,
  shortModelLabel,
} from "../../lib/models";

export interface BotModel {
  /** In words, for the top row. */
  name: string;
  effort?: string;
  id: string;
  level: string;
  openrouter: boolean;
  models: readonly ModelOption[];
}

/** The model and thinking level a bot answers with, and what its tool offers. */
export function useBotModel(agent: Agent | undefined): BotModel {
  const { modelId: id, openrouter } = agentConfiguredModel(agent);
  const native = useHarnessModels(agent?.adapter, Boolean(agent) && !openrouter).data;
  const routed = useOpenRouterModels(openrouter).data;
  return useMemo(() => {
    const own = native?.find((catalog) => catalog.harness === agent?.adapter)?.models;
    const models = openrouter
      ? (routed?.models ?? [])
      : own?.length
        ? own
        : agent
          ? fallbackHarnessCatalog(agent.adapter).models
          : [];
    const level = agent ? savedEffortValue(agent.adapter, getAdapterConfigRecord(agent.adapter_config)) : "";
    return {
      name: id ? shortModelLabel(modelLabel(id, models)) : "Default model",
      ...(level ? { effort: effortLabel(level) } : {}),
      id,
      level,
      openrouter,
      models,
    };
  }, [agent, id, native, openrouter, routed]);
}
