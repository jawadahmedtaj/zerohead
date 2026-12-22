import { execFileSync, spawn, type ChildProcess } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { expect, test, type Page } from "@playwright/test";
import { assertScreenLayout, rpc, watchPage } from "./helpers";
import {
  FAKE_AGENT_BIN,
  REPO_ROOT,
  ZEROHEAD_BIN,
  startZeroheadServer,
  type RunningServer,
} from "./server";

const GOOD_KEY = ["made", "up", "operator", "openrouter", "e2e", "key"].join("-");
const EXE = process.platform === "win32" ? ".exe" : "";
const STANDIN_BIN = path.join(REPO_ROOT, "target", "debug", "examples", `openrouter_standin${EXE}`);
const BUILD_ENV = { ...process.env, CARGO_BUILD_JOBS: "4", TMPDIR: "/tmp" };

interface CspViolationRecord {
  url: string;
  directive: string;
  blocked: string;
  source: string;
}

async function startOpenRouterStandin(): Promise<{ url: string; stop: () => Promise<void> }> {
  execFileSync(
    "cargo",
    [
      "build",
      "-p",
      "zerohead-connectors",
      "--features",
      "test-support",
      "--example",
      "openrouter_standin",
    ],
    { cwd: REPO_ROOT, stdio: "inherit", env: BUILD_ENV },
  );
  execFileSync(
    "cargo",
    ["build", "-p", "zerohead", "--features", "test-openrouter", "-p", "zerohead-fake-agent"],
    { cwd: REPO_ROOT, stdio: "inherit", env: BUILD_ENV },
  );
  const child: ChildProcess = spawn(STANDIN_BIN, [GOOD_KEY], {
    stdio: ["ignore", "pipe", "inherit"],
  });
  const url = await new Promise<string>((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error("openrouter_standin did not start")), 20_000);
    let buffer = "";
    child.stdout?.on("data", (chunk: Buffer) => {
      buffer += chunk.toString("utf8");
      const line = buffer.split("\n").find((l) => l.startsWith("LISTENING "));
      if (line) {
        clearTimeout(timer);
        resolve(line.slice("LISTENING ".length).trim());
      }
    });
    child.once("exit", () => reject(new Error("openrouter_standin exited early")));
  });
  return {
    url,
    stop: async () => {
      if (child.exitCode !== null) return;
      await new Promise<void>((resolve) => {
        child.once("exit", () => resolve());
        child.kill("SIGTERM");
        setTimeout(() => {
          child.kill("SIGKILL");
          resolve();
        }, 3_000);
      });
    },
  };
}

/**
 * Enforces the exact strict hosted Connect CSP (`connect/src/hosted-app.ts`) on the isolated test
 * server's `index.html` and verifies zero `securitypolicyviolation` events across every document.
 */
