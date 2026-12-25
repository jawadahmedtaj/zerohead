import { useMemo } from "react";
import { useHarnessModels, useOpenRouterModels } from "../../api/hooks";
import type { Agent, BotChatModel, ModelOption } from "../../api/types";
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

/**
 * The model and thinking level a bot answers with, and what its tool offers. With `chat` it is what
 * that conversation uses, which can be its own choice.
 */
export function useBotModel(agent: Agent | undefined, chat?: BotChatModel): BotModel {
  const { modelId: own, openrouter } = agentConfiguredModel(agent);
  const native = useHarnessModels(agent?.adapter, Boolean(agent) && !openrouter).data;
  const routed = useOpenRouterModels(openrouter).data;
  return useMemo(() => {
    const offered = native?.find((catalog) => catalog.harness === agent?.adapter)?.models;
    const models = openrouter
      ? (routed?.models ?? [])
      : offered?.length
        ? offered
        : agent
          ? fallbackHarnessCatalog(agent.adapter).models
          : [];
    const config = agent ? getAdapterConfigRecord(agent.adapter_config) : {};
    const id = agent && chat ? agentConfiguredModel({ adapter: agent.adapter, adapter_config: { ...config, model: chat.model } }).modelId : own;
    const level = chat ? (chat.effort ?? "") : agent ? savedEffortValue(agent.adapter, config) : "";
    return {
      name: id ? shortModelLabel(modelLabel(id, models)) : "Default model",
      ...(level ? { effort: effortLabel(level) } : {}),
      id,
      level,
      openrouter,
      models,
    };
  }, [agent, chat, native, openrouter, own, routed]);
}
