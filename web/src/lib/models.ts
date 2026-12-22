import type {
  AdapterKind,
  EffortLevel,
  HarnessModels,
  ModelOption,
  OpenRouterModelsResult,
} from "../api/types";
import {
  agentExplicitProvider,
  modelSlug,
  parseStoredModelId,
  serializeOpenRouterModelId,
} from "./openrouter";

/** Canonical ascending order of reasoning effort levels (`plan/30` §3.1). */
export const EFFORT_LEVELS: readonly EffortLevel[] = [
  "off",
  "minimal",
  "low",
  "medium",
  "high",
  "xhigh",
  "max",
  "ultra",
];

/** Human-readable label for each `EffortLevel` (`plan/30` §4.2). */
export const EFFORT_LABELS: Record<EffortLevel, string> = {
  off: "Off",
  minimal: "Minimal",
  low: "Low",
  medium: "Medium",
  high: "High",
  xhigh: "Extra high",
  max: "Max",
  ultra: "Ultra",
};

export function effortLabel(level: string): string {
  return EFFORT_LABELS[level as EffortLevel] ?? level;
}

export function defaultEffortLabel(model: ModelOption | null): string {
  return model?.default_effort ? `Default (${effortLabel(model.default_effort)})` : "Default";
}

function fallbackModel(
  id: string,
  label: string,
  description: string | null,
  effort_levels: EffortLevel[],
  default_effort: EffortLevel | null,
  is_default: boolean,
  secondary = false,
): ModelOption {
  return {
    id,
    label,
    resolved_id: null,
    description,
    context_window: null,
    effort_levels,
    default_effort,
    effort_model_ids: {},
    is_default,
    secondary,
    subscription_note: null,
    source: "fallback",
  };
}

const CLAUDE_EFFORTS: EffortLevel[] = ["low", "medium", "high", "xhigh", "max"];
const CODEX_EFFORTS: EffortLevel[] = ["low", "medium", "high", "xhigh", "max"];
const OPENCODE_EFFORTS: EffortLevel[] = ["low", "medium", "high"];
const PI_EFFORTS: EffortLevel[] = ["off", "minimal", "low", "medium", "high", "xhigh", "max"];
const ANTIGRAVITY_EFFORTS: EffortLevel[] = ["low", "medium", "high", "xhigh"];
const OPENROUTER_EFFORTS: EffortLevel[] = ["low", "medium", "high"];

/**
 * Built-in curated proper-name fallback catalog per harness, matching
 * `crates/runner/src/models.rs::fallback_catalog`. Used when the computer is below
 * `MODEL_CATALOG_API_LEVEL` or before `harness.models` responds.
 */
