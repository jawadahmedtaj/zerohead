import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { hasTaskModelOverride, TASK_MODEL_OVERRIDE_API_LEVEL } from "../../api/serverInfo";
import type { Agent, ModelOption, Run, Task } from "../../api/types";
import { formatFallbackRunSentence, formatTaskOverrideRunSentence } from "../../lib/fallback";
import { TaskMetadataCard } from "./TaskMetadataCard";

const BASE_AGENT: Agent = {
  id: "agent-1",
  name: "Ada",
  title: "Engineer",
  reports_to: null,
  adapter: "claude_code",
  adapter_config: { model: "claude-sonnet-4-5", effort: "medium" },
  status: "active",
  trust: "trusted",
  heartbeat_interval_s: null,
  instructions: "",
  created_at: 1000,
  updated_at: 1000,
};

const BASE_TASK: Task = {
  id: "task-1",
  number: 1,
  title: "Review architecture",
  description: "",
  status: "todo",
  kind: "work",
  priority: "medium",
  project_id: null,
  assignee_agent_id: "agent-1",
  parent_task_id: null,
  created_by: "user",
  checkout_run_id: null,
  status_version: 1,
  blocked_by: [],
  created_at: 1000,
  updated_at: 1000,
};

describe("Per-task model & effort overrides (Phase 1B)", () => {
  it("gates task model overrides on API level 49", () => {
    expect(TASK_MODEL_OVERRIDE_API_LEVEL).toBe(49);
    expect(hasTaskModelOverride({ version: "0.20.0", apiLevel: 48, minAppLevel: 1 })).toBe(false);
    expect(hasTaskModelOverride({ version: "0.21.0", apiLevel: 49, minAppLevel: 1 })).toBe(true);
    expect(hasTaskModelOverride(null)).toBe(false);
  });

  it("never labels primary or task_override runs as fallbacks even with effective_adapter set", () => {
    const primaryRun: Pick<
      Run,
      "effective_adapter" | "effective_model" | "effective_effort" | "fallback_reason" | "model_source"
    > = {
      effective_adapter: "claude_code",
      effective_model: "claude-sonnet-4-5",
      effective_effort: "medium",
      model_source: "agent_default",
    };
    expect(formatFallbackRunSentence(primaryRun, "claude_code")).toBeNull();
    expect(formatTaskOverrideRunSentence(primaryRun, "claude_code")).toBeNull();

    const overrideRun: typeof primaryRun = {
      effective_adapter: "claude_code",
      effective_model: "claude-opus-4-6",
      effective_effort: "high",
      model_source: "task_override",
    };
    expect(formatFallbackRunSentence(overrideRun, "claude_code")).toBeNull();
    expect(formatTaskOverrideRunSentence(overrideRun, "claude_code")).toContain("task's override");
  });

  it("shows override controls for harness assignees, hides for http/process, and clears with null", async () => {
    const onPatch = vi.fn().mockResolvedValue(true);
    const { rerender } = render(
      <TaskMetadataCard
        task={{ ...BASE_TASK, model_override: "claude-opus-4-6", effort_override: "high" }}
        agents={[BASE_AGENT]}
        projects={[]}
        parentCandidates={[]}
        assignee={BASE_AGENT}
        runningNow={false}
        canOverrideModel
        onPatch={onPatch}
        onRunAssignee={vi.fn().mockResolvedValue(undefined)}
      />,
    );

    expect(screen.getByLabelText("Model override")).toBeInTheDocument();
    expect(screen.getByLabelText("Effort override")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Clear override" }));
    expect(onPatch).toHaveBeenCalledWith({ model_override: null, effort_override: null });

    rerender(
      <TaskMetadataCard
        task={BASE_TASK}
        agents={[{ ...BASE_AGENT, adapter: "process" }]}
        projects={[]}
        parentCandidates={[]}
        assignee={{ ...BASE_AGENT, adapter: "process" }}
        runningNow={false}
        canOverrideModel
        onPatch={onPatch}
        onRunAssignee={vi.fn().mockResolvedValue(undefined)}
      />,
    );
    expect(screen.queryByLabelText("Model override")).not.toBeInTheDocument();

    rerender(
      <TaskMetadataCard
        task={BASE_TASK}
        agents={[BASE_AGENT]}
        projects={[]}
        parentCandidates={[]}
        assignee={BASE_AGENT}
        runningNow={false}
        canOverrideModel={false}
        onPatch={onPatch}
        onRunAssignee={vi.fn().mockResolvedValue(undefined)}
      />,
    );
    expect(screen.queryByLabelText("Model override")).not.toBeInTheDocument();
  });

  it("commits atomic (model, effort) overrides via unified selector and effort slider", async () => {
    const user = userEvent.setup();
    const onPatch = vi.fn().mockResolvedValue(true);

    render(
      <TaskMetadataCard
        task={BASE_TASK}
        agents={[BASE_AGENT]}
        projects={[]}
        parentCandidates={[]}
        assignee={BASE_AGENT}
        runningNow={false}
        canOverrideModel
        onPatch={onPatch}
        onRunAssignee={vi.fn().mockResolvedValue(undefined)}
      />,
    );

    const modelBtn = screen.getByLabelText("Model override");
    expect(modelBtn).toHaveTextContent("Default (Follow Ada)");
    await user.click(modelBtn);

    const listbox = await screen.findByRole("listbox", { name: "Model override" });
    await user.hover(within(listbox).getByRole("option", { name: /^Claude Opus/ }));
    const effortConsole = screen.getByRole("region", { name: "Reasoning effort" });
    await user.click(within(effortConsole).getByRole("button", { name: "Max" }));

    expect(onPatch).toHaveBeenCalledWith({
      model_override: "opus",
      effort_override: "max",
    });
  });

  it("resolves inherited effort from the agent's configured model and surfaces unsupported saved effort separately", async () => {
    const user = userEvent.setup();
    const onPatch = vi.fn().mockResolvedValue(true);
    const haikuAgent: Agent = {
      ...BASE_AGENT,
      name: "Hai",
      adapter_config: { model: "haiku" },
    };

    const { rerender } = render(
      <TaskMetadataCard
        task={BASE_TASK}
        agents={[haikuAgent]}
        projects={[]}
        parentCandidates={[]}
        assignee={haikuAgent}
        runningNow={false}
        canOverrideModel
        onPatch={onPatch}
        onRunAssignee={vi.fn().mockResolvedValue(undefined)}
      />,
    );

    // Following Haiku hides Effort override when no saved effort exists.
    expect(screen.queryByLabelText("Effort override")).toBeNull();

    // When an unsupported effort was previously saved on Haiku, show it with a clear Reset action and NO slider.
    rerender(
      <TaskMetadataCard
        task={{ ...BASE_TASK, effort_override: "max" }}
        agents={[haikuAgent]}
        projects={[]}
        parentCandidates={[]}
        assignee={haikuAgent}
        runningNow={false}
        canOverrideModel
        onPatch={onPatch}
        onRunAssignee={vi.fn().mockResolvedValue(undefined)}
      />,
    );

    const effortBtn = screen.getByLabelText("Effort override");
    await user.click(effortBtn);
    const dialog = await screen.findByRole("dialog", { name: "Reasoning effort" });
    expect(within(dialog).queryByRole("slider")).toBeNull();
    await user.click(within(dialog).getByRole("button", { name: "Reset to default" }));
    expect(onPatch).toHaveBeenCalledWith({ effort_override: null });
  });

  it("serializes fast Medium -> High -> Medium overrides while the first patch is still in flight", async () => {
    const user = userEvent.setup();
    const resolvers: Array<(ok: boolean) => void> = [];
    const patches: Array<Record<string, unknown>> = [];
    const onPatch = vi.fn((patch: Record<string, unknown>) => {
      patches.push(patch);
      return new Promise<boolean>((resolve) => {
        resolvers.push(resolve);
      });
    });

    render(
      <TaskMetadataCard
        task={{ ...BASE_TASK, model_override: "sonnet", effort_override: "medium" }}
        agents={[BASE_AGENT]}
        projects={[]}
        parentCandidates={[]}
        assignee={BASE_AGENT}
        runningNow={false}
        canOverrideModel
        onPatch={onPatch}
        onRunAssignee={vi.fn().mockResolvedValue(undefined)}
      />,
    );

    await user.click(screen.getByLabelText("Effort override"));
    const dialog = await screen.findByRole("dialog", { name: "Reasoning effort" });

    // Click High, then immediately click Medium while the High RPC is still pending.
    await user.click(within(dialog).getByRole("button", { name: "High" }));
    await user.click(within(dialog).getByRole("button", { name: "Medium" }));

    expect(patches).toEqual([{ effort_override: "high" }]);
    expect(resolvers).toHaveLength(1);

    // Resolve first patch -> queued Medium revert dispatches automatically.
    await act(async () => {
      resolvers[0]!(true);
    });

    await waitFor(() => {
      expect(patches).toEqual([
        { effort_override: "high" },
        { effort_override: "medium" },
      ]);
    });

    await act(async () => {
      resolvers[1]!(true);
    });
  });

  it("isolates in-flight patch queues across task IDs so switching tasks never blocks or clobbers task B", async () => {
    const user = userEvent.setup();
    const taskA: Task = { ...BASE_TASK, id: "task-a", model_override: "sonnet", effort_override: "medium" };
    const taskB: Task = { ...BASE_TASK, id: "task-b", model_override: "sonnet", effort_override: "low" };
    const pending: Array<{ taskId: string; patch: Record<string, unknown>; resolve: (ok: boolean) => void }> = [];

    const makeOnPatch = (taskId: string) =>
      vi.fn((patch: Record<string, unknown>) =>
        new Promise<boolean>((resolve) => {
          pending.push({ taskId, patch, resolve });
        }),
      );

    const onPatchA = makeOnPatch("task-a");
    const onPatchB = makeOnPatch("task-b");

    const { rerender } = render(
      <TaskMetadataCard
        task={taskA}
        agents={[BASE_AGENT]}
        projects={[]}
        parentCandidates={[]}
        assignee={BASE_AGENT}
        runningNow={false}
        canOverrideModel
        onPatch={onPatchA}
        onRunAssignee={vi.fn().mockResolvedValue(undefined)}
      />,
    );

    // Trigger in-flight patch on task A (Medium -> High).
    await user.click(screen.getByLabelText("Effort override"));
    const dialogA = await screen.findByRole("dialog", { name: "Reasoning effort" });
    await user.click(within(dialogA).getByRole("button", { name: "High" }));
    expect(pending).toHaveLength(1);
    expect(pending[0]!.taskId).toBe("task-a");

    // Navigate to task B while task A's RPC is still in flight.
    rerender(
      <TaskMetadataCard
        task={taskB}
        agents={[BASE_AGENT]}
        projects={[]}
        parentCandidates={[]}
        assignee={BASE_AGENT}
        runningNow={false}
        canOverrideModel
        onPatch={onPatchB}
        onRunAssignee={vi.fn().mockResolvedValue(undefined)}
      />,
    );

    // Choose Max on task B -> must dispatch immediately (not blocked by task A).
    await user.click(screen.getByLabelText("Effort override"));
    const dialogB = await screen.findByRole("dialog", { name: "Reasoning effort" });
    await user.click(within(dialogB).getByRole("button", { name: "Max" }));
    expect(pending).toHaveLength(2);
    expect(pending[1]!.taskId).toBe("task-b");
    expect(pending[1]!.patch).toEqual({ effort_override: "max" });
    expect(screen.getByLabelText("Effort override")).toHaveTextContent("Max");

    // Task A settles late with failure (false) -> must NOT clobber task B's optimistic "Max".
    await act(async () => {
      pending[0]!.resolve(false);
    });
    expect(screen.getByLabelText("Effort override")).toHaveTextContent("Max");

    // Finish task B cleanly.
    await act(async () => {
      pending[1]!.resolve(true);
    });
  });

  it("derives pending patches from complete desired snapshot so a failed model change never applies effort alone to the old model", async () => {
    const user = userEvent.setup();
    const task: Task = { ...BASE_TASK, model_override: "haiku" };
    const patches: Array<Record<string, unknown>> = [];
    const resolvers: Array<(ok: boolean) => void> = [];
    const onPatch = vi.fn((patch: Record<string, unknown>) => {
      patches.push(patch);
      return new Promise<boolean>((resolve) => {
        resolvers.push(resolve);
      });
    });

    render(
      <TaskMetadataCard
        task={task}
        agents={[BASE_AGENT]}
        projects={[]}
        parentCandidates={[]}
        assignee={BASE_AGENT}
        runningNow={false}
        canOverrideModel
        onPatch={onPatch}
        onRunAssignee={vi.fn().mockResolvedValue(undefined)}
      />,
    );

    // Step 1: change model Haiku -> Sonnet (in flight).
    await user.click(screen.getByLabelText("Model override"));
    await user.click(await screen.findByRole("option", { name: /^Claude Sonnet/ }));
    expect(patches).toEqual([{ model_override: "sonnet" }]);

    // Step 2: while model change is still pending, pick effort High.
    await user.click(screen.getByLabelText("Effort override"));
    const dialog = await screen.findByRole("dialog", { name: "Reasoning effort" });
    await user.click(within(dialog).getByRole("button", { name: "High" }));

    // Step 3: first model patch FAILS -> next patch must send BOTH model_override and effort_override
    // (never an effort-only patch applied to the previously persisted Haiku!).
    await act(async () => {
      resolvers[0]!(false);
    });
    await waitFor(() => expect(patches).toHaveLength(2));
    expect(patches[1]).toEqual({ model_override: "sonnet", effort_override: "high" });

    await act(async () => {
      resolvers[1]!(true);
    });
  });

  it("resolves inherited OpenRouter model capabilities against openRouterCatalog and honors agent configured Pi thinking effort", async () => {
    const user = userEvent.setup();
    const sharedSlug = "anthropic/claude-sonnet-4-5";
    const piOpenRouterAgent: Agent = {
      ...BASE_AGENT,
      id: "agent-pi-or",
      name: "Piper",
      adapter: "pi",
      adapter_config: { provider: "openrouter", model: sharedSlug, thinking: "high" },
    };

    render(
      <TaskMetadataCard
        task={{ ...BASE_TASK, assignee_agent_id: piOpenRouterAgent.id }}
        agents={[piOpenRouterAgent]}
        projects={[]}
        parentCandidates={[]}
        assignee={piOpenRouterAgent}
        runningNow={false}
        canOverrideModel
        modelCatalog={[
          {
            id: sharedSlug,
            label: "Native Sonnet",
            effort_levels: ["low"],
            default_effort: "low",
            effort_model_ids: {},
            is_default: true,
            secondary: false,
            source: "discovered",
          },
        ]}
        openRouterCatalog={[
          {
            id: sharedSlug,
            label: "OpenRouter Sonnet",
            effort_levels: ["low", "medium", "high", "max"],
            default_effort: "medium",
            effort_model_ids: {},
            is_default: false,
            secondary: false,
            source: "discovered",
          },
        ]}
        onPatch={vi.fn().mockResolvedValue(true)}
        onRunAssignee={vi.fn().mockResolvedValue(undefined)}
      />,
    );

    await user.click(screen.getByLabelText("Effort override"));
    const dialog = await screen.findByRole("dialog", { name: "Reasoning effort" });
    // OpenRouter catalog exposes Max (whereas native catalog only had Low), and inherited effort
    // shows Piper's configured thinking ("High") rather than the model default ("Medium").
    expect(within(dialog).getByRole("button", { name: "Max" })).toBeInTheDocument();
    expect(within(dialog).getByTestId("effort-console-active-label")).toHaveTextContent("High");
  });

  it("reconciles incompatible overrides in the same patch when reassigning to another adapter or HTTP/process", async () => {
    const user = userEvent.setup();
    const codexAgent: Agent = {
      ...BASE_AGENT,
      id: "agent-codex",
      name: "Cod",
      adapter: "codex",
      adapter_config: { model: "gpt-6-luna" },
    };
    const httpAgent: Agent = {
      ...BASE_AGENT,
      id: "agent-http",
      name: "Webby",
      adapter: "http",
      adapter_config: { url: "https://example.test" },
    };
    const onPatch = vi.fn().mockResolvedValue(true);

    const { rerender } = render(
      <TaskMetadataCard
        task={{ ...BASE_TASK, model_override: "opus", effort_override: "ultra" }}
        agents={[BASE_AGENT, codexAgent, httpAgent]}
        projects={[]}
        parentCandidates={[]}
        assignee={BASE_AGENT}
        runningNow={false}
        canOverrideModel
        onPatch={onPatch}
        onRunAssignee={vi.fn().mockResolvedValue(undefined)}
      />,
    );

    // Reassigning Claude task (opus/max) -> Codex clears incompatible Claude model & Max effort together.
    await user.selectOptions(screen.getByLabelText("Assignee"), "agent-codex");
    await waitFor(() => expect(onPatch).toHaveBeenCalledTimes(1));
    expect(onPatch).toHaveBeenLastCalledWith({
      assignee_agent_id: "agent-codex",
      model_override: null,
      effort_override: null,
    });

    // Reassigning a task with overrides -> HTTP clears both overrides in the same patch.
    onPatch.mockClear();
    rerender(
      <TaskMetadataCard
        task={{ ...BASE_TASK, id: "task-2", model_override: "opus", effort_override: "high" }}
        agents={[BASE_AGENT, codexAgent, httpAgent]}
        projects={[]}
        parentCandidates={[]}
        assignee={BASE_AGENT}
        runningNow={false}
        canOverrideModel
        onPatch={onPatch}
        onRunAssignee={vi.fn().mockResolvedValue(undefined)}
      />,
    );
    await user.selectOptions(screen.getByLabelText("Assignee"), "agent-http");
    await waitFor(() => expect(onPatch).toHaveBeenCalledTimes(1));
    expect(onPatch).toHaveBeenLastCalledWith({
      assignee_agent_id: "agent-http",
      model_override: null,
      effort_override: null,
    });
  });

  it("disables Run while task settings save queue is busy and re-enables only after settlement", async () => {
    const user = userEvent.setup();
    let resolvePatch: ((ok: boolean) => void) | null = null;
    const onPatch = vi.fn(
      () =>
        new Promise<boolean>((resolve) => {
          resolvePatch = resolve;
        }),
    );
    const onRunAssignee = vi.fn().mockResolvedValue(undefined);

    render(
      <TaskMetadataCard
        task={{ ...BASE_TASK, model_override: "sonnet" }}
        agents={[BASE_AGENT]}
        projects={[]}
        parentCandidates={[]}
        assignee={BASE_AGENT}
        runningNow={false}
        canOverrideModel
        onPatch={onPatch}
        onRunAssignee={onRunAssignee}
      />,
    );

    const runBtn = screen.getByRole("button", { name: /Run Ada on this task/i });
    expect(runBtn).toBeEnabled();

    // Start delayed model override save -> Run must disable immediately with "Saving changes…".
    await user.click(screen.getByLabelText("Model override"));
    await user.click(await screen.findByRole("option", { name: /^Claude Opus/ }));

    const savingBtn = screen.getByRole("button", { name: /Saving changes/i });
    expect(savingBtn).toBeDisabled();
    await user.click(savingBtn);
    expect(onRunAssignee).not.toHaveBeenCalled();

    // Resolve patch -> Run re-enables cleanly.
    await act(async () => {
      resolvePatch?.(true);
    });
    expect(await screen.findByRole("button", { name: /Run Ada on this task/i })).toBeEnabled();
  });

  it("keeps raw catalog slugs (including openrouter/auto) for Pi with explicit provider: openrouter, and prefixes OpenCode", async () => {
    const user = userEvent.setup();
    const orAutoCatalog: ModelOption[] = [
      {
        id: "openrouter/auto",
        label: "OpenRouter: Auto",
        effort_levels: ["low", "medium", "high"],
        default_effort: "medium",
        effort_model_ids: {},
        is_default: false,
        secondary: false,
        source: "discovered",
      },
    ];

    const piAgent: Agent = {
      ...BASE_AGENT,
      id: "agent-pi-or",
      name: "Piper",
      adapter: "pi",
      adapter_config: { provider: "openrouter", model: "anthropic/claude-sonnet-4-5" },
    };
    const onPatchPi = vi.fn().mockResolvedValue(true);

    const { rerender } = render(
      <TaskMetadataCard
        task={{ ...BASE_TASK, assignee_agent_id: piAgent.id }}
        agents={[piAgent]}
        projects={[]}
        parentCandidates={[]}
        assignee={piAgent}
        runningNow={false}
        canOverrideModel
        openRouterCatalog={orAutoCatalog}
        onPatch={onPatchPi}
        onRunAssignee={vi.fn().mockResolvedValue(undefined)}
      />,
    );

    await user.click(screen.getByLabelText("Model override"));
    await user.click(await screen.findByRole("option", { name: /^OpenRouter: Auto/ }));
    await waitFor(() => expect(onPatchPi).toHaveBeenCalledTimes(1));
    expect(onPatchPi).toHaveBeenLastCalledWith({ model_override: "openrouter/auto" });

    // OpenCode has no separate provider field -> must prefix `openrouter/openrouter/auto`.
    const ocAgent: Agent = {
      ...BASE_AGENT,
      id: "agent-oc-or",
      name: "Ocie",
      adapter: "opencode",
      adapter_config: { model: "openrouter/anthropic/claude-sonnet-4-5" },
    };
    const onPatchOc = vi.fn().mockResolvedValue(true);
    rerender(
      <TaskMetadataCard
        task={{ ...BASE_TASK, id: "task-oc", assignee_agent_id: ocAgent.id }}
        agents={[ocAgent]}
        projects={[]}
        parentCandidates={[]}
        assignee={ocAgent}
        runningNow={false}
        canOverrideModel
        openRouterCatalog={orAutoCatalog}
        onPatch={onPatchOc}
        onRunAssignee={vi.fn().mockResolvedValue(undefined)}
      />,
    );

    await user.click(screen.getByLabelText("Model override"));
    await user.click(await screen.findByRole("option", { name: /^OpenRouter: Auto/ }));
    await waitFor(() => expect(onPatchOc).toHaveBeenCalledTimes(1));
    expect(onPatchOc).toHaveBeenLastCalledWith({ model_override: "openrouter/openrouter/auto" });
  });

  it("surfaces incompatible inherited Pi thinking effort explicitly when previewing or overriding with a narrower model", async () => {
    const user = userEvent.setup();
    const piAgent: Agent = {
      ...BASE_AGENT,
      id: "agent-pi-xhigh",
      name: "Piper",
      adapter: "pi",
      adapter_config: { model: "wide-model", thinking: "xhigh" },
    };
    const piCatalog: ModelOption[] = [
      {
        id: "wide-model",
        label: "Wide Model",
        effort_levels: ["low", "medium", "high", "xhigh"],
        default_effort: "medium",
        effort_model_ids: {},
        is_default: true,
        secondary: false,
        source: "discovered",
      },
      {
        id: "narrow-model",
        label: "Narrow Model",
        effort_levels: ["low", "medium"],
        default_effort: "medium",
        effort_model_ids: {},
        is_default: false,
        secondary: false,
        source: "discovered",
      },
    ];

    render(
      <TaskMetadataCard
        task={{ ...BASE_TASK, assignee_agent_id: piAgent.id, model_override: "narrow-model" }}
        agents={[piAgent]}
        projects={[]}
        parentCandidates={[]}
        assignee={piAgent}
        runningNow={false}
        canOverrideModel
        modelCatalog={piCatalog}
        onPatch={vi.fn().mockResolvedValue(true)}
        onRunAssignee={vi.fn().mockResolvedValue(undefined)}
      />,
    );

    // Compact Effort popover for narrow-model should explicitly flag the incompatible inherited "Extra high" effort.
    await user.click(screen.getByLabelText("Effort override"));
    const dialog = await screen.findByRole("dialog", { name: "Reasoning effort" });
    expect(within(dialog).getByRole("status")).toHaveTextContent(
      /Inherited effort Extra high is not supported by this model/i,
    );
  });

  it("preserves cross-provider task overrides (native OpenCode assignee with OpenRouter override and reverse) on full-sheet effort-only edits", async () => {
    const user = userEvent.setup();
    const sharedSlug = "anthropic/claude-sonnet-4-5";
    const nativeCatalog: ModelOption[] = [
      {
        id: sharedSlug,
        label: "Native Sonnet",
        effort_levels: ["low"],
        default_effort: "low",
        effort_model_ids: {},
        is_default: true,
        secondary: false,
        source: "discovered",
      },
    ];
    const openRouterCatalog: ModelOption[] = [
      {
        id: sharedSlug,
        label: "OpenRouter Sonnet",
        effort_levels: ["low", "medium", "high", "max"],
        default_effort: "medium",
        effort_model_ids: {},
        is_default: false,
        secondary: false,
        source: "discovered",
      },
    ];

    // Direction 1: Native OpenCode assignee with stored OpenRouter override `openrouter/anthropic/claude-sonnet-4-5`.
    const nativeOcAgent: Agent = {
      ...BASE_AGENT,
      id: "agent-oc-native",
      name: "Ocie",
      adapter: "opencode",
      adapter_config: { model: sharedSlug },
    };
    const onPatch1 = vi.fn().mockResolvedValue(true);

    const { rerender } = render(
      <TaskMetadataCard
        task={{
          ...BASE_TASK,
          id: "task-cross-1",
          assignee_agent_id: nativeOcAgent.id,
          model_override: `openrouter/${sharedSlug}`,
        }}
        agents={[nativeOcAgent]}
        projects={[]}
        parentCandidates={[]}
        assignee={nativeOcAgent}
        runningNow={false}
        canOverrideModel
        modelCatalog={nativeCatalog}
        openRouterCatalog={openRouterCatalog}
        onPatch={onPatch1}
        onRunAssignee={vi.fn().mockResolvedValue(undefined)}
      />,
    );

    // Trigger displays the OpenRouter provider label, NOT "Native Sonnet".
    const modelBtn = screen.getByLabelText("Model override");
    expect(modelBtn).toHaveTextContent("OpenRouter Sonnet (OpenRouter)");

    // Open full sheet: Default still follows native assignee ("Native Sonnet"), while docked
    // Effort Console shows OpenRouter capabilities (includes Max), and clicking Max preserves
    // the exact `openrouter/anthropic/claude-sonnet-4-5` ID without downgrading to native.
    await user.click(modelBtn);
    const listbox1 = await screen.findByRole("listbox", { name: "Model override" });
    expect(within(listbox1).getByRole("option", { name: /Default \(Follow Ocie\)/ })).toHaveTextContent(
      "Follows Ocie · Native Sonnet",
    );
    const console1 = screen.getByRole("region", { name: "Reasoning effort" });
    await user.click(within(console1).getByRole("button", { name: "Max" }));
    await waitFor(() => expect(onPatch1).toHaveBeenCalledTimes(1));
    expect(onPatch1).toHaveBeenLastCalledWith({ effort_override: "max" });

    // Direction 2 (reverse): OpenRouter OpenCode assignee with stored native override `anthropic/claude-sonnet-4-5`.
    const orOcAgent: Agent = {
      ...BASE_AGENT,
      id: "agent-oc-or",
      name: "Ori",
      adapter: "opencode",
      adapter_config: { model: `openrouter/${sharedSlug}` },
    };
    const onPatch2 = vi.fn().mockResolvedValue(true);

    rerender(
      <TaskMetadataCard
        task={{
          ...BASE_TASK,
          id: "task-cross-2",
          assignee_agent_id: orOcAgent.id,
          model_override: sharedSlug,
        }}
        agents={[orOcAgent]}
        projects={[]}
        parentCandidates={[]}
        assignee={orOcAgent}
        runningNow={false}
        canOverrideModel
        modelCatalog={nativeCatalog}
        openRouterCatalog={openRouterCatalog}
        onPatch={onPatch2}
        onRunAssignee={vi.fn().mockResolvedValue(undefined)}
      />,
    );

    const modelBtn2 = screen.getByLabelText("Model override");
    expect(modelBtn2).toHaveTextContent("Native Sonnet (Native)");

    await user.click(modelBtn2);
    const listbox2 = await screen.findByRole("listbox", { name: "Model override" });
    expect(within(listbox2).getByRole("option", { name: /Default \(Follow Ori\)/ })).toHaveTextContent(
      "Follows Ori · OpenRouter Sonnet",
    );
    const console2 = screen.getByRole("region", { name: "Reasoning effort" });
    // Native Sonnet only supports "low", NOT OpenRouter's "max".
    expect(within(console2).queryByRole("button", { name: "Max" })).toBeNull();
    await user.click(within(console2).getByRole("button", { name: "Low" }));
    await waitFor(() => expect(onPatch2).toHaveBeenCalledTimes(1));
    expect(onPatch2).toHaveBeenLastCalledWith({ effort_override: "low" });
  });

  it("re-encodes or clears task overrides when reassigning between Pi explicit providers and Pi -> OpenCode", async () => {
    const user = userEvent.setup();
    const orCatalog: ModelOption[] = [
      {
        id: "anthropic/claude-sonnet-4-5",
        label: "OpenRouter Sonnet",
        effort_levels: ["low", "medium", "high"],
        default_effort: "medium",
        effort_model_ids: {},
        is_default: false,
        secondary: false,
        source: "discovered",
      },
    ];
    const piProviderless: Agent = {
      ...BASE_AGENT,
      id: "agent-pi-plain",
      name: "Pia",
      adapter: "pi",
      adapter_config: { model: "claude-sonnet-4-5" },
    };
    const piExplicitOr: Agent = {
      ...BASE_AGENT,
      id: "agent-pi-or",
      name: "Pio",
      adapter: "pi",
      adapter_config: { provider: "openrouter", model: "anthropic/claude-sonnet-4-5" },
    };
    const opencodeAgent: Agent = {
      ...BASE_AGENT,
      id: "agent-oc",
      name: "Ocie",
      adapter: "opencode",
      adapter_config: { model: "claude-sonnet-4-5" },
    };

    const patches: Array<Record<string, unknown>> = [];
    const onPatch = vi.fn(async (p: Record<string, unknown>) => {
      patches.push(p);
      return true;
    });

    // 1. Reassign `openrouter/anthropic/claude-sonnet-4-5` from provider-less Pi -> Pi with `provider: "openrouter"`
    const { rerender } = render(
      <TaskMetadataCard
        task={{
          ...BASE_TASK,
          id: "task-pi-1",
          assignee_agent_id: piProviderless.id,
          model_override: "openrouter/anthropic/claude-sonnet-4-5",
        }}
        agents={[piProviderless, piExplicitOr, opencodeAgent]}
        projects={[]}
        parentCandidates={[]}
        assignee={piProviderless}
        runningNow={false}
        canOverrideModel
        openRouterCatalog={orCatalog}
        onPatch={onPatch}
        onRunAssignee={vi.fn().mockResolvedValue(undefined)}
      />,
    );

    await user.selectOptions(screen.getByLabelText("Assignee"), piExplicitOr.id);
    await waitFor(() => expect(patches).toHaveLength(1));
    expect(patches[0]).toEqual({
      assignee_agent_id: piExplicitOr.id,
      model_override: "anthropic/claude-sonnet-4-5",
    });

    // 2. Reassign `anthropic/claude-sonnet-4-5` from Pi (`provider: "openrouter"`) -> OpenCode
    rerender(
      <TaskMetadataCard
        task={{
          ...BASE_TASK,
          id: "task-pi-2",
          assignee_agent_id: piExplicitOr.id,
          model_override: "anthropic/claude-sonnet-4-5",
        }}
        agents={[piProviderless, piExplicitOr, opencodeAgent]}
        projects={[]}
        parentCandidates={[]}
        assignee={piExplicitOr}
        runningNow={false}
        canOverrideModel
        openRouterCatalog={orCatalog}
        onPatch={onPatch}
        onRunAssignee={vi.fn().mockResolvedValue(undefined)}
      />,
    );

    await user.selectOptions(screen.getByLabelText("Assignee"), opencodeAgent.id);
    await waitFor(() => expect(patches).toHaveLength(2));
    expect(patches[1]).toEqual({
      assignee_agent_id: opencodeAgent.id,
      model_override: "openrouter/anthropic/claude-sonnet-4-5",
    });
  });

  it("reuses live Cursor catalog across Cursor-to-Cursor reassignment, cross-adapter reassignment, and queue recovery so live effort overrides are preserved", async () => {
    const user = userEvent.setup();
    const liveCursorCatalog: ModelOption[] = [
      {
        id: "gpt-5.3-codex",
        label: "GPT-5.3 Codex",
        effort_levels: ["low", "medium", "high"],
        default_effort: "medium",
        effort_model_ids: { high: "gpt-5.3-codex-high" },
        is_default: true,
        secondary: false,
        source: "discovered",
      },
    ];
    const cursorA: Agent = {
      ...BASE_AGENT,
      id: "agent-cursor-a",
      name: "Cura",
      adapter: "cursor",
      adapter_config: { model: "gpt-5.3-codex" },
    };
    const cursorB: Agent = {
      ...BASE_AGENT,
      id: "agent-cursor-b",
      name: "Curb",
      adapter: "cursor",
      adapter_config: { model: "gpt-5.3-codex" },
    };
    const claudeA: Agent = {
      ...BASE_AGENT,
      id: "agent-claude-a",
      name: "Clau",
      adapter: "claude_code",
      adapter_config: { model: "sonnet" },
    };

    // 1. Cursor A -> Cursor B with only `modelCatalog` passed (matching adapter): must preserve `effort_override: "high"` (NOT null!).
    const patches1: Array<Record<string, unknown>> = [];
    const onPatch1 = vi.fn(async (p: Record<string, unknown>) => {
      patches1.push(p);
      return true;
    });

    const { rerender } = render(
      <TaskMetadataCard
        task={{
          ...BASE_TASK,
          id: "task-cursor-1",
          assignee_agent_id: cursorA.id,
          model_override: "gpt-5.3-codex",
          effort_override: "high",
        }}
        agents={[cursorA, cursorB, claudeA]}
        projects={[]}
        parentCandidates={[]}
        assignee={cursorA}
        runningNow={false}
        canOverrideModel
        modelCatalog={liveCursorCatalog}
        onPatch={onPatch1}
        onRunAssignee={vi.fn().mockResolvedValue(undefined)}
      />,
    );

    await user.selectOptions(screen.getByLabelText("Assignee"), cursorB.id);
    await waitFor(() => expect(patches1).toHaveLength(1));
    expect(patches1[0]).toEqual({ assignee_agent_id: cursorB.id });

    // 2. Cross-adapter Claude A (sonnet + high) -> Cursor B with `modelCatalogs.cursor` live catalog:
    //    `sonnet` is incompatible with Cursor -> cleared to null, while Cursor B's live default
    //    `gpt-5.3-codex` supports `high` -> `high` is preserved against the live destination catalog!
    const patches2: Array<Record<string, unknown>> = [];
    const onPatch2 = vi.fn(async (p: Record<string, unknown>) => {
      patches2.push(p);
      return true;
    });

    rerender(
      <TaskMetadataCard
        task={{
          ...BASE_TASK,
          id: "task-cursor-2",
          assignee_agent_id: claudeA.id,
          model_override: "sonnet",
          effort_override: "high",
        }}
        agents={[cursorA, cursorB, claudeA]}
        projects={[]}
        parentCandidates={[]}
        assignee={claudeA}
        runningNow={false}
        canOverrideModel
        modelCatalogs={{ cursor: liveCursorCatalog }}
        onPatch={onPatch2}
        onRunAssignee={vi.fn().mockResolvedValue(undefined)}
      />,
    );

    await user.selectOptions(screen.getByLabelText("Assignee"), cursorB.id);
    await waitFor(() => expect(patches2).toHaveLength(1));
    expect(patches2[0]).toEqual({
      assignee_agent_id: cursorB.id,
      model_override: null,
    });

    // 3. Queue failure recovery: first patch (reassign to Cursor B) fails while a newer effort
    //    change arrives -> recovery revalidates against live Cursor catalog and keeps `high`!
    const patches3: Array<Record<string, unknown>> = [];
    const resolvers: Array<(ok: boolean) => void> = [];
    const onPatch3 = vi.fn((p: Record<string, unknown>) => {
      patches3.push(p);
      return new Promise<boolean>((resolve) => {
        resolvers.push(resolve);
      });
    });

    rerender(
      <TaskMetadataCard
        task={{
          ...BASE_TASK,
          id: "task-cursor-3",
          assignee_agent_id: cursorA.id,
          model_override: "gpt-5.3-codex",
          effort_override: "medium",
        }}
        agents={[cursorA, cursorB]}
        projects={[]}
        parentCandidates={[]}
        assignee={cursorA}
        runningNow={false}
        canOverrideModel
        modelCatalog={liveCursorCatalog}
        onPatch={onPatch3}
        onRunAssignee={vi.fn().mockResolvedValue(undefined)}
      />,
    );

    await user.selectOptions(screen.getByLabelText("Assignee"), cursorB.id);
    expect(patches3).toEqual([{ assignee_agent_id: cursorB.id }]);

    // Queue effort High on Cursor B while first patch is in flight.
    await user.click(screen.getByLabelText("Effort override"));
    const dlg = await screen.findByRole("dialog", { name: "Reasoning effort" });
    await user.click(within(dlg).getByRole("button", { name: "High" }));

    // First patch fails -> recovery must preserve BOTH Cursor B and effort High!
    await act(async () => {
      resolvers[0]!(false);
    });
    await waitFor(() => expect(patches3).toHaveLength(2));
    expect(patches3[1]).toEqual({
      assignee_agent_id: cursorB.id,
      effort_override: "high",
    });

    await act(async () => {
      resolvers[1]!(true);
    });
  });

  it("guards assignee reassignment while enabled catalogs are loading only when overrides need validation", () => {
    const cursorA: Agent = {
      ...BASE_AGENT,
      id: "agent-cursor-a",
      name: "Cura",
      adapter: "cursor",
      adapter_config: { model: "gpt-5.3-codex" },
    };
    const cursorB: Agent = {
      ...BASE_AGENT,
      id: "agent-cursor-b",
      name: "Curb",
      adapter: "cursor",
      adapter_config: { model: "gpt-5.3-codex" },
    };
    const onPatch = vi.fn().mockResolvedValue(true);

    // With overrides + harnessCatalogsLoading -> disabled & fireEvent.change blocked.
    const { rerender } = render(
      <TaskMetadataCard
        task={{
          ...BASE_TASK,
          id: "task-load-1",
          assignee_agent_id: cursorA.id,
          model_override: "gpt-5.3-codex",
          effort_override: "high",
        }}
        agents={[cursorA, cursorB]}
        projects={[]}
        parentCandidates={[]}
        assignee={cursorA}
        runningNow={false}
        canOverrideModel
        harnessCatalogsLoading
        onPatch={onPatch}
        onRunAssignee={vi.fn().mockResolvedValue(undefined)}
      />,
    );
    const select = screen.getByLabelText("Assignee");
    expect(select).toBeDisabled();
    fireEvent.change(select, { target: { value: cursorB.id } });
    expect(onPatch).not.toHaveBeenCalled();

    // openRouterCatalogLoading alone does NOT block when no Pi/OpenCode agent is relevant.
    rerender(
      <TaskMetadataCard
        task={{
          ...BASE_TASK,
          id: "task-load-1",
          assignee_agent_id: cursorA.id,
          model_override: "gpt-5.3-codex",
          effort_override: "high",
        }}
        agents={[cursorA, cursorB]}
        projects={[]}
        parentCandidates={[]}
        assignee={cursorA}
        runningNow={false}
        canOverrideModel
        harnessCatalogsLoading={false}
        openRouterCatalogLoading
        onPatch={onPatch}
        onRunAssignee={vi.fn().mockResolvedValue(undefined)}
      />,
    );
    expect(screen.getByLabelText("Assignee")).toBeEnabled();

    // Task WITHOUT overrides is never blocked even while harnessCatalogsLoading is true.
    rerender(
      <TaskMetadataCard
        task={{
          ...BASE_TASK,
          id: "task-load-2",
          assignee_agent_id: cursorA.id,
          model_override: undefined,
          effort_override: undefined,
        }}
        agents={[cursorA, cursorB]}
        projects={[]}
        parentCandidates={[]}
        assignee={cursorA}
        runningNow={false}
        canOverrideModel
        harnessCatalogsLoading
        onPatch={onPatch}
        onRunAssignee={vi.fn().mockResolvedValue(undefined)}
      />,
    );
    expect(screen.getByLabelText("Assignee")).toBeEnabled();
  });
});

it("keeps direct assignment and overrides off personal todo metadata", () => {
  render(<TaskMetadataCard task={{ ...BASE_TASK, kind: "personal", assignee_agent_id: null }}
    agents={[BASE_AGENT]} projects={[]} parentCandidates={[]} assignee={null} runningNow={false}
    onPatch={vi.fn()} onRunAssignee={vi.fn()} canOverrideModel />);
  expect(screen.queryByLabelText("Assignee")).toBeNull();
  expect(screen.queryByLabelText("Effort override")).toBeNull();
  expect(screen.queryByLabelText("Model override")).toBeNull();
});
