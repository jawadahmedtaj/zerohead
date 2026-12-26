import { act, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { MemoryRouter } from "react-router";
import { afterEach, describe, expect, it, onTestFinished, vi } from "vitest";
import type { ModelOption } from "../../api/types";
import { saveModelFavorites } from "../../lib/modelFavorites";
import { EffortSliderPopover } from "./EffortSliderPopover";
import { UnifiedModelSelector, type AdapterCatalogEntry } from "./UnifiedModelSelector";
import { findFixedContainingBlock, hasFixedContainingBlock } from "./useAnchoredPopover";

const CLAUDE_MODELS: ModelOption[] = [
  {
    id: "opus",
    label: "Claude Opus",
    resolved_id: "claude-opus-5-5",
    description: "For complex work and deep reasoning",
    context_window: 1_000_000,
    effort_levels: ["low", "medium", "high", "xhigh", "max"],
    default_effort: "medium",
    effort_model_ids: {},
    is_default: true,
    secondary: false,
    source: "discovered",
  },
  {
    id: "sonnet",
    label: "Claude Sonnet",
    resolved_id: "claude-sonnet-5-5",
    description: "Balanced speed and quality for everyday tasks",
    context_window: 200_000,
    effort_levels: ["low", "medium", "high", "xhigh", "max"],
    default_effort: "medium",
    effort_model_ids: {},
    is_default: false,
    secondary: false,
    source: "discovered",
  },
  {
    id: "haiku",
    label: "Claude Haiku",
    description: "Fastest for quick answers",
    effort_levels: [],
    default_effort: null,
    effort_model_ids: {},
    is_default: false,
    secondary: false,
    source: "discovered",
  },
  {
    id: "claude-opus-4-6",
    label: "Claude Opus 4.6",
    description: "Previous generation flagship",
    effort_levels: ["low", "medium", "high", "max"],
    default_effort: null,
    effort_model_ids: {},
    is_default: false,
    secondary: true,
    source: "discovered",
  },
];

const CODEX_MODELS: ModelOption[] = [
  {
    id: "gpt-6-luna",
    label: "GPT-6 Luna",
    description: "Capable flagship for coding and complex tasks",
    context_window: 400_000,
    effort_levels: ["low", "medium", "high", "xhigh", "max"],
    default_effort: "medium",
    effort_model_ids: {},
    is_default: true,
    secondary: false,
    source: "discovered",
  },
];

const MULTI_ADAPTERS: AdapterCatalogEntry[] = [
  { harness: "claude_code", label: "Claude Code", models: CLAUDE_MODELS },
  { harness: "codex", label: "Codex", models: CODEX_MODELS },
];

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
  saveModelFavorites([]);
  window.localStorage.clear();
});