export function fallbackHarnessCatalog(harness: AdapterKind): HarnessModels {
  let models: ModelOption[] = [];
  switch (harness) {
    case "claude_code":
      models = [
        fallbackModel("opus", "Claude Opus", "For complex work and deep reasoning", CLAUDE_EFFORTS, null, true),
        fallbackModel("sonnet", "Claude Sonnet", "Balanced speed and quality for everyday tasks", CLAUDE_EFFORTS, null, false),
        fallbackModel("fable", "Claude Fable", "For your toughest long-horizon challenges", CLAUDE_EFFORTS, null, false),
        fallbackModel("haiku", "Claude Haiku", "Fastest for quick answers and lightweight edits", [], null, false),
      ];
      break;
    case "codex":
      models = [
        fallbackModel("gpt-6-luna", "GPT-6 Luna", "Capable flagship for coding and complex tasks", CODEX_EFFORTS, "medium", true),
        fallbackModel("gpt-5.6-luna", "GPT-5.6 Luna", "Reliable earlier generation for steady coding work", CODEX_EFFORTS, "medium", false),
      ];
      break;
    case "cursor":
      models = [
        fallbackModel("auto", "Auto", "Automatically picks a strong model for the task", [], null, true),
        fallbackModel("gpt-5", "GPT-5", "Strong general reasoning and code generation", [], null, false),
        fallbackModel("sonnet-4-thinking", "Claude Sonnet 4 Thinking", "Step-by-step reasoning for tricky code changes", [], null, false),
      ];
      break;
    case "opencode":
      models = [
        fallbackModel("anthropic/claude-sonnet-4-5", "Anthropic: Claude Sonnet 4.5", "Balanced speed and quality for everyday coding", OPENCODE_EFFORTS, null, true),
        fallbackModel("openai/gpt-5", "OpenAI: GPT-5", "Strong general reasoning and code generation", OPENCODE_EFFORTS, null, false),
      ];
      break;
    case "pi":
      models = [
        fallbackModel("anthropic/claude-sonnet-4-5", "Anthropic: Claude Sonnet 4.5", "Balanced speed and quality for everyday coding", PI_EFFORTS, null, true),
        fallbackModel("openai/gpt-5", "OpenAI: GPT-5", "Strong general reasoning and code generation", PI_EFFORTS, null, false),
      ];
      break;
    case "antigravity":
      models = [
        fallbackModel("gemini-4-neon", "Gemini 4 Neon", "Balanced flagship for everyday work and reasoning", ANTIGRAVITY_EFFORTS, "medium", true),
        fallbackModel("gemini-4-carbon", "Gemini 4 Carbon", "Fast and efficient for quick iterations", ["low", "medium", "high"], "medium", false),
        fallbackModel("gemini-4-hydrogen", "Gemini 4 Hydrogen", "Deep reasoning for demanding engineering tasks", ANTIGRAVITY_EFFORTS, "medium", false),
        fallbackModel("gemini-pro-orchestrator-neon", "Orchestrator (Neon)", "Coordinates multi-step workflows across tools", [], null, false),
        fallbackModel("claude-opus-5-5", "Claude Opus 5.5", "For complex work and deep reasoning", ["low", "medium", "high"], "medium", false),
        fallbackModel("claude-sonnet-5-5", "Claude Sonnet 5.5", "Balanced speed and quality for everyday tasks", ["low", "medium", "high"], "medium", false),
      ];
      break;
    case "http":
    case "process":
      models = [];
      break;
  }
  return {
    harness,
    source: "fallback",
    account_note: null,
    fetched_at: null,
    models,
    problem: null,
  };
}

/** Curated fallback list for OpenRouter, matching `fallback_openrouter_models` in Rust. */
export function fallbackOpenRouterCatalog(): OpenRouterModelsResult {
  return {
    source: "fallback",
    fetched_at: null,
    models: [
      fallbackModel("anthropic/claude-sonnet-4-5", "Anthropic: Claude Sonnet 4.5", "Balanced speed and quality for everyday coding", OPENROUTER_EFFORTS, null, true),
      fallbackModel("anthropic/claude-opus-4-5", "Anthropic: Claude Opus 4.5", "For complex work and deep reasoning", OPENROUTER_EFFORTS, null, false),
      fallbackModel("openai/gpt-5", "OpenAI: GPT-5", "Strong general reasoning and code generation", OPENROUTER_EFFORTS, null, false),
      fallbackModel("google/gemini-2.5-pro", "Google: Gemini 2.5 Pro", "Long-context reasoning and analysis", OPENROUTER_EFFORTS, null, false),
    ],
    problem: null,
  };
}

/**
 * Returns the plain-English one-line guidance for a model option, always preferring a live
 * CLI-discovered or OpenRouter description when present and falling back to the built-in
 * curated guidance when absent.
 */
export function modelDescription(
  option: Pick<ModelOption, "id" | "resolved_id" | "description">,
  harness?: AdapterKind,
): string | null {
  const live = option.description?.trim();
  if (live) return live;
  if (harness) {
    const fallback = fallbackHarnessCatalog(harness).models;
    const match = fallback.find(
      (m) => m.id === option.id || (option.resolved_id != null && m.id === option.resolved_id),
    );
    if (match?.description) return match.description;
  }
  const orMatch = fallbackOpenRouterCatalog().models.find((m) => m.id === option.id);
  return orMatch?.description ?? null;
}

