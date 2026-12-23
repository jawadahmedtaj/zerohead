import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter, Route, Routes } from "react-router";
import { afterEach, describe, expect, it } from "vitest";
import { ApiProvider } from "../api/provider";
import type { Agent, Project, Task, TaskComment } from "../api/types";
import { ZeroheadClient } from "../api/ws";
import { FakeWebSocket, SAMPLE_DEVICE, type SentFrame } from "../test/fakeSocket";
import { NEVER_ANSWERED, renderInShell } from "../test/harness";
import { TaskDetailPage } from "./TaskDetailPage";

const ADA: Agent = {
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
};

const PROJECT: Project = {
  id: "proj-1",
  name: "Core",
  path: "/tmp/core",
  environment: "local",
  created_at: 1,
  updated_at: 1,
};

const TASK_1: Task = {
  id: "task-1",
  number: 1,
  title: "Original title",
  description: "Original description",
  status: "todo",
  kind: "work",
  priority: "medium",
  project_id: "proj-1",
  assignee_agent_id: "agent-1",
  parent_task_id: null,
  created_by: "user",
  checkout_run_id: null,
  status_version: 0,
  blocked_by: [],
  created_at: 1000,
  updated_at: 1000,
};

describe("TaskDetailPage", () => {
  afterEach(() => {
    window.localStorage.clear();
  });

  function renderTaskDetail(
    taskId: string,
    onFrame: (frame: SentFrame, ws: FakeWebSocket) => void,
  ) {
    window.localStorage.setItem("zerohead.device_token", "tok-1");
    window.localStorage.setItem("zerohead.active_company_id", "comp-1");

    const sockets: FakeWebSocket[] = [];
    const client = new ZeroheadClient({
      createSocket: () => {
        const ws = new FakeWebSocket();
        ws.onSend = onFrame;
        sockets.push(ws);
        return ws;
      },
    });
    const queryClient = new QueryClient({
      defaultOptions: { queries: { retry: false, staleTime: 30_000 } },
    });

    render(
      <QueryClientProvider client={queryClient}>
        <ApiProvider client={client}>
          <MemoryRouter initialEntries={[`/tasks/${taskId}`]}>
            <Routes>
              <Route path="/tasks/:taskId" element={<TaskDetailPage />} />
              <Route path="/tasks" element={<div>Tasks list</div>} />
            </Routes>
          </MemoryRouter>
        </ApiProvider>
      </QueryClientProvider>,
    );

    return { sockets, client, queryClient };
  }

  it("keeps unsaved title/description when save fails and shows error (I3 regression)", async () => {
    const user = userEvent.setup();
    const { sockets } = renderTaskDetail("task-1", (frame, ws) => {
      switch (frame.method) {
        case "auth.login":
          ws.replyOk(frame.id, { device: SAMPLE_DEVICE });
          break;
        case "events.subscribe":
          ws.replyOk(frame.id, {});
          break;
        case "tasks.get":
          ws.replyOk(frame.id, { task: TASK_1 });
          break;
        case "tasks.list":
          ws.replyOk(frame.id, { tasks: [TASK_1] });
          break;
        case "agents.list":
          ws.replyOk(frame.id, { agents: [ADA] });
          break;
        case "projects.list":
          ws.replyOk(frame.id, { projects: [PROJECT] });
          break;
        case "tasks.comments":
          ws.replyOk(frame.id, { comments: [] });
          break;
        case "runs.list":
          ws.replyOk(frame.id, { runs: [] });
          break;
        case "tasks.update":
          ws.replyError(frame.id, "invalid", "title contains forbidden characters");
          break;
      }
    });

    await act(async () => {
      sockets[0]!.triggerOpen();
    });

    const titleInput = await screen.findByLabelText("Title");
    const descInput = screen.getByLabelText("Description");
    expect(titleInput).toHaveValue("Original title");

    await user.clear(titleInput);
    await user.type(titleInput, "Draft title that must stay");
    await user.clear(descInput);
    await user.type(descInput, "Draft body that must stay");

    await user.click(screen.getByRole("button", { name: "Save changes" }));

    await waitFor(() => {
      expect(screen.getByRole("alert")).toHaveTextContent(
        "title contains forbidden characters",
      );
    });

    // User text MUST NOT be overwritten by server copy on failure
    expect(titleInput).toHaveValue("Draft title that must stay");
    expect(descInput).toHaveValue("Draft body that must stay");
    // Save button remains visible so the user can fix and retry
    expect(screen.getByRole("button", { name: "Save changes" })).toBeInTheDocument();
  });

  it("clears assignee and project with null, posts comments through the hook, and handles Run-now feedback/errors (I7 & M2)", async () => {
    const user = userEvent.setup();
    const updates: Array<Record<string, unknown> | undefined> = [];
    const comments: TaskComment[] = [];
    let currentTask: Task = { ...TASK_1 };
    let failRunNow = true;

    const { sockets } = renderTaskDetail("task-1", (frame, ws) => {
      switch (frame.method) {
        case "auth.login":
          ws.replyOk(frame.id, { device: SAMPLE_DEVICE });
          break;
        case "events.subscribe":
          ws.replyOk(frame.id, {});
          break;
        case "tasks.get":
          ws.replyOk(frame.id, { task: currentTask });
          break;
        case "tasks.list":
          ws.replyOk(frame.id, { tasks: [currentTask] });
          break;
        case "agents.list":
          ws.replyOk(frame.id, { agents: [ADA] });
          break;
        case "projects.list":
          ws.replyOk(frame.id, { projects: [PROJECT] });
          break;
        case "tasks.comments":
          ws.replyOk(frame.id, { comments });
          break;
        case "runs.list":
          ws.replyOk(frame.id, { runs: [] });
          break;
        case "tasks.update": {
          updates.push(frame.params);
          currentTask = {
            ...currentTask,
            ...(frame.params?.assignee_agent_id !== undefined
              ? { assignee_agent_id: frame.params.assignee_agent_id as string | null }
              : {}),
            ...(frame.params?.project_id !== undefined
              ? { project_id: frame.params.project_id as string | null }
              : {}),
          };
          ws.replyOk(frame.id, { task: currentTask });
          break;
        }
        case "tasks.comment": {
          const comment: TaskComment = {
            id: "c-new",
            task_id: "task-1",
            author: "user",
            body: String(frame.params?.body ?? ""),
            created_at: Date.now(),
          };
          comments.push(comment);
          ws.replyOk(frame.id, { comment });
          break;
        }
        case "agents.run_now":
          if (failRunNow) {
            ws.replyError(frame.id, "budget_exceeded", "monthly cap reached");
          } else {
            ws.replyOk(frame.id, {});
          }
          break;
      }
    });

    await act(async () => {
      sockets[0]!.triggerOpen();
    });

    await screen.findByLabelText("Title");

    // Run-now surfaces error instead of swallowing rejection (M2)
    await user.click(screen.getByRole("button", { name: "Run Ada on this task" }));
    await waitFor(() => {
      expect(screen.getByRole("alert")).toHaveTextContent(/Budget limit reached/i);
    });

    // Run-now shows confirmation notice on success (M2)
    failRunNow = false;
    await user.click(screen.getByRole("button", { name: "Run Ada on this task" }));
    await waitFor(() => {
      expect(screen.getByRole("status")).toHaveTextContent("Wakeup queued for Ada.");
    });

    // Post a comment through the real useAddTaskComment hook (I7)
    const commentBox = screen.getByLabelText("Write to Ada about this task");
    await user.type(commentBox, "Please verify edge cases.");
    await user.click(screen.getByRole("button", { name: "Send to Ada" }));
    await waitFor(() => {
      // Nothing has run, so it joins what the owner asked, shown in the middle (and listed under Details).
      expect(screen.getByRole("region", { name: "Answer" })).toHaveTextContent("Please verify edge cases.");
    });

    // Clear assignee and project -> must send explicit null (I7)
    await user.selectOptions(screen.getByLabelText("Assignee"), "");
    await user.selectOptions(screen.getByLabelText("Project"), "");

    await waitFor(() => {
      expect(updates).toContainEqual(
        expect.objectContaining({ assignee_agent_id: null }),
      );
      expect(updates).toContainEqual(
        expect.objectContaining({ project_id: null }),
      );
    });
  });

  it("renders a clear error state for a 404 task (I7)", async () => {
    const { sockets } = renderTaskDetail("does-not-exist", (frame, ws) => {
      if (frame.method === "auth.login") {
        ws.replyOk(frame.id, { device: SAMPLE_DEVICE });
      } else if (frame.method === "events.subscribe") {
        ws.replyOk(frame.id, {});
      } else if (frame.method === "tasks.get") {
        ws.replyError(frame.id, "not_found", "task does-not-exist not found");
      } else if (frame.method === "tasks.list") {
        ws.replyOk(frame.id, { tasks: [] });
      } else if (frame.method === "agents.list") {
        ws.replyOk(frame.id, { agents: [] });
      } else if (frame.method === "projects.list") {
        ws.replyOk(frame.id, { projects: [] });
      } else if (frame.method === "tasks.comments") {
        ws.replyError(frame.id, "not_found", "task not found");
      } else if (frame.method === "runs.list") {
        ws.replyOk(frame.id, { runs: [] });
      }
    });

    await act(async () => {
      sockets[0]!.triggerOpen();
    });

    await waitFor(() => {
      expect(screen.getByText("Could not load task")).toBeInTheDocument();
      expect(screen.getByText("task does-not-exist not found")).toBeInTheDocument();
    });
  });

  it("shows a Handoff link when handoffs/task-<number>.md exists", async () => {
    const { sockets } = renderTaskDetail("task-1", (frame, ws) => {
      switch (frame.method) {
        case "auth.login":
          ws.replyOk(frame.id, { device: SAMPLE_DEVICE });
          break;
        case "events.subscribe":
          ws.replyOk(frame.id, {});
          break;
        case "tasks.get":
          ws.replyOk(frame.id, { task: TASK_1 });
          break;
        case "tasks.list":
          ws.replyOk(frame.id, { tasks: [TASK_1] });
          break;
        case "agents.list":
          ws.replyOk(frame.id, { agents: [ADA] });
          break;
        case "projects.list":
          ws.replyOk(frame.id, { projects: [PROJECT] });
          break;
        case "tasks.comments":
          ws.replyOk(frame.id, { comments: [] });
          break;
        case "runs.list":
          ws.replyOk(frame.id, { runs: [] });
          break;
        case "memory.list":
          ws.replyOk(frame.id, {
            pages: [{ path: "handoffs/task-1.md", title: "Handoff: Task #1" }],
          });
          break;
      }
    });

    await act(async () => {
      sockets[0]!.triggerOpen();
    });

    const handoffLink = await screen.findByRole("link", { name: "Handoff" });
    expect(handoffLink).toHaveAttribute(
      "href",
      "/memory/page/handoffs/task-1.md",
    );
  });

  it("hides Mark as done when the task is already done or cancelled", async () => {
    for (const closedStatus of ["done", "cancelled"] as const) {
      const closedTask: Task = { ...TASK_1, status: closedStatus };
      const { sockets } = renderTaskDetail("task-1", (frame, ws) => {
        switch (frame.method) {
          case "auth.login":
            ws.replyOk(frame.id, {
              device: SAMPLE_DEVICE,
              server: { version: "0.19.1", api_level: 48, min_app_level: 1 },
            });
            break;
          case "events.subscribe":
            ws.replyOk(frame.id, {});
            break;
          case "tasks.get":
            ws.replyOk(frame.id, { task: closedTask });
            break;
          case "tasks.list":
            ws.replyOk(frame.id, { tasks: [closedTask] });
            break;
          case "agents.list":
            ws.replyOk(frame.id, { agents: [ADA] });
            break;
          case "projects.list":
            ws.replyOk(frame.id, { projects: [PROJECT] });
            break;
          case "tasks.comments":
            ws.replyOk(frame.id, { comments: [] });
            break;
          case "runs.list":
            ws.replyOk(frame.id, { runs: [] });
            break;
        }
      });

      await act(async () => {
        sockets[0]!.triggerOpen();
      });

      await screen.findByRole("heading", { name: "Original title" });
      expect(screen.queryByRole("button", { name: "Mark as done" })).not.toBeInTheDocument();
      expect(
        screen.queryByRole("button", { name: "More mark as done options" }),
      ).not.toBeInTheDocument();
      document.body.innerHTML = "";
    }
  });

  it("shows a single Mark as done button when there are 0 open subtasks or server api_level < 48", async () => {
    const openChild: Task = {
      ...TASK_1,
      id: "task-2",
      number: 2,
      title: "Open child",
      parent_task_id: "task-1",
    };

    // Case 1: api_level 47 with an open child -> single button, no split chevron.
    const { sockets } = renderTaskDetail("task-1", (frame, ws) => {
      switch (frame.method) {
        case "auth.login":
          ws.replyOk(frame.id, {
            device: SAMPLE_DEVICE,
            server: { version: "0.19.1", api_level: 47, min_app_level: 1 },
          });
          break;
        case "events.subscribe":
          ws.replyOk(frame.id, {});
          break;
        case "tasks.get":
          ws.replyOk(frame.id, { task: TASK_1 });
          break;
        case "tasks.list":
          ws.replyOk(frame.id, { tasks: [TASK_1, openChild] });
          break;
        case "agents.list":
          ws.replyOk(frame.id, { agents: [ADA] });
          break;
        case "projects.list":
          ws.replyOk(frame.id, { projects: [PROJECT] });
          break;
        case "tasks.comments":
          ws.replyOk(frame.id, { comments: [] });
          break;
        case "runs.list":
          ws.replyOk(frame.id, { runs: [] });
          break;
      }
    });

    await act(async () => {
      sockets[0]!.triggerOpen();
    });

    expect(await screen.findByRole("button", { name: "Mark as done" })).toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: "More mark as done options" }),
    ).not.toBeInTheDocument();
  });

  it("renders split Mark as done with recursive open subtask count, handles primary vs cascade RPC, pending state, and inline errors", async () => {
    const user = userEvent.setup();
    const childOpen: Task = {
      ...TASK_1,
      id: "task-2",
      number: 2,
      title: "Child open",
      parent_task_id: "task-1",
      status: "in_progress",
    };
    const grandchildOpen: Task = {
      ...TASK_1,
      id: "task-3",
      number: 3,
      title: "Grandchild open",
      parent_task_id: "task-2",
      status: "todo",
    };
    const childDone: Task = {
      ...TASK_1,
      id: "task-4",
      number: 4,
      title: "Child done",
      parent_task_id: "task-1",
      status: "done",
    };
    const openUnderDone: Task = {
      ...TASK_1,
      id: "task-5",
      number: 5,
      title: "Open under done",
      parent_task_id: "task-4",
      status: "blocked",
    };
    const childCancelled: Task = {
      ...TASK_1,
      id: "task-6",
      number: 6,
      title: "Child cancelled",
      parent_task_id: "task-1",
      status: "cancelled",
    };

    const allTasks = [TASK_1, childOpen, grandchildOpen, childDone, openUnderDone, childCancelled];
    const updates: Array<Record<string, unknown> | undefined> = [];
    let pendingReply: (() => void) | null = null;
    let mode: "error" | "hold" | "ok" = "error";

    const { sockets } = renderTaskDetail("task-1", (frame, ws) => {
      switch (frame.method) {
        case "auth.login":
          ws.replyOk(frame.id, {
            device: SAMPLE_DEVICE,
            server: { version: "0.19.1", api_level: 48, min_app_level: 1 },
          });
          break;
        case "events.subscribe":
          ws.replyOk(frame.id, {});
          break;
        case "tasks.get":
          ws.replyOk(frame.id, { task: TASK_1 });
          break;
        case "tasks.list":
          ws.replyOk(frame.id, { tasks: allTasks });
          break;
        case "agents.list":
          ws.replyOk(frame.id, { agents: [ADA] });
          break;
        case "projects.list":
          ws.replyOk(frame.id, { projects: [PROJECT] });
          break;
        case "tasks.comments":
          ws.replyOk(frame.id, { comments: [] });
          break;
        case "runs.list":
          ws.replyOk(frame.id, { runs: [] });
          break;
        case "tasks.update": {
          updates.push(frame.params);
          if (mode === "error") {
            ws.replyError(
              frame.id,
              "conflict",
              "task #1 cannot be marked done with its subtasks while blocked by open task: #9 External blocker",
            );
          } else if (mode === "hold") {
            pendingReply = () => ws.replyOk(frame.id, { task: { ...TASK_1, status: "done" } });
          } else {
            ws.replyOk(frame.id, { task: { ...TASK_1, status: "done" } });
          }
          break;
        }
      }
    });

    await act(async () => {
      sockets[0]!.triggerOpen();
    });

    const trigger = await screen.findByRole("button", { name: "More mark as done options" });

    // Open menu -> counts childOpen, grandchildOpen, openUnderDone = 3 recursive open subtasks.
    await user.click(trigger);
    const cascadeItem = screen.getByRole("menuitem", {
      name: "Mark this and 3 subtasks as done",
    });
    await user.click(cascadeItem);

    await waitFor(() => {
      expect(screen.getByRole("alert")).toHaveTextContent("#9 External blocker");
    });
    expect(updates[0]).toEqual({
      company_id: "comp-1",
      task_id: "task-1",
      status: "done",
      include_subtasks: true,
    });

    // Primary button marks only the current task done (without include_subtasks) and disables while in flight.
    mode = "hold";
    await user.click(screen.getByRole("button", { name: "Mark as done" }));
    await waitFor(() => {
      expect(screen.getByRole("button", { name: "Mark as done" })).toBeDisabled();
      expect(screen.getByRole("button", { name: "More mark as done options" })).toBeDisabled();
    });
    expect(updates[1]).toEqual({
      company_id: "comp-1",
      task_id: "task-1",
      status: "done",
    });
    expect(updates[1]).not.toHaveProperty("include_subtasks");

    await act(async () => {
      pendingReply?.();
    });
    await waitFor(() => {
      expect(screen.queryByRole("button", { name: "Mark as done" })).not.toBeInTheDocument();
    });
  });

  it("defers Cursor-to-Cursor reassignment until delayed harness.models settles, preserving gpt-5.3-codex High, and resets incompatible overrides once known", async () => {
    const user = userEvent.setup();
    const cursorA: Agent = {
      ...ADA,
      id: "agent-cursor-a",
      name: "Cura",
      adapter: "cursor",
      adapter_config: { model: "gpt-5.3-codex" },
    };
    const cursorB: Agent = {
      ...ADA,
      id: "agent-cursor-b",
      name: "Curb",
      adapter: "cursor",
      adapter_config: { model: "gpt-5.3-codex" },
    };
    const claudeHaiku: Agent = {
      ...ADA,
      id: "agent-claude-haiku",
      name: "Clau",
      adapter: "claude_code",
      adapter_config: { model: "haiku" },
    };
    let currentTask: Task = {
      ...TASK_1,
      id: "task-cursor-cold",
      assignee_agent_id: cursorA.id,
      model_override: "gpt-5.3-codex",
      effort_override: "high",
    };
    const updates: Array<Record<string, unknown> | undefined> = [];
    let replyHarnessModels: (() => void) | null = null;

    const { sockets } = renderTaskDetail("task-cursor-cold", (frame, ws) => {
      switch (frame.method) {
        case "auth.login":
          ws.replyOk(frame.id, {
            device: SAMPLE_DEVICE,
            server: { version: "0.25.0", api_level: 50, min_app_level: 1 },
          });
          break;
        case "events.subscribe":
          ws.replyOk(frame.id, {});
          break;
        case "tasks.get":
          ws.replyOk(frame.id, { task: currentTask });
          break;
        case "tasks.list":
          ws.replyOk(frame.id, { tasks: [currentTask] });
          break;
        case "agents.list":
          ws.replyOk(frame.id, { agents: [cursorA, cursorB, claudeHaiku] });
          break;
        case "projects.list":
          ws.replyOk(frame.id, { projects: [PROJECT] });
          break;
        case "tasks.comments":
          ws.replyOk(frame.id, { comments: [] });
          break;
        case "runs.list":
          ws.replyOk(frame.id, { runs: [] });
          break;
        case "harness.models":
          replyHarnessModels = () => {
            ws.replyOk(frame.id, {
              catalogs: [
                {
                  harness: "claude_code",
                  source: "discovered",
                  models: [
                    {
                      id: "haiku",
                      label: "Claude Haiku",
                      effort_levels: [],
                      default_effort: null,
                      effort_model_ids: {},
                      is_default: true,
                      secondary: false,
                      source: "discovered",
                    },
                  ],
                },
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
              ],
            });
          };
          break;
        case "tasks.update": {
          updates.push(frame.params);
          currentTask = {
            ...currentTask,
            ...(frame.params?.assignee_agent_id !== undefined
              ? { assignee_agent_id: frame.params.assignee_agent_id as string | null }
              : {}),
            ...(frame.params?.model_override !== undefined
              ? { model_override: (frame.params.model_override as string | null) ?? undefined }
              : {}),
            ...(frame.params?.effort_override !== undefined
              ? { effort_override: (frame.params.effort_override as string | null) ?? undefined }
              : {}),
          };
          ws.replyOk(frame.id, { task: currentTask });
          break;
        }
      }
    });

    await act(async () => {
      sockets[0]!.triggerOpen();
    });

    const assigneeSelect = await screen.findByLabelText("Assignee");
    // Cold load: harness.models is still pending -> Assignee select is disabled and handler guarded.
    expect(assigneeSelect).toBeDisabled();
    expect(screen.getByText("Loading model catalogs…")).toBeInTheDocument();
    fireEvent.change(assigneeSelect, { target: { value: cursorB.id } });
    expect(updates).toHaveLength(0);

    // Resolve delayed harness.models -> Assignee unlocks and Cursor-to-Cursor preserves High!
    expect(replyHarnessModels).not.toBeNull();
    await act(async () => {
      replyHarnessModels!();
    });
    await waitFor(() => expect(assigneeSelect).toBeEnabled());

    await user.selectOptions(assigneeSelect, cursorB.id);
    await waitFor(() => expect(updates).toHaveLength(1));
    expect(updates[0]).toEqual({
      company_id: "comp-1",
      task_id: "task-cursor-cold",
      assignee_agent_id: cursorB.id,
    });
    expect(updates[0]).not.toHaveProperty("effort_override");
    expect(updates[0]).not.toHaveProperty("model_override");

    // Reassigning to an incompatible adapter/model (Claude Haiku, no effort support) once catalogs
    // are loaded resets both model_override and effort_override to null.
    await user.selectOptions(assigneeSelect, claudeHaiku.id);
    await waitFor(() => expect(updates).toHaveLength(2));
    expect(updates[1]).toEqual({
      company_id: "comp-1",
      task_id: "task-cursor-cold",
      assignee_agent_id: claudeHaiku.id,
      model_override: null,
      effort_override: null,
    });
  });

  it("handles delayed openrouter.models, error settlement, missing adapter catalog without borrowing first adapter, and never blocks disabled queries", async () => {
    const user = userEvent.setup();
    const sharedSlug = "anthropic/claude-sonnet-4-5";
    const piExplicitOr: Agent = {
      ...ADA,
      id: "agent-pi-or",
      name: "Pio",
      adapter: "pi",
      adapter_config: { provider: "openrouter", model: "openai/gpt-5" },
    };
    const piProviderless: Agent = {
      ...ADA,
      id: "agent-pi-plain",
      name: "Pia",
      adapter: "pi",
      adapter_config: { model: "claude-sonnet-4-5" },
    };
    let piTask: Task = {
      ...TASK_1,
      id: "task-pi-cold",
      assignee_agent_id: piExplicitOr.id,
      model_override: sharedSlug,
      effort_override: "high",
    };
    const piUpdates: Array<Record<string, unknown> | undefined> = [];
    let replyOrModels: (() => void) | null = null;

    // 1. OpenRouter delayed after harness.models resolves: must wait for openrouter.models too.
    const { sockets: sockets1 } = renderTaskDetail("task-pi-cold", (frame, ws) => {
      switch (frame.method) {
        case "auth.login":
          ws.replyOk(frame.id, {
            device: SAMPLE_DEVICE,
            server: { version: "0.25.0", api_level: 50, min_app_level: 1 },
          });
          break;
        case "events.subscribe":
          ws.replyOk(frame.id, {});
          break;
        case "tasks.get":
          ws.replyOk(frame.id, { task: piTask });
          break;
        case "tasks.list":
          ws.replyOk(frame.id, { tasks: [piTask] });
          break;
        case "agents.list":
          ws.replyOk(frame.id, { agents: [piExplicitOr, piProviderless] });
          break;
        case "projects.list":
          ws.replyOk(frame.id, { projects: [PROJECT] });
          break;
        case "tasks.comments":
          ws.replyOk(frame.id, { comments: [] });
          break;
        case "runs.list":
          ws.replyOk(frame.id, { runs: [] });
          break;
        case "harness.models":
          ws.replyOk(frame.id, {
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
          });
          break;
        case "openrouter.models":
          replyOrModels = () => {
            ws.replyOk(frame.id, {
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
            });
          };
          break;
        case "tasks.update":
          piUpdates.push(frame.params);
          piTask = {
            ...piTask,
            ...(frame.params?.assignee_agent_id !== undefined
              ? { assignee_agent_id: frame.params.assignee_agent_id as string | null }
              : {}),
            ...(frame.params?.model_override !== undefined
              ? { model_override: (frame.params.model_override as string | null) ?? undefined }
              : {}),
            ...(frame.params?.effort_override !== undefined
              ? { effort_override: (frame.params.effort_override as string | null) ?? undefined }
              : {}),
          };
          ws.replyOk(frame.id, { task: piTask });
          break;
      }
    });

    await act(async () => {
      sockets1[0]!.triggerOpen();
    });

    const piAssigneeSelect = await screen.findByLabelText("Assignee");
    await waitFor(() => expect(replyOrModels).not.toBeNull());
    expect(piAssigneeSelect).toBeDisabled();
    fireEvent.change(piAssigneeSelect, { target: { value: piProviderless.id } });
    expect(piUpdates).toHaveLength(0);

    await act(async () => {
      replyOrModels!();
    });
    await waitFor(() => expect(piAssigneeSelect).toBeEnabled());

    await user.selectOptions(piAssigneeSelect, piProviderless.id);
    await waitFor(() => expect(piUpdates).toHaveLength(1));
    expect(piUpdates[0]).toEqual({
      company_id: "comp-1",
      task_id: "task-pi-cold",
      assignee_agent_id: piProviderless.id,
      model_override: `openrouter/${sharedSlug}`,
    });
    expect(piUpdates[0]).not.toHaveProperty("effort_override");

    // 2. Missing destination catalog (only claude_code returned) must NOT borrow claude_code's
    //    catalog for a Cursor assignee, and an RPC error must unlock Assignee cleanly.
    cleanup();
    const cursorA: Agent = {
      ...ADA,
      id: "agent-cursor-a",
      name: "Cura",
      adapter: "cursor",
      adapter_config: { model: "composer-2" },
    };
    const cursorTask: Task = {
      ...TASK_1,
      id: "task-missing-cat",
      assignee_agent_id: cursorA.id,
      model_override: "composer-2",
    };
    await renderInShell({
      entry: "/tasks/task-missing-cat",
      serverApiLevel: 50,
      routes: [{ path: "tasks/:taskId", element: <TaskDetailPage /> }],
      handlers: {
        "tasks.get": () => ({ task: cursorTask }),
        "tasks.list": () => ({ tasks: [cursorTask] }),
        "agents.list": () => ({ agents: [cursorA, ADA] }),
        "harness.models": () => ({
          catalogs: [
            {
              harness: "claude_code",
              source: "discovered",
              models: [
                {
                  id: "claude-only-unique",
                  label: "Claude Only Unique",
                  effort_levels: ["low", "high"],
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
      },
    });
    const modelTrigger = await screen.findByLabelText("Model override");
    await user.click(modelTrigger);
    expect(screen.queryByRole("option", { name: /Claude Only Unique/ })).toBeNull();

    // 3. Error settlement unlocks Assignee; disabled query (serverApiLevel < 49) never blocks.
    cleanup();
    let failHarnessReply: (() => void) | null = null;
    const { sockets: errSockets } = await renderInShell({
      entry: "/tasks/task-err-cat",
      serverApiLevel: 50,
      routes: [{ path: "tasks/:taskId", element: <TaskDetailPage /> }],
      handlers: {
        "tasks.get": () => ({ task: { ...cursorTask, id: "task-err-cat" } }),
        "tasks.list": () => ({ tasks: [{ ...cursorTask, id: "task-err-cat" }] }),
        "agents.list": () => ({ agents: [cursorA, ADA] }),
        "harness.models": () => NEVER_ANSWERED,
      },
    });
    const errSelect = await screen.findByLabelText("Assignee");
    expect(errSelect).toBeDisabled();
    const errFrame = errSockets[0]!.sent.find((f) => f.method === "harness.models");
    expect(errFrame).toBeDefined();
    failHarnessReply = () => errSockets[0]!.replyError(errFrame!.id, "internal", "catalog probe failed");
    await act(async () => {
      failHarnessReply!();
    });
    await waitFor(() => expect(errSelect).toBeEnabled());

    // Disabled query (API level 48 -> canOverrideModel is false) never blocks reassignment.
    cleanup();
    await renderInShell({
      entry: "/tasks/task-disabled-cat",
      serverApiLevel: 48,
      routes: [{ path: "tasks/:taskId", element: <TaskDetailPage /> }],
      handlers: {
        "tasks.get": () => ({ task: { ...cursorTask, id: "task-disabled-cat" } }),
        "tasks.list": () => ({ tasks: [{ ...cursorTask, id: "task-disabled-cat" }] }),
        "agents.list": () => ({ agents: [cursorA, ADA] }),
        "harness.models": () => NEVER_ANSWERED,
      },
    });
    expect(await screen.findByLabelText("Assignee")).toBeEnabled();
  });
});

it("promotes only after explicit confirmation and sends the assignment together", async () => {
  const user = userEvent.setup();
  const task = { ...TASK_1, kind: "personal" as const, assignee_agent_id: null };
  const changes: unknown[] = [];
  await renderInShell({
    entry: "/tasks/task-1", serverApiLevel: 63,
    routes: [{ path: "tasks/:taskId", element: <TaskDetailPage /> }],
    handlers: {
      "tasks.get": () => ({ task }), "tasks.list": () => ({ tasks: [task] }),
      "agents.list": () => ({ agents: [ADA] }),
      "tasks.update": (params) => { changes.push(params); return { task: TASK_1 }; },
    },
  });
  await user.click(await screen.findByRole("button", { name: "Delegate to agent…" }));
  expect(screen.queryByText("No run has worked on this task yet.")).toBeNull();
  await user.selectOptions(screen.getByLabelText("Delegate to"), ADA.id);
  expect(changes).toEqual([]);
  await user.click(screen.getByRole("button", { name: "Confirm delegation" }));
  expect(changes).toEqual([expect.objectContaining({ kind: "work", assignee_agent_id: ADA.id })]);
});

it("pastes directly on the task but stages comment media exactly once", async () => {
  const task = { ...TASK_1, assignee_agent_id: null };
  const { calls } = await renderInShell({
    entry: "/tasks/task-1", serverApiLevel: 68,
    routes: [{ path: "tasks/:taskId", element: <TaskDetailPage /> }],
    handlers: {
      "tasks.get": () => ({ task }),
      "tasks.comments": () => ({ comments: [] }),
      "tasks.comment": ({ body }) => ({ comment: { id: "c", task_id: task.id, author: "user", body, created_at: 3 } }),
      "attachments.upload_start": ({ file_name }) => ({ upload_id: file_name, chunk_size: 512 }),
      "attachments.upload_chunk": () => ({ received_bytes: 1 }),
      "attachments.upload_finish": () => ({
        attachment: { id: "f", kind: "image", title: "reference", task_id: task.id, created_at: 2 },
      }),
    },
  });
  const input = await screen.findByLabelText("Write a comment on this task");
  const starts = () => calls.filter((call) => call.method === "attachments.upload_start");
  fireEvent.paste(input, { clipboardData: { files: [new File(["x"], "comment.wav")] } });
  expect(starts()).toHaveLength(0);
  fireEvent.paste(screen.getByRole("region", { name: "Task attachments" }), {
    clipboardData: { files: [new File(["y"], "reference.png")] },
  });
  await waitFor(() => expect(calls.some((call) => call.method === "attachments.upload_finish")).toBe(true));
  fireEvent.change(input, { target: { value: "Listen" } });
  fireEvent.click(screen.getByRole("button", { name: "Send the comment" }));
  await waitFor(() => expect(calls.find((call) => call.method === "tasks.comment")?.params)
    .toMatchObject({ body: "Listen", staged_upload_ids: ["comment.wav"] }));
  expect(starts().map(({ params }) => [params.file_name, params.task_id]))
    .toEqual([["reference.png", task.id], ["comment.wav", undefined]]);
});
