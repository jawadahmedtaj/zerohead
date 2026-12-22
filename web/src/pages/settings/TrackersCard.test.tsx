import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import * as provider from "../../api/provider";
import type { TrackerContainer, TrackerView } from "../../api/types";
import { TRACKERS_SETTINGS_PATH } from "../../lib/settings";
import { ADA, COMPANY, NEVER_ANSWERED, renderInShell, type RpcHandlers } from "../../test/harness";
import { CONNECT_STATUS, mountHosted, SERVER_INFO } from "../../test/hostedHarness";
import { SettingsPage } from "../SettingsPage";
import { TrackersCard } from "./TrackersCard";

function sampleTrackerView(overrides: Partial<TrackerView> = {}): TrackerView {
  return {
    integration: {
      id: "tr-1",
      kind: "linear",
      name: "Engineering Linear",
      auth_kind: "api_token",
      has_credentials: true,
      has_webhook_secret: false,
      webhook_enabled: false,
      webhook_path_hint: "/api/webhooks/trackers/abcd…",
      workspace_id: "ws-1",
      workspace_name: "Acme Workspace",
      sync_mode: "approval_required",
      poll_interval_s: 120,
      pull_enabled: true,
      push_status_enabled: true,
      push_comments_enabled: true,
      status_map: [
        {
          task_status: "in_progress",
          external_state_id: "st-prog",
          external_state_name: "In Progress",
          external_state_type: "started",
        },
        {
          task_status: "done",
          external_state_id: "st-done",
          external_state_name: "Done",
          external_state_type: "completed",
        },
      ],
      last_synced_at: Date.now() - 60_000,
      last_sync_status: "ok",
      last_error: null,
      created_at: 100,
      updated_at: 200,
    },
    enabled: true,
    linked_task_count: 3,
    pending_task_count: 1,
    failed_task_count: 0,
    last_report: {
      pulled_created: 1,
      pulled_updated: 2,
      pushed_count: 0,
      queued_approvals: 1,
      skipped_echoes: 0,
      synced_at: Date.now() - 60_000,
      error: null,
    },
    mappings: [
      {
        id: "map-1",
        integration_id: "tr-1",
        external_container_id: "team-eng",
        external_container_name: "Engineering",
        external_container_kind: "team",
        project_id: "p1",
        assignee_agent_id: ADA.id,
        assignee_team_id: null,
        default_priority: "medium",
        created_at: 100,
        updated_at: 100,
      },
    ],
    webhook_path: "/api/webhooks/trackers/abcd…",
    ...overrides,
  };
}

const DISCOVERED_CONTAINERS: TrackerContainer[] = [
  {
    id: "team-eng",
    name: "Engineering",
    kind: "team",
    workspace_id: "ws-1",
    parents: [],
    states: [
      { id: "st-todo", name: "Todo", state_type: "unstarted" },
      { id: "st-prog", name: "In Progress", state_type: "started" },
      { id: "st-done", name: "Done", state_type: "completed" },
    ],
  },
  {
    id: "proj-core",
    name: "Core Platform",
    kind: "project",
    workspace_id: "ws-1",
    parents: [{ id: "team-eng", name: "Engineering" }],
    states: [
      { id: "st-todo", name: "Todo", state_type: "unstarted" },
      { id: "st-prog", name: "In Progress", state_type: "started" },
      { id: "st-done", name: "Done", state_type: "completed" },
    ],
  },
];

function mountSettings(handlers: RpcHandlers = {}, level = 67) {
  return renderInShell({
    entry: TRACKERS_SETTINGS_PATH,
    routes: [{ path: "/settings/:section", element: <SettingsPage /> }],
    handlers: {
      "companies.list": () => ({ companies: [COMPANY] }),
      "agents.list": () => ({ agents: [ADA] }),
      "projects.list": () => ({
        projects: [{ id: "p1", name: "Zerohead", path: "/tmp/zerohead", created_at: 1, updated_at: 1 }],
      }),
      "teams.list": () => ({ teams: [] }),
      "trackers.list": () => ({ integrations: [] }),
      ...handlers,
    },
    serverApiLevel: level,
  });
}

afterEach(() => {
  window.localStorage.clear();
  vi.restoreAllMocks();
});