/** Compact model name for tight headers such as the Effort Console header. */
export function shortModelLabel(label: string): string {
  const trimmed = label.trim();
  const colonIdx = trimmed.indexOf(": ");
  const withoutProvider = colonIdx > 0 ? trimmed.slice(colonIdx + 2) : trimmed;
  if (withoutProvider.startsWith("Claude ") && withoutProvider.length > 10) {
    return withoutProvider.slice("Claude ".length);
  }
  return withoutProvider;
}

/** Readable short names for the multi-harness horizontal tab strip and search group headers. */
export const HARNESS_SHORT_NAMES: Record<AdapterKind, string> = {
  claude_code: "Claude",
  codex: "Codex",
  cursor: "Cursor",
  opencode: "OpenCode",
  pi: "Pi",
  antigravity: "Antigravity",
  http: "HTTP",
  process: "Process",
};

/** Formats a token count as a concise IBM Plex Mono context-window tag (e.g. `200k`, `1M`). */
export function formatContextWindow(tokens: number | null | undefined): string | null {
  if (typeof tokens !== "number" || !Number.isFinite(tokens) || tokens <= 0) return null;
  if (tokens >= 1_000_000) {
    const m = tokens / 1_000_000;
    return Number.isInteger(m) ? `${m}M` : `${m.toFixed(1)}M`;
  }
  if (tokens >= 1_000) {
    const k = Math.round(tokens / 1_000);
    return `${k}k`;
  }
  return String(tokens);
}

/** Concise labels for the Calibrated Segmented Step Bar. */
export const EFFORT_SHORT_LABELS: Record<EffortLevel, string> = {
  off: "Off",
  minimal: "Min",
  low: "Low",
  medium: "Med",
  high: "High",
  xhigh: "XHigh",
  max: "Max",
  ultra: "Ultra",
};

export function effortShortLabel(level: EffortLevel): string {
  return EFFORT_SHORT_LABELS[level] ?? effortLabel(level);
}

/** Calm 1-line micro-copy for the selected or previewed reasoning effort level. */
export function effortDescription(
  level: EffortLevel | null,
  defaultEffort?: EffortLevel | null,
): string {
  const effective = level ?? defaultEffort ?? null;
  const isDefault = level === null || (defaultEffort != null && level === defaultEffort);
  if (effective === null) {
    return "Follows the model's default reasoning depth.";
  }
  const base: Record<EffortLevel, string> = {
    off: "No extra reasoning — fastest direct response",
    minimal: "Fastest pass, minimal reasoning",
    low: "Quick reasoning for straightforward tasks",
    medium: "Balanced depth and speed",
    high: "Deep multi-step reasoning",
    xhigh: "Extended reasoning — slower, uses more quota",
    max: "Exhaustive reasoning — slower, higher quota use",
    ultra: "Maximum reasoning — slowest, highest quota use",
  };
  const copy = base[effective] ?? "Adjusted reasoning depth";
  return isDefault ? `${copy} (Default).` : `${copy}.`;
}

/** Whether an effort tier represents peak reasoning intensity (shown in calm monochrome copy). */
export function isPeakEffort(level: EffortLevel | string): boolean {
  return level === "max" || level === "ultra";
}

export interface AgentConfiguredModel {
  modelId: string;
  openrouter: boolean;
}

/**
 * Extracts an agent's configured model ID and provider identity (`openrouter` vs native)
 * from `adapter_config` using `modelSlug` (empty `modelId` when inheriting the harness default).
 * Used when a task override is blank (`Default (Follow <agent>)`) so effort options and previews
 * resolve against the right catalog rather than dropping OpenRouter provider identity.
 */
export function agentConfiguredModel(
  agent: { adapter?: AdapterKind; adapter_config?: unknown } | null | undefined,
): AgentConfiguredModel {
  if (!agent || typeof agent.adapter_config !== "object" || agent.adapter_config === null) {
    return { modelId: "", openrouter: false };
  }
  if (agent.adapter) {
    const orSlug = modelSlug(agent.adapter, agent.adapter_config);
    if (orSlug !== null) {
      return { modelId: orSlug.trim(), openrouter: true };
    }
  }
  const rec = agent.adapter_config as Record<string, unknown>;
  const raw = typeof rec.model === "string" ? rec.model.trim() : "";
  return { modelId: raw, openrouter: false };
}

