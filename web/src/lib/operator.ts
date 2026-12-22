import type { EffortLevel, OperatorConfig } from "../api/types";

export const MAX_OPERATOR_TURNS = 6;
export const MIN_TURNS_PER_HOUR = 1;
export const MAX_TURNS_PER_HOUR = 240;
export const DEFAULT_TURNS_PER_HOUR = 30;
export const OPERATOR_DISABLED_COPY =
  "Connect an operator model in Settings → Tools & integrations to ask questions or plan changes";

/** Effort levels accepted by `crates/runner/src/operator.rs::validate` (excludes `ultra`). */
export const OPERATOR_EFFORT_LEVELS: readonly EffortLevel[] = [
  "off",
  "minimal",
  "low",
  "medium",
  "high",
  "xhigh",
  "max",
];

const MODEL_PART_RE = /^[A-Za-z0-9][A-Za-z0-9._-]*$/;

/** Matches `crates/runner/src/operator.rs::validate` for `openrouter/vendor/model`. */
export function isValidOperatorModel(value: string): boolean {
  const trimmed = value.trim();
  if (!trimmed.startsWith("openrouter/")) return false;
  const slug = trimmed.slice("openrouter/".length);
  if (slug.length === 0 || slug.length > 160) return false;
  const slash = slug.indexOf("/");
  if (slash <= 0 || slash === slug.length - 1) return false;
  if (slug.indexOf("/", slash + 1) !== -1) return false;
  const vendor = slug.slice(0, slash);
  const model = slug.slice(slash + 1);
  if (vendor === "openrouter") return false;
  return MODEL_PART_RE.test(vendor) && MODEL_PART_RE.test(model);
}

/** Ensures an OpenRouter model ID carries the `openrouter/` prefix expected by Pi. */
export function normalizeOpenRouterModel(id: string): string {
  const trimmed = id.trim();
  if (!trimmed) return "";
  return trimmed.startsWith("openrouter/") ? trimmed : `openrouter/${trimmed}`;
}

export function isOperatorConfigured(config: OperatorConfig | null | undefined): boolean {
  if (!config) return false;
  return config.enabled && config.adapter === "pi" && Boolean(config.model);
}

function isWordBoundary(target: string, index: number): boolean {
  return index === 0 || /[\s/_#-]/.test(target[index - 1]!);
}

function matchesAcronym(target: string, token: string): boolean {
  let ti = 0;
  let lastMatched = -2;
  for (let qi = 0; qi < token.length; qi += 1) {
    const ch = token[qi]!;
    let found = -1;
    for (let i = ti; i < target.length; i += 1) {
      if (target[i] !== ch) continue;
      if (isWordBoundary(target, i) || i === lastMatched + 1) {
        found = i;
        break;
      }
    }
    if (found < 0) return false;
    lastMatched = found;
    ti = found + 1;
  }
  return true;
}

/**
 * Lightweight, deterministic fuzzy matcher for instant local Ctrl/Cmd+K search.
 * Returns a positive score when `query` matches `label` (higher is a stronger match),
 * or `0` when it does not match.
 */
export function fuzzyScore(label: string, rawQuery: string): number {
  const query = rawQuery.trim().toLowerCase();
  if (!query) return 1;
  const target = label.toLowerCase();
  if (target === query) return 1000;
  if (target.startsWith(query)) return 800 - (target.length - query.length) * 0.01;
  const subIdx = target.indexOf(query);
  if (subIdx >= 0) return 600 - subIdx * 2 - target.length * 0.01;

  // Token match: every whitespace-separated token matches as a substring or word-boundary acronym.
  const tokens = query.split(/\s+/).filter(Boolean);
  if (
    tokens.length > 1 &&
    tokens.every((token) => target.includes(token) || matchesAcronym(target, token))
  ) {
    return 450 - target.length * 0.01;
  }

  // Single-token word-boundary acronym (e.g. "stg" -> "Settings / General", "par" -> "Pause all routines").
  if (tokens.length === 1 && query.length >= 2 && matchesAcronym(target, query)) {
    return 250 - target.length * 0.01;
  }

  return 0;
}

export interface OperatorTurnSummaryInput {
  prompt: string;
  text: string;
  blockCount: number;
}

/** Produces a concise plain-text summary of an ephemeral Operator conversation. */
export function summarizeOperatorConversation(turns: readonly OperatorTurnSummaryInput[]): string {
  const completed = turns.filter((t) => t.prompt.trim().length > 0);
  if (completed.length === 0) return "";
  const first = completed[0]!.prompt.trim();
  const clipped = first.length > 72 ? `${first.slice(0, 71).trimEnd()}…` : first;
  const cards = completed.reduce((sum, t) => sum + t.blockCount, 0);
  const turnWords = `${completed.length} ${completed.length === 1 ? "turn" : "turns"}`;
  const cardWords = cards > 0 ? ` · ${cards} ${cards === 1 ? "card" : "cards"}` : "";
  return `${turnWords}${cardWords} — “${clipped}”`;
}
