import { useMemo, useRef, useState } from "react";
import { useChatOptions, useSetChatModel } from "../../api/botChats";
import { useHarnesses, useHarnessModels, useOpenRouterModels } from "../../api/hooks";
import type { AdapterKind, Agent, BotConversation, CompanyId, ModelOption } from "../../api/types";
import type { AdapterCatalogEntry, ModelSelectionPayload } from "../../components/model/UnifiedModelSelector";
import { toolName } from "../../lib/botChats/wait";
import { formatErrorMessage } from "../../lib/errors";
import { ADAPTER_LABELS } from "../../lib/format";
import { fallbackHarnessCatalog, validEffortLevels } from "../../lib/models";
import { agentExplicitProvider, serializeOpenRouterModelId } from "../../lib/openrouter";
import type { BotModel } from "./useBotModel";

const ROUTED: readonly AdapterKind[] = ["pi", "opencode"];

/** A choice of this chat, and not one that follows the bot. */
export const hasOwnChoice = (chat: BotConversation) =>
  chat.adapter_override !== undefined || chat.model.model_from === "chat" || chat.model.effort_from === "chat";

/**
 * Tool, model and thinking level of one chat (`plan/51` §4.1). The computer changes the tool and the
 * model in two calls, so the tool goes first and what he reads afterwards is what is saved.
 */
export function useChatTool({ companyId, agent, own, model, chat, opened, onSaid }: {
  companyId: CompanyId;
  agent?: Agent;
  /** What the bot itself is set to. */
  own: BotModel;
  /** What this chat uses. */
  model: BotModel;
  chat?: BotConversation;
  /** The choice was opened: the models of the other tools are asked for only then. */
  opened: boolean;
  onSaid: (words: string) => void;
}) {
  const options = useChatOptions();
  const setModel = useSetChatModel();
  const { data: harnesses } = useHarnesses();
  const connected = useMemo(
    () => (harnesses ?? []).filter((tool) => tool.state === "connected").map((tool) => tool.harness),
    [harnesses],
  );
  const catalogs = useHarnessModels(undefined, opened).data;
  const routed = useOpenRouterModels(opened && connected.some((tool) => ROUTED.includes(tool))).data;
  const tool = chat?.adapter_override ?? agent?.adapter;

  const tools = useMemo<AdapterCatalogEntry[]>(() => {
    if (!agent || !tool) return [];
    // The one in use is named also while it is not connected.
    const list = connected.includes(tool) ? connected : [tool, ...connected];
    return list.map((harness) => {
      const mine = harness === agent.adapter;
      const provider = mine ? agentExplicitProvider(agent.adapter, agent.adapter_config) : null;
      const found = catalogs?.find((catalog) => catalog.harness === harness)?.models;
      const here = harness === tool ? model.models : [];
      const native: readonly ModelOption[] = found?.length ? found : harness === tool && !model.openrouter ? here : fallbackHarnessCatalog(harness).models;
      const viaRouter = ROUTED.includes(harness) && (provider === null || provider === "openrouter");
      return {
        harness,
        label: ADAPTER_LABELS[harness],
        // A bot that names its provider can use only the models of that one.
        models: provider === "openrouter" ? [] : native,
        ...(viaRouter ? { openrouterModels: routed?.models ?? (model.openrouter ? here : []) } : {}),
        caption: "Only in this chat",
        ...(mine ? { defaultLabel: `As ${agent.name} is set`, defaultDescription: own.name } : { defaultLabel: "Default" }),
        ...(connected.includes(harness) ? {} : { disconnected: true }),
      };
    });
  }, [agent, catalogs, connected, model.models, model.openrouter, own.name, routed, tool]);

  const going = useRef(false);
  const [saving, setSaving] = useState(false);

  /** `null` for the tool, the model or the level is the bot's own. */
  async function save(harness: AdapterKind, wanted: { model: string | null; effort: string | null }) {
    if (!chat || !agent || going.current) return;
    going.current = true;
    setSaving(true);
    const here = { company_id: companyId, task_id: chat.task_id };
    const mine = harness === agent.adapter;
    const override = mine ? undefined : harness;
    let now = chat;
    let moved = false;
    try {
      if (chat.adapter_override !== override) {
        const before = tool;
        const result = await options.mutateAsync({ ...here, adapter_override: override ?? null });
        now = result.chat;
        moved = before !== harness;
        if (moved) {
          const name = toolName(harness);
          onSaid(
            mine
              ? `${agent.name} answers with ${name} here again.`
              : result.model_cleared && !wanted.model
                ? `${agent.name} answers with ${name} in this chat now. The model from before belongs to the other tool, so ${name} uses its own.`
                : `${agent.name} answers with ${name} in this chat now.`,
          );
        }
      }
      const has = {
        model: now.model.model_from === "chat" ? (now.model.model ?? null) : null,
        effort: now.model.effort_from === "chat" ? (now.model.effort ?? null) : null,
      };
      if (has.model !== wanted.model || has.effort !== wanted.effort) await setModel.mutateAsync({ ...here, ...wanted });
    } catch (error) {
      if (!moved) throw error;
      throw new Error(`The tool is changed, but the model is not. ${formatErrorMessage(error, "Choose it again.")}`);
    } finally {
      going.current = false;
      setSaving(false);
    }
  }

  function choose(picked: ModelSelectionPayload): Promise<void> {
    if (!chat || !agent) return Promise.resolve();
    const { harness, modelId } = picked;
    const mine = harness === agent.adapter;
    const entry = tools.find((one) => one.harness === harness);
    const levels = validEffortLevels(modelId, (picked.openrouter ? entry?.openrouterModels : entry?.models) ?? []);
    // A level he chose here stays with another model of the same tool that has it.
    const { effort, effort_from } = chat.model;
    const stays = harness === tool && modelId !== "" && effort_from === "chat" && levels.some((level) => level === effort);
    return save(harness, {
      model:
        serializeOpenRouterModelId({
          adapter: harness,
          slug: modelId,
          openrouter: picked.openrouter === true,
          hasExplicitProvider: mine && agentExplicitProvider(agent.adapter, agent.adapter_config) === "openrouter",
        }) || null,
      effort: picked.effort !== undefined ? picked.effort : stays ? (effort ?? null) : null,
    });
  }

  const reset = () => (agent ? save(agent.adapter, { model: null, effort: null }) : Promise.resolve());
  return { tool, tools, saving, choose, reset };
}