/**
 * Extracts an agent's configured model ID from `adapter_config` (empty string when the agent
 * inherits the harness default).
 */
export function agentConfiguredModelId(
  agent: { adapter?: AdapterKind; adapter_config?: unknown } | null | undefined,
): string {
  return agentConfiguredModel(agent).modelId;
}

/**
 * Curated alias-to-label map for legacy model strings saved before discovery existed
 * (`plan/30` §4.3, matching `legacy_model_label` in `crates/runner/src/models.rs`).
 */
const LEGACY_LABELS: Readonly<Record<string, string>> = {
  // Claude Code
  opus: "Claude Opus",
  sonnet: "Claude Sonnet",
  haiku: "Claude Haiku",
  fable: "Claude Fable",
  "sonnet[1m]": "Claude Sonnet (1M context)",
  "opus[1m]": "Claude Opus (1M context)",
  opusplan: "Claude Opus (Plan) + Sonnet",
  // Codex
  "gpt-6.2-sol": "GPT-6.2 Sol",
  "gpt-6.2-astra": "GPT-6.2 Astra",
  "gpt-6.1-sol": "GPT-6.1 Sol",
  "gpt-6.1-terra": "GPT-6.1 Terra",
  "gpt-6-astra": "GPT-6 Astra",
  "gpt-6-luna": "GPT-6 Luna",
  "gpt-5.6-luna": "GPT-5.6 Luna",
  // Cursor
  auto: "Auto",
  "gpt-5": "GPT-5",
  "sonnet-4-thinking": "Claude Sonnet 4 Thinking",
  // Antigravity
  "gemini-4-neon": "Gemini 4 Neon",
  "gemini-4-carbon": "Gemini 4 Carbon",
  "gemini-4-hydrogen": "Gemini 4 Hydrogen",
  "gemini-pro-orchestrator-neon": "Orchestrator (Neon)",
  "gemini-pro-orchestrator": "Orchestrator (Carbon)",
  "gemini-pro-orchestrator-argon": "Orchestrator (Argon)",
  "claude-opus-5-5": "Claude Opus 5.5",
  "claude-sonnet-5-5": "Claude Sonnet 5.5",
  // OpenCode / Pi / OpenRouter common IDs
  "anthropic/claude-sonnet-4-5": "Anthropic: Claude Sonnet 4.5",
  "anthropic/claude-sonnet-5-5": "Anthropic: Claude Sonnet 5.5",
  "anthropic/claude-opus-4-5": "Anthropic: Claude Opus 4.5",
  "openai/gpt-5": "OpenAI: GPT-5",
  "google/gemini-2.5-pro": "Google: Gemini 2.5 Pro",
};

export function legacyModelLabel(id: string): string | null {
  return LEGACY_LABELS[id] ?? null;
}

export interface ResolvedModelMatch {
  option: ModelOption;
  /** Set when `id` matched an entry in `option.effort_model_ids` (e.g. Cursor variant ID). */
  matchedEffort: EffortLevel | null;
}

/**
 * Finds the `ModelOption` matching a saved `model` ID:
 * 1. Exact `option.id`
 * 2. `option.resolved_id` or a value in `option.effort_model_ids`
 */
export function resolveModelOption(
  id: string,
  models: readonly ModelOption[],
): ResolvedModelMatch | null {
  if (!id) return null;
  const exact = models.find((m) => m.id === id);
  if (exact) return { option: exact, matchedEffort: null };

  for (const m of models) {
    if (m.resolved_id && m.resolved_id === id) {
      return { option: m, matchedEffort: null };
    }
    if (m.effort_model_ids) {
      for (const [level, variantId] of Object.entries(m.effort_model_ids)) {
        if (variantId === id) {
          return { option: m, matchedEffort: level as EffortLevel };
        }
      }
    }
  }
  return null;
}

/**
 * Resolves a human-readable label for any saved `model` string (`plan/30` §4.3):
 * 1. Catalog `id`
 * 2. Catalog `resolved_id` or `effort_model_ids` reverse lookup
 * 3. Built-in curated alias-to-label map
 * 4. Raw ID as-is
 */
