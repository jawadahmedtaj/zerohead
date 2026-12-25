import { expect, test, type Page } from "@playwright/test";
import { assertScreenLayout, openSection, rpc, watchPage, onlyCompany } from "./helpers";
import { FAKE_AGENT_BIN, startZeroheadServer } from "./server";

interface MockState {
  integrations: Record<string, unknown>[];
  links: Record<string, Record<string, unknown>[]>;
  trackerApproval: Record<string, unknown> | null;
  remoteMode: boolean;
  preSaveTestHadIntegrationId: boolean;
}

async function installTrackerWsBridge(page: Page, state: MockState): Promise<void> {
  await page.routeWebSocket(/\/ws(\?.*)?$/, (ws) => {
    const server = ws.connectToServer();

    ws.onMessage((raw) => {
      if (typeof raw !== "string") {
        server.send(raw);
        return;
      }
      let msg: { id?: string; method?: string; params?: Record<string, unknown> };
      try {
        msg = JSON.parse(raw) as typeof msg;
      } catch {
        server.send(raw);
        return;
      }
      const id = msg.id;
      const method = msg.method;
      const params = msg.params ?? {};

      const ok = (result: unknown) => {
        ws.send(JSON.stringify({ id, ok: true, result }));
      };
      const fail = (code: string, message: string) => {
        ws.send(JSON.stringify({ id, ok: false, error: { code, message } }));
      };

      if (method === "remotes.list" && state.remoteMode) {
        ok({
          local_name: "This computer",
          remotes: [
            {
              id: "rem-1",
              name: "Office Mac",
              connected: true,
              last_seen_at: Date.now(),
              created_at: Date.now() - 60_000,
            },
          ],
        });
        return;
      }
      if (method === "trackers.list") {
        ok({ integrations: state.integrations });
        return;
      }
      if (method === "trackers.test") {
        if (!("integration_id" in params)) {
          state.preSaveTestHadIntegrationId = false;
          if (state.remoteMode) {
            fail("conflict", "Do this on the computer itself.");
            return;
          }
        } else if (params.integration_id === null || params.integration_id === undefined) {
          state.preSaveTestHadIntegrationId = true;
        }
        ok({ id: "ws-linear-1", name: "Acme Engineering", viewer_label: "owner@acme.test" });
        return;
      }
      if (method === "trackers.create") {
        if (state.remoteMode) {
          fail("conflict", "Do this on the computer itself.");
          return;
        }
        const now = Date.now();
        const created = {
          integration: {
            id: "tr-linear-1",
            kind: params.kind ?? "linear",
            name: (params.name as string) || "Acme Engineering",
            auth_kind: params.auth_kind ?? "api_token",
            has_credentials: true,
            has_webhook_secret: false,
            webhook_enabled: false,
            webhook_path_hint: "/api/webhooks/trackers/9f4c…",
            workspace_id: "ws-linear-1",
            workspace_name: "Acme Engineering",
            sync_mode: "approval_required",
            poll_interval_s: 120,
            pull_enabled: true,
            push_status_enabled: true,
            push_comments_enabled: true,
            status_map: [],
            last_synced_at: null,
            last_sync_status: "idle",
            last_error: null,
            created_at: now,
            updated_at: now,
          },
          enabled: true,
          linked_task_count: 2,
          pending_task_count: 1,
          failed_task_count: 0,
          last_report: null,
          mappings: [],
          webhook_path: "/api/webhooks/trackers/one-time-e2e-token",
        };
        state.integrations = [
          { ...created, webhook_path: "/api/webhooks/trackers/9f4c…" },
        ];
        ok(created);
        return;
      }
      if (method === "trackers.discover") {
        ok([
          {
            id: "team-eng",
            name: "Engineering",
            kind: "team",
            workspace_id: "ws-linear-1",
            parents: [],
            states: [
              { id: "st-backlog", name: "Backlog", state_type: "backlog" },
              { id: "st-todo", name: "Todo", state_type: "unstarted" },
              { id: "st-prog", name: "In Progress", state_type: "started" },
              { id: "st-done", name: "Done", state_type: "completed" },
            ],
          },
        ]);
        return;
      }
      if (method === "trackers.update") {
        if (state.remoteMode) {
          fail("conflict", "Do this on the computer itself.");
          return;
        }
        const existing = state.integrations[0] as {
          integration: Record<string, unknown>;
          mappings: Record<string, unknown>[];
        };
        const updated = {
          ...existing,
          integration: {
            ...existing.integration,
            name: params.name ?? existing.integration.name,
            sync_mode: params.sync_mode ?? existing.integration.sync_mode,
            status_map: params.status_map ?? existing.integration.status_map,
            updated_at: Date.now(),
          },
          mappings: Array.isArray(params.mappings)
            ? (params.mappings as Record<string, unknown>[]).map((m, idx) => ({
                id: `map-${idx + 1}`,
                integration_id: existing.integration.id,
                external_container_id: m.external_container_id,
                external_container_name: m.external_container_name,
                external_container_kind: m.external_container_kind,
                project_id: m.project_id ?? null,
                assignee_agent_id: m.assignee_agent_id ?? null,
                assignee_team_id: m.assignee_team_id ?? null,
                default_priority: m.default_priority ?? "medium",
                created_at: Date.now(),
                updated_at: Date.now(),
              }))
            : existing.mappings,
        };
        state.integrations = [updated];
        ok(updated);
        return;
      }
      if (method === "trackers.sync_now") {
        if (state.remoteMode) {
          fail("conflict", "Do this on the computer itself.");
          return;
        }
        const report = {
          pulled_created: 1,
          pulled_updated: 1,
          pushed_count: 0,
          queued_approvals: 1,
          skipped_echoes: 0,
          synced_at: Date.now(),
          error: null,
        };
        if (state.integrations[0]) {
          const cur = state.integrations[0] as { integration: Record<string, unknown> };
          cur.integration.last_synced_at = report.synced_at;
          cur.integration.last_sync_status = "ok";
          (state.integrations[0] as Record<string, unknown>).last_report = report;
        }
        ok(report);
        return;
      }
      if (method === "trackers.links_list") {
        const requested = Array.isArray(params.task_ids) ? new Set(params.task_ids as string[]) : null;
        const out: Record<string, unknown[]> = {};
        for (const [taskId, items] of Object.entries(state.links)) {
          if (!requested || requested.has(taskId)) out[taskId] = items;
        }
        ok({ links: out });
        return;
      }
      if (method === "approvals.get" && state.trackerApproval && params.approval_id === state.trackerApproval.id) {
        ok({ approval: state.trackerApproval });
        return;
      }
      if (method === "approvals.list" && state.trackerApproval) {
        // Let real server answer then merge our tracker_write approval via response interception?
        // Simpler: return our tracker_write approval directly for clean deterministic UI testing.
        ok({ approvals: [state.trackerApproval] });
        return;
      }

      server.send(raw);
    });

    server.onMessage((raw) => {
      if (typeof raw === "string" && state.remoteMode) {
        try {
          const parsed = JSON.parse(raw) as { ok?: boolean; result?: Record<string, unknown> };
          if (parsed.ok && parsed.result && "server" in parsed.result && "device" in parsed.result) {
            // Expose remembered remote state on auth.login when testing remote Connect guard.
            parsed.result.remote = {
              id: "rem-1",
              name: "Office Mac",
              connected: true,
            };
            ws.send(JSON.stringify(parsed));
            return;
          }
        } catch {
          // forward verbatim
        }
      }
      ws.send(raw);
    });
  });
}

