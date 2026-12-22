import fs from "node:fs";
import path from "node:path";
import { expect, test, type Page } from "@playwright/test";
import { assertScreenLayout, rpc, watchPage } from "./helpers";
import { startZeroheadServer } from "./server";

/**
 * Writes a tiny executable stub harness into `dir` that:
 * - Answers `--version` and `auth` for `zerohead harness connect`
 * - In company runs (`ZEROHEAD_MCP_URL` + `ZEROHEAD_MCP_TOKEN` set), calls `present_ui` via MCP
 * - In Standalone Chat (`ZEROHEAD_MCP_URL` unset), returns fenced `zerohead-ui` JSON blocks
 */
function writeUiBlockStubScript(dir: string, agentId: string): string {
  const scriptPath = path.join(dir, "ui-block-stub.mjs");
  const nodeBin = process.execPath;
  const source = `#!${nodeBin}
import fs from "node:fs";

const args = process.argv.slice(2);
if (args.includes("--version")) {
  console.log("claude 1.0.0");
  process.exit(0);
}
if (args[0] === "auth") {
  console.log(JSON.stringify({ loggedIn: true }));
  process.exit(0);
}

const prompt = fs.readFileSync(0, "utf8");
let mcpUrl = process.env.ZEROHEAD_MCP_URL || null;
let mcpAuth = process.env.ZEROHEAD_MCP_TOKEN ? "Bearer " + process.env.ZEROHEAD_MCP_TOKEN : null;
const mcpIdx = args.indexOf("--mcp-config");
if (mcpIdx >= 0 && args[mcpIdx + 1]) {
  const cfg = JSON.parse(fs.readFileSync(args[mcpIdx + 1], "utf8"));
  const srv = cfg.mcpServers && cfg.mcpServers.zerohead;
  if (srv) {
    mcpUrl = srv.url || mcpUrl;
    mcpAuth = (srv.headers && (srv.headers.Authorization || srv.headers.authorization)) || mcpAuth;
  }
}

async function callPresentUi(block, waitForOwner = false) {
  const res = await fetch(mcpUrl, {
    method: "POST",
    headers: {
      "content-type": "application/json",
      authorization: mcpAuth,
    },
    body: JSON.stringify({
      jsonrpc: "2.0",
      id: 1,
      method: "tools/call",
      params: {
        name: "present_ui",
        arguments: { block, wait_for_owner: waitForOwner },
      },
    }),
  });
  if (!res.ok) {
    throw new Error("MCP call failed: " + res.status);
  }
}

if (mcpUrl && mcpAuth) {
  if (prompt.includes("E2E_WORK_TASK")) {
    await callPresentUi({
      kind: "decision_card",
      title: "Choose rollout region",
      summary: "Select the target cluster for deployment.",
      fields: [
        {
          input: "single_choice",
          key: "region",
          label: "Target region",
          options: [
            { value: "us", label: "US East", hint: "Lowest latency" },
            { value: "eu", label: "EU Central", hint: "GDPR zone" },
          ],
          default_value: null,
          required: true,
        },
        {
          input: "toggle",
          key: "canary",
          label: "Enable 10% canary",
          default_value: true,
        },
      ],
      submit_label: "Confirm region",
    }, true);

    await callPresentUi({
      kind: "action_proposal",
      title: "Spin up QA team",
      rationale: "Dedicated QA before launch.",
      operations: [
        {
          op: "create_team",
          name: "QA",
          parent_team_id: null,
          manager_agent_id: ${JSON.stringify(agentId)},
        },
      ],
      impact_notes: [],
    }, false);

    await callPresentUi({
      kind: "metric_table",
      title: "Wide benchmark matrix",
      columns: ["Service Component", "Region Cluster", "P50 Latency", "P99 Latency", "Monthly Cost"],
      rows: [
        ["Gateway Edge Proxy", "us-east-1-primary", "12.4ms", "41.8ms", "$142.00"],
        ["Worker Queue Pool", "eu-central-1-main", "18.1ms", "63.2ms", "$219.50"],
      ],
      footnote: "Measured over 24h rolling window.",
    }, false);

    await callPresentUi({
      kind: "checklist_card",
      title: "Launch checklist",
      items: [
        { label: "Verify staging health", checked: false, note: "All green" },
        { label: "Tag release commit", checked: true, note: null },
      ],
      interactive: true,
    }, false);

    console.log(JSON.stringify({
      type: "result",
      subtype: "success",
      is_error: false,
      result: "Prepared rollout cards for review.",
      session_id: "sess-work",
    }));
  } else if (prompt.includes("E2E_ASSISTANT_THREAD")) {
    await callPresentUi({
      kind: "entity_snapshot",
      title: "Live team overview",
      refs: [{ kind: "agent", id: ${JSON.stringify(agentId)} }],
    }, false);

    await callPresentUi({
      kind: "metric_table",
      title: "Assistant summary",
      columns: ["Metric", "Value"],
      rows: [["Open tasks", "1"]],
      footnote: null,
    }, false);

    console.log(JSON.stringify({
      type: "result",
      subtype: "success",
      is_error: false,
      result: "Here is the live overview.",
      session_id: "sess-assist",
    }));
  } else {
    console.log(JSON.stringify({
      type: "result",
      subtype: "success",
      is_error: false,
      result: "Acknowledged.",
      session_id: "sess-other",
    }));
  }
  process.exit(0);
}

// Standalone Chat (no MCP): emit non-mutating zerohead-ui fenced cards.
const chatCards = [
  "Here is your local checklist and latency table.",
  "\`\`\`zerohead-ui",
  JSON.stringify({
    kind: "metric_table",
    title: "Standalone latency matrix",
    columns: ["Endpoint Path", "Environment", "P50 Latency", "P99 Latency", "Error Rate"],
    rows: [["/api/v1/checkout/confirm", "production-primary", "14.2ms", "52.9ms", "0.01%"]],
    footnote: "Local measurement",
  }),
  "\`\`\`",
  "\`\`\`zerohead-ui",
  JSON.stringify({
    kind: "checklist_card",
    title: "Standalone steps",
    items: [
      { label: "Run local verification", checked: false, note: "Before push" },
      { label: "Check bundle size", checked: true, note: null },
    ],
    interactive: true,
  }),
  "\`\`\`",
].join("\\n");

console.log(JSON.stringify({
  type: "result",
  subtype: "success",
  is_error: false,
  result: chatCards,
  session_id: "sess-chat",
}));
`;
  fs.writeFileSync(scriptPath, source, { mode: 0o755 });
  return scriptPath;
}

