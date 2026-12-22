import { describe, expect, it } from "vitest";
import { reconcileModelOverrideForAssignee } from "./models";
import {
  OPENROUTER_SETTINGS_PATH,
  agentExplicitProvider,
  configForOpenRouter,
  hasOwnKey,
  modelSlug,
  needsInstallKey,
  parseStoredModelId,
  serializeOpenRouterModelId,
  slugProblem,
  usesOpenRouter,
} from "./openrouter";

describe("which agents use OpenRouter (the engine's rules, crates/engine/src/openrouter.rs)", () => {
  it("reads Pi's provider and model and OpenCode's model, and nothing else", () => {
    const cases: [Parameters<typeof modelSlug>[0], Record<string, unknown>, string | null][] = [
      ["pi", { provider: "openrouter", model: "a/b" }, "a/b"],
      ["pi", { provider: "openrouter" }, ""],
      ["pi", { model: "openrouter/a/b" }, "a/b"],
      ["pi", { provider: "openai", model: "openrouter/a/b" }, null],
      ["pi", { model: "a/b" }, null],
      ["opencode", { model: "openrouter/a/b" }, "a/b"],
      ["opencode", { model: "anthropic/x" }, null],
      ["opencode", {}, null],
      ["claude_code", { model: "openrouter/a/b" }, null],
      ["codex", { model: "openrouter/a/b" }, null],
    ];
    for (const [adapter, config, slug] of cases) {
      expect(modelSlug(adapter, config), `${adapter} ${JSON.stringify(config)}`).toBe(slug);
      expect(usesOpenRouter(adapter, config)).toBe(slug !== null);
    }
  });

  it("an agent's own key wins, and it is seen masked", () => {
    const mine = { model: "openrouter/a/b", env: { OPENROUTER_API_KEY: { set: true } } };
    expect(hasOwnKey(mine)).toBe(true);
    expect(needsInstallKey("opencode", mine)).toBe(false);
    expect(needsInstallKey("opencode", { model: "openrouter/a/b", env: { OTHER: { set: true } } })).toBe(true);
    expect(needsInstallKey("opencode", { model: "a/b" })).toBe(false);
  });

  it("checks a model name as the server does", () => {
    for (const good of ["anthropic/claude-sonnet-4-5", "openrouter/auto", "@preset/mine", "deepseek/deepseek-r1:free"]) {
      expect(slugProblem(good), good).toBeNull();
    }
    for (const bad of ["", "a b/c", "a/b\n", "-x/y", "noslash", "/b", "a/"]) {
      expect(slugProblem(bad), JSON.stringify(bad)).not.toBeNull();
    }
  });

  it("writes the settings each tool reads, and leaves the others as they were", () => {
    expect(configForOpenRouter("pi", " anthropic/x ", { thinking: "high" })).toEqual({
      thinking: "high",
      provider: "openrouter",
      model: "anthropic/x",
    });
    expect(configForOpenRouter("opencode", "anthropic/x", { agent: "build" })).toEqual({
      agent: "build",
      model: "openrouter/anthropic/x",
    });
    expect(OPENROUTER_SETTINGS_PATH).toBe("/settings/tools#openrouter");
  });

  it("serializes and round-trips openrouter/auto, identical native/OpenRouter slugs, and Pi explicit-provider overrides", () => {
    expect(agentExplicitProvider("pi", { provider: "openrouter" })).toBe("openrouter");
    expect(agentExplicitProvider("pi", { model: "openrouter/auto" })).toBeNull();
    expect(agentExplicitProvider("opencode", { provider: "openrouter" })).toBeNull();

    // OpenCode and provider-less Pi (e.g. Standalone Chat) always prepend one routing prefix,
    // so catalog slug `openrouter/auto` serializes to `openrouter/openrouter/auto` and round-trips.
    for (const adapter of ["opencode", "pi"] as const) {
      const wireAuto = serializeOpenRouterModelId({
        adapter,
        slug: "openrouter/auto",
        openrouter: true,
        hasExplicitProvider: false,
      });
      expect(wireAuto).toBe("openrouter/openrouter/auto");
      expect(parseStoredModelId({ adapter, stored: wireAuto })).toEqual({
        slug: "openrouter/auto",
        openrouter: true,
      });

      const wireSharedOr = serializeOpenRouterModelId({
        adapter,
        slug: "anthropic/claude-sonnet-4-5",
        openrouter: true,
        hasExplicitProvider: false,
      });
      expect(wireSharedOr).toBe("openrouter/anthropic/claude-sonnet-4-5");
      expect(parseStoredModelId({ adapter, stored: wireSharedOr })).toEqual({
        slug: "anthropic/claude-sonnet-4-5",
        openrouter: true,
      });

      // Native route with identical slug stays unprefixed and round-trips as native.
      const wireSharedNative = serializeOpenRouterModelId({
        adapter,
        slug: "anthropic/claude-sonnet-4-5",
        openrouter: false,
      });
      expect(wireSharedNative).toBe("anthropic/claude-sonnet-4-5");
      expect(parseStoredModelId({ adapter, stored: wireSharedNative })).toEqual({
        slug: "anthropic/claude-sonnet-4-5",
        openrouter: false,
      });
    }

    // Pi with explicit `provider: "openrouter"` preserves raw catalog slugs without double-prefixing.
    expect(
      serializeOpenRouterModelId({
        adapter: "pi",
        slug: "openrouter/auto",
        openrouter: true,
        hasExplicitProvider: true,
      }),
    ).toBe("openrouter/auto");
    expect(
      parseStoredModelId({
        adapter: "pi",
        stored: "openrouter/auto",
        explicitProvider: "openrouter",
      }),
    ).toEqual({ slug: "openrouter/auto", openrouter: true });

    // configForOpenRouter on OpenCode also preserves `openrouter/auto` as `openrouter/openrouter/auto`.
    expect(configForOpenRouter("opencode", "openrouter/auto")).toEqual({
      model: "openrouter/openrouter/auto",
    });
    expect(configForOpenRouter("pi", "openrouter/auto")).toEqual({
      provider: "openrouter",
      model: "openrouter/auto",
    });
  });

  it("reconciles task model overrides across Pi explicit-provider changes and Pi <-> OpenCode without double-encoding", () => {
    const orCatalog = [
      {
        id: "anthropic/claude-sonnet-4-5",
        label: "OpenRouter Sonnet",
        effort_levels: ["low", "medium", "high"] as ("low" | "medium" | "high")[],
        default_effort: "medium" as const,
        effort_model_ids: {},
        is_default: false,
        secondary: false,
        source: "discovered" as const,
      },
      {
        id: "openrouter/auto",
        label: "OpenRouter: Auto",
        effort_levels: [] as [],
        default_effort: null,
        effort_model_ids: {},
        is_default: false,
        secondary: false,
        source: "discovered" as const,
      },
    ];
    const nativeCatalog = [
      {
        id: "claude-sonnet-4-5",
        label: "Native Sonnet",
        effort_levels: ["low", "high"] as ("low" | "high")[],
        default_effort: "low" as const,
        effort_model_ids: {},
        is_default: true,
        secondary: false,
        source: "discovered" as const,
      },
    ];

    const piProviderless = { adapter: "pi" as const, adapter_config: { model: "claude-sonnet-4-5" } };
    const piOpenRouter = { adapter: "pi" as const, adapter_config: { provider: "openrouter", model: "anthropic/claude-sonnet-4-5" } };
    const piAnthropic = { adapter: "pi" as const, adapter_config: { provider: "anthropic", model: "claude-sonnet-4-5" } };
    const opencodeNative = { adapter: "opencode" as const, adapter_config: { model: "claude-sonnet-4-5" } };

    // 1. Provider-less Pi (`openrouter/anthropic/...`) -> Pi with `provider: "openrouter"` strips routing prefix cleanly.
    expect(
      reconcileModelOverrideForAssignee({
        sourceAgent: piProviderless,
        nextAgent: piOpenRouter,
        modelOverride: "openrouter/anthropic/claude-sonnet-4-5",
        nextNativeCatalog: nativeCatalog,
        openRouterCatalog: orCatalog,
      }),
    ).toBe("anthropic/claude-sonnet-4-5");

    // 2. Reverse: Pi with `provider: "openrouter"` (`anthropic/...` and `openrouter/auto`) -> provider-less Pi prepends routing prefix.
    expect(
      reconcileModelOverrideForAssignee({
        sourceAgent: piOpenRouter,
        nextAgent: piProviderless,
        modelOverride: "anthropic/claude-sonnet-4-5",
        nextNativeCatalog: nativeCatalog,
        openRouterCatalog: orCatalog,
      }),
    ).toBe("openrouter/anthropic/claude-sonnet-4-5");
    expect(
      reconcileModelOverrideForAssignee({
        sourceAgent: piOpenRouter,
        nextAgent: piProviderless,
        modelOverride: "openrouter/auto",
        nextNativeCatalog: nativeCatalog,
        openRouterCatalog: orCatalog,
      }),
    ).toBe("openrouter/openrouter/auto");

    // 3. Pi with `provider: "openrouter"` -> OpenCode prepends routing prefix cleanly.
    expect(
      reconcileModelOverrideForAssignee({
        sourceAgent: piOpenRouter,
        nextAgent: opencodeNative,
        modelOverride: "anthropic/claude-sonnet-4-5",
        nextNativeCatalog: nativeCatalog,
        openRouterCatalog: orCatalog,
      }),
    ).toBe("openrouter/anthropic/claude-sonnet-4-5");

    // 4. Native Pi override -> Pi locked to `provider: "openrouter"` is cleared atomically (never reinterpreted as OpenRouter).
    expect(
      reconcileModelOverrideForAssignee({
        sourceAgent: piProviderless,
        nextAgent: piOpenRouter,
        modelOverride: "claude-sonnet-4-5",
        nextNativeCatalog: nativeCatalog,
        openRouterCatalog: orCatalog,
      }),
    ).toBeNull();

    // 5. OpenRouter Pi override -> Pi locked to `provider: "anthropic"` is cleared atomically.
    expect(
      reconcileModelOverrideForAssignee({
        sourceAgent: piOpenRouter,
        nextAgent: piAnthropic,
        modelOverride: "anthropic/claude-sonnet-4-5",
        nextNativeCatalog: nativeCatalog,
        openRouterCatalog: orCatalog,
      }),
    ).toBeNull();

    // 6. Queue failure recovery (sourceAgent === nextAgent): already serialized for destination -> never double-encoded!
    expect(
      reconcileModelOverrideForAssignee({
        sourceAgent: piProviderless,
        nextAgent: piProviderless,
        modelOverride: "openrouter/anthropic/claude-sonnet-4-5",
        nextNativeCatalog: nativeCatalog,
        openRouterCatalog: orCatalog,
      }),
    ).toBe("openrouter/anthropic/claude-sonnet-4-5");
  });
});