describe("Project trackers settings card", () => {
  it("hides the card and calls no tracker RPCs below API level 67", async () => {
    const { calls } = await mountSettings({}, 66);
    await screen.findByTestId("openrouter-card");
    expect(screen.queryByTestId("trackers-settings-card")).toBeNull();
    expect(calls.some((c) => c.method.startsWith("trackers."))).toBe(false);
  });

  it("tests a pre-save credential omitting integration_id, connects, and shows one-time webhook_path", async () => {
    const created = sampleTrackerView({
      webhook_path: "/api/webhooks/trackers/one-time-secret-token",
    });
    let integrations: TrackerView[] = [];
    const { calls } = await mountSettings({
      "trackers.list": () => ({ integrations }),
      "trackers.test": () => ({
        id: "ws-1",
        name: "Acme Workspace",
        viewer_label: "owner@acme.test",
      }),
      "trackers.create": () => {
        integrations = [sampleTrackerView()];
        return created;
      },
    });

    await screen.findByTestId("trackers-settings-card");
    fireEvent.click(screen.getByRole("button", { name: /Connect tracker/i }));

    const form = await screen.findByTestId("tracker-connect-form");
    const tokenInput = within(form).getByLabelText(/API token/i);
    expect(tokenInput).toHaveAttribute("type", "password");
    fireEvent.change(tokenInput, { target: { value: "lin_api_test_token_123456" } });

    fireEvent.click(within(form).getByRole("button", { name: /Test connection/i }));
    await screen.findByTestId("tracker-test-result");
    expect(screen.getByText(/Acme Workspace/)).toBeInTheDocument();

    const testCall = calls.find((c) => c.method === "trackers.test");
    expect(testCall).toBeDefined();
    expect("integration_id" in (testCall?.params ?? {})).toBe(false);

    fireEvent.click(within(form).getByRole("button", { name: /Connect Linear/i }));
    const onceBanner = await screen.findByTestId("tracker-webhook-once");
    expect(onceBanner).toHaveTextContent("/api/webhooks/trackers/one-time-secret-token");
    expect(screen.queryByTestId("tracker-connect-form")).toBeNull();
  });

  it("clears the typed token when changing provider and ignores stale in-flight test responses", async () => {
    const { sockets } = await mountSettings({
      "trackers.test": () => NEVER_ANSWERED,
    });

    await screen.findByTestId("trackers-settings-card");
    fireEvent.click(screen.getByRole("button", { name: /Connect tracker/i }));
    const form = await screen.findByTestId("tracker-connect-form");

    const tokenInput = within(form).getByLabelText(/API token/i);
    fireEvent.change(tokenInput, { target: { value: "lin_api_secret_value" } });
    fireEvent.click(within(form).getByRole("button", { name: /Test connection/i }));

    await waitFor(() =>
      expect(
        sockets[0]!.sent.some((f) => f.method === "trackers.test"),
      ).toBe(true),
    );
    const testFrame = sockets[0]!.sent.find((f) => f.method === "trackers.test")!;

    // Switch provider while the Linear test is genuinely still in flight.
    fireEvent.change(within(form).getByLabelText(/Provider/i), { target: { value: "clickup" } });
    expect(tokenInput).toHaveValue("");

    // Late resolution from the old Linear test must be discarded.
    await act(async () => {
      sockets[0]!.replyOk(testFrame.id, {
        id: "ws-lin",
        name: "Stale Linear Workspace",
        viewer_label: "a@b.test",
      });
    });
    expect(within(form).queryByTestId("tracker-test-result")).toBeNull();
  });

  it("rotates the webhook path with a minimal payload only when clean, and blocks rotation while dirty", async () => {
    const view = sampleTrackerView();
    const { calls } = await mountSettings({
      "trackers.list": () => ({ integrations: [view] }),
      "trackers.update": () => ({
        ...view,
        webhook_path: "/api/webhooks/trackers/rotated-once-token",
      }),
    });

    const row = await screen.findByTestId("tracker-row-tr-1");
    fireEvent.click(within(row).getByRole("button", { name: /Configure/i }));
    const editor = await screen.findByTestId("tracker-editor-tr-1");

    // Explicit copy for owner + agent comments in both Auto-sync and Push task comments checkbox.
    expect(within(editor).getByText(/owner and agent comments/i)).toBeInTheDocument();
    expect(
      within(editor).getByLabelText(/Push task comments \(all non-system comments from you and agents\)/i),
    ).toBeInTheDocument();

    const rotateBtn = within(editor).getByRole("button", { name: /Rotate webhook path/i });
    expect(rotateBtn).toBeEnabled();

    // Dirtying the form (switching to Auto-sync) disables rotation so edits are never silently saved or discarded.
    fireEvent.click(within(editor).getByLabelText(/Auto-sync/i));
    expect(rotateBtn).toBeDisabled();
    expect(within(editor).getByTestId("tracker-rotate-dirty-hint")).toHaveTextContent(
      /Save or discard pending edits before rotating/i,
    );

    // Discarding edits restores clean state and re-enables rotation.
    fireEvent.click(within(editor).getByRole("button", { name: /Discard changes/i }));
    expect(rotateBtn).toBeEnabled();

    fireEvent.click(rotateBtn);
    await waitFor(() => {
      const updateCall = calls.find((c) => c.method === "trackers.update");
      expect(updateCall).toBeDefined();
      expect(updateCall?.params).toEqual({
        company_id: COMPANY.id,
        integration_id: "tr-1",
        rotate_webhook_token: true,
      });
    });
    expect(await screen.findByTestId("tracker-webhook-once")).toHaveTextContent(
      "/api/webhooks/trackers/rotated-once-token",
    );
  });

  it("discovers containers, updates mappings and policy, and runs Sync now locally", async () => {
    const view = sampleTrackerView();
    const { calls } = await mountSettings({
      "trackers.list": () => ({ integrations: [view] }),
      "trackers.discover": () => DISCOVERED_CONTAINERS,
      "trackers.update": () => view,
      "trackers.sync_now": () => ({
        pulled_created: 2,
        pulled_updated: 1,
        pushed_count: 1,
        queued_approvals: 0,
        skipped_echoes: 0,
        synced_at: Date.now(),
        error: null,
      }),
    });

    const row = await screen.findByTestId("tracker-row-tr-1");
    fireEvent.click(within(row).getByRole("button", { name: /Sync now/i }));
    await waitFor(() =>
      expect(calls.some((c) => c.method === "trackers.sync_now")).toBe(true),
    );
    expect(await within(row).findByText(/2 new · 1 updated · 1 pushed/)).toBeInTheDocument();

    fireEvent.click(within(row).getByRole("button", { name: /Configure/i }));
    const editor = await screen.findByTestId("tracker-editor-tr-1");
    fireEvent.click(within(editor).getByRole("button", { name: /^Discover$/i }));
    await within(editor).findByText(/Discovered 2 containers/);

    // Discovery must not auto-select states or trigger revocation warning on its own.
    expect(within(editor).queryByTestId("tracker-revoke-warning")).toBeNull();

    // Renaming or changing poll interval omits unchanged mappings and status_map so pending writes are not revoked.
    fireEvent.change(within(editor).getByLabelText(/Display name/i), {
      target: { value: "Engineering Linear Renamed" },
    });
    fireEvent.click(within(editor).getByRole("button", { name: /Save settings/i }));
    await waitFor(() => {
      const firstUpdate = calls.find((c) => c.method === "trackers.update");
      expect(firstUpdate).toBeDefined();
      expect(firstUpdate?.params?.name).toBe("Engineering Linear Renamed");
      expect("mappings" in (firstUpdate?.params ?? {})).toBe(false);
      expect("status_map" in (firstUpdate?.params ?? {})).toBe(false);
    });

    // Adding a mapping triggers the revocation warning and sends mappings cleanly.
    fireEvent.click(within(editor).getByRole("button", { name: /Add mapping/i }));
    expect(within(editor).getByText("Engineering / Core Platform")).toBeInTheDocument();
    expect(within(editor).getByTestId("tracker-revoke-warning")).toHaveTextContent(
      /revoke 1 pending tracker approval/i,
    );

    fireEvent.click(within(editor).getByLabelText(/Auto-sync/i));
    fireEvent.click(within(editor).getByRole("button", { name: /Save settings/i }));

    await waitFor(() => {
      const updateCalls = calls.filter((c) => c.method === "trackers.update");
      const secondUpdate = updateCalls[1];
      expect(secondUpdate).toBeDefined();
      expect(secondUpdate?.params?.sync_mode).toBe("auto_sync");
      expect(Array.isArray(secondUpdate?.params?.mappings)).toBe(true);
      expect((secondUpdate?.params?.mappings as unknown[]).length).toBe(2);
    });
  });

  it("preserves existing per-container status overrides and does not auto-select states on discover", async () => {
    const existingOverride = [
      {
        task_status: "done" as const,
        external_state_id: "st-team-a-done",
        external_state_name: "Shipped",
        external_state_type: "completed",
      },
    ];
    const view = sampleTrackerView({
      integration: {
        ...sampleTrackerView().integration,
        status_map: [],
      },
      mappings: [
        {
          id: "map-1",
          integration_id: "tr-1",
          external_container_id: "team-eng",
          external_container_name: "Engineering",
          external_container_kind: "team",
          project_id: "p1",
          assignee_agent_id: ADA.id,
          assignee_team_id: null,
          default_priority: "medium",
          status_map_override: existingOverride,
          created_at: 100,
          updated_at: 100,
        },
      ],
    });
    const { calls } = await mountSettings({
      "trackers.list": () => ({ integrations: [view] }),
      "trackers.discover": () => DISCOVERED_CONTAINERS,
      "trackers.update": () => view,
    });

    const row = await screen.findByTestId("tracker-row-tr-1");
    fireEvent.click(within(row).getByRole("button", { name: /Configure/i }));
    const editor = await screen.findByTestId("tracker-editor-tr-1");
    fireEvent.click(within(editor).getByRole("button", { name: /^Discover$/i }));
    await within(editor).findByText(/Discovered 2 containers/);

    // Discovery must leave empty integration status_map empty (no silent cross-team auto-select).
    expect(within(editor).getByLabelText(/Done external state/i)).toHaveValue("");

    // Changing container priority preserves its existing status_map_override.
    fireEvent.change(within(editor).getByLabelText(/Default priority for Engineering/i), {
      target: { value: "high" },
    });
    fireEvent.click(within(editor).getByRole("button", { name: /Save settings/i }));

    await waitFor(() => {
      const updateCall = calls.find((c) => c.method === "trackers.update");
      expect(updateCall).toBeDefined();
      expect("status_map" in (updateCall?.params ?? {})).toBe(false);
      const sentMappings = updateCall?.params?.mappings as Array<{
        status_map_override?: unknown[];
      }>;
      expect(sentMappings[0]?.status_map_override).toEqual(existingOverride);
    });
  });

  it("keeps Sync now disabled and hides credential/edit mutations in remote Connect and hosted modes", async () => {
    const view = sampleTrackerView();
    const useApiOrig = provider.useApi;
    vi.spyOn(provider, "useApi").mockImplementation(() => ({
      ...useApiOrig(),
      isRemote: true,
    }));

    const { calls } = await mountSettings({
      "trackers.list": () => ({ integrations: [view] }),
      "trackers.test": () => ({ id: "ws-1", name: "Acme Workspace", viewer_label: "owner@acme.test" }),
    });

    await screen.findByTestId("trackers-remote-notice");
    expect(screen.queryByRole("button", { name: /Connect tracker/i })).toBeNull();

    const row = await screen.findByTestId("tracker-row-tr-1");
    const syncBtn = within(row).getByRole("button", { name: /Sync now/i });
    expect(syncBtn).toBeDisabled();

    // Saved-identity test remains available remotely.
    fireEvent.click(within(row).getByRole("button", { name: /^Test$/i }));
    await within(row).findByText(/Verified Acme Workspace/);
    expect(
      calls.find((c) => c.method === "trackers.test")?.params,
    ).toEqual({ company_id: COMPANY.id, integration_id: "tr-1" });

    fireEvent.click(within(row).getByRole("button", { name: /View mappings/i }));
    const editor = await screen.findByTestId("tracker-editor-tr-1");
    expect(within(editor).getByText("Engineering")).toBeInTheDocument();
    expect(within(editor).queryByRole("button", { name: /Save settings/i })).toBeNull();
    expect(within(editor).queryByRole("button", { name: /Remove tracker/i })).toBeNull();

    vi.restoreAllMocks();
    const hostedView = mountHosted(<TrackersCard />, {
      respond: (method) => {
        if (method === "connect.status") {
          return { status: CONNECT_STATUS, server: { ...SERVER_INFO, api_level: 67 } };
        }
        if (method === "companies.list") return { companies: [COMPANY] };
        if (method === "agents.list") return { agents: [ADA] };
        if (method === "projects.list") return { projects: [] };
        if (method === "teams.list") return { teams: [] };
        if (method === "trackers.list") return { integrations: [view] };
      },
    });
    await hostedView.open();
    expect(screen.getAllByTestId("trackers-remote-notice").length).toBeGreaterThanOrEqual(1);
  });
});
