import { useCallback, useEffect, useState } from "react";
import type { AdapterKind } from "../api/types";

export const MODEL_FAVORITES_STORAGE_KEY = "zerohead.model_favorites.v1";
const SYNC_EVENT = "zerohead:model-favorites-changed";

const VALID_HARNESSES = new Set<AdapterKind>([
  "claude_code",
  "codex",
  "cursor",
  "opencode",
  "pi",
  "antigravity",
  "http",
  "process",
]);

export interface ModelFavorite {
  harness: AdapterKind;
  modelId: string;
  openrouter?: boolean;
}

/**
 * In-memory session fallback used whenever `localStorage` reads OR writes throw (e.g., private
 * browsing or quota errors). When a write fails while reads still return stale data,
 * `storageWriteFailed` keeps successive session pins/unpins in memory until a write succeeds
 * or another tab fires a cross-tab `storage` event.
 */
let memoryFallback: ModelFavorite[] = [];
let storageWriteFailed = false;

function sameFavorite(a: ModelFavorite, b: ModelFavorite): boolean {
  return (
    a.harness === b.harness &&
    a.modelId === b.modelId &&
    Boolean(a.openrouter) === Boolean(b.openrouter)
  );
}

function sanitizeFavorites(raw: unknown): ModelFavorite[] {
  if (!Array.isArray(raw)) return [];
  const out: ModelFavorite[] = [];
  for (const item of raw) {
    if (!item || typeof item !== "object") continue;
    const rec = item as Record<string, unknown>;
    const harness = rec.harness;
    const modelId = rec.modelId;
    if (typeof harness !== "string" || !VALID_HARNESSES.has(harness as AdapterKind)) continue;
    if (typeof modelId !== "string" || modelId.trim() === "") continue;
    const fav: ModelFavorite = {
      harness: harness as AdapterKind,
      modelId: modelId.trim(),
      ...(rec.openrouter === true ? { openrouter: true } : {}),
    };
    if (!out.some((existing) => sameFavorite(existing, fav))) {
      out.push(fav);
    }
  }
  return out;
}

export function loadModelFavorites(): ModelFavorite[] {
  if (typeof window === "undefined") return [...memoryFallback];
  if (storageWriteFailed) {
    return [...memoryFallback];
  }
  try {
    const text = window.localStorage.getItem(MODEL_FAVORITES_STORAGE_KEY);
    if (!text) {
      memoryFallback = [];
      return [];
    }
    const parsed = sanitizeFavorites(JSON.parse(text));
    memoryFallback = parsed;
    return [...parsed];
  } catch {
    return [...memoryFallback];
  }
}

export function saveModelFavorites(favorites: readonly ModelFavorite[]): ModelFavorite[] {
  const clean = sanitizeFavorites(favorites);
  memoryFallback = clean;
  if (typeof window !== "undefined") {
    try {
      window.localStorage.setItem(MODEL_FAVORITES_STORAGE_KEY, JSON.stringify(clean));
      storageWriteFailed = false;
    } catch {
      // Keep successive toggles in memoryFallback instead of reloading stale localStorage reads.
      storageWriteFailed = true;
    }
    try {
      window.dispatchEvent(new CustomEvent(SYNC_EVENT));
    } catch {
      // Ignore synthetic environments without CustomEvent.
    }
  }
  return [...clean];
}

export function isModelFavorite(
  favorites: readonly ModelFavorite[],
  target: ModelFavorite,
): boolean {
  return favorites.some((fav) => sameFavorite(fav, target));
}

export function toggleModelFavorite(target: ModelFavorite): ModelFavorite[] {
  const current = loadModelFavorites();
  const exists = isModelFavorite(current, target);
  const next = exists
    ? current.filter((fav) => !sameFavorite(fav, target))
    : [
        ...current,
        {
          harness: target.harness,
          modelId: target.modelId.trim(),
          ...(target.openrouter ? { openrouter: true } : {}),
        },
      ];
  return saveModelFavorites(next);
}

/**
 * React hook keeping pinned models synchronized across components in the same tab
 * (via custom event) and across browser tabs (via `window` `storage` event).
 */
export function useModelFavorites() {
  const [favorites, setFavorites] = useState<ModelFavorite[]>(() => loadModelFavorites());

  useEffect(() => {
    const refresh = () => setFavorites(loadModelFavorites());
    const onStorage = (e: StorageEvent) => {
      if (e.key === MODEL_FAVORITES_STORAGE_KEY || e.key === null) {
        storageWriteFailed = false;
        if (e.key === MODEL_FAVORITES_STORAGE_KEY && typeof e.newValue === "string") {
          try {
            const parsed = sanitizeFavorites(JSON.parse(e.newValue));
            memoryFallback = parsed;
            setFavorites(parsed);
            return;
          } catch {
            // Fall through to normal reload.
          }
        }
        refresh();
      }
    };
    window.addEventListener(SYNC_EVENT, refresh);
    window.addEventListener("storage", onStorage);
    return () => {
      window.removeEventListener(SYNC_EVENT, refresh);
      window.removeEventListener("storage", onStorage);
    };
  }, []);

  const toggleFavorite = useCallback((target: ModelFavorite) => {
    const next = toggleModelFavorite(target);
    setFavorites(next);
    return next;
  }, []);

  const isFavorite = useCallback(
    (target: ModelFavorite) => isModelFavorite(favorites, target),
    [favorites],
  );

  return { favorites, isFavorite, toggleFavorite };
}
