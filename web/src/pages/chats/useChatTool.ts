import { useEffect, useMemo, useRef, useState } from "react";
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

/** `null` for the model or the level is the bot's own, or the default of another tool. */
interface Choice {
  harness: AdapterKind;
  model: string | null;
  effort: string | null;
}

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

  // The chat as it was last saved. A choice made while another is on its way starts from that one.
  const last = useRef(chat);
  useEffect(() => {
    last.current = chat;
  }, [chat]);
  const going = useRef(false);
  const next = useRef<((from: BotConversation) => Choice) | null>(null);
  const [saving, setSaving] = useState(false);
  const [level, setLevel] = useState<string>();

  async function save(from: BotConversation, bot: Agent, { harness, ...wanted }: Choice) {
    const here = { company_id: companyId, task_id: from.task_id };
    const mine = harness === bot.adapter;
    const override = mine ? undefined : harness;
    let now = from;
    let moved = false;
    try {
      if (from.adapter_override !== override) {
        const result = await options.mutateAsync({ ...here, adapter_override: override ?? null });
        now = result.chat;
        moved = (from.adapter_override ?? bot.adapter) !== harness;
        if (moved) {
          const name = toolName(harness);
          onSaid(
            mine
              ? `${bot.name} answers with ${name} here again.`
              : result.model_cleared && !wanted.model
                ? `${bot.name} answers with ${name} in this chat now. The model from before belongs to the other tool, so ${name} uses its own.`
                : `${bot.name} answers with ${name} in this chat now.`,
          );
        }
      }
      const has = {
        model: now.model.model_from === "chat" ? (now.model.model ?? null) : null,
        effort: now.model.effort_from === "chat" ? (now.model.effort ?? null) : null,
      };
      if (has.model !== wanted.model || has.effort !== wanted.effort) now = (await setModel.mutateAsync({ ...here, ...wanted })).chat;
    } catch (error) {
      if (!moved) throw error;
      throw new Error(`The tool is changed, but the model is not. ${formatErrorMessage(error, "Choose it again.")}`);
    } finally {
      last.current = now;
    }
  }

  /**
   * One at a time, and of those that wait only the newest: the level is changed step by step with the
   * arrow keys. What went wrong is said for the last one.
   */
  async function change(choice: (from: BotConversation) => Choice) {
    if (!agent || !last.current) return;
    next.current = choice;
    if (going.current) return;
    going.current = true;
    setSaving(true);
    let failed: { error: unknown } | null = null;
    while (next.current) {
      const one = next.current;
      next.current = null;
      failed = null;
      try {
        await save(last.current, agent, one(last.current));
      } catch (error) {
        failed = { error };
      }
    }
    going.current = false;
    setSaving(false);
    setLevel(undefined);
    if (failed) throw failed.error;
  }

  function choose(picked: ModelSelectionPayload): Promise<void> {
    if (!agent) return Promise.resolve();
    const { harness, modelId } = picked;
    const mine = harness === agent.adapter;
    const entry = tools.find((one) => one.harness === harness);
    const levels = validEffortLevels(modelId, (picked.openrouter ? entry?.openrouterModels : entry?.models) ?? []);
    setLevel(picked.effort === undefined ? undefined : (picked.effort ?? ""));
    return change((from) => {
      // A level he chose here stays with another model of the same tool that has it.
      const { effort, effort_from } = from.model;
      const same = harness === (from.adapter_override ?? agent.adapter);
      const stays = same && modelId !== "" && effort_from === "chat" && levels.some((one) => one === effort);
      return {
        harness,
        model:
          serializeOpenRouterModelId({
            adapter: harness,
            slug: modelId,
            openrouter: picked.openrouter === true,
            hasExplicitProvider: mine && agentExplicitProvider(agent.adapter, agent.adapter_config) === "openrouter",
          }) || null,
        effort: picked.effort !== undefined ? picked.effort : stays ? (effort ?? null) : null,
      };
    });
  }

  const reset = () => (agent ? change(() => ({ harness: agent.adapter, model: null, effort: null })) : Promise.resolve());
  return {
    tool,
    tools,
    saving,
    /** The level he chose, until it is saved. */
    level,
    choose,
    reset,
  };
}