describe("UnifiedModelSelector (Editorial Instrument Sheet)", () => {
  it("supports Split-Cap Trigger, named horizontal tool strip, Pinned tab, context tags, and + Tools link", async () => {
    const user = userEvent.setup();
    const onSelect = vi.fn();

    render(
      <MemoryRouter>
        <UnifiedModelSelector
          variant="split"
          harness="claude_code"
          adapters={MULTI_ADAPTERS}
          value="sonnet"
          effort="medium"
          showEffortPane
          onSelect={onSelect}
        />
      </MemoryRouter>,
    );

    // Split-Cap Trigger exposes both Model segment and Reasoning effort segment.
    const modelBtn = screen.getByRole("button", { name: /Model: Claude Sonnet/ });
    const effortBtn = screen.getByRole("button", { name: /Reasoning effort: Medium/ });
    expect(modelBtn).toBeInTheDocument();
    expect(effortBtn).toBeInTheDocument();

    await user.click(modelBtn);

    // Top horizontal tab strip has Pinned + readable short tool names + Tools link.
    const tablist = screen.getByRole("tablist", { name: "Agent tools" });
    expect(within(tablist).getByRole("tab", { name: "Pinned" })).toBeInTheDocument();
    expect(within(tablist).getByRole("tab", { name: "Claude" })).toHaveAttribute(
      "aria-selected",
      "true",
    );
    expect(within(tablist).getByRole("tab", { name: "Codex" })).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Connect more agent tools" })).toHaveAttribute(
      "href",
      "/settings/tools",
    );

    // Context window tags render in monospace when provided.
    const listbox = screen.getByRole("listbox", { name: "Model" });
    expect(within(listbox).getByText("1M")).toBeInTheDocument();
    expect(within(listbox).getByText("200k")).toBeInTheDocument();

    // Pin Claude Opus and switch to Codex to pin GPT-6 Luna.
    await user.click(screen.getByRole("button", { name: "Pin Claude Opus" }));
    await user.click(within(tablist).getByRole("tab", { name: "Codex" }));
    await user.click(screen.getByRole("button", { name: "Pin GPT-6 Luna" }));

    // Switch to Pinned view and verify both pinned models appear in user-pinned order.
    await user.click(within(tablist).getByRole("tab", { name: "Pinned" }));
    const labels = Array.from(listbox.querySelectorAll(".ems-option-label")).map(
      (n) => n.textContent,
    );
    expect(labels).toEqual(["Claude Opus", "GPT-6 Luna"]);

    await user.click(within(listbox).getByRole("option", { name: /^GPT-6 Luna/ }));
    expect(onSelect).toHaveBeenCalledWith({ harness: "codex", modelId: "gpt-6-luna" });
  });

  it("opens Compact Tuning Mode from right Split-Cap segment and expands seamlessly to Full Model Sheet via Switch model", async () => {
    const user = userEvent.setup();
    const onEffortChange = vi.fn();

    render(
      <MemoryRouter>
        <UnifiedModelSelector
          variant="split"
          harness="claude_code"
          adapters={MULTI_ADAPTERS}
          value="sonnet"
          effort="medium"
          showEffortPane
          onEffortChange={onEffortChange}
          onSelect={vi.fn()}
        />
      </MemoryRouter>,
    );

    await user.click(screen.getByRole("button", { name: /Reasoning effort: Medium/ }));
    const dialog = await screen.findByRole("dialog", { name: "Reasoning effort" });
    expect(dialog).toHaveAttribute("data-ems-density", "compact");

    // Change effort in Compact Tuning Mode.
    await user.click(within(dialog).getByRole("button", { name: "High" }));
    expect(onEffortChange).toHaveBeenCalledWith("high");

    // Click Switch model to seamlessly expand into Full Model Sheet in place.
    await user.click(within(dialog).getByRole("button", { name: /Switch model/ }));
    expect(await screen.findByRole("listbox", { name: "Model" })).toBeInTheDocument();
    expect(screen.getByLabelText("Filter models")).toHaveFocus();
  });

  it("performs grouped cross-tool search across all connected harnesses", async () => {
    const user = userEvent.setup();
    const onSelect = vi.fn();

    render(
      <MemoryRouter>
        <UnifiedModelSelector
          variant="split"
          harness="claude_code"
          adapters={MULTI_ADAPTERS}
          value="opus"
          showEffortPane
          onSelect={onSelect}
        />
      </MemoryRouter>,
    );

    await user.click(screen.getByRole("button", { name: /Model: Claude Opus/ }));
    const filter = screen.getByLabelText("Filter models");
    await user.type(filter, "complex");

    const listbox = screen.getByRole("listbox", { name: "Model" });
    // Matches both Claude Opus ("For complex work...") and Codex GPT-6 Luna ("...complex tasks")
    // grouped under readable tool headers.
    expect(within(listbox).getByText("Claude")).toBeInTheDocument();
    expect(within(listbox).getByText("Codex")).toBeInTheDocument();
    expect(within(listbox).getByRole("option", { name: /^Claude Opus/ })).toBeInTheDocument();
    expect(within(listbox).getByRole("option", { name: /^GPT-6 Luna/ })).toBeInTheDocument();

    await user.click(within(listbox).getByRole("option", { name: /^GPT-6 Luna/ }));
    expect(onSelect).toHaveBeenCalledWith({ harness: "codex", modelId: "gpt-6-luna" });
  });

  it("handles Ctrl/Cmd+1..4 ONLY while popover is open", async () => {
    const user = userEvent.setup();
    const onSelect = vi.fn();
    saveModelFavorites([
      { harness: "claude_code", modelId: "opus" },
      { harness: "codex", modelId: "gpt-6-luna" },
    ]);

    render(
      <MemoryRouter>
        <UnifiedModelSelector
          variant="split"
          harness="claude_code"
          adapters={MULTI_ADAPTERS}
          value="sonnet"
          enableFavoriteShortcuts
          onSelect={onSelect}
        />
      </MemoryRouter>,
    );

    fireEvent.keyDown(document, { key: "2", ctrlKey: true });
    fireEvent.keyDown(document, { key: "2", metaKey: true });
    expect(onSelect).not.toHaveBeenCalled();

    await user.click(screen.getByRole("button", { name: /Model: Claude Sonnet/ }));
    expect(screen.getByRole("listbox", { name: "Model" })).toBeInTheDocument();
    fireEvent.keyDown(document, { key: "2", ctrlKey: true });
    expect(onSelect).toHaveBeenCalledWith({ harness: "codex", modelId: "gpt-6-luna" });
    expect(screen.queryByRole("listbox", { name: "Model" })).toBeNull();
  });

  it("supports inline Older models drill-down, resolved_id/description search, and Other model…", async () => {
    const user = userEvent.setup();
    const onSelect = vi.fn();

    render(
      <MemoryRouter>
        <UnifiedModelSelector
          variant="field"
          label="Model"
          harness="claude_code"
          models={CLAUDE_MODELS}
          value=""
          allowDefault
          allowOther
          onSelect={onSelect}
        />
      </MemoryRouter>,
    );

    await user.click(screen.getByRole("button"));
    const search = screen.getByLabelText("Filter models");
    const listbox = screen.getByRole("listbox", { name: "Model" });

    // Older models are collapsed until drilled into inline subview.
    expect(within(listbox).queryByRole("option", { name: /^Claude Opus 4\.6/ })).toBeNull();
    await user.click(within(listbox).getByRole("button", { name: /Older models \(1\)/ }));
    expect(within(listbox).getByRole("option", { name: /^Claude Opus 4\.6/ })).toBeInTheDocument();

    // Navigate back to Current models inline.
    await user.click(screen.getByRole("button", { name: "Current models" }));
    expect(within(listbox).queryByRole("option", { name: /^Claude Opus 4\.6/ })).toBeNull();

    // Search by resolved_id.
    await user.type(search, "claude-sonnet-5-5");
    expect(within(listbox).getByRole("option", { name: /^Claude Sonnet/ })).toBeInTheDocument();
    expect(within(listbox).queryByRole("option", { name: /^Claude Opus\b/ })).toBeNull();

    // Search by description.
    await user.clear(search);
    await user.type(search, "quick answers");
    expect(within(listbox).getByRole("option", { name: /^Claude Haiku/ })).toBeInTheDocument();

    // Pick Other model…
    await user.click(within(listbox).getByRole("option", { name: /^Other model…/ }));
    expect(onSelect).toHaveBeenCalledWith({ harness: "claude_code", modelId: "", other: true });
  });

  it("preserves intended preview when moving pointer downward across rows into the docked Effort Console", async () => {
    const onSelect = vi.fn();

    render(
      <MemoryRouter>
        <UnifiedModelSelector
          variant="split"
          harness="claude_code"
          adapters={MULTI_ADAPTERS}
          value="sonnet"
          effort="medium"
          showEffortPane
          onSelect={onSelect}
        />
      </MemoryRouter>,
    );

    fireEvent.click(screen.getByRole("button", { name: /Model: Claude Sonnet/ }));
    const listbox = screen.getByRole("listbox", { name: "Model" });
    const opusRow = within(listbox).getByRole("option", { name: /^Claude Opus/ }).closest(".ems-row")!;
    const haikuRow = within(listbox).getByRole("option", { name: /^Claude Haiku/ }).closest(".ems-row")!;
    const consoleEl = screen.getByRole("region", { name: "Reasoning effort" });

    // Hover Opus at y=120 -> preview switches immediately to Opus.
    const enterOpus = new MouseEvent("pointerover", { bubbles: true, clientY: 120 });
    fireEvent(opusRow, enterOpus);
    expect(within(consoleEl).getByText("Opus")).toBeInTheDocument();

    // Rapidly move pointer downward across Haiku (y=260) into the docked Effort Console before dwell expires.
    const enterHaiku = new MouseEvent("pointerover", { bubbles: true, clientY: 260 });
    fireEvent(haikuRow, enterHaiku);
    fireEvent(consoleEl, new MouseEvent("pointerover", { bubbles: true, clientY: 360 }));

    // Console must STILL preview Opus (not Haiku) so clicking Max applies (opus, max) atomically!
    expect(within(consoleEl).getByText("Opus")).toBeInTheDocument();
    fireEvent.click(within(consoleEl).getByRole("button", { name: "Max" }));
    expect(onSelect).toHaveBeenCalledWith({
      harness: "claude_code",
      modelId: "opus",
      effort: "max",
    });
  });

  it("protects preview across continuous 1px downward pointermove steps and cancels pending dwell on list leave", async () => {
    const onSelect = vi.fn();

    render(
      <MemoryRouter>
        <UnifiedModelSelector
          variant="split"
          harness="claude_code"
          adapters={MULTI_ADAPTERS}
          value="sonnet"
          effort="medium"
          showEffortPane
          onSelect={onSelect}
        />
      </MemoryRouter>,
    );

    fireEvent.click(screen.getByRole("button", { name: /Model: Claude Sonnet/ }));
    const listbox = screen.getByRole("listbox", { name: "Model" });
    const opusRow = within(listbox).getByRole("option", { name: /^Claude Opus/ }).closest(".ems-row")!;
    const sonnetRow = within(listbox).getByRole("option", { name: /^Claude Sonnet/ }).closest(".ems-row")!;
    const haikuRow = within(listbox).getByRole("option", { name: /^Claude Haiku/ }).closest(".ems-row")!;
    const consoleEl = screen.getByRole("region", { name: "Reasoning effort" });

    vi.useFakeTimers();
    onTestFinished(() => void vi.useRealTimers());

    // Hover Opus at y=100 -> preview switches to Opus.
    fireEvent(opusRow, new MouseEvent("pointerover", { bubbles: true, clientY: 100 }));
    expect(within(consoleEl).getByText("Opus")).toBeInTheDocument();

    // Simulate continuous 1px downward pointer moves across Opus -> Sonnet -> Haiku -> exit list.
    for (let y = 101; y <= 140; y += 1) {
      fireEvent(listbox, new MouseEvent("pointermove", { bubbles: true, clientY: y }));
    }
    fireEvent(sonnetRow, new MouseEvent("pointerover", { bubbles: true, clientY: 141 }));
    for (let y = 142; y <= 180; y += 1) {
      fireEvent(listbox, new MouseEvent("pointermove", { bubbles: true, clientY: y }));
    }
    fireEvent(haikuRow, new MouseEvent("pointerover", { bubbles: true, clientY: 181 }));
    fireEvent(listbox, new MouseEvent("pointerout", { bubbles: true, clientY: 220 }));
    fireEvent(consoleEl, new MouseEvent("pointerover", { bubbles: true, clientY: 240 }));

    // Even past HOVER_DWELL_MS, leaving the list cancelled the dwell so Opus remains targeted.
    act(() => void vi.advanceTimersByTime(1_000));
    expect(within(consoleEl).getByText("Opus")).toBeInTheDocument();
    fireEvent.click(within(consoleEl).getByRole("button", { name: "Max" }));
    expect(onSelect).toHaveBeenCalledWith({
      harness: "claude_code",
      modelId: "opus",
      effort: "max",
    });
  });

  it("preserves secondary (Older models) and versioned resolved_id saved models on full-sheet effort-only changes", async () => {
    const user = userEvent.setup();
    const onSelect = vi.fn();

    // Case A: saved model is secondary (`claude-opus-4-6`, hidden under Older models).
    const { rerender } = render(
      <MemoryRouter>
        <UnifiedModelSelector
          variant="field"
          label="Model"
          harness="claude_code"
          models={CLAUDE_MODELS}
          value="claude-opus-4-6"
          effort="low"
          showEffortPane
          allowDefault
          onSelect={onSelect}
        />
      </MemoryRouter>,
    );

    await user.click(screen.getByRole("button"));
    const consoleA = screen.getByRole("region", { name: "Reasoning effort" });
    expect(within(consoleA).getByText("Opus 4.6")).toBeInTheDocument();
    await user.click(within(consoleA).getByRole("button", { name: "High" }));
    expect(onSelect).toHaveBeenCalledWith({
      harness: "claude_code",
      modelId: "claude-opus-4-6",
      effort: "high",
    });

    // Case B: saved model is a versioned ID matching `resolved_id` of `opus`.
    onSelect.mockClear();
    rerender(
      <MemoryRouter>
        <UnifiedModelSelector
          variant="field"
          label="Model"
          harness="claude_code"
          models={CLAUDE_MODELS}
          value="claude-opus-5-5-20260401"
          effort="low"
          showEffortPane
          allowDefault
          onSelect={onSelect}
        />
      </MemoryRouter>,
    );

    await user.click(screen.getByRole("button"));
    const consoleB = screen.getByRole("region", { name: "Reasoning effort" });
    await user.click(within(consoleB).getByRole("button", { name: "Max" }));
    expect(onSelect).toHaveBeenCalledWith({
      harness: "claude_code",
      modelId: "claude-opus-5-5-20260401",
      effort: "max",
    });
  });

  it("supports roving tabIndex and ArrowLeft/Right/Home/End navigation across tool tabs", async () => {
    const user = userEvent.setup();
    const threeAdapters: AdapterCatalogEntry[] = [
      ...MULTI_ADAPTERS,
      { harness: "pi", label: "Pi", models: CODEX_MODELS },
    ];

    render(
      <MemoryRouter>
        <UnifiedModelSelector
          variant="split"
          harness="claude_code"
          adapters={threeAdapters}
          value="opus"
          showEffortPane
          onSelect={vi.fn()}
        />
      </MemoryRouter>,
    );

    await user.click(screen.getByRole("button", { name: /Model: Claude Opus/ }));
    const tablist = screen.getByRole("tablist", { name: "Agent tools" });
    const pinnedTab = within(tablist).getByRole("tab", { name: "Pinned" });
    const claudeTab = within(tablist).getByRole("tab", { name: "Claude" });
    const codexTab = within(tablist).getByRole("tab", { name: "Codex" });
    const piTab = within(tablist).getByRole("tab", { name: "Pi" });

    // Roving tabIndex: only active tab (Claude) is tabbable.
    expect(claudeTab).toHaveAttribute("tabindex", "0");
    expect(pinnedTab).toHaveAttribute("tabindex", "-1");
    expect(codexTab).toHaveAttribute("tabindex", "-1");
    expect(piTab).toHaveAttribute("tabindex", "-1");

    claudeTab.focus();
    await user.keyboard("{ArrowRight}");
    expect(codexTab).toHaveFocus();
    expect(codexTab).toHaveAttribute("aria-selected", "true");
    expect(codexTab).toHaveAttribute("tabindex", "0");
    expect(claudeTab).toHaveAttribute("tabindex", "-1");

    await user.keyboard("{End}");
    expect(piTab).toHaveFocus();
    expect(piTab).toHaveAttribute("aria-selected", "true");

    await user.keyboard("{Home}");
    expect(pinnedTab).toHaveFocus();
    expect(pinnedTab).toHaveAttribute("aria-selected", "true");

    await user.keyboard("{ArrowLeft}");
    expect(piTab).toHaveFocus();
    expect(piTab).toHaveAttribute("aria-selected", "true");
  });

  it("evaluates inheritedEffort per previewed model and surfaces incompatible inherited effort explicitly", async () => {
    const user = userEvent.setup();

    render(
      <MemoryRouter>
        <UnifiedModelSelector
          variant="field"
          label="Model override"
          harness="claude_code"
          models={CLAUDE_MODELS}
          value=""
          effort={null}
          inheritedEffort="max"
          showEffortPane
          allowDefault
          defaultLabel="Default (Follow Ada)"
          defaultOption={CLAUDE_MODELS[0]!}
          onSelect={vi.fn()}
        />
      </MemoryRouter>,
    );

    await user.click(screen.getByRole("button"));
    const listbox = screen.getByRole("listbox", { name: "Model override" });
    const consoleEl = screen.getByRole("region", { name: "Reasoning effort" });

    // On Default (Opus, which supports max), inherited effort highlights Max cleanly.
    expect(within(consoleEl).getByTestId("effort-console-active-label")).toHaveTextContent("Max");
    expect(within(consoleEl).queryByText(/is not supported by this model/i)).toBeNull();

    // Hover Haiku (effort_levels: []) -> incompatible inherited effort Max is explicitly surfaced!
    await user.hover(within(listbox).getByRole("option", { name: /^Claude Haiku/ }));
    expect(within(consoleEl).getByRole("status")).toHaveTextContent(
      /Inherited effort Max is not supported by this model/i,
    );
  });

  it("supports keyboard navigation (ArrowDown/Up/Enter/Escape)", async () => {
    const user = userEvent.setup();
    const onSelect = vi.fn();

    render(
      <MemoryRouter>
        <UnifiedModelSelector
          variant="field"
          label="Model"
          harness="claude_code"
          models={CLAUDE_MODELS}
          value="opus"
          allowDefault
          onSelect={onSelect}
        />
      </MemoryRouter>,
    );

    const trigger = screen.getByRole("button");
    await user.click(trigger);
    const search = screen.getByLabelText("Filter models");
    expect(search).toHaveFocus();

    await user.keyboard("{ArrowDown}{Enter}");
    expect(onSelect).toHaveBeenCalledWith({ harness: "claude_code", modelId: "sonnet" });

    await user.click(trigger);
    expect(screen.getByRole("listbox", { name: "Model" })).toBeInTheDocument();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("listbox", { name: "Model" })).toBeNull();
    expect(trigger).toHaveFocus();
  });

  it("clears stale hover on Home and End so the docked Effort Console previews first/last models", async () => {
    const user = userEvent.setup();

    render(
      <MemoryRouter>
        <UnifiedModelSelector
          variant="split"
          harness="claude_code"
          adapters={MULTI_ADAPTERS}
          value="sonnet"
          showEffortPane
          onSelect={vi.fn()}
        />
      </MemoryRouter>,
    );

    await user.click(screen.getByRole("button", { name: /Model: Claude Sonnet/ }));
    const listbox = screen.getByRole("listbox", { name: "Model" });
    const consoleEl = screen.getByRole("region", { name: "Reasoning effort" });

    // Hover Sonnet first -> console previews Sonnet.
    await user.hover(within(listbox).getByRole("option", { name: /^Claude Sonnet/ }));
    expect(within(consoleEl).getByText("Sonnet")).toBeInTheDocument();

    // Pressing Home from the search input clears stale hover and previews the first entry (Default -> Opus).
    const search = screen.getByLabelText("Filter models");
    search.focus();
    await user.keyboard("{Home}");
    expect(within(consoleEl).getByText("Opus")).toBeInTheDocument();
  });

  it("hides the right Split-Cap segment for models with no effort levels and updates footer on keyboard focus + Enter", async () => {
    const user = userEvent.setup();
    const onSelect = vi.fn();

    // Active model is Haiku (effort_levels: []) -> right Split-Cap segment must be hidden.
    render(
      <MemoryRouter>
        <UnifiedModelSelector
          variant="split"
          harness="claude_code"
          adapters={MULTI_ADAPTERS}
          value="haiku"
          effort="high"
          showEffortPane
          onSelect={onSelect}
        />
      </MemoryRouter>,
    );

    expect(screen.queryByRole("button", { name: /^Reasoning effort:/ })).toBeNull();

    // Open full sheet -> keyboard focusing an option updates the docked Effort Console,
    // and arrowing from a focused option moves focus so Enter picks the indicated row.
    await user.click(screen.getByRole("button", { name: /Model: Claude Haiku/ }));
    const listbox = screen.getByRole("listbox", { name: "Model" });
    const opusOpt = within(listbox).getByRole("option", { name: /^Claude Opus/ });
    const sonnetOpt = within(listbox).getByRole("option", { name: /^Claude Sonnet/ });

    act(() => {
      opusOpt.focus();
    });
    const consoleEl = screen.getByRole("region", { name: "Reasoning effort" });
    expect(within(consoleEl).getByText("Opus")).toBeInTheDocument();

    // ArrowDown from focused Opus moves DOM focus & highlight to Sonnet; Enter selects Sonnet.
    await user.keyboard("{ArrowDown}");
    expect(sonnetOpt).toHaveFocus();
    expect(within(consoleEl).getByText("Sonnet")).toBeInTheDocument();
    await user.keyboard("{Enter}");
    expect(onSelect).toHaveBeenCalledWith({ harness: "claude_code", modelId: "sonnet" });
  });

  it("renders as a Radix bottom sheet dialog on mobile viewports (<640px)", async () => {
    const origMatchMedia = window.matchMedia;
    window.matchMedia = ((query: string) => ({
      matches: query.includes("639.98"),
      media: query,
      onchange: null,
      addEventListener: () => {},
      removeEventListener: () => {},
      addListener: () => {},
      removeListener: () => {},
      dispatchEvent: () => false,
    })) as typeof window.matchMedia;

    try {
      const user = userEvent.setup();
      render(
        <MemoryRouter>
          <UnifiedModelSelector
            variant="split"
            harness="claude_code"
            adapters={MULTI_ADAPTERS}
            value="opus"
            showEffortPane
            onSelect={vi.fn()}
          />
        </MemoryRouter>,
      );

      await user.click(screen.getByRole("button", { name: /Model: Claude Opus/ }));
      const sheet = await screen.findByRole("dialog", { name: "Select model" });
      expect(sheet).toHaveClass("ems-sheet");
      expect(within(sheet).getByRole("heading", { name: "Select model" })).toBeInTheDocument();
    } finally {
      window.matchMedia = origMatchMedia;
    }
  });
});

