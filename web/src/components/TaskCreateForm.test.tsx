import { act, cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { useState } from "react";
import { COMPANY, NEVER_ANSWERED, renderInShell, renderWithApi as render } from "../test/harness";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import type { Agent, Project, Task } from "../api/types";
import { TaskCreateForm, TaskCreateSheet } from "./TaskCreateForm";

const AGENTS: Agent[] = [
  {
    id: "agent-1",
    name: "Ada",
    title: "Engineer",
    reports_to: null,
    adapter: "claude_code",
    adapter_config: {},
    status: "active",
    trust: "trusted",
    heartbeat_interval_s: null,
    instructions: "",
    created_at: 1,
    updated_at: 1,
  },
];

const PROJECTS: Project[] = [
  {
    id: "proj-1",
    name: "Core",
    path: "/tmp/core",
    environment: "local",
    created_at: 1,
    updated_at: 1,
  },
];

/** An agent with a default project, for the API level 50 project behaviour. */
const ADA_WITH_DEFAULT: Agent = {
  ...AGENTS[0]!,
  project_ids: ["proj-1"],
  default_project_id: "proj-1",
};

const EXISTING_TASKS: Task[] = [
  {
    id: "task-1",
    number: 1,
    title: "Design schema",
    description: "",
    status: "todo",
    kind: "work",
    priority: "medium",
    project_id: null,
    assignee_agent_id: null,
    parent_task_id: null,
    created_by: "user",
    checkout_run_id: null,
    status_version: 0,
    blocked_by: [],
    created_at: 1,
    updated_at: 1,
  },
];

describe("TaskCreateForm", () => {
  it("validates required title and submits a complete TasksCreateParams payload", async () => {
    const user = userEvent.setup();
    const onSubmit = vi.fn().mockResolvedValue(undefined);

    render(
      <TaskCreateForm
        companyId="comp-1"
        agents={AGENTS}
        projects={PROJECTS}
        tasks={EXISTING_TASKS}
        onSubmit={onSubmit}
      />,
    );

    // Submitting empty shows validation error
    await user.click(screen.getByRole("button", { name: "Create task" }));
    expect(screen.getByRole("alert")).toHaveTextContent("Title is required.");
    expect(onSubmit).not.toHaveBeenCalled();

    // Fill out fields
    await user.type(screen.getByLabelText("Title"), "  Ship PWA  ");
    await user.type(screen.getByLabelText("Description"), "Works offline.");
    await user.selectOptions(screen.getByLabelText("Assignee"), "agent-1");
    await user.click(screen.getByText("More options"));
    await user.selectOptions(screen.getByLabelText("Priority"), "high");
    await user.selectOptions(screen.getByLabelText("Project"), "proj-1");
    await user.selectOptions(screen.getByLabelText("Parent task"), "task-1");
    await user.click(screen.getByLabelText(/Design schema/));

    await user.click(screen.getByRole("button", { name: "Create task" }));

    expect(onSubmit).toHaveBeenCalledTimes(1);
    expect(onSubmit).toHaveBeenCalledWith({
      company_id: "comp-1",
      title: "Ship PWA",
      description: "Works offline.",
      status: "todo",
      priority: "high",
      kind: "work",
      assignee_agent_id: "agent-1",
      project_id: "proj-1",
      parent_task_id: "task-1",
      blocked_by: ["task-1"],
    });
  });

  it("submits the task form with IDs from completed staged uploads", async () => {
    const user = userEvent.setup();
    const onSubmit = vi.fn().mockResolvedValue(EXISTING_TASKS[0]);
    await renderInShell({
      entry: "/create",
      serverApiLevel: 52,
      routes: [{ path: "create", element: <TaskCreateForm companyId={COMPANY.id}
        agents={[]} projects={[]} tasks={[]} defaultTitle="Review" onSubmit={onSubmit} /> }],
      handlers: {
        "attachments.upload_start": () => ({ upload_id: "queued", chunk_size: 512 }),
        "attachments.upload_chunk": () => ({ received_bytes: 3 }),
      },
    });
    await user.upload(screen.getByLabelText("Attach photos or videos"), new File(["abc"], "ref.png", { type: "image/png" }));
    await user.click(screen.getByRole("button", { name: "Create task" }));
    await waitFor(() => expect(onSubmit).toHaveBeenCalledWith(expect.objectContaining({
      title: "Review", staged_upload_ids: ["queued"],
    })));
  });

  it("asks for a title and an assignee; the rest waits under More options with its defaults", async () => {
    const user = userEvent.setup();
    const onSubmit = vi.fn().mockResolvedValue(undefined);
    render(
      <TaskCreateForm
        companyId="comp-1"
        agents={AGENTS}
        projects={PROJECTS}
        tasks={EXISTING_TASKS}
        defaultAssigneeId="agent-1"
        onSubmit={onSubmit}
      />,
    );
    for (const hidden of ["Status", "Priority", "Kind", "Project", "Parent task"]) {
      expect(screen.getByLabelText(hidden)).not.toBeVisible();
    }
    expect(screen.getByLabelText("Assignee")).toHaveValue("agent-1");
    await user.type(screen.getByLabelText("Title"), "Ship it{Enter}");
    expect(onSubmit).toHaveBeenCalledWith({
      company_id: "comp-1",
      title: "Ship it",
      status: "todo",
      priority: "medium",
      kind: "work",
      assignee_agent_id: "agent-1",
    });
  });

  it("at level 50 sends an explicit null when the owner picks No project", async () => {
    const user = userEvent.setup();
    const onSubmit = vi.fn().mockResolvedValue(undefined);
    render(
      <TaskCreateForm
        companyId="comp-1"
        agents={[ADA_WITH_DEFAULT]}
        projects={PROJECTS}
        tasks={EXISTING_TASKS}
        defaultAssigneeId="agent-1"
        canAttachProjects
        defaultProjectId={undefined}
        onSubmit={onSubmit}
      />,
    );
    // The assignee's default project is chosen for the owner; they change it to No project.
    expect(screen.getByLabelText("Project")).toHaveValue("proj-1");
    await user.type(screen.getByLabelText("Title"), "Ship it{Enter}");
    expect(onSubmit).toHaveBeenCalledWith({
      company_id: "comp-1",
      title: "Ship it",
      status: "todo",
      priority: "medium",
      kind: "work",
      assignee_agent_id: "agent-1",
      project_id: "proj-1",
    });

    // Opening the sheet with the owner's own No project choice sends an explicit null, never
    // "inherit the assignee's default".
    cleanup();
    const nullSubmit = vi.fn().mockResolvedValue(undefined);
    render(
      <TaskCreateForm
        companyId="comp-1"
        agents={[ADA_WITH_DEFAULT]}
        projects={PROJECTS}
        tasks={EXISTING_TASKS}
        defaultAssigneeId="agent-1"
        canAttachProjects
        defaultProjectId={null}
        onSubmit={nullSubmit}
      />,
    );
    await user.type(screen.getByLabelText("Title"), "Ship it{Enter}");
    expect(nullSubmit).toHaveBeenCalledWith({
      company_id: "comp-1",
      title: "Ship it",
      status: "todo",
      priority: "medium",
      kind: "work",
      assignee_agent_id: "agent-1",
      project_id: null,
    });
  });

  it("follows changed assignees until the owner chooses a project", async () => {
    const user = userEvent.setup();
    const onSubmit = vi.fn().mockResolvedValue(undefined);
    const second = { ...ADA_WITH_DEFAULT, id: "agent-2", name: "Bo", default_project_id: "proj-2" };
    render(
      <TaskCreateForm
        companyId="comp-1"
        agents={[ADA_WITH_DEFAULT, second]}
        projects={[...PROJECTS, { ...PROJECTS[0]!, id: "proj-2", name: "Docs" }]}
        tasks={[]}
        defaultAssigneeId="agent-1"
        canAttachProjects
        onSubmit={onSubmit}
      />,
    );

    await user.click(screen.getByText("More options"));
    const project = screen.getByLabelText("Project");
    const assignee = screen.getByLabelText("Assignee");
    await user.selectOptions(assignee, "agent-2");
    expect(project).toHaveValue("proj-2");
    await user.selectOptions(assignee, "");
    expect(project).toHaveValue("");
    await user.selectOptions(project, "proj-1");
    await user.selectOptions(assignee, "agent-2");
    expect(project).toHaveValue("proj-1");
    await user.selectOptions(project, "");
    await user.selectOptions(assignee, "agent-1");
    expect(project).toHaveValue("");
    await user.type(screen.getByLabelText("Title"), "Ship it{Enter}");
    expect(onSubmit).toHaveBeenCalledWith(expect.objectContaining({ project_id: null }));
  });

  it.each([48, 49, 50])("gates overrides at API level %i and omits them and the inherited project for Chat", async (serverApiLevel) => {
    const user = userEvent.setup();
    const onSubmit = vi.fn().mockResolvedValue(undefined);
    await renderInShell({
      entry: "/create",
      serverApiLevel,
      handlers: {},
      routes: [{
        path: "create",
        element: (
          <TaskCreateForm
            companyId="comp-1"
            agents={[ADA_WITH_DEFAULT]}
            projects={PROJECTS}
            tasks={[]}
            defaultAssigneeId="agent-1"
            defaultTitle="Ship it"
            canAttachProjects={serverApiLevel >= 50}
            onSubmit={onSubmit}
          />
        ),
      }],
    });
    await user.click(screen.getByText("More options"));
    const submit = screen.getByRole("button", { name: "Create task" });
    if (serverApiLevel >= 49) {
      await user.click(screen.getByLabelText("Model override"));
      await user.click(await screen.findByRole("option", { name: /^Claude Sonnet/ }));
      await user.click(screen.getByLabelText("Effort override"));
      await user.click(await screen.findByRole("button", { name: "High" }));
      await user.click(submit);
      expect(onSubmit).toHaveBeenLastCalledWith(expect.objectContaining({
        model_override: "sonnet",
        effort_override: "high",
        ...(serverApiLevel >= 50 ? { project_id: "proj-1" } : {}),
      }));
    } else {
      expect(screen.queryByLabelText("Model override")).toBeNull();
      expect(screen.queryByLabelText("Effort override")).toBeNull();
    }

    await user.selectOptions(screen.getByLabelText("Kind"), "chat");
    expect(screen.getByLabelText("Project")).toHaveValue("");
    expect(screen.queryByLabelText("Model override")).toBeNull();
    expect(screen.queryByLabelText("Effort override")).toBeNull();
    await user.click(submit);
    const params = onSubmit.mock.lastCall?.[0];
    expect(params).toHaveProperty("kind", "chat");
    expect(params).not.toHaveProperty("project_id");
    expect(params).not.toHaveProperty("model_override");
    expect(params).not.toHaveProperty("effort_override");
  });

  it("closes only the nested model or effort popover on Escape inside TaskCreateSheet and restores trigger focus", async () => {
    const user = userEvent.setup();
    const onCancel = vi.fn();

    await renderInShell({
      entry: "/create",
      serverApiLevel: 50,
      handlers: {},
      routes: [{
        path: "create",
        element: (
          <TaskCreateSheet
            title="New task"
            companyId="comp-1"
            agents={[ADA_WITH_DEFAULT]}
            projects={PROJECTS}
            tasks={[]}
            defaultAssigneeId="agent-1"
            onSubmit={vi.fn().mockResolvedValue(undefined)}
            onCancel={onCancel}
          />
        ),
      }],
    });

    const titleInput = await screen.findByLabelText("Title");
    await user.type(titleInput, "Unsaved draft");
    await user.click(screen.getByText("More options"));

    // Open Model override popover, press Escape -> popover closes, sheet stays open, focus returns to trigger.
    const modelBtn = screen.getByLabelText("Model override");
    await user.click(modelBtn);
    expect(await screen.findByRole("listbox", { name: "Model override" })).toBeInTheDocument();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("listbox", { name: "Model override" })).toBeNull();
    expect(onCancel).not.toHaveBeenCalled();
    expect(titleInput).toHaveValue("Unsaved draft");
    expect(modelBtn).toHaveFocus();

    // Open Effort override popover, press Escape -> popover closes, sheet stays open, focus returns to trigger.
    const effortBtn = screen.getByLabelText("Effort override");
    await user.click(effortBtn);
    expect(await screen.findByRole("dialog", { name: "Reasoning effort" })).toBeInTheDocument();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog", { name: "Reasoning effort" })).toBeNull();
    expect(onCancel).not.toHaveBeenCalled();
    expect(effortBtn).toHaveFocus();
  });

  it("resolves inherited model/effort from the assignee's configured model and resets overrides on assignee change", async () => {
    const user = userEvent.setup();
    const haikuAgent: Agent = {
      ...AGENTS[0]!,
      id: "agent-haiku",
      name: "Hai",
      adapter: "claude_code",
      adapter_config: { model: "haiku" },
    };
    const codexAgent: Agent = {
      ...AGENTS[0]!,
      id: "agent-codex",
      name: "Cod",
      adapter: "codex",
      adapter_config: { model: "gpt-6-luna" },
    };
    const onSubmit = vi.fn().mockResolvedValue(undefined);

    await renderInShell({
      entry: "/create",
      serverApiLevel: 50,
      handlers: {},
      routes: [{
        path: "create",
        element: (
          <TaskCreateForm
            companyId="comp-1"
            agents={[haikuAgent, codexAgent]}
            projects={PROJECTS}
            tasks={[]}
            defaultAssigneeId="agent-haiku"
            defaultTitle="Check effort"
            onSubmit={onSubmit}
          />
        ),
      }],
    });

    await user.click(screen.getByText("More options"));
    // Haiku does not support effort levels, so Effort override is hidden while following Hai's default model.
    expect(screen.getByLabelText("Model override")).toHaveTextContent("Default (Follow Hai)");
    expect(screen.queryByLabelText("Effort override")).toBeNull();

    // Picking Claude Sonnet enables Effort override.
    await user.click(screen.getByLabelText("Model override"));
    await user.click(await screen.findByRole("option", { name: /^Claude Sonnet/ }));
    await user.click(screen.getByLabelText("Effort override"));
    await user.click(await screen.findByRole("button", { name: "High" }));

    // Switching assignee to Codex resets the Claude-specific model & effort override.
    await user.selectOptions(screen.getByLabelText("Assignee"), "agent-codex");
    expect(screen.getByLabelText("Model override")).toHaveTextContent("Default (Follow Cod)");
    expect(screen.getByLabelText("Effort override")).toHaveTextContent("Follow Cod");

    await user.click(screen.getByRole("button", { name: "Create task" }));
    const payload = onSubmit.mock.lastCall?.[0];
    expect(payload).not.toHaveProperty("model_override");
    expect(payload).not.toHaveProperty("effort_override");
  });

  it("resolves OpenRouter inherited capabilities and displays agent configured effort on TaskCreateForm", async () => {
    const user = userEvent.setup();
    const sharedSlug = "anthropic/claude-sonnet-4-5";
    const piOpenRouter: Agent = {
      ...AGENTS[0]!,
      id: "agent-pi-or",
      name: "Piper",
      adapter: "pi",
      adapter_config: { provider: "openrouter", model: sharedSlug, thinking: "high" },
    };

    await renderInShell({
      entry: "/create",
      serverApiLevel: 50,
      handlers: {
        "harness.models": () => ({
          catalogs: [
            {
              harness: "pi",
              source: "discovered",
              models: [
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
              ],
            },
          ],
        }),
        "openrouter.models": () => ({
          source: "discovered",
          models: [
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
          ],
        }),
      },
      routes: [{
        path: "create",
        element: (
          <TaskCreateForm
            companyId="comp-1"
            agents={[piOpenRouter]}
            projects={PROJECTS}
            tasks={[]}
            defaultAssigneeId="agent-pi-or"
            defaultTitle="Check OpenRouter inherited effort"
            onSubmit={vi.fn().mockResolvedValue(undefined)}
          />
        ),
      }],
    });

    await user.click(screen.getByText("More options"));
    const effortBtn = await screen.findByLabelText("Effort override");
    await user.click(effortBtn);
    const dialog = await screen.findByRole("dialog", { name: "Reasoning effort" });
    expect(within(dialog).getByRole("button", { name: "Max" })).toBeInTheDocument();
    expect(within(dialog).getByTestId("effort-console-active-label")).toHaveTextContent("High");
  });

  it("preserves cross-provider OpenCode overrides (native assignee + OpenRouter override and reverse) on full-sheet effort-only edits", async () => {
    const user = userEvent.setup();
    const sharedSlug = "anthropic/claude-sonnet-4-5";
    const nativeOc: Agent = {
      ...AGENTS[0]!,
      id: "agent-oc-native",
      name: "Ocie",
      adapter: "opencode",
      adapter_config: { model: sharedSlug },
    };
    const orOc: Agent = {
      ...AGENTS[0]!,
      id: "agent-oc-or",
      name: "Ori",
      adapter: "opencode",
      adapter_config: { model: `openrouter/${sharedSlug}` },
    };
    const onSubmit = vi.fn().mockResolvedValue(undefined);

    await renderInShell({
      entry: "/create",
      serverApiLevel: 50,
      handlers: {
        "harness.models": () => ({
          catalogs: [
            {
              harness: "opencode",
              source: "discovered",
              models: [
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
              ],
            },
          ],
        }),
        "openrouter.models": () => ({
          source: "discovered",
          models: [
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
          ],
        }),
      },
      routes: [{
        path: "create",
        element: (
          <TaskCreateForm
            companyId="comp-1"
            agents={[nativeOc, orOc]}
            projects={PROJECTS}
            tasks={[]}
            defaultAssigneeId="agent-oc-native"
            defaultTitle="Cross-provider task"
            onSubmit={onSubmit}
          />
        ),
      }],
    });

    await user.click(screen.getByText("More options"));

    // Direction 1: native OpenCode assignee, enter OpenRouter override via Other model…, then
    // pick Max in the full-sheet Effort Console -> submits exact `openrouter/anthropic/claude-sonnet-4-5`.
    await user.click(screen.getByLabelText("Model override"));
    await user.click(await screen.findByRole("option", { name: "Other model…" }));
    const otherInput = await screen.findByLabelText("Other model");
    await user.type(otherInput, `openrouter/${sharedSlug}`);

    await user.click(screen.getByLabelText("Model override"));
    const console1 = await screen.findByRole("region", { name: "Reasoning effort" });
    await user.click(within(console1).getByRole("button", { name: "Max" }));
    expect(screen.getByLabelText("Model override")).toHaveTextContent("OpenRouter Sonnet (OpenRouter)");

    await user.click(screen.getByRole("button", { name: "Create task" }));
    expect(onSubmit).toHaveBeenLastCalledWith(
      expect.objectContaining({
        model_override: `openrouter/${sharedSlug}`,
        effort_override: "max",
      }),
    );

    // Direction 2: switch to OpenRouter OpenCode assignee, enter native override via Other model…,
    // then pick Low in full-sheet Effort Console -> submits exact native `anthropic/claude-sonnet-4-5`.
    await user.selectOptions(screen.getByLabelText("Assignee"), "agent-oc-or");
    await user.click(screen.getByLabelText("Model override"));
    await user.click(await screen.findByRole("option", { name: "Other model…" }));
    const otherInput2 = await screen.findByLabelText("Other model");
    await user.clear(otherInput2);
    await user.type(otherInput2, sharedSlug);

    await user.click(screen.getByLabelText("Model override"));
    const console2 = await screen.findByRole("region", { name: "Reasoning effort" });
    expect(within(console2).queryByRole("button", { name: "Max" })).toBeNull();
    await user.click(within(console2).getByRole("button", { name: "Low" }));
    expect(screen.getByLabelText("Model override")).toHaveTextContent("Native Sonnet (Native)");

    await user.click(screen.getByRole("button", { name: "Create task" }));
    expect(onSubmit).toHaveBeenLastCalledWith(
      expect.objectContaining({
        model_override: sharedSlug,
        effort_override: "low",
      }),
    );
  });

  it("preserves re-encoded OpenRouter slug AND high effort when reassigning explicit OpenRouter Pi -> provider-less Pi whose native same-slug only supports low", async () => {
    const user = userEvent.setup();
    const sharedSlug = "anthropic/claude-sonnet-4-5";
    const piExplicitOr: Agent = {
      ...AGENTS[0]!,
      id: "agent-pi-or",
      name: "Pio",
      adapter: "pi",
      adapter_config: { provider: "openrouter", model: "openai/gpt-5" },
    };
    const piProviderless: Agent = {
      ...AGENTS[0]!,
      id: "agent-pi-plain",
      name: "Pia",
      adapter: "pi",
      adapter_config: { model: sharedSlug },
    };
    const onSubmit = vi.fn().mockResolvedValue(undefined);

    await renderInShell({
      entry: "/create",
      serverApiLevel: 50,
      handlers: {
        "harness.models": () => ({
          catalogs: [
            {
              harness: "pi",
              source: "discovered",
              models: [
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
              ],
            },
          ],
        }),
        "openrouter.models": () => ({
          source: "discovered",
          models: [
            {
              id: sharedSlug,
              label: "OpenRouter Sonnet",
              effort_levels: ["low", "medium", "high"],
              default_effort: "medium",
              effort_model_ids: {},
              is_default: false,
              secondary: false,
              source: "discovered",
            },
          ],
        }),
      },
      routes: [{
        path: "create",
        element: (
          <TaskCreateForm
            companyId="comp-1"
            agents={[piExplicitOr, piProviderless]}
            projects={PROJECTS}
            tasks={[]}
            defaultAssigneeId="agent-pi-or"
            defaultTitle="Pi provider switch keeps high effort"
            onSubmit={onSubmit}
          />
        ),
      }],
    });

    await user.click(screen.getByText("More options"));

    // Select raw OpenRouter slug `anthropic/claude-sonnet-4-5` + `high` effort on explicit OpenRouter Pi.
    await user.click(screen.getByLabelText("Model override"));
    await user.click(await screen.findByRole("option", { name: /^OpenRouter Sonnet/ }));
    await user.click(screen.getByLabelText("Effort override"));
    const effortDlg = await screen.findByRole("dialog", { name: "Reasoning effort" });
    await user.click(within(effortDlg).getByRole("button", { name: "High" }));

    // Reassign to provider-less Pi (whose native same-slug only supports `low`, while OpenRouter supports `high`).
    await user.selectOptions(screen.getByLabelText("Assignee"), "agent-pi-plain");

    // Must re-encode to `openrouter/anthropic/claude-sonnet-4-5` AND preserve `high` effort!
    await user.click(screen.getByRole("button", { name: "Create task" }));
    expect(onSubmit).toHaveBeenLastCalledWith(
      expect.objectContaining({
        assignee_agent_id: "agent-pi-plain",
        model_override: `openrouter/${sharedSlug}`,
        effort_override: "high",
      }),
    );

    // Switching to the native model (which only supports `low`) still clears unsupported `high` effort.
    await user.click(screen.getByLabelText("Model override"));
    await user.click(await screen.findByRole("option", { name: /^Native Sonnet/ }));
    await user.click(screen.getByRole("button", { name: "Create task" }));
    expect(onSubmit).toHaveBeenLastCalledWith(
      expect.objectContaining({
        assignee_agent_id: "agent-pi-plain",
        model_override: sharedSlug,
      }),
    );
    expect(onSubmit.mock.lastCall?.[0]).not.toHaveProperty("effort_override");
  });

  it("preserves live Cursor destination catalog effort on Cursor-to-Cursor and cross-adapter switches in TaskCreateForm", async () => {
    const user = userEvent.setup();
    const cursorA: Agent = {
      ...AGENTS[0]!,
      id: "agent-cursor-a",
      name: "Cura",
      adapter: "cursor",
      adapter_config: { model: "gpt-5.3-codex" },
    };
    const cursorB: Agent = {
      ...AGENTS[0]!,
      id: "agent-cursor-b",
      name: "Curb",
      adapter: "cursor",
      adapter_config: { model: "gpt-5.3-codex" },
    };
    const claudeA: Agent = {
      ...AGENTS[0]!,
      id: "agent-claude-a",
      name: "Clau",
      adapter: "claude_code",
      adapter_config: { model: "sonnet" },
    };
    const onSubmit = vi.fn().mockResolvedValue(undefined);

    await renderInShell({
      entry: "/create",
      serverApiLevel: 50,
      handlers: {
        "harness.models": () => ({
          catalogs: [
            {
              harness: "cursor",
              source: "discovered",
              models: [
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
              ],
            },
            {
              harness: "claude_code",
              source: "discovered",
              models: [
                {
                  id: "sonnet",
                  label: "Claude Sonnet",
                  effort_levels: ["low", "medium", "high"],
                  default_effort: "medium",
                  effort_model_ids: {},
                  is_default: true,
                  secondary: false,
                  source: "discovered",
                },
              ],
            },
          ],
        }),
      },
      routes: [{
        path: "create",
        element: (
          <TaskCreateForm
            companyId="comp-1"
            agents={[cursorA, cursorB, claudeA]}
            projects={PROJECTS}
            tasks={[]}
            defaultAssigneeId="agent-cursor-a"
            defaultTitle="Cursor live catalog switch"
            onSubmit={onSubmit}
          />
        ),
      }],
    });

    await user.click(screen.getByText("More options"));
    // Pick live gpt-5.3-codex + High on Cursor A.
    await user.click(screen.getByLabelText("Model override"));
    await user.click(await screen.findByRole("option", { name: /^GPT-5\.3 Codex/ }));
    await user.click(screen.getByLabelText("Effort override"));
    const dlg = await screen.findByRole("dialog", { name: "Reasoning effort" });
    await user.click(within(dlg).getByRole("button", { name: "High" }));

    // Reassign to Cursor B -> preserves both gpt-5.3-codex and High!
    await user.selectOptions(screen.getByLabelText("Assignee"), "agent-cursor-b");
    await user.click(screen.getByRole("button", { name: "Create task" }));
    expect(onSubmit).toHaveBeenLastCalledWith(
      expect.objectContaining({
        assignee_agent_id: "agent-cursor-b",
        model_override: "gpt-5.3-codex",
        effort_override: "high",
      }),
    );

    // Cross-adapter switch to Claude A -> gpt-5.3-codex is incompatible with Claude so both reset.
    await user.selectOptions(screen.getByLabelText("Assignee"), "agent-claude-a");
    await user.click(screen.getByRole("button", { name: "Create task" }));
    expect(onSubmit.mock.lastCall?.[0]).not.toHaveProperty("model_override");
    expect(onSubmit.mock.lastCall?.[0]).not.toHaveProperty("effort_override");
  });

  it("preserves re-encoded OpenRouter wire ID AND High effort when the SAME Pi agent is refreshed via props without explicit provider", async () => {
    const user = userEvent.setup();
    const sharedSlug = "anthropic/claude-sonnet-4-5";
    const piWithExplicitOr: Agent = {
      ...AGENTS[0]!,
      id: "agent-pi-same",
      name: "Pio",
      adapter: "pi",
      adapter_config: { provider: "openrouter", model: "openai/gpt-5" },
    };
    const piRefreshedProviderless: Agent = {
      ...AGENTS[0]!,
      id: "agent-pi-same",
      name: "Pio",
      adapter: "pi",
      adapter_config: { model: sharedSlug },
    };
    const onSubmit = vi.fn().mockResolvedValue(undefined);
    let triggerRefresh!: () => void;

    function Host() {
      const [agent, setAgent] = useState<Agent>(piWithExplicitOr);
      triggerRefresh = () => setAgent(piRefreshedProviderless);
      return (
        <TaskCreateForm
          companyId="comp-1"
          agents={[agent]}
          projects={PROJECTS}
          tasks={[]}
          defaultAssigneeId="agent-pi-same"
          defaultTitle="External prop refresh keeps High"
          onSubmit={onSubmit}
        />
      );
    }

    await renderInShell({
      entry: "/create",
      serverApiLevel: 50,
      handlers: {
        "harness.models": () => ({
          catalogs: [
            {
              harness: "pi",
              source: "discovered",
              models: [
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
              ],
            },
          ],
        }),
        "openrouter.models": () => ({
          source: "discovered",
          models: [
            {
              id: sharedSlug,
              label: "OpenRouter Sonnet",
              effort_levels: ["low", "medium", "high"],
              default_effort: "medium",
              effort_model_ids: {},
              is_default: false,
              secondary: false,
              source: "discovered",
            },
          ],
        }),
      },
      routes: [{ path: "create", element: <Host /> }],
    });

    await user.click(screen.getByText("More options"));

    // Select raw OpenRouter slug `anthropic/claude-sonnet-4-5` + `high` on explicit OpenRouter Pi.
    await user.click(screen.getByLabelText("Model override"));
    await user.click(await screen.findByRole("option", { name: /^OpenRouter Sonnet/ }));
    await user.click(screen.getByLabelText("Effort override"));
    const effortDlg = await screen.findByRole("dialog", { name: "Reasoning effort" });
    await user.click(within(effortDlg).getByRole("button", { name: "High" }));

    // Externally refresh the SAME agent via props dropping `provider: "openrouter"`.
    await act(async () => {
      triggerRefresh();
    });

    // Submit -> must send re-encoded `openrouter/anthropic/claude-sonnet-4-5` AND preserved `high`!
    await user.click(screen.getByRole("button", { name: "Create task" }));
    expect(onSubmit).toHaveBeenLastCalledWith(
      expect.objectContaining({
        assignee_agent_id: "agent-pi-same",
        model_override: `openrouter/${sharedSlug}`,
        effort_override: "high",
      }),
    );
  });

  it("defers destructive reassignment reconciliation while delayed harness.models is pending in TaskCreateForm and preserves overrides after resolution", async () => {
    const user = userEvent.setup();
    const cursorA: Agent = {
      ...AGENTS[0]!,
      id: "agent-cursor-a",
      name: "Cura",
      adapter: "cursor",
      adapter_config: { model: "gpt-5.3-codex" },
    };
    const cursorB: Agent = {
      ...AGENTS[0]!,
      id: "agent-cursor-b",
      name: "Curb",
      adapter: "cursor",
      adapter_config: { model: "gpt-5.3-codex" },
    };
    const claudeA: Agent = {
      ...AGENTS[0]!,
      id: "agent-claude-a",
      name: "Clau",
      adapter: "claude_code",
      adapter_config: { model: "sonnet" },
    };
    const onSubmit = vi.fn().mockResolvedValue(undefined);

    const { sockets } = await renderInShell({
      entry: "/create",
      serverApiLevel: 50,
      handlers: {
        "harness.models": () => NEVER_ANSWERED,
      },
      routes: [{
        path: "create",
        element: (
          <TaskCreateForm
            companyId="comp-1"
            agents={[cursorA, cursorB, claudeA]}
            projects={PROJECTS}
            tasks={[]}
            defaultAssigneeId={cursorA.id}
            defaultTitle="Cold load create override"
            onSubmit={onSubmit}
          />
        ),
      }],
    });

    // Without overrides, Assignee is immediately enabled even while harness.models is pending.
    const assigneeSelect = screen.getByLabelText("Assignee");
    expect(assigneeSelect).toBeEnabled();

    // Enter a custom Cursor override (`gpt-5.3-codex`) while harness.models is still pending.
    await user.click(screen.getByText("More options"));
    await user.click(screen.getByLabelText("Model override"));
    await user.click(await screen.findByRole("option", { name: "Other model…" }));
    await user.type(await screen.findByLabelText("Other model"), "gpt-5.3-codex");

    // Once an override exists while harness.models is pending, Assignee is guarded.
    expect(assigneeSelect).toBeDisabled();
    fireEvent.change(assigneeSelect, { target: { value: claudeA.id } });
    expect(assigneeSelect).toHaveValue(cursorA.id);

    // Resolve delayed harness.models -> Assignee unlocks, live Cursor effort High is selectable,
    // Cursor-to-Cursor preserves both, and switching to Claude clears both.
    const harnessFrame = sockets[0]!.sent.find((f) => f.method === "harness.models");
    expect(harnessFrame).toBeDefined();
    await act(async () => {
      sockets[0]!.replyOk(harnessFrame!.id, {
        catalogs: [
          {
            harness: "cursor",
            source: "discovered",
            models: [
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
            ],
          },
          {
            harness: "claude_code",
            source: "discovered",
            models: [
              {
                id: "sonnet",
                label: "Claude Sonnet",
                effort_levels: ["low", "medium", "high"],
                default_effort: "medium",
                effort_model_ids: {},
                is_default: true,
                secondary: false,
                source: "discovered",
              },
            ],
          },
        ],
      });
    });

    await waitFor(() => expect(assigneeSelect).toBeEnabled());

    // Pick High effort now that live Cursor catalog arrived, then switch Cursor A -> Cursor B.
    await user.click(await screen.findByLabelText("Effort override"));
    const dlg = await screen.findByRole("dialog", { name: "Reasoning effort" });
    await user.click(within(dlg).getByRole("button", { name: "High" }));

    await user.selectOptions(assigneeSelect, cursorB.id);
    await user.click(screen.getByRole("button", { name: "Create task" }));
    expect(onSubmit).toHaveBeenLastCalledWith(
      expect.objectContaining({
        assignee_agent_id: cursorB.id,
        model_override: "gpt-5.3-codex",
        effort_override: "high",
      }),
    );

    // Switching to incompatible Claude clears both model_override and effort_override.
    await user.selectOptions(assigneeSelect, claudeA.id);
    await user.click(screen.getByRole("button", { name: "Create task" }));
    const claudePayload = onSubmit.mock.calls[onSubmit.mock.calls.length - 1]![0] as Record<string, unknown>;
    expect(claudePayload.assignee_agent_id).toBe(claudeA.id);
    expect(claudePayload).not.toHaveProperty("model_override");
    expect(claudePayload).not.toHaveProperty("effort_override");
  });

});

