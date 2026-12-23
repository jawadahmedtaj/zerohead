import { fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { BrowserSessionSummary, InboxItem, Task } from "../../api/types";
import { ADA, COMPANY, renderInShell, type RpcHandlers } from "../../test/harness";
import { InboxPage } from "../../pages/InboxPage";
import { TaskDetailPage } from "../../pages/TaskDetailPage";
import { decodeBase64ToBlob } from "./BrowserViewerDrawer";

const TASK: Task = {
  id: "task-1",
  number: 12,
  title: "Verify checkout flow",
  description: "Open staging and inspect checkout.",
  status: "in_progress",
  priority: "medium",
  kind: "work",
  assignee_agent_id: ADA.id,
  parent_task_id: null,
  project_id: null,
  blocked_by: [],
  created_by: "user",
  checkout_run_id: null,
  status_version: 1,
  created_at: 1,
  updated_at: 1,
};

const ACTIVE_SESSION: BrowserSessionSummary = {
  company_id: COMPANY.id,
  active: true,
  tabs: [
    {
      tab_id: "tab-1",
      url: "https://staging.example.com/checkout",
      title: "Checkout",
      active: true,
    },
    {
      tab_id: "tab-2",
      url: "https://staging.example.com/docs",
      title: "Docs",
      active: false,
    },
  ],
  active_tab_id: "tab-1",
  url: "https://staging.example.com/checkout",
  title: "Checkout",
  watcher_count: 1,
  takeover_state: "none",
  last_activity_at: 100,
};

function mountTask(handlers: RpcHandlers = {}, level = 62, entry = `/tasks/${TASK.id}`) {
  return renderInShell({
    entry,
    routes: [{ path: "/tasks/:taskId", element: <TaskDetailPage /> }],
    handlers: {
      "companies.list": () => ({ companies: [COMPANY] }),
      "agents.list": () => ({ agents: [ADA] }),
      "tasks.list": () => ({ tasks: [TASK] }),
      "tasks.get": () => ({ task: TASK }),
      "tasks.comments": () => ({ comments: [] }),
      "browser.sessions": () => ({ sessions: [ACTIVE_SESSION] }),
      "browser.watch": () => ({
        session: ACTIVE_SESSION,
        profile: "local",
        target_fps: 12,
        quality: 75,
      }),
      "browser.unwatch": () => ({ session: ACTIVE_SESSION }),
      ...handlers,
    },
    serverApiLevel: level,
  });
}

afterEach(() => {
  window.localStorage.clear();
  vi.restoreAllMocks();
});

describe("BrowserViewerDrawer", () => {
  it("decodes base64 frame bytes to a Blob without using data: URIs", () => {
    const blob = decodeBase64ToBlob("AQID", "image/jpeg");
    expect(blob).toBeInstanceOf(Blob);
    expect(blob.size).toBe(3);
    expect(blob.type).toBe("image/jpeg");
  });

  it("hides below API level 62 and when no session is active", async () => {
    const low = await mountTask({}, 61);
    await screen.findByRole("heading", { name: TASK.title });
    expect(screen.queryByTestId("browser-viewer-drawer")).toBeNull();
    expect(low.calls.some((c) => c.method.startsWith("browser."))).toBe(false);
  });

  it("starts collapsed for an active session, watches on expand, renders frames to canvas, and unwatches on collapse", async () => {
    const drawImage = vi.fn();
    vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue({
      drawImage,
    } as unknown as CanvasRenderingContext2D);
    const closeBitmap = vi.fn();
    const createImageBitmapSpy = vi.fn().mockResolvedValue({ close: closeBitmap });
    vi.stubGlobal("createImageBitmap", createImageBitmapSpy);

    const { calls, emitInstall } = await mountTask();
    const drawer = await screen.findByTestId("browser-viewer-drawer");
    expect(drawer).toHaveAttribute("data-takeover", "none");
    expect(screen.getByText("https://staging.example.com/checkout")).toBeInTheDocument();
    expect(calls.some((c) => c.method === "browser.watch")).toBe(false);

    // Expand viewer -> subscribes to browser.watch
    fireEvent.click(screen.getByRole("button", { name: /Managed browser active/ }));
    await waitFor(() => {
      expect(calls.some((c) => c.method === "browser.watch")).toBe(true);
    });
    await screen.findByText(/Local stream · up to 12 fps/);

    // Tabs preserve native button semantics inside semantic list items.
    const tabList = screen.getByRole("list", { name: "Open browser tabs" });
    expect(tabList.tagName).toBe("UL");
    expect(tabList.querySelectorAll("li > button.browser-tab")).toHaveLength(2);
    expect(tabList.querySelector("button[role='listitem']")).toBeNull();

    // Receive live frame -> decoded via Blob + createImageBitmap and drawn to canvas
    await emitInstall("browser.frame", {
      company_id: COMPANY.id,
      tab_id: "tab-1",
      mime_type: "image/jpeg",
      data_base64: "AQID",
      width: 1280,
      height: 720,
      seq: 7,
      timestamp_ms: 1234,
    });
    await waitFor(() => expect(drawImage).toHaveBeenCalledTimes(1));
    expect(createImageBitmapSpy).toHaveBeenCalledTimes(1);
    expect(createImageBitmapSpy.mock.calls[0]?.[0]).toBeInstanceOf(Blob);
    expect(closeBitmap).toHaveBeenCalledTimes(1);
    expect(screen.getByText(/1280×720 · frame #7/)).toBeInTheDocument();

    // Collapse viewer -> calls browser.unwatch
    fireEvent.click(screen.getByRole("button", { name: /Managed browser active/ }));
    await waitFor(() => {
      expect(calls.some((c) => c.method === "browser.unwatch")).toBe(true);
    });
  });

  it("resets frame sequence counter on rewatch so fresh seq=1 frames render after collapse and reopen", async () => {
    const drawImage = vi.fn();
    vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue({
      drawImage,
    } as unknown as CanvasRenderingContext2D);
    vi.stubGlobal(
      "createImageBitmap",
      vi.fn().mockResolvedValue({ close: vi.fn() }),
    );

    const { emitInstall } = await mountTask();
    await screen.findByTestId("browser-viewer-drawer");

    // Expand viewer and receive seq=5
    fireEvent.click(screen.getByRole("button", { name: /Managed browser active/ }));
    await screen.findByText(/Local stream · up to 12 fps/);
    await emitInstall("browser.frame", {
      company_id: COMPANY.id,
      tab_id: "tab-1",
      mime_type: "image/jpeg",
      data_base64: "AQID",
      width: 1280,
      height: 720,
      seq: 5,
      timestamp_ms: 1000,
    });
    await waitFor(() => expect(drawImage).toHaveBeenCalledTimes(1));
    expect(screen.getByText(/frame #5/)).toBeInTheDocument();

    // Collapse and re-expand viewer (server restarts watcher seq at 1)
    fireEvent.click(screen.getByRole("button", { name: /Managed browser active/ }));
    fireEvent.click(screen.getByRole("button", { name: /Managed browser active/ }));
    await screen.findByText(/Local stream · up to 12 fps/);

    await emitInstall("browser.frame", {
      company_id: COMPANY.id,
      tab_id: "tab-1",
      mime_type: "image/jpeg",
      data_base64: "BAUG",
      width: 1280,
      height: 720,
      seq: 1,
      timestamp_ms: 2000,
    });
    await waitFor(() => expect(drawImage).toHaveBeenCalledTimes(2));
    expect(screen.getByText(/frame #1/)).toBeInTheDocument();
  });

  it("shows amber attention banner on takeover requested, supports active takeover navigation/input/handback, and stops browser", async () => {
    let session: BrowserSessionSummary = {
      ...ACTIVE_SESSION,
      takeover_state: "requested",
      takeover_reason: "Complete 2FA login",
      takeover_agent_id: ADA.id,
      takeover_task_id: TASK.id,
      takeover_inbox_item_id: "inbox-99",
    };

    const { calls } = await mountTask({
      "browser.sessions": () => ({ sessions: [session] }),
      "browser.watch": () => ({
        session,
        profile: "remote",
        target_fps: 2,
        quality: 55,
      }),
      "browser.takeover": () => {
        session = { ...session, takeover_state: "active" };
        return { session };
      },
      "browser.input": (params) => {
        const ev = params.event as { type: string; url?: string };
        return { ok: true, url: ev.type === "navigate" ? ev.url : session.url };
      },
      "browser.handback": () => {
        session = {
          ...session,
          takeover_state: "none",
          takeover_reason: undefined,
          takeover_agent_id: undefined,
          takeover_task_id: undefined,
          takeover_inbox_item_id: undefined,
        };
        return { session };
      },
      "browser.stop": () => ({ stopped_company_ids: [COMPANY.id] }),
    });

    // Auto-expands with amber takeover banner.
    const banner = await screen.findByTestId("browser-takeover-banner");
    expect(banner).toHaveTextContent("Ada requested human takeover: Complete 2FA login");
    expect(screen.getByTestId("browser-viewer-drawer")).toHaveAttribute(
      "data-takeover",
      "requested",
    );

    // Take over -> unlocks navigation, canvas input, and handback controls.
    fireEvent.click(screen.getByRole("button", { name: /Take over/ }));
    await screen.findByTestId("browser-takeover-controls");
    expect(calls.some((c) => c.method === "browser.takeover")).toBe(true);

    // Navigate via URL bar
    const urlInput = screen.getByLabelText("Browser URL");
    fireEvent.change(urlInput, { target: { value: "staging.example.com/verify" } });
    fireEvent.click(screen.getByRole("button", { name: "Go" }));
    await waitFor(() => {
      expect(
        calls.some(
          (c) =>
            c.method === "browser.input" &&
            (c.params.event as { type: string; url?: string }).type === "navigate" &&
            (c.params.event as { type: string; url?: string }).url ===
              "https://staging.example.com/verify",
        ),
      ).toBe(true);
    });

    // Back / Reload / Type text
    fireEvent.click(screen.getByRole("button", { name: "Back" }));
    fireEvent.click(screen.getByRole("button", { name: "Reload" }));
    const typeInput = screen.getByLabelText("Type text into the browser");
    fireEvent.change(typeInput, { target: { value: "482910" } });
    fireEvent.click(screen.getByRole("button", { name: "Type" }));
    await waitFor(() => {
      expect(
        calls.some(
          (c) =>
            c.method === "browser.input" &&
            (c.params.event as { type: string; text?: string }).type === "char" &&
            (c.params.event as { type: string; text?: string }).text === "482910",
        ),
      ).toBe(true);
    });

    // Hand back with note
    const noteInput = screen.getByLabelText("Optional note for the agent on handback");
    fireEvent.change(noteInput, { target: { value: "Signed in, proceed with checkout." } });
    fireEvent.click(screen.getByRole("button", { name: "Hand back control" }));
    await waitFor(() => {
      expect(calls.find((c) => c.method === "browser.handback")?.params).toEqual({
        company_id: COMPANY.id,
        note: "Signed in, proceed with checkout.",
      });
    });

    // Stop browser with inline confirmation
    fireEvent.click(screen.getByRole("button", { name: /Stop browser/ }));
    expect(calls.some((c) => c.method === "browser.stop")).toBe(false);
    fireEvent.click(screen.getByRole("button", { name: "Confirm stop" }));
    await waitFor(() => {
      expect(calls.find((c) => c.method === "browser.stop")?.params).toEqual({
        company_id: COMPANY.id,
      });
    });
  });

  it("deep-links action_needed takeover items in Inbox directly to the task browser viewer", async () => {
    const takeoverItem: InboxItem = {
      id: "inbox-takeover-1",
      kind: "action_needed",
      source: "agent",
      title: "Browser takeover needed",
      body: "Please solve the SSO prompt.",
      options: [],
      agent_id: ADA.id,
      task_id: TASK.id,
      created_at: 100,
      updated_at: 100,
    };

    const takeoverSession: BrowserSessionSummary = {
      ...ACTIVE_SESSION,
      takeover_state: "requested",
      takeover_reason: "Please solve the SSO prompt.",
      takeover_agent_id: ADA.id,
      takeover_task_id: TASK.id,
      takeover_inbox_item_id: takeoverItem.id,
    };

    await renderInShell({
      entry: "/inbox",
      routes: [
        { path: "/inbox", element: <InboxPage /> },
        { path: "/tasks/:taskId", element: <TaskDetailPage /> },
      ],
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [ADA] }),
        "inbox.list": () => ({ items: [takeoverItem], unread_count: 1, needs_count: 1 }),
        "browser.sessions": () => ({ sessions: [takeoverSession] }),
      },
      serverApiLevel: 62,
    });

    const btn = await screen.findByRole("button", { name: "Open browser takeover" });
    expect(btn).toBeInTheDocument();
  });
});