for (const design of ["classic", "alpine"] as const) {
  for (const colorScheme of ["light", "dark"] as const) {
    for (const isPhone of [false, true]) {
      const size = isPhone ? { width: 390, height: 844 } : { width: 1280, height: 800 };
      const tag = `${design}-${colorScheme}-${size.width}`;

      test(`Project trackers UI matrix: ${tag}`, async ({ page }, info) => {
        const server = await startZeroheadServer({ connectHarnesses: false });
        const watch = watchPage(page);
        const state: MockState = {
          integrations: [],
          links: {},
          trackerApproval: null,
          remoteMode: false,
          preSaveTestHadIntegrationId: false,
        };

        try {
          watch.setAllowedHost(new URL(server.baseUrl).host);
          await installTrackerWsBridge(page, state);
          await page.setViewportSize(size);
          await page.emulateMedia({ colorScheme, reducedMotion: "reduce" });
          await page.addInitScript((value) => localStorage.setItem("zerohead.design", value), design);

          await page.goto(`${server.baseUrl}/pair#code=${server.pairingCode}`);
          await onlyCompany(page);
          await page.getByLabel("Company name").fill("Northwind");
          await page.getByRole("button", { name: "Create company" }).click();
          await expect(page.getByRole("heading", { name: "All quiet." })).toBeVisible();

          const { companies } = await rpc<{ companies: { id: string }[] }>(page, "companies.list");
          const company_id = companies[0]!.id;
          const { agent } = await rpc<{ agent: { id: string } }>(page, "agents.create", {
            company_id,
            name: "Ada",
            title: "Engineer",
            adapter: "process",
            adapter_config: { command: FAKE_AGENT_BIN },
            paused: true,
          });
          const { task: workTask } = await rpc<{ task: { id: string; number: number } }>(
            page,
            "tasks.create",
            {
              company_id,
              title: "Ship OAuth callback fix",
              status: "in_progress",
              assignee_agent_id: agent.id,
            },
          );
          const { task: personalTask } = await rpc<{ task: { id: string } }>(
            page,
            "tasks.create",
            {
              company_id,
              title: "Pick up dry cleaning",
              kind: "personal",
              status: "todo",
            },
          );

          state.links = {
            [workTask.id]: [
              {
                integration_id: "tr-linear-1",
                kind: "linear",
                integration_name: "Acme Engineering",
                external_id: "lin-issue-1",
                external_key: "ENG-123",
                external_url: "https://linear.app/acme/issue/ENG-123",
                external_status: "In Progress",
                sync_state: "pending_approval",
                last_synced_at: Date.now() - 30_000,
                last_error: null,
              },
            ],
            [personalTask.id]: [
              {
                integration_id: "tr-linear-1",
                kind: "linear",
                integration_name: "Acme Engineering",
                external_id: "lin-never",
                external_key: "NO-PERSONAL",
                external_url: "https://linear.app/acme/issue/NO-PERSONAL",
                external_status: "Todo",
                sync_state: "synced",
                last_synced_at: Date.now(),
                last_error: null,
              },
            ],
          };
          state.trackerApproval = {
            id: "ap-tw-e2e",
            kind: "tracker_write",
            title: "Update ENG-123 status to Done",
            details: JSON.stringify({
              integration_id: "tr-linear-1",
              integration_name: "Acme Engineering",
              kind: "linear",
              task_id: workTask.id,
              task_number: workTask.number,
              external_id: "lin-issue-1",
              external_key: "ENG-123",
              external_url: "https://linear.app/acme/issue/ENG-123",
              action: {
                type: "update_status",
                from_status: "in_progress",
                to_status: "done",
                external_state_id: "st-done",
                external_state_name: "Done",
              },
              actor: "user",
            }),
            agent_id: "",
            run_id: "",
            task_id: workTask.id,
            blocked_task: false,
            status: "pending",
            decided_by: null,
            decided_at: null,
            reason: null,
            created_at: Date.now() - 10_000,
            updated_at: Date.now() - 10_000,
          };

          const audit = async (stage: string, targetWidth = true) => {
            await page.evaluate(() => document.fonts.ready);
            await assertScreenLayout(page, `${tag}-${stage}`, { ...size, isPhone }, { targetWidth });
            await page.screenshot({
              path: info.outputPath(`${tag}-${stage}.png`),
              animations: "disabled",
            });
          };

          // 1. Settings → Tools & integrations → Project trackers (local connect, test, discover, mapping, sync-now)
          await page.goto(`${server.baseUrl}/settings/tools#trackers`);
          const card = page.getByTestId("trackers-settings-card");
          await expect(card).toBeVisible();
          await expect(card).toContainText("Personal todos never sync to trackers.");
          await card.getByRole("button", { name: /Connect tracker/i }).click();
          await card.getByLabel(/API token/i).fill("lin_api_e2e_test_secret_123");
          await card.getByRole("button", { name: /Test connection/i }).click();
          await expect(card.getByTestId("tracker-test-result")).toContainText("Acme Engineering");
          expect(state.preSaveTestHadIntegrationId).toBe(false);

          await card.getByRole("button", { name: /Connect Linear/i }).click();
          await expect(card.getByTestId("tracker-webhook-once")).toContainText(
            "/api/webhooks/trackers/one-time-e2e-token",
          );
          const editor = card.getByTestId("tracker-editor-tr-linear-1");
          await editor.getByRole("button", { name: /^Discover$/i }).click();
          await expect(editor).toContainText("Discovered 1 container");
          await editor.getByRole("button", { name: /Add mapping/i }).click();
          await editor.getByLabel(/Auto-sync/i).check();
          await editor.getByRole("button", { name: /Save settings/i }).click();
          await expect(editor).toContainText("Tracker settings saved.");
          await card.getByRole("button", { name: /Sync now/i }).click();
          await expect(card).toContainText("1 new · 1 updated · 1 queued for approval");

          // Verify saved state survives full TrackersCard & editor remount across Settings sections.
          const settingsNav = page.getByRole("navigation", { name: "Settings sections" });
          await settingsNav.getByRole("link", { name: /^General/ }).click();
          await expect(page.getByTestId("trackers-settings-card")).toHaveCount(0);
          await settingsNav.getByRole("link", { name: /^Tools & integrations/ }).click();
          const remountedCard = page.getByTestId("trackers-settings-card");
          await expect(remountedCard).toBeVisible();
          await remountedCard.getByRole("button", { name: /Configure/i }).click();
          const remountedEditor = remountedCard.getByTestId("tracker-editor-tr-linear-1");
          await expect(remountedEditor).toContainText("Engineering");
          await expect(remountedEditor.getByLabel(/Auto-sync/i)).toBeChecked();

          if (isPhone) {
            // Every interactive control inside the Project trackers card itself must be >= 44px tall and wide.
            const smallInCard = await remountedCard.evaluate((root) => {
              const bad: Array<{ tag: string; text: string; w: number; h: number }> = [];
              for (const el of root.querySelectorAll<HTMLElement>(
                'button, select, textarea, input:not([type="hidden"]):not([type="checkbox"]):not([type="radio"]), label:has(input[type="checkbox"], input[type="radio"])',
              )) {
                const r = el.getBoundingClientRect();
                if (r.width === 0 || r.height === 0) continue;
                if (r.height < 43.5 || r.width < 43.5) {
                  bad.push({
                    tag: el.tagName.toLowerCase(),
                    text: (el.innerText || el.getAttribute("aria-label") || "").slice(0, 30),
                    w: Math.round(r.width),
                    h: Math.round(r.height),
                  });
                }
              }
              return bad;
            });
            expect(smallInCard).toEqual([]);
          }
          await audit("settings-trackers", false);

          // 2. Tasks List + Board hairline external badges (no nested anchor, real popup click without card nav or drag conflict, no personal badge)
          await page.context().route("https://linear.app/**", (route) =>
            route.fulfill({ status: 200, contentType: "text/html", body: "<title>Linear stub</title>" }),
          );
          await page.goto(`${server.baseUrl}/tasks`);
          await expect(page.getByText(/You asked: Update ENG-123 status to Done\./)).toBeVisible();
          await expect(page.getByText(/You asks:/)).toHaveCount(0);
          const listBadge = page.getByRole("link", { name: /Linear ENG-123/i });
          await expect(listBadge).toBeVisible();
          await expect(listBadge).toHaveAttribute("href", "https://linear.app/acme/issue/ENG-123");
          await expect(page.getByText("NO-PERSONAL")).toHaveCount(0);
          const nestedInList = await listBadge.evaluate((el) => Boolean(el.parentElement?.closest("a")));
          expect(nestedInList).toBe(false);
          if (isPhone) {
            const box = await listBadge.boundingBox();
            expect(box).not.toBeNull();
            expect(box!.height).toBeGreaterThanOrEqual(44);
          }
          const [listPopup] = await Promise.all([
            page.waitForEvent("popup"),
            listBadge.click(),
          ]);
          expect(listPopup.url()).toBe("https://linear.app/acme/issue/ENG-123");
          await listPopup.close();
          expect(new URL(page.url()).pathname).toBe("/tasks");
          await audit("tasks-list");

          await page.getByRole("button", { name: "Board", exact: true }).click();
          const boardBadge = page.locator(".board-card").getByRole("link", { name: /Linear ENG-123/i });
          await expect(boardBadge).toBeVisible();
          await expect(boardBadge).toHaveAttribute("draggable", "false");
          if (isPhone) {
            await boardBadge.scrollIntoViewIfNeeded();
            const box = await boardBadge.boundingBox();
            expect(box).not.toBeNull();
            expect(box!.height).toBeGreaterThanOrEqual(44);
          }
          const [boardPopup] = await Promise.all([
            page.waitForEvent("popup"),
            boardBadge.click(),
          ]);
          expect(boardPopup.url()).toBe("https://linear.app/acme/issue/ENG-123");
          await boardPopup.close();
          expect(new URL(page.url()).pathname).toBe("/tasks");
          expect(new URL(page.url()).searchParams.get("view")).toBe("board");
          await audit("tasks-board");

          // 3. TaskDetail linked external ticket panel
          await page.goto(`${server.baseUrl}/tasks/${workTask.id}`);
          const detailPanel = page.getByTestId("task-tracker-panel");
          await expect(detailPanel).toBeVisible();
          await expect(detailPanel).toContainText("ENG-123");
          await expect(detailPanel).toContainText("Waiting for approval");
          await audit("task-detail");

          // 4. Approvals list + tracker_write Approval detail view
          await page.goto(`${server.baseUrl}/approvals`);
          await expect(page.getByText("Tracker update")).toBeVisible();
          await expect(page.getByText("tracker_write")).toHaveCount(0);
          const approvalSummary = page.getByTestId("tracker-write-summary");
          await expect(approvalSummary).toBeVisible();
          if (isPhone) {
            for (const link of [
              approvalSummary.getByTestId("tracker-write-ticket-link"),
              approvalSummary.getByTestId("tracker-write-task-link"),
            ]) {
              const box = await link.boundingBox();
              expect(box).not.toBeNull();
              expect(box!.height).toBeGreaterThanOrEqual(44);
              expect(box!.width).toBeGreaterThanOrEqual(44);
            }
          }
          await page.getByRole("button", { name: /^Details$/i }).click();
          await expect(page.getByTestId("tracker-write-card")).toBeVisible();
          await audit("approvals-list");

          await page.goto(`${server.baseUrl}/approvals/ap-tw-e2e`);
          const writeCard = page.getByTestId("tracker-write-card");
          await expect(writeCard).toBeVisible();
          await expect(page.getByText("Tracker update")).toBeVisible();
          await expect(page.getByText("tracker_write")).toHaveCount(0);
          await expect(writeCard).toContainText("This will update Linear");
          await expect(writeCard).toContainText("In progress");
          await expect(writeCard).toContainText("Done");
          await expect(page.getByText("integration_id")).toHaveCount(0);
          await audit("approval-tracker-write");

          watch.assertClean();
        } finally {
          await server.stop();
          server.cleanup();
        }
      });
    }
  }
}