it("hides agent options and drops inherited settings for an owner todo", async () => {
  const user = userEvent.setup();
  const submit = vi.fn().mockResolvedValue(EXISTING_TASKS[0]);
  await renderInShell({
    entry: "/create", serverApiLevel: 63, handlers: {},
    routes: [{ path: "create", element: <TaskCreateForm companyId={COMPANY.id} agents={[ADA_WITH_DEFAULT]}
      projects={PROJECTS} tasks={[]} canAttachProjects defaultAssigneeId={ADA_WITH_DEFAULT.id}
      defaultTitle="Call" onSubmit={submit} /> }],
  });
  await user.click(screen.getByText("More options"));
  await user.click(screen.getByLabelText(/Personal todo/));
  expect(screen.queryByLabelText("Assignee")).toBeNull();
  expect(screen.queryByLabelText("Model override")).toBeNull();
  await user.click(screen.getByRole("button", { name: "Create task" }));
  const params = submit.mock.calls[0]![0];
  expect(params.kind).toBe("personal");
  expect(params).not.toHaveProperty("assignee_agent_id");
  expect(params).not.toHaveProperty("project_id");
});

it("stages media from both task fields and keeps ordinary paste native", async () => {
  const onSubmit = vi.fn().mockResolvedValue(EXISTING_TASKS[0]);
  await renderInShell({
    entry: "/create", serverApiLevel: 68,
    routes: [{ path: "create", element: <TaskCreateForm companyId={COMPANY.id}
      agents={[]} projects={[]} tasks={[]} defaultTitle="Review" onSubmit={onSubmit} /> }],
    handlers: {
      "attachments.upload_start": ({ file_name }) => ({ upload_id: file_name, chunk_size: 512 }),
      "attachments.upload_chunk": () => ({ received_bytes: 1 }),
    },
  });
  const title = await screen.findByLabelText("Title");
  const user = userEvent.setup();
  await user.click(title);
  await user.paste(" files");
  expect(title).toHaveValue("Review files");
  expect(fireEvent.paste(title, { clipboardData: { files: [new File(["a"], "meeting.wav")] } })).toBe(false);
  fireEvent.paste(screen.getByLabelText("Description"), { clipboardData: { files: [new File(["b"], "demo.mov")] } });
  expect(screen.getByLabelText("Attach media").getAttribute("accept")).toContain("audio/wav");
  await user.click(screen.getByRole("button", { name: "Create task" }));
  await waitFor(() => expect(onSubmit).toHaveBeenCalledWith(expect.objectContaining({
    title: "Review files", staged_upload_ids: ["meeting.wav", "demo.mov"],
  })));
});