/**
 * Rewrites the test's isolated `server.webDir/index.html` to enforce the exact strict Connect CSP
 * (`connect/src/hosted-app.ts`: `script-src 'self'; style-src 'self' 'nonce-...'`, no `'unsafe-inline'`,
 * no `data:` images, no `eval`) natively from the real local server without `route.fulfill`, and
 * records every `securitypolicyviolation` event fired in the page.
 */
async function installConnectCspCheck(page: Page, webDir: string) {
  const nonce = "e2etestnonce123456";
  const csp = [
    "default-src 'none'",
    "script-src 'self'",
    `style-src 'self' 'nonce-${nonce}'`,
    "img-src 'self' blob:",
    "media-src 'self' blob:",
    "font-src 'self'",
    "connect-src 'self' ws: wss:",
    "manifest-src 'self'",
    "worker-src 'self'",
    "base-uri 'none'",
    "form-action 'self'",
    "object-src 'none'",
  ].join("; ");

  const indexPath = path.join(webDir, "index.html");
  const original = fs.readFileSync(indexPath, "utf8");
  const patched = original.replace(
    /<meta\s+http-equiv="Content-Security-Policy"[^>]*>/i,
    `<meta name="csp-nonce" content="${nonce}" />\n    <meta http-equiv="Content-Security-Policy" content="${csp}" />`,
  );
  if (patched === original) {
    throw new Error("Could not patch CSP meta tag in test webDir/index.html");
  }
  fs.writeFileSync(indexPath, patched, "utf8");

  await page.addInitScript(() => {
    (window as unknown as { __cspViolations: unknown[] }).__cspViolations = [];
    document.addEventListener("securitypolicyviolation", (e) => {
      (window as unknown as { __cspViolations: unknown[] }).__cspViolations.push({
        directive: e.violatedDirective,
        blocked: e.blockedURI,
        source: e.sourceFile,
      });
    });
  });

  return {
    async assertNoCspViolations() {
      const found = await page.evaluate(
        () =>
          (
            window as unknown as {
              __cspViolations?: Array<{ directive: string; blocked: string; source: string }>;
            }
          ).__cspViolations ?? [],
      );
      expect(found, `Connect CSP violations detected: ${JSON.stringify(found)}`).toEqual([]);
    },
  };
}

