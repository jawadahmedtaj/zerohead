import { act, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  isModelFavorite,
  loadModelFavorites,
  MODEL_FAVORITES_STORAGE_KEY,
  saveModelFavorites,
  toggleModelFavorite,
  useModelFavorites,
} from "./modelFavorites";

afterEach(() => {
  vi.restoreAllMocks();
  saveModelFavorites([]);
  window.localStorage.clear();
});

describe("modelFavorites", () => {
  it("persists starred models in user-starred order and toggles cleanly", () => {
    expect(loadModelFavorites()).toEqual([]);

    const first = toggleModelFavorite({ harness: "claude_code", modelId: "opus" });
    expect(first).toEqual([{ harness: "claude_code", modelId: "opus" }]);

    const second = toggleModelFavorite({ harness: "codex", modelId: "gpt-6-luna" });
    expect(second).toEqual([
      { harness: "claude_code", modelId: "opus" },
      { harness: "codex", modelId: "gpt-6-luna" },
    ]);

    const third = toggleModelFavorite({
      harness: "pi",
      modelId: "anthropic/claude-sonnet-4-5",
      openrouter: true,
    });
    expect(third).toHaveLength(3);
    expect(isModelFavorite(third, { harness: "pi", modelId: "anthropic/claude-sonnet-4-5", openrouter: true })).toBe(true);
    expect(isModelFavorite(third, { harness: "pi", modelId: "anthropic/claude-sonnet-4-5" })).toBe(false);

    // Unstarring preserves order of remaining entries.
    const removed = toggleModelFavorite({ harness: "claude_code", modelId: "opus" });
    expect(removed).toEqual([
      { harness: "codex", modelId: "gpt-6-luna" },
      { harness: "pi", modelId: "anthropic/claude-sonnet-4-5", openrouter: true },
    ]);
    expect(loadModelFavorites()).toEqual(removed);
  });

  it("handles malformed storage, invalid entries, duplicates, and unavailable localStorage safely", () => {
    window.localStorage.setItem(MODEL_FAVORITES_STORAGE_KEY, "{not-valid-json");
    expect(loadModelFavorites()).toEqual([]);

    window.localStorage.setItem(
      MODEL_FAVORITES_STORAGE_KEY,
      JSON.stringify([
        { harness: "claude_code", modelId: "opus" },
        { harness: "claude_code", modelId: "opus" }, // duplicate
        { harness: "unknown_adapter", modelId: "foo" }, // invalid harness
        { harness: "codex", modelId: "" }, // empty modelId
        null,
        42,
      ]),
    );
    expect(loadModelFavorites()).toEqual([{ harness: "claude_code", modelId: "opus" }]);

    saveModelFavorites([]);
    vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => {
      throw new Error("SecurityError");
    });
    expect(loadModelFavorites()).toEqual([]);
  });

  it("preserves successive favorite toggles in memory when localStorage throws", () => {
    vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => {
      throw new Error("SecurityError");
    });
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new Error("QuotaExceededError");
    });

    const hook = renderHook(() => useModelFavorites());
    act(() => {
      hook.result.current.toggleFavorite({ harness: "claude_code", modelId: "opus" });
    });
    act(() => {
      hook.result.current.toggleFavorite({ harness: "codex", modelId: "gpt-6-luna" });
    });

    expect(hook.result.current.favorites).toEqual([
      { harness: "claude_code", modelId: "opus" },
      { harness: "codex", modelId: "gpt-6-luna" },
    ]);
    expect(loadModelFavorites()).toEqual([
      { harness: "claude_code", modelId: "opus" },
      { harness: "codex", modelId: "gpt-6-luna" },
    ]);

    act(() => {
      hook.result.current.toggleFavorite({ harness: "claude_code", modelId: "opus" });
    });
    expect(hook.result.current.favorites).toEqual([{ harness: "codex", modelId: "gpt-6-luna" }]);
  });

  it("keeps successive session pins and unpins when only localStorage.setItem throws while reads return stale data, and still syncs cross-tab events", () => {
    window.localStorage.setItem(
      MODEL_FAVORITES_STORAGE_KEY,
      JSON.stringify([{ harness: "claude_code", modelId: "opus" }]),
    );
    expect(loadModelFavorites()).toEqual([{ harness: "claude_code", modelId: "opus" }]);

    // Only setItem throws; getItem continues returning the stale entry ["opus"].
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new Error("QuotaExceededError");
    });

    const hook = renderHook(() => useModelFavorites());
    act(() => {
      hook.result.current.toggleFavorite({ harness: "codex", modelId: "gpt-6-luna" });
    });
    expect(hook.result.current.favorites).toEqual([
      { harness: "claude_code", modelId: "opus" },
      { harness: "codex", modelId: "gpt-6-luna" },
    ]);

    // A second pin must keep both previous pins instead of reloading stale ["opus"].
    act(() => {
      hook.result.current.toggleFavorite({ harness: "pi", modelId: "openai/gpt-5", openrouter: true });
    });
    expect(hook.result.current.favorites).toEqual([
      { harness: "claude_code", modelId: "opus" },
      { harness: "codex", modelId: "gpt-6-luna" },
      { harness: "pi", modelId: "openai/gpt-5", openrouter: true },
    ]);

    // Unpinning the stale entry must stay unpinned in this session.
    act(() => {
      hook.result.current.toggleFavorite({ harness: "claude_code", modelId: "opus" });
    });
    expect(hook.result.current.favorites).toEqual([
      { harness: "codex", modelId: "gpt-6-luna" },
      { harness: "pi", modelId: "openai/gpt-5", openrouter: true },
    ]);

    // A cross-tab StorageEvent from another tab still updates cleanly.
    const crossTabPayload = JSON.stringify([{ harness: "cursor", modelId: "auto" }]);
    act(() => {
      window.dispatchEvent(
        new StorageEvent("storage", {
          key: MODEL_FAVORITES_STORAGE_KEY,
          newValue: crossTabPayload,
        }),
      );
    });
    expect(hook.result.current.favorites).toEqual([{ harness: "cursor", modelId: "auto" }]);
  });

  it("syncs across same-tab hooks and cross-tab storage events", () => {
    const hookA = renderHook(() => useModelFavorites());
    const hookB = renderHook(() => useModelFavorites());

    act(() => {
      hookA.result.current.toggleFavorite({ harness: "claude_code", modelId: "sonnet" });
    });

    expect(hookA.result.current.favorites).toEqual([{ harness: "claude_code", modelId: "sonnet" }]);
    expect(hookB.result.current.favorites).toEqual([{ harness: "claude_code", modelId: "sonnet" }]);
    expect(hookB.result.current.isFavorite({ harness: "claude_code", modelId: "sonnet" })).toBe(true);

    // Simulate a write from another tab + StorageEvent.
    window.localStorage.setItem(
      MODEL_FAVORITES_STORAGE_KEY,
      JSON.stringify([{ harness: "codex", modelId: "gpt-6-luna" }]),
    );
    act(() => {
      window.dispatchEvent(
        new StorageEvent("storage", {
          key: MODEL_FAVORITES_STORAGE_KEY,
          newValue: window.localStorage.getItem(MODEL_FAVORITES_STORAGE_KEY),
        }),
      );
    });

    expect(hookA.result.current.favorites).toEqual([{ harness: "codex", modelId: "gpt-6-luna" }]);
    expect(hookB.result.current.favorites).toEqual([{ harness: "codex", modelId: "gpt-6-luna" }]);

    saveModelFavorites([]);
  });
});