export function modelLabel(id: string, models: readonly ModelOption[]): string {
  if (!id) return defaultModelLabel(models);
  const match = resolveModelOption(id, models);
  if (match) return match.option.label;
  return legacyModelLabel(id) ?? id;
}

/** Label for the blank/`Default` model option, including the resolved default model when known. */
export function defaultModelLabel(models: readonly ModelOption[]): string {
  const def = models.find((m) => m.is_default);
  return def ? `Default (${def.label})` : "Default";
}

/** Union of all effort levels supported by any model in `models`, in canonical order. */
export function unionEffortLevels(models: readonly ModelOption[]): EffortLevel[] {
  const set = new Set<EffortLevel>();
  for (const m of models) {
    for (const level of m.effort_levels ?? []) {
      set.add(level);
    }
  }
  return EFFORT_LEVELS.filter((level) => set.has(level));
}

/**
 * Valid effort levels for `modelId` (or the harness's `is_default` model when `modelId === ""`).
 * For a custom `"Other model…"` ID not in `models`, returns the harness's union of effort levels.
 */
export function validEffortLevels(
  modelId: string,
  models: readonly ModelOption[],
): EffortLevel[] {
  if (models.length === 0) return [];
  if (!modelId) {
    const def = models.find((m) => m.is_default);
    return def ? [...(def.effort_levels ?? [])] : unionEffortLevels(models);
  }
  const match = resolveModelOption(modelId, models);
  if (match) return [...(match.option.effort_levels ?? [])];
  return unionEffortLevels(models);
}

/** The `ModelOption` whose `default_effort` applies when `modelId` is selected. */
export function effectiveModelOption(
  modelId: string,
  models: readonly ModelOption[],
): ModelOption | null {
  if (!modelId) return models.find((m) => m.is_default) ?? null;
  return resolveModelOption(modelId, models)?.option ?? null;
}

/**
 * Reads the saved effort level from `adapter_config`, falling back to Pi's legacy `thinking`
 * key when `effort` is absent.
 */
export function savedEffortValue(
  adapter: AdapterKind,
  config: Record<string, unknown>,
): string {
  if (typeof config.effort === "string" && config.effort !== "") return config.effort;
  if (adapter === "pi" && typeof config.thinking === "string" && config.thinking !== "") {
    return config.thinking;
  }
  return "";
}

/** Whether a catalog is large enough to warrant a searchable combobox instead of a plain menu. */
export function isLargeCatalog(models: readonly ModelOption[]): boolean {
  const primaryCount = models.filter((m) => !m.secondary).length;
  return primaryCount > 12 || models.length > 20;
}

/** Filters models client-side by human label, ID, or description. */
export function filterModels(models: readonly ModelOption[], query: string): ModelOption[] {
  const q = query.trim().toLowerCase();
  if (!q) return [...models];
  const terms = q.split(/\s+/).filter(Boolean);
  return models.filter((m) => {
    const haystack = `${m.label} ${m.id} ${m.resolved_id ?? ""} ${m.description ?? ""}`.toLowerCase();
    return terms.every((term) => haystack.includes(term));
  });
}

/** Quiet caption under a harness model picker (`plan/30` §4.1). */
export function catalogCaption(
  catalog: Pick<HarnessModels, "source" | "account_note" | "fetched_at">,
  nowMs = Date.now(),
): string {
  if (catalog.source === "discovered") {
    const who = catalog.account_note
      ? `From your ${catalog.account_note} plan`
      : "From your account";
    const when = catalog.fetched_at ? ` · Updated ${formatRelativeTime(catalog.fetched_at, nowMs)}` : "";
    return `${who}${when}`;
  }
  return "Using built-in list — Refresh to check your account";
}

/** Quiet caption under the OpenRouter model picker. */
export function openRouterCatalogCaption(
  catalog: Pick<OpenRouterModelsResult, "source" | "fetched_at">,
  nowMs = Date.now(),
): string {
  if (catalog.source === "discovered") {
    const when = catalog.fetched_at ? ` · Updated ${formatRelativeTime(catalog.fetched_at, nowMs)}` : "";
    return `From OpenRouter${when}`;
  }
  return "Using built-in list — Refresh to check OpenRouter";
}