async function installConnectCspCheck(page: Page, webDir: string, baseUrl: string) {
  const nonce = "operatorc2nonce12345";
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
  if (patched === original && !original.includes(nonce)) {
    throw new Error("Could not patch CSP meta tag in test webDir/index.html");
  }
  fs.writeFileSync(indexPath, patched, "utf8");

  const accumulated: CspViolationRecord[] = [];
  await page.exposeFunction("__recordOperatorCspViolation", (entry: CspViolationRecord) => {
    accumulated.push(entry);
  });

  await page.addInitScript((expectedNonce: string) => {
    // Mirror `web/src/main.tsx` hosted build behavior so Radix scroll-lock `<style>` elements
    // carry the page's CSP nonce when testing strict hosted Connect CSP against `web/dist`.
    (window as unknown as { __webpack_nonce__?: string }).__webpack_nonce__ = expectedNonce;
    (window as unknown as { __operatorCspViolations: CspViolationRecord[] }).__operatorCspViolations =
      [];
    document.addEventListener("securitypolicyviolation", (e) => {
      const entry = {
        url: window.location.pathname,
        directive: e.violatedDirective,
        blocked: e.blockedURI,
        source: e.sourceFile,
      };
      (
        window as unknown as { __operatorCspViolations: CspViolationRecord[] }
      ).__operatorCspViolations.push(entry);
      const record = (
        window as unknown as {
          __recordOperatorCspViolation?: (v: CspViolationRecord) => void;
        }
      ).__recordOperatorCspViolation;
      if (record) record(entry);
    });
  }, nonce);

  return {
    async assertNoCspViolations(surface: string) {
      const hasMeta = await page.evaluate(() =>
        Boolean(document.querySelector('meta[http-equiv="Content-Security-Policy"]')),
      );
      expect(hasMeta, `Missing CSP meta tag on ${surface}`).toBe(true);
      const docViolations = await page.evaluate(
        () =>
          (
            window as unknown as {
              __operatorCspViolations?: CspViolationRecord[];
            }
          ).__operatorCspViolations ?? [],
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

async function assertMobileOperatorTargets(page: Page, surface: string, selectors: string[]) {
  const audit = await page.evaluate((sels: string[]) => {
    const overflow = document.documentElement.scrollWidth - window.innerWidth;
    const small: Array<{ sel: string; text: string; width: number; height: number }> = [];
    let checked = 0;
    for (const sel of sels) {
      for (const el of Array.from(document.querySelectorAll(sel))) {
        const rect = el.getBoundingClientRect();
        if (rect.width === 0 || rect.height === 0) continue;
        checked += 1;
        if (rect.height < 43.5 || rect.width < 43.5) {
          small.push({
            sel,
            text: (el.textContent ?? el.getAttribute("aria-label") ?? "").trim().slice(0, 40),
            width: Math.round(rect.width),
            height: Math.round(rect.height),
          });
        }
      }
    }
    return { overflow, checked, small };
  }, selectors);

  expect(audit.overflow, `Horizontal overflow on ${surface}`).toBeLessThanOrEqual(1);
  expect(audit.checked, `No visible targets matched on ${surface}`).toBeGreaterThan(0);
  expect(audit.small, `Mobile targets < 44px on ${surface}: ${JSON.stringify(audit.small)}`).toEqual(
    [],
  );
}

const DESIGNS = ["classic", "alpine"] as const;
const SCHEMES = ["light", "dark"] as const;
const SIZES = [
  { name: "desktop", width: 1280, height: 800, isPhone: false },
  { name: "mobile", width: 390, height: 844, isPhone: true },
] as const;

let sharedStandin: Awaited<ReturnType<typeof startOpenRouterStandin>> | null = null;
let sharedServer: RunningServer | null = null;
let sharedOperatorPiPath: string | null = null;
let sharedDeviceToken: string | null = null;
let sharedDeviceId: string | null = null;

test.describe.serial("Phase 2 Operator UI matrix (Classic/Alpine × light/dark × desktop/mobile + Connect CSP)", () => {
  test.beforeAll(async () => {
    test.setTimeout(180_000);
    sharedStandin = await startOpenRouterStandin();
    sharedServer = await startZeroheadServer({
      program: ZEROHEAD_BIN,
      connectHarnesses: false,
      env: { ZEROHEAD_TEST_OPENROUTER_URL: sharedStandin.url },
    });
    sharedOperatorPiPath = path.join(sharedServer.homeDir, `operator-pi${EXE}`);
    fs.copyFileSync(FAKE_AGENT_BIN, sharedOperatorPiPath);
    fs.chmodSync(sharedOperatorPiPath, 0o755);
  });

  test.afterAll(async () => {
    await sharedServer?.stop();
    sharedServer?.cleanup();
    await sharedStandin?.stop();
  });

  for (const design of DESIGNS) {
    for (const scheme of SCHEMES) {
      for (const vp of SIZES) {
        test(`${design} × ${scheme} × ${vp.name} (${vp.width}x${vp.height}): Settings #operator, local Ctrl/Cmd+K, Home toggle, Operator streaming + apply + promote + Spending`, async ({
          browser,
        }) => {
          test.setTimeout(90_000);
          const server = sharedServer!;
          const context = await browser.newContext({
            viewport: { width: vp.width, height: vp.height },
            colorScheme: scheme,
            reducedMotion: "reduce",
          });
          const page = await context.newPage();
          const watch = watchPage(page);
          watch.setAllowedHost(new URL(server.baseUrl).host);
          const cspCheck = await installConnectCspCheck(page, server.webDir, server.baseUrl);

          const wsSent: string[] = [];
          page.on("websocket", (ws) => {
            ws.on("framesent", (frame) => wsSent.push(String(frame.payload)));
          });

          try {
            // Pair once on cell 1 (pairing codes are single-use), then reuse the isolated device token.
            if (!sharedDeviceToken) {
              await page.goto(`${server.baseUrl}/pair#code=${server.pairingCode}`);
              await expect(page.getByLabel("Company name")).toBeVisible({ timeout: 15_000 });
              const creds = await page.evaluate(() => ({
                token: localStorage.getItem("zerohead.device_token"),
                deviceId: localStorage.getItem("zerohead.device_id"),
              }));
              sharedDeviceToken = creds.token;
              sharedDeviceId = creds.deviceId;
            } else {
              await page.goto(`${server.baseUrl}/`);
              await page.evaluate(
                ({ token, deviceId }) => {
                  localStorage.setItem("zerohead.device_token", token);
                  if (deviceId) localStorage.setItem("zerohead.device_id", deviceId);
                },
                { token: sharedDeviceToken, deviceId: sharedDeviceId },
              );
            }

            await page.evaluate(
              ({ designChoice, schemeChoice }) => {
                if (designChoice === "alpine") {
                  localStorage.setItem("zerohead.design", "alpine");
                } else {
                  localStorage.removeItem("zerohead.design");
                }
                localStorage.setItem("zerohead.theme", schemeChoice);
              },
              { designChoice: design, schemeChoice: scheme },
            );

            // Create a fresh isolated company for this matrix cell.
            const companyLabel = `Op ${design} ${scheme} ${vp.name}`;
            const created = await rpc<{ company: { id: string } }>(page, "companies.create", {
              name: companyLabel,
            });
            const companyId = created.company.id;
            await page.evaluate((cid) => {
              localStorage.setItem("zerohead.active_company_id", cid);
            }, companyId);

            // Connect operator-pi (1.7.0) and install OpenRouter key via stand-in.
            await rpc(page, "harness.connect", {
              harness: "pi",
              path: sharedOperatorPiPath!,
            });
            await rpc(page, "openrouter.set_key", { api_key: GOOD_KEY });

            // Seed one agent, one routine, and one memory page for local Ctrl/Cmd+K checks.
            const madeAgent = await rpc<{ agent: { id: string } }>(page, "agents.create", {
              company_id: companyId,
              name: "Ada",
              title: "Lead Engineer",
              adapter: "pi",
              adapter_config: { provider: "openrouter", model: "openrouter/vendor/model" },
              trust: "trusted",
              paused: true,
            });
            await rpc(page, "routines.create", {
              company_id: companyId,
              agent_id: madeAgent.agent.id,
              title: "Morning check",
              instructions: "Summarize overnight status",
              schedule: { kind: "daily", at: "09:00" },
              time_zone: "UTC",
              notify: "only_when_needed",
            });
            await rpc(page, "memory.write", {
              company_id: companyId,
              path: "knowledge/runbook.md",
              content: "# Release Runbook\n\nCheck staging before tagging.\n",
            });

            // 1. Settings → Tools & integrations #operator anchor + local save.
            await page.goto(`${server.baseUrl}/settings/tools#operator`);
            const operatorCard = page.getByTestId("operator-card");
            await expect(operatorCard).toBeVisible({ timeout: 15_000 });
            await expect(operatorCard).toHaveAttribute("id", "operator");

            // Verify only eligible adapter (pi) is listed and exclusions are explained.
            const exclusions = operatorCard.getByTestId("operator-exclusions");
            await exclusions.locator("summary").click();
            await expect(exclusions).toContainText("Claude Code");

            const enableBox = operatorCard.getByLabel("Enable operator");
            if (!(await enableBox.isChecked())) {
              await enableBox.check();
            }
            await operatorCard.getByLabel("Model", { exact: true }).fill("openrouter/vendor/model");
            await operatorCard.getByLabel("Effort").selectOption("medium");
            await operatorCard.getByLabel("Max turns per hour").fill("60");
            await operatorCard.getByRole("button", { name: "Save operator settings" }).click();
            await expect(operatorCard.getByRole("status")).toContainText("Operator settings saved.");

            if (vp.isPhone) {
              await assertMobileOperatorTargets(page, `settings-operator-${design}-${scheme}`, [
                "#operator button",
                "#operator select",
                "#operator input[type='text']",
                "#operator label.operator-toggle-row",
                "#operator .operator-exclusions > summary",
              ]);
            } else {
              await assertScreenLayout(page, `settings-operator-${design}-${scheme}`, vp);
            }
            await cspCheck.assertNoCspViolations(`settings-operator-${design}-${scheme}-${vp.name}`);

            // 2. Home: verify single-column quick-task dock + compact hairline Ask / Plan toggle.
            await page.goto(`${server.baseUrl}/`);
            await expect(page.getByLabel("New task")).toBeVisible({ timeout: 15_000 });
            const homeAskToggle = page.getByTestId("home-ask-plan-toggle");
            await expect(homeAskToggle).toBeVisible();
            if (vp.isPhone) {
              await assertMobileOperatorTargets(page, `home-dock-${design}-${scheme}`, [
                '[data-testid="home-ask-plan-toggle"]',
                ".dock-details",
                ".dock-send",
                ".dock-target",
              ]);
            } else {
              await assertScreenLayout(page, `home-${design}-${scheme}`, vp);
            }
            await cspCheck.assertNoCspViolations(`home-${design}-${scheme}-${vp.name}`);

            // 3. Local Ctrl/Cmd+K: fuzzy search + Pause all routines confirm-first (zero LLM calls).
            const beforeAskCount = wsSent.filter((s) => s.includes('"operator.ask"')).length;
            await page.keyboard.press("Control+k");
            const searchDialog = page.getByRole("dialog", { name: "Search workspace" });
            await expect(searchDialog).toBeVisible();
            await expect(
              searchDialog.getByRole("link", { name: /Morning check/ }),
            ).toBeVisible({ timeout: 10_000 });
            await expect(
              searchDialog.getByRole("link", { name: /Release Runbook/ }),
            ).toBeVisible();

            // Trigger Pause all routines -> confirm prompt opens -> Escape cancels without pausing.
            await searchDialog.getByRole("button", { name: /Pause all routines/ }).click();
            const pauseConfirm = searchDialog.getByTestId("pause-routines-confirm");
            await expect(pauseConfirm).toBeVisible();
            await page.keyboard.press("Escape");
            await expect(pauseConfirm).toBeHidden();
            await page.keyboard.press("Escape");
            await expect(searchDialog).toBeHidden();

            const afterLocalAskCount = wsSent.filter((s) => s.includes('"operator.ask"')).length;
            expect(afterLocalAskCount).toBe(beforeAskCount);

            // 4. Open Operator via Home Ask / Plan toggle, stream turn, apply ActionProposal via operator.apply_plan.
            await homeAskToggle.click();
            const operatorPanel = page.getByTestId("operator-panel");
            await expect(operatorPanel).toBeVisible();

            if (vp.isPhone) {
              await assertMobileOperatorTargets(page, `operator-drawer-${design}-${scheme}`, [
                '[data-testid="operator-panel"] .operator-toolbar .btn',
                '[data-testid="operator-panel"] .operator-composer input',
                '[data-testid="operator-panel"] .operator-composer button',
              ]);
            }

            await operatorPanel.getByRole("textbox").fill("Inspect company and draft a budget");
            await operatorPanel.getByRole("button", { name: "Ask" }).click();

            // Wait for completed answer + ActionProposalCard via UiBlockStream.
            const proposalCard = operatorPanel.locator('[data-kind="action_proposal"]');
            await expect(proposalCard).toBeVisible({ timeout: 25_000 });
            await expect(proposalCard).toHaveAttribute("data-waiting", "true");
            if (vp.isPhone) {
              await assertMobileOperatorTargets(page, `operator-proposal-${design}-${scheme}`, [
                '[data-kind="action_proposal"] button',
                '[data-kind="action_proposal"] label.ui-block-check-label',
              ]);
            }

            // Uncheck "Create team Studio", apply only the $15.00 company budget operation.
            await proposalCard.getByLabel(/Studio/).uncheck();
            if (design === "classic" && scheme === "light" && !vp.isPhone) {
              // Exercise intentional drift detection + explicit force_on_drift override end to end.
              await rpc(page, "budgets.set", {
                company_id: companyId,
                scope: "company",
                limit_e7: 100_000_000,
              });
              await proposalCard.getByRole("button", { name: "Apply 1 change" }).click();
              const driftBanner = proposalCard.getByTestId("proposal-drift-banner");
              await expect(driftBanner).toBeVisible({ timeout: 15_000 });
              await driftBanner.getByRole("button", { name: "Apply 1 change anyway" }).click();
            } else {
              await proposalCard.getByRole("button", { name: "Apply 1 change" }).click();
            }
            await expect(proposalCard).toHaveAttribute("data-status", "resolved", {
              timeout: 15_000,
            });
            await expect(proposalCard.getByRole("button", { name: /Apply/ })).toHaveCount(0);

            // 5. Promote into Standalone Chat (/chat/:id) and verify CSP.
            await operatorPanel.getByRole("button", { name: "Continue in Chat" }).click();
            await expect(page).toHaveURL(/\/chat\/.+/, { timeout: 15_000 });
            await expect(
              page.getByText("Operator discussion").filter({ visible: true }).first(),
            ).toBeVisible({
              timeout: 15_000,
            });
            await cspCheck.assertNoCspViolations(`chat-promoted-${design}-${scheme}-${vp.name}`);

            // 6. Spending (/budgets & /budgets/costs): explicitly labels Operator costs + CSP clean.
            await page.goto(`${server.baseUrl}/budgets`);
            await expect(page.getByTestId("operator-spend-card")).toBeVisible({ timeout: 15_000 });
            await cspCheck.assertNoCspViolations(`spending-${design}-${scheme}-${vp.name}`);

            await page.goto(`${server.baseUrl}/budgets/costs`);
            await expect(page.getByRole("rowheader", { name: "Operator", exact: true })).toBeVisible(
              { timeout: 15_000 },
            );
            await cspCheck.assertNoCspViolations(`costs-${design}-${scheme}-${vp.name}`);

            watch.assertClean();
          } finally {
            await context.close();
          }
        });
      }
    }
  }
});