test("All four company states stay token-clean with tracker badges and long unbroken mobile metadata wraps cleanly", async ({
  page,
}, info) => {
  const server = await startZeroheadServer({ connectHarnesses: false });
  const watch = watchPage(page);
  const state: MockState = {
    integrations: [],
    links: {},
    trackerApproval: null,
    remoteMode: false,
    preSaveTestHadIntegrationId: false,
  };
  try {
    watch.setAllowedHost(new URL(server.baseUrl).host);
    await installTrackerWsBridge(page, state);
    await page.setViewportSize({ width: 1280, height: 800 });
    await page.emulateMedia({ colorScheme: "dark", reducedMotion: "reduce" });
    await page.goto(`${server.baseUrl}/pair#code=${server.pairingCode}`);
    await onlyCompany(page);
    await page.getByLabel("Company name").fill("StatesCo");
    await page.getByRole("button", { name: "Create company" }).click();
    await expect(page.getByRole("heading", { name: "All quiet." })).toBeVisible();

    const { companies } = await rpc<{ companies: { id: string }[] }>(page, "companies.list");
    const company_id = companies[0]!.id;
    const longTaskTitle = "FixOAuthCallbackRedirectWithExtremelyLongUnbrokenIdentifier";
    const { task } = await rpc<{ task: { id: string; number: number } }>(page, "tasks.create", {
      company_id,
      title: longTaskTitle,
    });
    state.links = {
      [task.id]: [
        {
          integration_id: "tr-cu-1",
          kind: "clickup",
          integration_name: "Product ClickUp",
          external_id: "cu-42",
          external_key: "CU-42",
          external_url: "https://app.clickup.com/t/cu-42",
          external_status: "Open",
          sync_state: "synced",
          last_synced_at: Date.now(),
          last_error: null,
        },
      ],
    };
    state.trackerApproval = {
      id: "ap-tw-long-wrap",
      kind: "tracker_write",
      title: "Write to VeryLongUnbrokenEngineeringLinearWorkspaceNameWithoutSpaces · SUPERLONGUNBROKENPROJECTKEY-99999999",
      details: JSON.stringify({
        integration_id: "tr-linear-long",
        integration_name: "VeryLongUnbrokenEngineeringLinearWorkspaceNameWithoutSpaces",
        kind: "linear",
        task_id: task.id,
        task_number: task.number,
        external_id: "lin-long-1",
        external_key: "SUPERLONGUNBROKENPROJECTKEY-99999999",
        external_url: "https://linear.app/acme/issue/SUPERLONGUNBROKENPROJECTKEY-99999999",
        action: {
          type: "update_status",
          from_status: "in_progress",
          to_status: "done",
          external_state_id: "st-done",
          external_state_name: "Done",
        },
        actor: "user",
      }),
      agent_id: "",
      run_id: "",
      task_id: task.id,
      blocked_task: false,
      status: "pending",
      decided_by: null,
      decided_at: null,
      reason: null,
      created_at: Date.now() - 10_000,
      updated_at: Date.now() - 10_000,
    };

    await page.goto(`${server.baseUrl}/tasks`);
    await expect(page.getByRole("link", { name: /ClickUp CU-42/i })).toBeVisible();

    for (const agentState of ["quiet", "working", "needs", "stopped"] as const) {
      await page.evaluate((s) => document.documentElement.setAttribute("data-agents-state", s), agentState);
      await assertScreenLayout(
        page,
        `state-${agentState}`,
        { width: 1280, height: 800, isPhone: false },
        { targetWidth: true },
      );
    }

    // Verify 390px phone layout wraps long unbroken integration name, ticket key, and task title
    // with zero horizontal overflow while keeping link tap targets >= 44px across all four states.
    await page.setViewportSize({ width: 390, height: 844 });
    await page.goto(`${server.baseUrl}/approvals`);
    const summary = page.getByTestId("tracker-write-summary");
    await expect(summary).toBeVisible();
    await page.getByRole("button", { name: /^Details$/i }).click();
    await expect(page.getByTestId("tracker-write-card")).toBeVisible();
    await page.screenshot({ path: info.outputPath("approvals-wrap-390.png"), fullPage: true });
    for (const link of [
      summary.getByTestId("tracker-write-ticket-link"),
      summary.getByTestId("tracker-write-task-link"),
    ]) {
      const box = await link.boundingBox();
      expect(box).not.toBeNull();
      expect(box!.height).toBeGreaterThanOrEqual(44);
      expect(box!.width).toBeGreaterThanOrEqual(44);
      expect(box!.x + box!.width).toBeLessThanOrEqual(392);
    }
    for (const agentState of ["quiet", "working", "needs", "stopped"] as const) {
      await page.evaluate((s) => document.documentElement.setAttribute("data-agents-state", s), agentState);
      await assertScreenLayout(
        page,
        `approvals-wrap-390-${agentState}`,
        { width: 390, height: 844, isPhone: true },
        { targetWidth: true },
      );
    }
    watch.assertClean();
  } finally {
    await server.stop();
    server.cleanup();
  }
});