function formatRelativeTime(timestampMs: number, nowMs: number): string {
  const diffSec = Math.max(0, Math.floor((nowMs - timestampMs) / 1000));
  if (diffSec < 60) return "just now";
  const diffMin = Math.floor(diffSec / 60);
  if (diffMin < 60) return `${diffMin}m ago`;
  const diffHr = Math.floor(diffMin / 60);
  if (diffHr < 24) return `${diffHr}h ago`;
  const diffDay = Math.floor(diffHr / 24);
  return `${diffDay}d ago`;
}

/**
 * Re-encodes or clears a task's `model_override` when moving between assignees whose adapter
 * or explicit Pi `provider` differs.
 *
 * - Parses `modelOverride` using `sourceAgent`'s adapter and explicit provider so Pi-to-Pi
 *   provider switches (`provider: "openrouter"` <-> provider-less Pi) and Pi <-> OpenCode
 *   switches preserve the true provider and catalog slug (`openrouter/auto`, etc.).
 * - Returns `null` when the destination assignee cannot run the override's provider or model.
 * - When `sourceAgent` and `nextAgent` have identical adapter & explicit provider (including
 *   queue failure recovery where the desired value is already in destination format), returns
 *   `modelOverride` unchanged without double-encoding.
 */
export function reconcileModelOverrideForAssignee(options: {
  sourceAgent: { adapter: AdapterKind; adapter_config: unknown } | null;
  nextAgent: { adapter: AdapterKind; adapter_config: unknown } | null;
  modelOverride: string | null;
  nextNativeCatalog: readonly ModelOption[];
  openRouterCatalog: readonly ModelOption[];
}): string | null {
  const { sourceAgent, nextAgent, modelOverride, nextNativeCatalog, openRouterCatalog } = options;
  if (!nextAgent || nextAgent.adapter === "http" || nextAgent.adapter === "process") {
    return null;
  }
  const trimmed = (modelOverride ?? "").trim();
  if (!trimmed) return null;

  const sourceAdapter = sourceAgent?.adapter ?? nextAgent.adapter;
  const sourceExplicit = sourceAgent
    ? agentExplicitProvider(sourceAgent.adapter, sourceAgent.adapter_config)
    : agentExplicitProvider(nextAgent.adapter, nextAgent.adapter_config);
  const nextExplicit = agentExplicitProvider(nextAgent.adapter, nextAgent.adapter_config);

  const adapterChanged = sourceAdapter !== nextAgent.adapter;
  const providerChanged = sourceExplicit !== nextExplicit;
  if (!adapterChanged && !providerChanged) {
    return modelOverride;
  }

  const parsed = parseStoredModelId({
    adapter: sourceAdapter,
    stored: trimmed,
    explicitProvider: sourceExplicit,
  });

  const nextSupportsOr = nextAgent.adapter === "pi" || nextAgent.adapter === "opencode";
  const nextHasExplicitOr = nextExplicit === "openrouter";
  const nextHasExplicitNonOr = nextExplicit !== null && nextExplicit !== "openrouter";

  if (parsed.openrouter) {
    // Destination cannot run OpenRouter models (different harness or Pi locked to a non-OpenRouter provider).
    if (!nextSupportsOr || nextHasExplicitNonOr) return null;
    if (adapterChanged && resolveModelOption(parsed.slug, openRouterCatalog) === null) {
      return null;
    }
    return serializeOpenRouterModelId({
      adapter: nextAgent.adapter,
      slug: parsed.slug,
      openrouter: true,
      hasExplicitProvider: nextHasExplicitOr,
    });
  }

  // Source override was a native model: cannot silently reinterpret as OpenRouter on a Pi agent
  // locked to `provider: "openrouter"`.
  if (nextHasExplicitOr) return null;
  if (
    (adapterChanged || providerChanged) &&
    resolveModelOption(parsed.slug, nextNativeCatalog) === null
  ) {
    return null;
  }
  return parsed.slug;
}