async function assertMobileUiBlockMetrics(page: Page) {
  const metrics = await page.evaluate(() => {
    const docOverflow = document.documentElement.scrollWidth - window.innerWidth;
    const targets: Array<{ label: string; height: number }> = [];
    const selector = [
      ".ui-block-card button",
      ".ui-block-option",
      ".ui-block-toggle-row",
      ".ui-block-check-item",
      ".ui-block-details > summary",
    ].join(", ");
    for (const el of Array.from(document.querySelectorAll(selector))) {
      const rect = el.getBoundingClientRect();
      if (rect.width === 0 || rect.height === 0) continue;
      targets.push({
        label: (el.textContent ?? "").trim().slice(0, 40),
        height: Math.round(rect.height),
      });
    }
    const tableWraps = Array.from(document.querySelectorAll(".ui-block-table-wrap")).map((el) => ({
      clientWidth: el.clientWidth,
      scrollWidth: el.scrollWidth,
      overflowX: getComputedStyle(el).overflowX,
    }));
    return { docOverflow, targets, tableWraps };
  });

  expect(
    metrics.docOverflow,
    `Viewport horizontal overflow on mobile: ${metrics.docOverflow}px`,
  ).toBeLessThanOrEqual(1);
  for (const t of metrics.targets) {
    expect(
      t.height,
      `Mobile touch target "${t.label}" height ${t.height}px < 44px`,
    ).toBeGreaterThanOrEqual(44);
  }
  for (const w of metrics.tableWraps) {
    expect(["auto", "scroll"]).toContain(w.overflowX);
    expect(w.clientWidth).toBeLessThanOrEqual(390);
  }
}

async function assertAssistantsNavAbsent(page: Page, isPhone: boolean) {
  if (isPhone) {
    const navLinks = await page
      .locator("nav.bar a, nav.bar button")
      .allTextContents();
    expect(navLinks.some((t) => t.trim() === "Assistants")).toBe(false);
  } else {
    const sideLinks = await page
      .locator('aside[aria-label="Sidebar"] a')
      .allTextContents();
    expect(sideLinks.some((t) => t.trim() === "Assistants")).toBe(false);
  }
}