describe("EffortSliderPopover (Calibrated Effort Console)", () => {
  it("supports keyboard slider navigation, calm monochrome peak copy, Reset, and Switch model", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();
    const onSelectModelClick = vi.fn();

    const { rerender } = render(
      <EffortSliderPopover
        variant="chip"
        value="high"
        levels={["low", "medium", "high", "xhigh", "max"]}
        defaultEffort="medium"
        modelName="Claude Opus 5.5"
        onChange={onChange}
        onSelectModelClick={onSelectModelClick}
      />,
    );

    const chip = screen.getByRole("button", { name: "Effort: High" });
    await user.click(chip);

    const dialog = await screen.findByRole("dialog", { name: "Reasoning effort" });
    expect(within(dialog).getByTestId("effort-console-active-label")).toHaveTextContent("High");
    expect(within(dialog).getByText(/Deep multi-step reasoning/i)).toBeInTheDocument();

    const slider = within(dialog).getByRole("slider", { name: "Reasoning effort" });
    expect(slider).toHaveAttribute("aria-valuemin", "0");
    expect(slider).toHaveAttribute("aria-valuemax", "4");
    expect(slider).toHaveAttribute("aria-valuenow", "2");
    expect(slider).toHaveAttribute("aria-valuetext", "High");

    // Verify zero inline style attributes on the Calibrated Segmented Step Bar.
    expect(slider.getAttribute("style")).toBeNull();

    slider.focus();
    await user.keyboard("{ArrowRight}");
    expect(onChange).toHaveBeenLastCalledWith("xhigh");

    await user.keyboard("{End}");
    expect(onChange).toHaveBeenLastCalledWith("max");

    await user.keyboard("{Home}");
    expect(onChange).toHaveBeenLastCalledWith("low");

    await user.keyboard("{ArrowLeft}");
    expect(onChange).toHaveBeenLastCalledWith("medium");

    await user.click(within(dialog).getByRole("button", { name: "Reset effort to default" }));
    expect(onChange).toHaveBeenLastCalledWith(null);

    // Rerender with "max" to confirm calm monochrome exhaustive copy (no amber pill).
    rerender(
      <EffortSliderPopover
        variant="chip"
        value="max"
        levels={["low", "medium", "high", "xhigh", "max"]}
        defaultEffort="medium"
        modelName="Claude Opus 5.5"
        onChange={onChange}
        onSelectModelClick={onSelectModelClick}
      />,
    );
    expect(within(dialog).getByText(/Exhaustive reasoning/i)).toBeInTheDocument();

    await user.click(within(dialog).getByRole("button", { name: /Switch model \(Claude Opus 5\.5\)/ }));
    expect(onSelectModelClick).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("dialog", { name: "Reasoning effort" })).toBeNull();
  });

  it("previews pointer drags without emitting on pointermove, commits once on pointerup, and discards cancelled or no-op drags", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();

    render(
      <EffortSliderPopover
        variant="chip"
        value="medium"
        levels={["low", "medium", "high", "xhigh", "max"]}
        defaultEffort="medium"
        modelName="Claude Sonnet"
        onChange={onChange}
      />,
    );

    await user.click(screen.getByRole("button", { name: "Effort: Medium" }));
    const dialog = await screen.findByRole("dialog", { name: "Reasoning effort" });
    const slider = within(dialog).getByRole("slider", { name: "Reasoning effort" });

    expect(slider).toHaveFocus();

    vi.spyOn(slider, "getBoundingClientRect").mockReturnValue({
      left: 0,
      top: 0,
      right: 250,
      bottom: 40,
      width: 250,
      height: 40,
      x: 0,
      y: 0,
      toJSON: () => ({}),
    });

    const dispatchPointer = (type: string, clientX: number, extra: MouseEventInit = {}) => {
      const ev = new MouseEvent(type, { bubbles: true, cancelable: true, clientX, ...extra });
      Object.defineProperty(ev, "pointerId", { value: 1 });
      Object.defineProperty(ev, "pointerType", { value: "mouse" });
      fireEvent(slider, ev);
    };

    // 5 segments across 250px -> 50px each: 0..49=low, 50..99=medium, 100..149=high, 150..199=xhigh, 200..249=max.
    dispatchPointer("pointerdown", 75, { button: 0 });
    dispatchPointer("pointermove", 175);
    expect(within(dialog).getByTestId("effort-console-active-label")).toHaveTextContent("Extra high");
    dispatchPointer("pointermove", 225);
    expect(within(dialog).getByTestId("effort-console-active-label")).toHaveTextContent("Max");
    expect(onChange).not.toHaveBeenCalled();

    dispatchPointer("pointerup", 225);
    expect(onChange).toHaveBeenCalledTimes(1);
    expect(onChange).toHaveBeenCalledWith("max");

    // Drag out to Extra high and back to original Medium -> 0 additional commits.
    onChange.mockClear();
    dispatchPointer("pointerdown", 75, { button: 0 });
    dispatchPointer("pointermove", 175);
    expect(within(dialog).getByTestId("effort-console-active-label")).toHaveTextContent("Extra high");
    dispatchPointer("pointermove", 75);
    dispatchPointer("pointerup", 75);
    expect(onChange).not.toHaveBeenCalled();

    // Pointer cancel discards preview without committing.
    dispatchPointer("pointerdown", 75, { button: 0 });
    dispatchPointer("pointermove", 225);
    expect(within(dialog).getByTestId("effort-console-active-label")).toHaveTextContent("Max");
    dispatchPointer("pointercancel", 225);
    expect(within(dialog).getByTestId("effort-console-active-label")).toHaveTextContent("Medium");
    expect(onChange).not.toHaveBeenCalled();

    // Escape cancels active drag without committing and suppresses any trailing click.
    onChange.mockClear();
    dispatchPointer("pointerdown", 75, { button: 0 });
    dispatchPointer("pointermove", 225);
    expect(within(dialog).getByTestId("effort-console-active-label")).toHaveTextContent("Max");
    fireEvent.keyDown(slider, { key: "Escape" });
    expect(within(dialog).getByTestId("effort-console-active-label")).toHaveTextContent("Medium");
    fireEvent.click(within(dialog).getByRole("button", { name: "Max" }));
    expect(onChange).not.toHaveBeenCalled();
  });

  it("drags starting directly on a visible .ems-seg stop, uses 2D stop hit boxes for wrapped rows, and commits once without synthetic click duplicate", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();

    render(
      <EffortSliderPopover
        variant="chip"
        value="off"
        levels={["off", "minimal", "low", "medium", "high", "xhigh", "max"]}
        defaultEffort="medium"
        modelName="Pi Model"
        onChange={onChange}
      />,
    );

    await user.click(screen.getByRole("button", { name: "Effort: Off" }));
    const dialog = await screen.findByRole("dialog", { name: "Reasoning effort" });
    const stops = [
      "Off",
      "Minimal",
      "Low",
      "Medium",
      "High",
      "Extra high",
      "Max",
    ].map((name) => within(dialog).getByRole("button", { name }));

    // Simulate a 2-row mobile wrapped layout: 4 stops on row 1 (y=0..44), 3 stops on row 2 (y=52..96).
    const boxes: Array<[number, number]> = [
      [0, 0],
      [80, 0],
      [160, 0],
      [240, 0],
      [0, 52],
      [80, 52],
      [160, 52],
    ];
    stops.forEach((btn, idx) => {
      const [x, y] = boxes[idx]!;
      vi.spyOn(btn, "getBoundingClientRect").mockReturnValue({
        left: x,
        top: y,
        right: x + 72,
        bottom: y + 44,
        width: 72,
        height: 44,
        x,
        y,
        toJSON: () => ({}),
      });
    });

    const sendPtr = (target: Element, type: string, clientX: number, clientY: number) => {
      const ev = new MouseEvent(type, {
        bubbles: true,
        cancelable: true,
        clientX,
        clientY,
        button: 0,
      });
      Object.defineProperty(ev, "pointerId", { value: 2 });
      Object.defineProperty(ev, "pointerType", { value: "mouse" });
      fireEvent(target, ev);
    };

    // Start drag directly on the visible "Off" stop button (row 1, col 1),
    // move down to row 2 col 3 ("Max"), then release + synthetic click.
    sendPtr(stops[0]!, "pointerdown", 30, 20);
    sendPtr(stops[0]!, "pointermove", 190, 20); // row 1 col 3 -> Low
    expect(within(dialog).getByTestId("effort-console-active-label")).toHaveTextContent("Low");
    expect(onChange).not.toHaveBeenCalled();

    sendPtr(stops[0]!, "pointermove", 190, 70); // row 2 col 3 -> Max
    expect(within(dialog).getByTestId("effort-console-active-label")).toHaveTextContent("Max");
    expect(onChange).not.toHaveBeenCalled();

    sendPtr(stops[6]!, "pointerup", 190, 70);
    // Simulate trailing browser synthetic click on release.
    fireEvent.click(stops[6]!);
    expect(onChange).toHaveBeenCalledTimes(1);
    expect(onChange).toHaveBeenCalledWith("max");
  });

  it("never duplicates Default (Medium) (Medium) in aria-valuetext or Default Default in header", async () => {
    const user = userEvent.setup();
    const { rerender } = render(
      <EffortSliderPopover
        variant="chip"
        value={null}
        levels={["low", "medium", "high"]}
        defaultEffort="medium"
        defaultLabel="Default (Medium)"
        modelName="Claude Sonnet"
        onChange={vi.fn()}
      />,
    );

    await user.click(screen.getByRole("button", { name: "Effort: Default (Medium)" }));
    const dialog = await screen.findByRole("dialog", { name: "Reasoning effort" });
    const slider = within(dialog).getByRole("slider", { name: "Reasoning effort" });
    expect(slider).toHaveAttribute("aria-valuetext", "Default (Medium)");
    expect(within(dialog).getByTestId("effort-console-active-label")).toHaveTextContent("Medium");
    expect(within(dialog).getAllByText("Default")).toHaveLength(1);

    // Without a known default_effort, slider exposes distinct numeric Default position (-1) with
    // aria-valuetext="Default" while keeping all visual stops neutral until user chooses one.
    rerender(
      <EffortSliderPopover
        variant="chip"
        value={null}
        levels={["low", "medium", "high"]}
        defaultEffort={null}
        defaultLabel="Default"
        modelName="Claude Opus"
        onChange={vi.fn()}
      />,
    );
    const unknownSlider = within(dialog).getByRole("slider");
    expect(unknownSlider).toHaveAttribute("aria-valuemin", "-1");
    expect(unknownSlider).toHaveAttribute("aria-valuemax", "2");
    expect(unknownSlider).toHaveAttribute("aria-valuenow", "-1");
    expect(unknownSlider).toHaveAttribute("aria-valuetext", "Default");
    expect(within(dialog).getByTestId("effort-console-active-label")).toHaveTextContent("Default");
    expect(within(dialog).getAllByText("Default")).toHaveLength(1);
    // All stops remain neutral (no fabricated Medium/midpoint selected) until user chooses one.
    const stops = within(dialog).getAllByRole("button", { name: /^(Low|Medium|High)$/ });
    for (const stop of stops) {
      expect(stop).toHaveAttribute("data-state", "empty");
      expect(stop).toHaveAttribute("aria-pressed", "false");
    }
  });

  it("restarts downward hover dwell during slow continuous movement across multiple timer intervals and commits only after a genuine pause", async () => {
    vi.useFakeTimers();
    const onSelect = vi.fn();

    render(
      <MemoryRouter>
        <UnifiedModelSelector
          variant="split"
          harness="claude_code"
          adapters={MULTI_ADAPTERS}
          value="opus"
          showEffortPane
          onSelect={onSelect}
        />
      </MemoryRouter>,
    );

    fireEvent.click(screen.getByRole("button", { name: /Model: Claude Opus/ }));
    const listbox = screen.getByRole("listbox", { name: "Model" });
    const opusRow = within(listbox).getByRole("option", { name: /^Claude Opus/ }).closest(".ems-row")!;
    const sonnetRow = within(listbox).getByRole("option", { name: /^Claude Sonnet/ }).closest(".ems-row")!;
    const consoleEl = screen.getByRole("region", { name: "Reasoning effort" });

    // Hover Opus initially -> console previews Opus.
    fireEvent(opusRow, new MouseEvent("pointerover", { bubbles: true, clientY: 100 }));
    expect(within(consoleEl).getByText("Opus")).toBeInTheDocument();

    // Cross into Sonnet and move slowly downward (2px every 60ms across 10 steps = 600ms > 3x dwell).
    fireEvent(sonnetRow, new MouseEvent("pointerover", { bubbles: true, clientY: 140 }));
    for (let step = 1; step <= 10; step += 1) {
      act(() => {
        vi.advanceTimersByTime(60);
      });
      fireEvent(listbox, new MouseEvent("pointermove", { bubbles: true, clientY: 140 + step * 2 }));
      expect(within(consoleEl).getByText("Opus")).toBeInTheDocument();
    }

    // Genuine pause (> 180ms with no further downward motion) commits the Sonnet preview.
    act(() => {
      vi.advanceTimersByTime(200);
    });
    expect(within(consoleEl).getByText("Sonnet")).toBeInTheDocument();
  });

  it("falls back to the primary trigger on mobile when switching from effort segment to a model without effort support", async () => {
    const origMatchMedia = window.matchMedia;
    window.matchMedia = ((query: string) => ({
      matches: query.includes("639.98"),
      media: query,
      onchange: null,
      addEventListener: () => {},
      removeEventListener: () => {},
      addListener: () => {},
      removeListener: () => {},
      dispatchEvent: () => false,
    })) as typeof window.matchMedia;

    try {
      const user = userEvent.setup();
      function StatefulSplit() {
        const [model, setModel] = useState("opus");
        const [effort, setEffort] = useState<string | null>("high");
        return (
          <UnifiedModelSelector
            variant="split"
            harness="claude_code"
            adapters={MULTI_ADAPTERS}
            value={model}
            effort={effort}
            showEffortPane
            onSelect={(sel) => {
              setModel(sel.modelId);
              if (sel.effort !== undefined) setEffort(sel.effort);
            }}
            onEffortChange={(next) => setEffort(next)}
          />
        );
      }

      render(
        <MemoryRouter>
          <StatefulSplit />
        </MemoryRouter>,
      );

      // Open Compact Tuning Mode via right Split-Cap trigger.
      await user.click(screen.getByRole("button", { name: /Reasoning effort: High/ }));
      const compactSheet = await screen.findByRole("dialog", { name: "Reasoning effort" });
      // Click Switch model -> expands to Full sheet -> pick Haiku (effort_levels: []).
      await user.click(within(compactSheet).getByRole("button", { name: /Switch model/ }));
      const fullSheet = await screen.findByRole("dialog", { name: "Select model" });
      await user.click(within(fullSheet).getByRole("option", { name: /^Claude Haiku/ }));

      // Right trigger unmounted because Haiku has no effort levels; focus must land on primary trigger.
      expect(screen.queryByRole("button", { name: /^Reasoning effort:/ })).toBeNull();
      expect(screen.getByRole("button", { name: /Model: Claude Haiku/ })).toHaveFocus();
    } finally {
      window.matchMedia = origMatchMedia;
    }
  });

  it("omits the slider when effort is unsupported and surfaces obsolete saved values with a reset action", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();

    const { rerender } = render(
      <EffortSliderPopover
        variant="field"
        value="ultra"
        levels={[]}
        modelName="Claude Haiku"
        onChange={onChange}
      />,
    );

    await user.click(screen.getByRole("button"));
    const dialog = await screen.findByRole("dialog", { name: "Reasoning effort" });
    expect(within(dialog).queryByRole("slider")).toBeNull();
    expect(within(dialog).getByText(/does not support effort levels/i)).toBeInTheDocument();
    await user.click(within(dialog).getByRole("button", { name: "Reset to default" }));
    expect(onChange).toHaveBeenCalledWith(null);

    onChange.mockClear();
    rerender(
      <EffortSliderPopover
        variant="field"
        value="ultra"
        levels={["low", "medium", "high"]}
        modelName="Claude Sonnet"
        onChange={onChange}
      />,
    );
    expect(within(dialog).getByRole("slider")).toHaveAttribute("aria-valuemax", "2");
    expect(within(dialog).getByText(/is not supported by this model/i)).toBeInTheDocument();
    expect(within(dialog).queryByRole("button", { name: "Ultra" })).toBeNull();
    await user.click(within(dialog).getByRole("button", { name: "Reset to default" }));
    expect(onChange).toHaveBeenCalledWith(null);
  });

  it("gives every Pi stop its full accessible name and auto-closes when disabled", async () => {
    const user = userEvent.setup();
    const piLevels = ["off", "minimal", "low", "medium", "high", "xhigh", "max"] as const;

    const { rerender } = render(
      <EffortSliderPopover
        variant="chip"
        value="medium"
        levels={piLevels}
        modelName="Pi Model"
        onChange={vi.fn()}
      />,
    );

    await user.click(screen.getByRole("button", { name: "Effort: Medium" }));
    const dialog = await screen.findByRole("dialog", { name: "Reasoning effort" });

    for (const expectedName of ["Off", "Minimal", "Low", "Medium", "High", "Extra high", "Max"]) {
      expect(within(dialog).getByRole("button", { name: expectedName })).toBeInTheDocument();
    }
    expect(within(dialog).queryByRole("button", { name: "·" })).toBeNull();

    rerender(
      <EffortSliderPopover
        variant="chip"
        value="medium"
        levels={piLevels}
        modelName="Pi Model"
        disabled
        onChange={vi.fn()}
      />,
    );
    expect(screen.queryByRole("dialog", { name: "Reasoning effort" })).toBeNull();
  });
});

