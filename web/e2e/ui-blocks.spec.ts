import fs from "node:fs";
import path from "node:path";
import { expect, test, type Page } from "@playwright/test";
import { assertScreenLayout, rpc, watchPage, onlyCompany } from "./helpers";
import { startZeroheadServer } from "./server";

/**
 * Writes a tiny executable local stub harness into `dir` that:
 * - Answers `--version` and `auth` for `zerohead harness connect`
 * - In company runs (`--mcp-config`), optionally waits for a local gate file so tests can
 *   verify the `working` company state and live WebSocket UI block creation without refresh,
 *   then calls `present_ui` via local MCP
 * - In Standalone Chat (no MCP), returns fenced `zerohead-ui` JSON blocks
 */
function writeUiBlockStubScript(dir: string, agentId: string, gateFile: string): string {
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
  const payload = await res.json();
  if (payload.error) {
    throw new Error("MCP JSON-RPC error: " + JSON.stringify(payload.error));
  }
  if (payload.result && payload.result.isError) {
    throw new Error("MCP tool error: " + JSON.stringify(payload.result));
  }
}

async function waitForGate(filePath) {
  const deadline = Date.now() + 20000;
  while (!fs.existsSync(filePath) && Date.now() < deadline) {
    await new Promise((r) => setTimeout(r, 50));
  }
}