for (const design of ["classic", "alpine"] as const) {
  for (const colorScheme of ["light", "dark"] as const) {
    for (const isPhone of [false, true]) {
      const size = isPhone ? { width: 390, height: 844 } : { width: 1280, height: 800 };
      const label = `${design} ${colorScheme} ${size.width}x${size.height}`;

      test(`UI blocks across Tasks, Inbox, Chat, and Assistants (${label})`, async ({ page }) => {
        const server = await startZeroheadServer({ connectHarnesses: false });
        const watch = watchPage(page);
        try {
          watch.setAllowedHost(new URL(server.baseUrl).host);
          const cspCheck = await installConnectCspCheck(page, server.webDir);

          await page.setViewportSize(size);
          await page.emulateMedia({ colorScheme, reducedMotion: "reduce" });
          await page.addInitScript(
            (value) => localStorage.setItem("zerohead.design", value),
            design,
          );

          await page.goto(`${server.baseUrl}/pair#code=${server.pairingCode}`);
          await page.getByLabel("Company name").fill("Studio");
          await page.getByRole("button", { name: "Create company" }).click();
          await expect(page.getByRole("heading", { name: "All quiet." })).toBeVisible();

          await assertAssistantsNavAbsent(page, isPhone);

          const { companies } = await rpc<{ companies: { id: string }[] }>(page, "companies.list");
          const companyId = companies[0]!.id;

          // Create a work agent and an independent assistant agent.
          const { agent: workAgent } = await rpc<{ agent: { id: string } }>(page, "agents.create", {
            company_id: companyId,
            name: "Ada",
            title: "Engineer",
            adapter: "claude_code",
            adapter_config: {},
            paused: true,
          });
          const { agent: assistantAgent } = await rpc<{ agent: { id: string } }>(
            page,
            "agents.create",
            {
              company_id: companyId,
              name: "Maya",
              title: "Personal Assistant",
              adapter: "claude_code",
              adapter_config: {},
              independent: true,
              paused: true,
            },
          );

          // Connect stub claude_code harness that emits real UI blocks via MCP & zerohead-ui fences.
          const stubPath = writeUiBlockStubScript(server.homeDir, workAgent.id);
          await rpc(page, "harness.connect", { harness: "claude_code", path: stubPath });
          await rpc(page, "agents.update", {
            company_id: companyId,
            agent_id: workAgent.id,
            status: "active",
            adapter_config: { command: stubPath },
          });
          await rpc(page, "agents.update", {
            company_id: companyId,
            agent_id: assistantAgent.id,
            status: "active",
            adapter_config: { command: stubPath },
          });

          // 1. Work task emitting DecisionCard (wait_for_owner), ActionProposal, wide MetricTable, interactive ChecklistCard
          const { task } = await rpc<{ task: { id: string } }>(page, "tasks.create", {
            company_id: companyId,
            title: "E2E_WORK_TASK rollout",
            description: "E2E_WORK_TASK",
            assignee_agent_id: workAgent.id,
          });

          await expect
            .poll(async () => {
              const blocks = await rpc<Array<{ id: string }>>(page, "ui_blocks.list", {
                company_id: companyId,
                task_id: task.id,
              });
              return blocks.length;
            }, { timeout: 15_000 })
            .toBe(4);

          await page.goto(`${server.baseUrl}/tasks/${task.id}`);
          await expect(page.getByText("Choose rollout region")).toBeVisible();
          await expect(page.getByText("Spin up QA team")).toBeVisible();
          await expect(page.getByText("Wide benchmark matrix")).toBeVisible();
          await expect(page.getByText("Launch checklist")).toBeVisible();

          // One-colour rule: active DecisionCard & ActionProposal have data-waiting="true",
          // while MetricTable & ChecklistCard do NOT.
          await expect(page.locator('[data-kind="decision_card"][data-waiting="true"]')).toHaveCount(1);
          await expect(page.locator('[data-kind="action_proposal"][data-waiting="true"]')).toHaveCount(1);
          await expect(page.locator('[data-kind="metric_table"][data-waiting="true"]')).toHaveCount(0);
          await expect(page.locator('[data-kind="checklist_card"][data-waiting="true"]')).toHaveCount(0);

          if (isPhone) {
            await assertMobileUiBlockMetrics(page);
          } else {
            await assertScreenLayout(page, `tasks-${label}`, { ...size, isPhone });
          }

          // Apply ActionProposal on Tasks -> collapses to neutral stone receipt without data-waiting.
          const proposal = page.locator('[data-kind="action_proposal"]');
          await proposal.getByRole("button", { name: "Apply 1 change" }).click();
          await expect(proposal).toHaveAttribute("data-status", "resolved");
          await expect(proposal).not.toHaveAttribute("data-waiting", "true");
          await expect(proposal).toContainText("Applied 1 change");

          // Toggle ChecklistCard item on Tasks.
          const checklist = page.locator('[data-kind="checklist_card"]');
          await checklist.getByLabel(/Verify staging health/).click();
          await expect(checklist).toContainText("2 / 2");

          // 2. Inbox: waiting DecisionCard renders inside Inbox item expansion and can be submitted inline.
          await page.goto(`${server.baseUrl}/inbox`);
          const inboxDecision = page.locator('.inbox-item-expanded [data-kind="decision_card"]');
          await expect(inboxDecision).toBeVisible();
          await expect(inboxDecision).toHaveAttribute("data-waiting", "true");
          if (isPhone) {
            await assertMobileUiBlockMetrics(page);
          }
          await inboxDecision.getByLabel(/US East/).click();
          await inboxDecision.getByRole("button", { name: "Confirm region" }).click();
          await expect(
            page.locator('.inbox-item-expanded [data-kind="decision_card"][data-waiting="true"]'),
          ).toHaveCount(0);

          // 3. Standalone Chat (/chat): non-mutating MetricTable & interactive ChecklistCard.
          const createdChat = await rpc<{ chat: { id: string } }>(page, "standalone_chat.create", {
            adapter: "claude_code",
            initial_message: "Show local metrics",
          });
          await expect
            .poll(async () => {
              const blocks = await rpc<Array<{ id: string }>>(page, "standalone_chat.ui_blocks", {
                chat_id: createdChat.chat.id,
              });
              return blocks.length;
            }, { timeout: 15_000 })
            .toBe(2);

          await page.goto(`${server.baseUrl}/chat/${createdChat.chat.id}`);
          await expect(page.getByText("Standalone latency matrix")).toBeVisible();
          await expect(page.getByText("Standalone steps")).toBeVisible();
          if (isPhone) {
            await assertMobileUiBlockMetrics(page);
          }
          const chatChecklist = page.locator('[data-kind="checklist_card"]');
          await chatChecklist.getByLabel(/Run local verification/).click();
          await expect(chatChecklist).toContainText("2 / 2");

          // 4. Assistants deep link (/assistants): EntitySnapshot & MetricTable under assistant run.
          const createdThread = await rpc<{ thread: { id: string } }>(
            page,
            "assistants.create_thread",
            {
              company_id: companyId,
              agent_id: assistantAgent.id,
              message: "E2E_ASSISTANT_THREAD status",
            },
          );
          await expect
            .poll(async () => {
              const blocks = await rpc<Array<{ id: string }>>(page, "ui_blocks.list", {
                company_id: companyId,
                assistant_thread_id: createdThread.thread.id,
              });
              return blocks.length;
            }, { timeout: 15_000 })
            .toBe(2);

          await page.goto(`${server.baseUrl}/assistants/${assistantAgent.id}/${createdThread.thread.id}`);
          await expect(page.getByText("Live team overview")).toBeVisible();
          await expect(page.getByText("Assistant summary")).toBeVisible();
          if (isPhone) {
            await assertMobileUiBlockMetrics(page);
          }

          await assertAssistantsNavAbsent(page, isPhone);
          await cspCheck.assertNoCspViolations();
          watch.assertClean();
        } finally {
          await server.stop();
          server.cleanup();
        }
      });
    }
  }
}
