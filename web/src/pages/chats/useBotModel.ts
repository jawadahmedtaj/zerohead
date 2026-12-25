import { useMemo } from "react";
import { useHarnessModels, useOpenRouterModels } from "../../api/hooks";
import type { AdapterKind, Agent, BotChatModel, ModelOption } from "../../api/types";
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
  /** The bot, on the tool that answers here. */
  agent?: Agent;
}

/**
 * The model and thinking level a bot answers with, and what its tool offers. With `chat` it is what
 * that conversation uses, which can be its own choice, and with `tool` the one chosen for it alone.
 */
export function useBotModel(bot: Agent | undefined, chat?: BotChatModel, tool?: AdapterKind): BotModel {
  // The bot's settings are for its own tool. Another one starts with none of them.
  const agent = useMemo(() => (bot && tool && tool !== bot.adapter ? { ...bot, adapter: tool, adapter_config: {} } : bot), [bot, tool]);
  const { modelId: own, openrouter } = agentConfiguredModel(
    agent && chat ? { adapter: agent.adapter, adapter_config: { ...getAdapterConfigRecord(agent.adapter_config), model: chat.model } } : agent,
  );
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
    const id = own;
    const level = chat ? (chat.effort ?? "") : agent ? savedEffortValue(agent.adapter, config) : "";
    return {
      name: id ? shortModelLabel(modelLabel(id, models)) : "Default model",
      ...(level ? { effort: effortLabel(level) } : {}),
      id,
      level,
      openrouter,
      models,
      ...(agent ? { agent } : {}),
    };
  }, [agent, chat, native, openrouter, own, routed]);
}