if (mcpUrl && mcpAuth) {
  if (prompt.includes("E2E_WORK_TASK")) {
    await waitForGate(${JSON.stringify(gateFile)});

    await callPresentUi({
      kind: "decision_card",
      title: "Choose rollout region for cluster_production_east_primary_superlongtoken_2026",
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
        {
          input: "text",
          key: "notes",
          label: "Rollout notes",
          placeholder: "Optional rollout notes",
          multiline: true,
          max_len: 200,
          required: false,
        },
      ],
      submit_label: "Confirm region",
    }, true);

    await callPresentUi({
      kind: "action_proposal",
      title: "Spin up QA team and hire reviewer",
      rationale: "Dedicated QA before launch.",
      operations: [
        {
          op: "create_team",
          name: "QA",
          parent_team_id: null,
          manager_agent_id: ${JSON.stringify(agentId)},
        },
        {
          op: "create_agent",
          name: "Lin",
          role: "QA Reviewer",
          adapter: "claude_code",
          model: null,
          effort: null,
          manager_agent_id: ${JSON.stringify(agentId)},
          team_id: null,
          instructions: "Review all launch checks carefully.",
          paused: false,
        },
      ],
      impact_notes: [
        "Creates team QA and requests approval to hire Lin for deployment_cluster_superlongidentifier_check.",
      ],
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
        {
          label: "Verify staging health on release_pipeline_unspaced_identifier_01",
          checked: false,
          note: "All green",
        },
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

interface CspViolationRecord {
  url: string;
  directive: string;
  blocked: string;
  source: string;
}

/**
 * Rewrites the test's isolated `server.webDir/index.html` to enforce the exact strict Connect CSP
 * (`connect/src/hosted-app.ts`: `script-src 'self'; style-src 'self' 'nonce-...'`, exact
 * `connect-src 'self' <ws-origin>`, no `'unsafe-inline'`, no `data:` images, no `eval`) natively
 * from the real local server without `route.fulfill`, and accumulates every
 * `securitypolicyviolation` across ALL navigations via `exposeFunction`.
 */
async function installConnectCspCheck(page: Page, webDir: string, baseUrl: string) {
  const nonce = "e2etestnonce123456";
  const wsOrigin = new URL(baseUrl).origin.replace(/^http/, "ws");
  const csp = [
    "default-src 'none'",
    "script-src 'self'",
    `style-src 'self' 'nonce-${nonce}'`,
    "img-src 'self' blob:",
    "media-src 'self' blob:",
    "font-src 'self'",
    `connect-src 'self' ${wsOrigin}`,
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

  const accumulated: CspViolationRecord[] = [];
  await page.exposeFunction("__recordUiBlockCspViolation", (entry: CspViolationRecord) => {
    accumulated.push(entry);
  });

  await page.addInitScript(() => {
    (window as unknown as { __cspViolations: CspViolationRecord[] }).__cspViolations = [];
    document.addEventListener("securitypolicyviolation", (e) => {
      const entry = {
        url: window.location.pathname,
        directive: e.violatedDirective,
        blocked: e.blockedURI,
        source: e.sourceFile,
      };
      (window as unknown as { __cspViolations: CspViolationRecord[] }).__cspViolations.push(entry);
      const record = (
        window as unknown as {
          __recordUiBlockCspViolation?: (v: CspViolationRecord) => void;
        }
      ).__recordUiBlockCspViolation;
      if (record) record(entry);
    });
  });

  return {
    async assertNoCspViolations(surface: string) {
      const docViolations = await page.evaluate(
        () =>
          (
            window as unknown as {
              __cspViolations?: CspViolationRecord[];
            }
          ).__cspViolations ?? [],
      );
      expect(
        docViolations,
        `Connect CSP violations on ${surface}: ${JSON.stringify(docViolations)}`,
      ).toEqual([]);
      expect(
        accumulated,
        `Accumulated Connect CSP violations through ${surface}: ${JSON.stringify(accumulated)}`,
      ).toEqual([]);
    },
  };
}

interface MobileMetricsExpectation {
  minTargets: number;
  requiredSelectors: string[];
  minTables?: number;
}

/**
 * Verifies actual clickable targets (labels, links, buttons, inputs, textareas, summaries — never
 * just wrapper `<li>` containers) have BOTH width and height `>= 44px`, asserts expected controls
 * are non-empty so checks cannot pass vacuously, and verifies horizontal-scroll safety on tables
 * and zero viewport overflow on mobile (`390×844`).
 */
async function assertMobileUiBlockMetrics(
  page: Page,
  surface: string,
  expected: MobileMetricsExpectation,
) {
  const metrics = await page.evaluate((requiredSelectors: string[]) => {
    const docOverflow = document.documentElement.scrollWidth - window.innerWidth;
    const targets: Array<{
      tag: string;
      cls: string;
      label: string;
      width: number;
      height: number;
    }> = [];
    const selector = [
      ".ui-block-card button",
      "label.ui-block-option",
      "label.ui-block-toggle-row",
      "label.ui-block-check-label",
      "a.ui-block-receipt-link",
      "a.ui-block-row-link",
      ".ui-block-details > summary",
      "input.ui-block-input",
      "textarea.ui-block-textarea",
    ].join(", ");
    for (const el of Array.from(document.querySelectorAll(selector))) {
      const rect = el.getBoundingClientRect();
      if (rect.width === 0 || rect.height === 0) continue;
      targets.push({
        tag: el.tagName.toLowerCase(),
        cls: (el as HTMLElement).className,
        label: (el.textContent ?? (el as HTMLInputElement).placeholder ?? "").trim().slice(0, 40),
        width: Math.round(rect.width),
        height: Math.round(rect.height),
      });
    }
    const selectorCounts: Record<string, number> = {};
    for (const reqSel of requiredSelectors) {
      selectorCounts[reqSel] = Array.from(document.querySelectorAll(reqSel)).filter((el) => {
        const rect = el.getBoundingClientRect();
        return rect.width > 0 && rect.height > 0;
      }).length;
    }
    const tableWraps = Array.from(document.querySelectorAll(".ui-block-table-wrap")).map((el) => ({
      clientWidth: el.clientWidth,
      scrollWidth: el.scrollWidth,
      overflowX: getComputedStyle(el).overflowX,
    }));
    return { docOverflow, targets, selectorCounts, tableWraps };
  }, expected.requiredSelectors);

  expect(
    metrics.docOverflow,
    `Viewport horizontal overflow on mobile (${surface}): ${metrics.docOverflow}px`,
  ).toBeLessThanOrEqual(1);
  expect(
    metrics.targets.length,
    `Expected at least ${expected.minTargets} visible mobile UI block controls on ${surface}, found ${metrics.targets.length}`,
  ).toBeGreaterThanOrEqual(expected.minTargets);
  for (const reqSel of expected.requiredSelectors) {
    expect(
      metrics.selectorCounts[reqSel] ?? 0,
      `Expected visible control matching "${reqSel}" on ${surface}`,
    ).toBeGreaterThanOrEqual(1);
  }
  for (const t of metrics.targets) {
    expect(
      t.width,
      `Mobile clickable target width <${t.tag} class="${t.cls}"> "${t.label}" on ${surface}: ${t.width}px < 44px`,
    ).toBeGreaterThanOrEqual(44);
    expect(
      t.height,
      `Mobile clickable target height <${t.tag} class="${t.cls}"> "${t.label}" on ${surface}: ${t.height}px < 44px`,
    ).toBeGreaterThanOrEqual(44);
  }
  if (expected.minTables !== undefined) {
    expect(
      metrics.tableWraps.length,
      `Expected at least ${expected.minTables} table wrappers on ${surface}`,
    ).toBeGreaterThanOrEqual(expected.minTables);
  }
  for (const w of metrics.tableWraps) {
    expect(["auto", "scroll"]).toContain(w.overflowX);
    expect(w.clientWidth).toBeLessThanOrEqual(390);
  }
}

async function assertAssistantsNavAbsent(page: Page, isPhone: boolean) {
  if (isPhone) {
    const nav = page.locator('nav[aria-label="Primary navigation"]');
    await expect(nav).toBeVisible();
    const navLinks = await nav.locator("a, button").allTextContents();
    expect(navLinks.length).toBeGreaterThan(0);
    expect(navLinks.some((t) => t.trim() === "Assistants")).toBe(false);
  } else {
    const nav = page.locator('nav[aria-label="Main navigation"]');
    await expect(nav).toBeVisible();
    const sideLinks = await nav.locator("a, button").allTextContents();
    expect(sideLinks.length).toBeGreaterThan(0);
    expect(sideLinks.some((t) => t.trim() === "Assistants")).toBe(false);
  }
}

for (const design of ["classic", "alpine"] as const) {
  for (const colorScheme of ["light", "dark"] as const) {
    for (const isPhone of [false, true]) {
      const size = isPhone ? { width: 390, height: 844 } : { width: 1280, height: 800 };
      const label = `${design} ${colorScheme} ${size.width}x${size.height}`;

      test(`UI blocks across Tasks, Inbox, Chat, Assistants, and all 4 states (${label})`, async ({
        page,
      }) => {
        const server = await startZeroheadServer({ connectHarnesses: false });
        const watch = watchPage(page);
        try {
          watch.setAllowedHost(new URL(server.baseUrl).host);
          const cspCheck = await installConnectCspCheck(page, server.webDir, server.baseUrl);
          const gateFile = path.join(server.homeDir, "release-work.flag");

          await page.setViewportSize(size);
          await page.emulateMedia({ colorScheme, reducedMotion: "reduce" });
          await page.addInitScript(
            (value) => localStorage.setItem("zerohead.design", value),
            design,
          );

          await page.goto(`${server.baseUrl}/pair#code=${server.pairingCode}`);
          await onlyCompany(page);
          await page.getByLabel("Company name").fill("Studio");
          await page.getByRole("button", { name: "Create company" }).click();
          await expect(page.getByRole("heading", { name: "All quiet." })).toBeVisible();

          // Company state 1: quiet
          await expect(page.locator("html")).toHaveAttribute("data-agents-state", "quiet");
          await assertAssistantsNavAbsent(page, isPhone);
          await cspCheck.assertNoCspViolations("home-quiet");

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

          // Connect local stub claude_code harness that emits real UI blocks via MCP & zerohead-ui fences.
          const stubPath = writeUiBlockStubScript(server.homeDir, workAgent.id, gateFile);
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

          // 1. Work task: open /tasks/:id while run is actively waiting on gateFile ->
          //    verifies company state 2 (`working`) AND live WebSocket block creation without refresh!
          const { task } = await rpc<{ task: { id: string } }>(page, "tasks.create", {
            company_id: companyId,
            title: "E2E_WORK_TASK rollout",
            description: "E2E_WORK_TASK",
            assignee_agent_id: workAgent.id,
          });

          await page.goto(`${server.baseUrl}/tasks/${task.id}`);
          await expect(page.locator("html")).toHaveAttribute("data-agents-state", "working", {
            timeout: 15_000,
          });
          await cspCheck.assertNoCspViolations("tasks-working");

          // Release the stub run without navigating or reloading — blocks must appear LIVE via WS.
          fs.writeFileSync(gateFile, "go", "utf8");

          await expect(
            page.getByText(/Choose rollout region for cluster_production_east_primary/),
          ).toBeVisible({ timeout: 15_000 });
          await expect(page.getByText("Spin up QA team and hire reviewer")).toBeVisible();
          await expect(page.getByText("Review all launch checks carefully.")).toBeVisible();
          await expect(page.getByText("Wide benchmark matrix")).toBeVisible();
          await expect(page.getByText("Launch checklist")).toBeVisible();

          // One-colour rule: active DecisionCard & ActionProposal have data-waiting="true",
          // while MetricTable & ChecklistCard do NOT.
          await expect(page.locator('[data-kind="decision_card"][data-waiting="true"]')).toHaveCount(1);
          await expect(page.locator('[data-kind="action_proposal"][data-waiting="true"]')).toHaveCount(1);
          await expect(page.locator('[data-kind="metric_table"][data-waiting="true"]')).toHaveCount(0);
          await expect(page.locator('[data-kind="checklist_card"][data-waiting="true"]')).toHaveCount(0);

          if (isPhone) {
            await assertMobileUiBlockMetrics(page, "tasks-active", {
              minTargets: 8,
              requiredSelectors: [
                ".ui-block-card button",
                "label.ui-block-option",
                "label.ui-block-toggle-row",
                "label.ui-block-check-label",
                "textarea.ui-block-textarea",
              ],
              minTables: 1,
            });
          } else {
            await assertScreenLayout(page, `tasks-${label}`, { ...size, isPhone });
          }

          // Apply ActionProposal on Tasks -> collapses to neutral stone receipt with clickable
          // receipt links AND requests a hire approval -> company state 3 (`needs`)!
          const proposal = page.locator('[data-kind="action_proposal"]');
          await proposal.getByRole("button", { name: "Apply 2 changes" }).click();
          await expect(proposal).toHaveAttribute("data-status", "resolved");
          await expect(proposal).not.toHaveAttribute("data-waiting", "true");
          await expect(proposal).toContainText("Applied 1 change");
          await expect(proposal).toContainText("1 approval requested");
          await expect(proposal.locator("a.ui-block-receipt-link")).toHaveCount(2);

          // Company state 3: needs (from pending hire approval)
          await expect(page.locator("html")).toHaveAttribute("data-agents-state", "needs", {
            timeout: 10_000,
          });

          if (isPhone) {
            // Re-check mobile touch targets now that collapsed receipt links (including short "QA")
            // & Details summary exist.
            await assertMobileUiBlockMetrics(page, "tasks-receipt", {
              minTargets: 6,
              requiredSelectors: [
                "a.ui-block-receipt-link",
                ".ui-block-details > summary",
                "textarea.ui-block-textarea",
                "label.ui-block-check-label",
              ],
              minTables: 1,
            });
          }

          // Toggle ChecklistCard item via UI, then verify live WS update from an out-of-band RPC
          // without any page refresh.
          const checklist = page.locator('[data-kind="checklist_card"]');
          await checklist.getByLabel(/Verify staging health/).click();
          await expect(checklist).toContainText("2 / 2");

          const taskBlocks = await rpc<Array<{ id: string; kind: string }>>(page, "ui_blocks.list", {
            company_id: companyId,
            task_id: task.id,
          });
          const checklistId = taskBlocks.find((b) => b.kind === "checklist_card")!.id;
          await rpc(page, "ui_blocks.toggle_check", {
            company_id: companyId,
            block_id: checklistId,
            item_index: 0,
            checked: false,
          });
          await expect(checklist).toContainText("1 / 2");
          await cspCheck.assertNoCspViolations("tasks-needs");

          // 2. Inbox: waiting DecisionCard auto-expands; first click on "Hide details" must
          //    collapse it immediately, "Details" re-expands, then inline submit resolves it.
          await page.goto(`${server.baseUrl}/inbox`);
          const inboxDecision = page.locator('.inbox-item-expanded [data-kind="decision_card"]');
          await expect(inboxDecision).toBeVisible();
          await expect(inboxDecision).toHaveAttribute("data-waiting", "true");

          const decisionInboxItem = page.locator("li.inbox-item", {
            hasText: /Choose rollout region for cluster_production_east_primary/,
          });
          await decisionInboxItem.getByRole("button", { name: "Hide details" }).click();
          await expect(inboxDecision).toBeHidden();
          await decisionInboxItem.getByRole("button", { name: "Details" }).click();
          await expect(inboxDecision).toBeVisible();

          if (isPhone) {
            await assertMobileUiBlockMetrics(page, "inbox", {
              minTargets: 5,
              requiredSelectors: [
                ".ui-block-card button",
                "label.ui-block-option",
                "label.ui-block-toggle-row",
                "textarea.ui-block-textarea",
              ],
            });
          }
          await inboxDecision.getByLabel(/US East/).click();
          await inboxDecision.getByRole("button", { name: "Confirm region" }).click();
          await expect(
            page.locator('.inbox-item-expanded [data-kind="decision_card"][data-waiting="true"]'),
          ).toHaveCount(0);
          await cspCheck.assertNoCspViolations("inbox");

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
            await assertMobileUiBlockMetrics(page, "standalone-chat", {
              minTargets: 2,
              requiredSelectors: ["label.ui-block-check-label"],
              minTables: 1,
            });
          }
          const chatChecklist = page.locator('[data-kind="checklist_card"]');
          await chatChecklist.getByLabel(/Run local verification/).click();
          await expect(chatChecklist).toContainText("2 / 2");
          await cspCheck.assertNoCspViolations("standalone-chat");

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
            // EntitySnapshot renders short "Ada" link (`a.ui-block-row-link`).
            await assertMobileUiBlockMetrics(page, "assistants", {
              minTargets: 1,
              requiredSelectors: ["a.ui-block-row-link"],
              minTables: 1,
            });
          }
          await cspCheck.assertNoCspViolations("assistants");

          // Company state 4: stopped ($0.00 company budget with hard stop holds all agents).
          await rpc(page, "budgets.set", {
            company_id: companyId,
            scope: "company",
            limit_e7: 0,
            warn_percent: 80,
            hard_stop: true,
          });
          await page.goto(`${server.baseUrl}/tasks/${task.id}`);
          await expect(page.locator("html")).toHaveAttribute("data-agents-state", "stopped", {
            timeout: 15_000,
          });
          await expect(page.getByText("Wide benchmark matrix")).toBeVisible();
          if (isPhone) {
            await assertMobileUiBlockMetrics(page, "tasks-stopped", {
              minTargets: 8,
              requiredSelectors: [
                ".ui-block-card button",
                "label.ui-block-option",
                "label.ui-block-toggle-row",
                "label.ui-block-check-label",
                "textarea.ui-block-textarea",
              ],
              minTables: 1,
            });
          } else {
            await assertScreenLayout(page, `tasks-stopped-${label}`, { ...size, isPhone });
          }

          await assertAssistantsNavAbsent(page, isPhone);
          await cspCheck.assertNoCspViolations("tasks-stopped");
          watch.assertClean();
        } finally {
          await server.stop();
          server.cleanup();
        }
      });
    }
  }
}