for (const design of ["classic", "alpine"] as const) {
  for (const colorScheme of ["light", "dark"] as const) {
    for (const isPhone of [false, true]) {
      const size = isPhone ? { width: 390, height: 844 } : { width: 1280, height: 800 };
      const tag = `remote-${design}-${colorScheme}-${size.width}`;

      test(`Remote Connect tracker guard matrix: ${tag}`, async ({ page }, info) => {
        const server = await startZeroheadServer({ connectHarnesses: false });
        const watch = watchPage(page);
        const now = Date.now();
        const REMOTE_ID = "rem-trackers-e2e";
        const REMOTE_DEVICE_ID = "connect-dev-trackers-e2e";
        const REMOTE_COMPANY_ID = "comp-remote-trackers";
        const REMOTE_TASK_ID = "t-remote-trackers";
        const REMOTE_APPROVAL_ID = "ap-remote-tw";

        const remoteIntegration = {
          integration: {
            id: "tr-linear-remote",
            kind: "linear",
            name: "Engineering Linear",
            auth_kind: "api_token",
            has_credentials: true,
            has_webhook_secret: false,
            webhook_enabled: false,
            webhook_path_hint: "/api/webhooks/trackers/9f4c…",
            workspace_id: "ws-linear-1",
            workspace_name: "Acme Engineering",
            sync_mode: "approval_required",
            poll_interval_s: 120,
            pull_enabled: true,
            push_status_enabled: true,
            push_comments_enabled: true,
            status_map: [
              {
                task_status: "done",
                external_state_id: "st-done",
                external_state_name: "Done",
                external_state_type: "completed",
              },
            ],
            last_synced_at: now - 60_000,
            last_sync_status: "ok",
            last_error: null,
            created_at: now - 120_000,
            updated_at: now - 60_000,
          },
          enabled: true,
          linked_task_count: 1,
          pending_task_count: 1,
          failed_task_count: 0,
          last_report: null,
          mappings: [
            {
              id: "map-1",
              integration_id: "tr-linear-remote",
              external_container_id: "team-eng",
              external_container_name: "Engineering",
              external_container_kind: "team",
              project_id: null,
              assignee_agent_id: null,
              assignee_team_id: null,
              default_priority: "medium",
              created_at: now - 120_000,
              updated_at: now - 120_000,
            },
          ],
          webhook_path: "/api/webhooks/trackers/9f4c…",
        };
        const remoteTask = {
          id: REMOTE_TASK_ID,
          number: 7,
          title: "Remote tracked task",
          description: "Synced with Linear.",
          kind: "work",
          status: "in_progress",
          priority: "medium",
          project_id: null,
          assignee_agent_id: null,
          parent_task_id: null,
          blocked_by: [],
          created_by: "user",
          checkout_run_id: null,
          status_version: 0,
          created_at: now - 60_000,
          updated_at: now - 60_000,
        };
        let remoteApproval = {
          id: REMOTE_APPROVAL_ID,
          kind: "tracker_write",
          title: "Update ENG-99 status to Done",
          details: JSON.stringify({
            integration_id: "tr-linear-remote",
            integration_name: "Engineering Linear",
            kind: "linear",
            task_id: REMOTE_TASK_ID,
            task_number: 7,
            external_id: "lin-rem-1",
            external_key: "ENG-99",
            external_url: "https://linear.app/acme/issue/ENG-99",
            action: {
              type: "update_status",
              from_status: "in_progress",
              to_status: "done",
              external_state_id: "st-done",
              external_state_name: "Done",
            },
            actor: "user",
          }),
          agent_id: "",
          run_id: "",
          task_id: REMOTE_TASK_ID,
          blocked_task: false,
          status: "pending",
          decided_by: null as string | null,
          decided_at: null as number | null,
          reason: null as string | null,
          created_at: now - 15_000,
          updated_at: now - 15_000,
        };

        try {
          watch.setAllowedHost(new URL(server.baseUrl).host);
          await page.setViewportSize(size);
          await page.emulateMedia({ colorScheme, reducedMotion: "reduce" });
          await page.addInitScript((value) => localStorage.setItem("zerohead.design", value), design);

          // Pair and create a local company first on the real server (same pattern as remotes.spec.ts).
          await page.goto(`${server.baseUrl}/pair#code=${server.pairingCode}`);
          await onlyCompany(page);
          await page.getByLabel("Company name").fill("LocalCo");
          await page.getByRole("button", { name: "Create company" }).click();
          await expect(page.getByRole("heading", { name: "All quiet." })).toBeVisible();

          await page.routeWebSocket(/\/ws(\?.*)?$/, (ws) => {
            let mode: "unknown" | "local" | "remote" = "unknown";
            let serverWs: ReturnType<typeof ws.connectToServer> | null = null;

            ws.onMessage((raw) => {
              const text = typeof raw === "string" ? raw : raw.toString("utf8");
              const frame = JSON.parse(text) as {
                id?: string;
                method?: string;
                params?: Record<string, unknown>;
              };
              const reply = (result: unknown) =>
                ws.send(JSON.stringify({ id: frame.id, ok: true, result }));
              const fail = (code: string, message: string) =>
                ws.send(JSON.stringify({ id: frame.id, ok: false, error: { code, message } }));

              if (mode === "unknown" && frame.method === "auth.login") {
                if (frame.params?.remote_id === REMOTE_ID) {
                  mode = "remote";
                  reply({
                    device: {
                      id: "dev-local",
                      name: "Browser",
                      created_at: 1000,
                      last_seen_at: 2000,
                    },
                    server: { version: "0.1.0", api_level: 67, min_app_level: 1 },
                    remote: {
                      id: REMOTE_ID,
                      name: "Home Studio",
                      connect_device_id: REMOTE_DEVICE_ID,
                    },
                  });
                  return;
                }
                mode = "local";
                serverWs = ws.connectToServer();
                serverWs.onMessage((sRaw) => ws.send(sRaw));
                serverWs.send(text);
                return;
              }

              if (mode === "local") {
                if (frame.method === "remotes.list") {
                  reply({
                    local_name: "Work PC",
                    remotes: [
                      {
                        id: REMOTE_ID,
                        name: "Home Studio",
                        computer_id: "comp-home-studio",
                        device_id: REMOTE_DEVICE_ID,
                        added_at: now - 3600_000,
                        last_connected_at: now - 60_000,
                      },
                    ],
                  });
                  return;
                }
                serverWs?.send(text);
                return;
              }

              // Simulated remote computer responses at API level 67.
              switch (frame.method) {
                case "connect.status":
                  reply({
                    status: { linked: true, relay: "online", devices: [] },
                    server: { version: "0.1.0", api_level: 67, min_app_level: 1 },
                  });
                  break;
                case "devices.list":
                  reply({
                    devices: [
                      {
                        id: "dev-remote-1",
                        name: "Work PC",
                        connect_device_id: REMOTE_DEVICE_ID,
                        created_at: 1000,
                        last_seen_at: 2000,
                      },
                    ],
                  });
                  break;
                case "companies.list":
                  reply({
                    companies: [
                      { id: REMOTE_COMPANY_ID, name: "Home Co", created_at: 1, updated_at: 1 },
                    ],
                  });
                  break;
                case "tasks.list":
                  reply({ tasks: [remoteTask] });
                  break;
                case "tasks.get":
                  reply({ task: remoteTask });
                  break;
                case "tasks.comments":
                  reply({ comments: [] });
                  break;
                case "agents.list":
                case "agents.archived":
                case "agents.deleted":
                  reply({ agents: [] });
                  break;
                case "projects.list":
                  reply({ projects: [] });
                  break;
                case "teams.list":
                  reply({ teams: [] });
                  break;
                case "runs.list":
                  reply({ runs: [] });
                  break;
                case "approvals.list":
                  reply({
                    approvals:
                      frame.params?.status === "pending" && remoteApproval.status !== "pending"
                        ? []
                        : [remoteApproval],
                  });
                  break;
                case "approvals.get":
                  reply({ approval: remoteApproval });
                  break;
                case "approvals.decide":
                  remoteApproval = {
                    ...remoteApproval,
                    status: frame.params?.decision === "approved" ? "approved" : "rejected",
                    decided_by: "user",
                    decided_at: Date.now(),
                  };
                  reply({ approval: remoteApproval });
                  break;
                case "trackers.list":
                  reply({ integrations: [remoteIntegration] });
                  break;
                case "trackers.test":
                  if (!frame.params?.integration_id) {
                    fail("conflict", "Do this on the computer itself.");
                  } else {
                    reply({
                      id: "ws-linear-1",
                      name: "Acme Engineering",
                      viewer_label: "owner@acme.test",
                    });
                  }
                  break;
                case "trackers.sync_now":
                case "trackers.create":
                case "trackers.update":
                case "trackers.delete":
                  fail("conflict", "Do this on the computer itself.");
                  break;
                case "trackers.links_list":
                  reply({
                    links: {
                      [REMOTE_TASK_ID]: [
                        {
                          integration_id: "tr-linear-remote",
                          kind: "linear",
                          integration_name: "Engineering Linear",
                          external_id: "lin-rem-1",
                          external_key: "ENG-99",
                          external_url: "https://linear.app/acme/issue/ENG-99",
                          external_status: "In Progress",
                          sync_state:
                            remoteApproval.status === "pending" ? "pending_approval" : "synced",
                          last_synced_at: now - 60_000,
                          last_error: null,
                        },
                      ],
                    },
                  });
                  break;
                case "connectors.list":
                  reply({ connectors: [] });
                  break;
                case "connectors.presets":
                  reply({ presets: [] });
                  break;
                case "memory.list":
                  reply({ pages: [] });
                  break;
                case "memory.proposals":
                  reply({ proposals: [] });
                  break;
                case "budgets.list":
                  reply({ budgets: [] });
                  break;
                case "costs.summary":
                case "costs.by_task":
                  reply({ rows: [] });
                  break;
                case "usage.windows":
                  reply({ windows: [] });
                  break;
                case "harness.list":
                  reply({ harnesses: [] });
                  break;
                case "harness.models":
                  reply({ catalogs: [] });
                  break;
                case "inbox.list":
                  reply({ items: [], unread_count: 0, needs_count: 0 });
                  break;
                case "attachments.list":
                  reply({ attachments: [] });
                  break;
                case "routines.list":
                  reply({ routines: [] });
                  break;
                case "triggers.list":
                  reply({ triggers: [] });
                  break;
                case "fallback.cooldowns":
                  reply({ cooldowns: [] });
                  break;
                case "standalone_chat.list":
                  reply({ chats: [] });
                  break;
                case "assistants.list_threads":
                  reply({ threads: [] });
                  break;
                case "personal_skills.list":
                case "skills.list":
                  reply({ skills: [] });
                  break;
                case "openrouter.status":
                case "composio.status":
                  reply({ key: { set: false } });
                  break;
                case "openrouter.models":
                  reply({ source: "fallback", models: [] });
                  break;
                case "openrouter.waiting":
                  reply({ agents: [] });
                  break;
                case "voice.status":
                  reply({
                    mode: "off",
                    provider: "openai_compatible",
                    api_key_set: false,
                    whisper_detected: false,
                    ready: false,
                    checks: [],
                    model_presets: [],
                  });
                  break;
                case "chat.status":
                  reply({ channels: [] });
                  break;
                case "browser.status":
                  reply({
                    status: "missing",
                    ready: false,
                    message: "No Chromium-based browser detected.",
                    warnings: [],
                    config: { max_concurrent_pages: 4, idle_shutdown_secs: 600, updated_at: 0 },
                    profiles: [],
                    active_sessions: [],
                  });
                  break;
                case "browser.config_get":
                  reply({
                    config: { max_concurrent_pages: 4, idle_shutdown_secs: 600, updated_at: 0 },
                  });
                  break;
                case "browser.policy_get":
                  reply({
                    policy: {
                      allow_localhost: false,
                      allowed_domains: [],
                      blocked_domains: [],
                      approval_policy: "consequential_writes",
                      updated_at: 0,
                    },
                  });
                  break;
                case "browser.sessions":
                  reply({ sessions: [] });
                  break;
                case "update.status":
                  reply({
                    mode: "notify",
                    running: "0.25.1",
                    phase: { state: "idle" },
                    runs_going: 0,
                    can_update: true,
                    checked_at: 1,
                    result: "Up to date.",
                    whats_new_unseen: false,
                  });
                  break;
                case "operator.config_get":
                  reply({
                    config: {
                      enabled: false,
                      adapter: null,
                      model: null,
                      effort: null,
                      max_turns_per_hour: 20,
                    },
                    adapters: [],
                    turns_last_hour: 0,
                  });
                  break;
                case "ui_blocks.list":
                  reply([]);
                  break;
                default:
                  reply({});
              }
            });
          });

          const auditRemote = async (stage: string, targetWidth = true) => {
            await page.evaluate(() => document.fonts.ready);
            await assertScreenLayout(page, `${tag}-${stage}`, { ...size, isPhone }, { targetWidth });
            await page.screenshot({
              path: info.outputPath(`${tag}-${stage}.png`),
              animations: "disabled",
            });
          };

          await page.reload();
          if (isPhone) {
            await page
              .getByRole("button", { name: "More", exact: true })
              .filter({ visible: true })
              .click();
            await page.getByRole("menuitem", { name: "Home Studio" }).click();
          } else {
            const switcher = page.getByRole("button", { name: "Switch computer" });
            await expect(switcher).toBeVisible();
            await switcher.click();
            await page.getByRole("menuitem", { name: "Home Studio" }).click();
            await expect(page.getByRole("button", { name: "Switch computer" })).toHaveText(
              "Home Studio",
            );
          }
          await expect(page.getByRole("button", { name: "Switch company" })).toContainText(
            "Home Co",
          );

          // Settings → Tools & integrations → Project trackers on remote computer.
          await openSection(page, isPhone, "Settings");
          await page
            .getByRole("navigation", { name: "Settings sections" })
            .getByRole("link", { name: /^Tools & integrations/ })
            .click();
          const card = page.getByTestId("trackers-settings-card");
          await expect(card.getByTestId("trackers-remote-notice")).toBeVisible();
          await expect(card.getByRole("button", { name: /Connect tracker/i })).toHaveCount(0);

          const row = card.getByTestId("tracker-row-tr-linear-remote");
          await expect(row.getByRole("button", { name: /Sync now/i })).toBeDisabled();
          await row.getByRole("button", { name: /^Test$/i }).click();
          await expect(row).toContainText("Verified Acme Engineering");
          await row.getByRole("button", { name: /View mappings/i }).click();
          const editor = row.getByTestId("tracker-editor-tr-linear-remote");
          await expect(editor).toContainText("Engineering");
          await expect(editor.getByRole("button", { name: /Save settings/i })).toHaveCount(0);
          await expect(editor.getByRole("button", { name: /Remove tracker/i })).toHaveCount(0);
          await auditRemote("settings-trackers", false);

          // Task detail panel on remote computer: Sync now disabled, approval link works, decision succeeds remotely.
          await openSection(page, isPhone, "Tasks");
          await page.getByRole("link", { name: /Remote tracked task/ }).click();
          const detailPanel = page.getByTestId("task-tracker-panel");
          await expect(detailPanel).toBeVisible();
          await expect(detailPanel.getByRole("button", { name: /Sync now/i })).toBeDisabled();
          await expect(detailPanel).toContainText("Manual sync runs on this computer itself.");
          await auditRemote("task-detail");

          await detailPanel.getByRole("link", { name: /Review in Approvals/i }).click();
          await expect(page.getByTestId("tracker-write-card")).toContainText("ENG-99");
          await page.getByRole("button", { name: /^Approve$/i }).click();
          await page.getByRole("button", { name: /Confirm approval/i }).click();
          await expect(page.getByText(/Sent the update to Linear \(ENG-99\)/)).toBeVisible();

          watch.assertClean();
        } finally {
          await server.stop();
          server.cleanup();
        }
      });
    }
  }
}