describe("UnifiedModelSelector review regressions", () => {
  it("preserves provider identity for identical native and OpenRouter slugs across catalogs, pins, and shortcuts", async () => {
    const user = userEvent.setup();
    const onSelect = vi.fn();

    const sharedSlug = "anthropic/claude-sonnet-4-5";
    const nativeModel: ModelOption = {
      id: sharedSlug,
      label: "Claude Sonnet 4.5 (Native)",
      description: "Direct Pi provider route",
      effort_levels: ["low", "high"],
      default_effort: "low",
      effort_model_ids: {},
      is_default: true,
      secondary: false,
      source: "discovered",
    };
    const openrouterModel: ModelOption = {
      id: sharedSlug,
      label: "Claude Sonnet 4.5 (OR)",
      description: "Routed via OpenRouter balance",
      effort_levels: ["low", "medium", "high", "max"],
      default_effort: "medium",
      effort_model_ids: {},
      is_default: false,
      secondary: false,
      source: "discovered",
    };

    const adapters: AdapterCatalogEntry[] = [
      {
        harness: "pi",
        label: "Pi",
        models: [nativeModel],
        openrouterModels: [openrouterModel],
      },
    ];

    render(
      <MemoryRouter>
        <UnifiedModelSelector
          variant="split"
          harness="pi"
          adapters={adapters}
          value={sharedSlug}
          valueOpenRouter={false}
          showEffortPane
          enableFavoriteShortcuts
          onSelect={onSelect}
        />
      </MemoryRouter>,
    );

    await user.click(screen.getByRole("button", { name: /Model: Claude Sonnet 4\.5 \(Native\)/ }));
    const listbox = screen.getByRole("listbox", { name: "Model" });

    expect(within(listbox).getByText("Direct Pi provider route")).toBeInTheDocument();
    expect(within(listbox).getByText("Routed via OpenRouter balance")).toBeInTheDocument();

    // Hover OpenRouter entry -> Effort Console reflects its 4 effort levels (including Max).
    await user.hover(within(listbox).getByRole("option", { name: /^Claude Sonnet 4\.5 \(OR\)/ }));
    const consoleEl = screen.getByRole("region", { name: "Reasoning effort" });
    expect(within(consoleEl).getByRole("button", { name: "Max" })).toBeInTheDocument();

    // Pin BOTH native and OpenRouter separately and test Ctrl+1 vs Ctrl+2.
    await user.click(
      within(listbox).getByRole("button", { name: "Pin Claude Sonnet 4.5 (Native)" }),
    );
    await user.click(
      within(listbox).getByRole("button", { name: "Pin Claude Sonnet 4.5 (OR) (OpenRouter)" }),
    );

    fireEvent.keyDown(document, { key: "2", ctrlKey: true });
    expect(onSelect).toHaveBeenLastCalledWith({
      harness: "pi",
      modelId: sharedSlug,
      openrouter: true,
    });

    await user.click(screen.getByRole("button", { name: /Model: Claude Sonnet 4\.5 \(Native\)/ }));
    fireEvent.keyDown(document, { key: "1", ctrlKey: true });
    expect(onSelect).toHaveBeenLastCalledWith({
      harness: "pi",
      modelId: sharedSlug,
    });
  });

  it("activates focused effort options, pin toggles, Refresh, and + Tools on Enter without hijacking to the model list", async () => {
    const user = userEvent.setup();
    const onSelect = vi.fn();
    const onRefresh = vi.fn();

    render(
      <MemoryRouter>
        <UnifiedModelSelector
          variant="split"
          harness="claude_code"
          adapters={[
            {
              harness: "claude_code",
              label: "Claude Code",
              models: CLAUDE_MODELS,
              onRefresh,
            },
          ]}
          value="opus"
          effort="medium"
          showEffortPane
          onSelect={onSelect}
        />
      </MemoryRouter>,
    );

    await user.click(screen.getByRole("button", { name: /Model: Claude Opus/ }));
    const search = screen.getByLabelText("Filter models");

    await user.keyboard("{ArrowDown}");
    const sonnetId = search.getAttribute("aria-activedescendant");
    expect(sonnetId).toBeTruthy();
    await user.keyboard("{ArrowDown}");
    const haikuId = search.getAttribute("aria-activedescendant");
    expect(haikuId).toBeTruthy();
    expect(haikuId).not.toBe(sonnetId);
    await user.keyboard("{ArrowUp}");
    expect(search.getAttribute("aria-activedescendant")).toBe(sonnetId);

    const refreshBtn = screen.getByRole("button", { name: "Refresh" });
    refreshBtn.focus();
    await user.keyboard("{Enter}");
    expect(onRefresh).toHaveBeenCalledTimes(1);
    expect(onSelect).not.toHaveBeenCalled();

    const pinBtn = screen.getByRole("button", { name: "Pin Claude Opus" });
    pinBtn.focus();
    await user.keyboard("{Enter}");
    expect(onSelect).not.toHaveBeenCalled();
    expect(screen.getByRole("button", { name: "Unpin Claude Opus" })).toBeInTheDocument();

    const consoleEl = screen.getByRole("region", { name: "Reasoning effort" });
    const maxBtn = within(consoleEl).getByRole("button", { name: "Max" });
    maxBtn.focus();
    await user.keyboard("{Enter}");
    expect(onSelect).toHaveBeenCalledWith({
      harness: "claude_code",
      modelId: "sonnet",
      effort: "max",
    });
  });

  it("shows pinned secondary models in user order and clears Pinned filter when the last pin is removed", async () => {
    const user = userEvent.setup();
    saveModelFavorites([{ harness: "claude_code", modelId: "claude-opus-4-6" }]);

    render(
      <MemoryRouter>
        <UnifiedModelSelector
          variant="field"
          label="Model"
          harness="claude_code"
          models={CLAUDE_MODELS}
          value="opus"
          allowDefault
          onSelect={vi.fn()}
        />
      </MemoryRouter>,
    );

    await user.click(screen.getByRole("button"));
    await user.click(screen.getByRole("button", { name: "Pinned" }));

    const listbox = screen.getByRole("listbox", { name: "Model" });
    expect(within(listbox).getByRole("option", { name: /^Claude Opus 4\.6/ })).toBeInTheDocument();

    await user.click(within(listbox).getByRole("button", { name: "Unpin Claude Opus 4.6" }));
    expect(within(listbox).getByRole("option", { name: /^Claude Opus\b/ })).toBeInTheDocument();
  });

  it("auto-closes and ignores Ctrl+1..4 when disabled becomes true", async () => {
    const user = userEvent.setup();
    const onSelect = vi.fn();
    saveModelFavorites([{ harness: "claude_code", modelId: "opus" }]);

    const { rerender } = render(
      <MemoryRouter>
        <UnifiedModelSelector
          variant="split"
          harness="claude_code"
          adapters={MULTI_ADAPTERS}
          value="sonnet"
          enableFavoriteShortcuts
          onSelect={onSelect}
        />
      </MemoryRouter>,
    );

    await user.click(screen.getByRole("button", { name: /Model: Claude Sonnet/ }));
    expect(screen.getByRole("listbox", { name: "Model" })).toBeInTheDocument();

    rerender(
      <MemoryRouter>
        <UnifiedModelSelector
          variant="split"
          harness="claude_code"
          adapters={MULTI_ADAPTERS}
          value="sonnet"
          enableFavoriteShortcuts
          disabled
          onSelect={onSelect}
        />
      </MemoryRouter>,
    );

    expect(screen.queryByRole("listbox", { name: "Model" })).toBeNull();
    fireEvent.keyDown(document, { key: "1", ctrlKey: true });
    expect(onSelect).not.toHaveBeenCalled();
  });

  it("detects Tailwind v4 translate/scale/rotate containing blocks and offsets popover coordinates via CSSOM", async () => {
    const user = userEvent.setup();

    const el = document.createElement("div");
    document.body.appendChild(el);
    try {
      expect(hasFixedContainingBlock(el)).toBe(false);

      const origGetComputedStyle = window.getComputedStyle;
      vi.spyOn(window, "getComputedStyle").mockImplementation((node) => {
        const base = origGetComputedStyle(node);
        if (node === el) {
          return {
            ...base,
            transform: "none",
            filter: "none",
            perspective: "none",
            backdropFilter: "none",
            contain: "none",
            willChange: "auto",
            borderTopWidth: "1px",
            borderLeftWidth: "1px",
            getPropertyValue: (prop: string) => (prop === "translate" ? "-50% -50%" : ""),
          } as unknown as CSSStyleDeclaration;
        }
        return base;
      });

      expect(hasFixedContainingBlock(el)).toBe(true);
      expect(findFixedContainingBlock(el)).toBe(el);
    } finally {
      el.remove();
      vi.restoreAllMocks();
    }

    render(
      <MemoryRouter>
        <div role="dialog" data-testid="translated-dialog">
          <UnifiedModelSelector
            variant="field"
            label="Model"
            harness="claude_code"
            models={CLAUDE_MODELS}
            value="opus"
            onSelect={vi.fn()}
          />
        </div>
      </MemoryRouter>,
    );

    const dialog = screen.getByTestId("translated-dialog");
    const trigger = screen.getByRole("button");
    const origStyle = window.getComputedStyle;
    vi.spyOn(window, "getComputedStyle").mockImplementation((node) => {
      const base = origStyle(node);
      if (node === dialog) {
        return {
          ...base,
          transform: "none",
          filter: "none",
          perspective: "none",
          backdropFilter: "none",
          contain: "none",
          willChange: "auto",
          borderTopWidth: "1px",
          borderLeftWidth: "1px",
          getPropertyValue: (prop: string) => (prop === "translate" ? "-50% -50%" : ""),
        } as unknown as CSSStyleDeclaration;
      }
      return base;
    });
    vi.spyOn(dialog, "getBoundingClientRect").mockReturnValue({
      left: 300,
      top: 100,
      right: 812,
      bottom: 680,
      width: 512,
      height: 580,
      x: 300,
      y: 100,
      toJSON: () => ({}),
    });
    vi.spyOn(trigger, "getBoundingClientRect").mockReturnValue({
      left: 340,
      top: 320,
      right: 760,
      bottom: 356,
      width: 420,
      height: 36,
      x: 340,
      y: 320,
      toJSON: () => ({}),
    });

    await user.click(trigger);
    await act(async () => {});
    const popover = dialog.querySelector<HTMLElement>('[data-ums-popover="true"]');
    expect(popover).not.toBeNull();
    // Strict zero-inline-style compliance: positioning uses static CSS Anchor Positioning + data attributes.
    expect(popover!.getAttribute("style")).toBeNull();
    expect(trigger).toHaveAttribute("data-ems-anchor", "active");
    expect(popover).toHaveAttribute("data-ems-contained", "true");
    expect(popover).toHaveAttribute("data-ems-placement", "bottom");
  });
});
