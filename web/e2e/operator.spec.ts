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
 * Loopback Connect CSP simulation: patches the isolated test server's `index.html` with the exact
 * hosted Connect CSP directives from `connect/src/hosted-app.ts` (with loopback `wsOrigin` and a
 * per-test nonce) and verifies zero `securitypolicyviolation` events across every document.
 */
async function installLoopbackConnectCspSimulation(page: Page, webDir: string, baseUrl: string) {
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

async function assertThemeAndViewport(
  page: Page,
  surface: string,
  design: "classic" | "alpine",
  scheme: "light" | "dark",
  vp: { width: number; height: number },
) {
  const state = await page.evaluate(() => {
    const root = document.documentElement;
    const bodyStyle = window.getComputedStyle(document.body);
    const parseRgb = (css: string): [number, number, number] | null => {
      const m = css.match(/rgba?\(\s*(\d+)[,\s]+(\d+)[,\s]+(\d+)/i);
      if (!m) return null;
      return [Number(m[1]), Number(m[2]), Number(m[3])];
    };
    const relLuminance = ([r, g, b]: [number, number, number]): number => {
      const ch = [r, g, b].map((v) => {
        const s = v / 255;
        return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
      });
      return 0.2126 * ch[0]! + 0.7152 * ch[1]! + 0.0722 * ch[2]!;
    };
    const bg = parseRgb(bodyStyle.backgroundColor);
    const fg = parseRgb(bodyStyle.color);
    const bgLum = bg ? relLuminance(bg) : null;
    const fgLum = fg ? relLuminance(fg) : null;
    const contrast =
      bgLum !== null && fgLum !== null
        ? (Math.max(bgLum, fgLum) + 0.05) / (Math.min(bgLum, fgLum) + 0.05)
        : null;
    return {
      designAttr: root.getAttribute("data-design"),
      themeAttr: root.getAttribute("data-theme"),
      innerWidth: window.innerWidth,
      innerHeight: window.innerHeight,
      bgCss: bodyStyle.backgroundColor,
      fgCss: bodyStyle.color,
      bgLum,
      contrast,
    };
  });

  expect(state.innerWidth, `Viewport width mismatch on ${surface}`).toBe(vp.width);
  expect(state.innerHeight, `Viewport height mismatch on ${surface}`).toBe(vp.height);
  expect(state.themeAttr, `Expected data-theme="${scheme}" on ${surface}`).toBe(scheme);
  expect(
    state.designAttr,
    `Expected data-design="${design === "alpine" ? "alpine" : "null"}" on ${surface}`,
  ).toBe(design === "alpine" ? "alpine" : null);
  expect(state.bgLum, `Unparsed body background (${state.bgCss}) on ${surface}`).not.toBeNull();
  if (scheme === "light") {
    expect(state.bgLum!, `Expected light background luminance on ${surface}`).toBeGreaterThan(0.6);
  } else {
    expect(state.bgLum!, `Expected dark background luminance on ${surface}`).toBeLessThan(0.2);
  }
  expect(
    state.contrast ?? 0,
    `Expected >= 4.5 contrast (${state.fgCss} on ${state.bgCss}) on ${surface}`,
  ).toBeGreaterThanOrEqual(4.5);

  // Verify token-based page tints and text contrast across all four data-agents-state values
  // (working/default, quiet, needs, stopped) via CSS custom properties (no inline styles).
  const tintCheck = await page.evaluate(() => {
    const root = document.documentElement;
    const original = root.getAttribute("data-agents-state");
    const parseColor = (css: string): [number, number, number] | null => {
      const trimmed = css.trim();
      const hex = trimmed.match(/^#([0-9a-f]{6})$/i);
      if (hex) {
        const v = Number.parseInt(hex[1]!, 16);
        return [(v >> 16) & 255, (v >> 8) & 255, v & 255];
      }
      const m = trimmed.match(/rgba?\(\s*(\d+)[,\s]+(\d+)[,\s]+(\d+)/i);
      if (!m) return null;
      return [Number(m[1]), Number(m[2]), Number(m[3])];
    };
    const relLuminance = ([r, g, b]: [number, number, number]): number => {
      const ch = [r, g, b].map((v) => {
        const s = v / 255;
        return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
      });
      return 0.2126 * ch[0]! + 0.7152 * ch[1]! + 0.0722 * ch[2]!;
    };

    const results: Array<{ state: string; bg: string; fg: string; contrast: number | null }> = [];
    for (const s of ["working", "quiet", "needs", "stopped"] as const) {
      if (s === "working") root.removeAttribute("data-agents-state");
      else root.setAttribute("data-agents-state", s);
      const cs = window.getComputedStyle(root);
      const bgRaw = cs.getPropertyValue("--page");
      const fgRaw = cs.getPropertyValue("--text");
      const bg = parseColor(bgRaw);
      const fg = parseColor(fgRaw);
      const contrast =
        bg && fg
          ? (Math.max(relLuminance(bg), relLuminance(fg)) + 0.05) /
            (Math.min(relLuminance(bg), relLuminance(fg)) + 0.05)
          : null;
      results.push({ state: s, bg: bgRaw.trim(), fg: fgRaw.trim(), contrast });
    }
    if (original === null) root.removeAttribute("data-agents-state");
    else root.setAttribute("data-agents-state", original);
    return results;
  });

  for (const entry of tintCheck) {
    expect(
      entry.contrast ?? 0,
      `Expected >= 4.5 contrast for data-agents-state="${entry.state}" (${entry.fg} on ${entry.bg}) on ${surface}`,
    ).toBeGreaterThanOrEqual(4.5);
  }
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

test.describe.serial("Phase 2 Operator UI matrix (Classic/Alpine × light/dark × desktop/mobile + loopback Connect CSP simulation)", () => {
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
          const cspCheck = await installLoopbackConnectCspSimulation(
            page,
            server.webDir,
            server.baseUrl,
          );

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
            // Seed extra tasks so an unfiltered mobile command bar scrolls past the fold before Quick actions.
            if (vp.isPhone) {
              for (let i = 1; i <= 10; i += 1) {
                await rpc(page, "tasks.create", {
                  company_id: companyId,
                  title: `Backlog item ${i}`,
                });
              }
            }

            // 1. Settings → Tools & integrations #operator anchor + local save.
            await page.goto(`${server.baseUrl}/settings/tools#operator`);
            const operatorCard = page.getByTestId("operator-card");
            await expect(operatorCard).toBeVisible({ timeout: 15_000 });
            await expect(operatorCard).toHaveAttribute("id", "operator");
            await assertThemeAndViewport(
              page,
              `settings-operator-${design}-${scheme}-${vp.name}`,
              design,
              scheme,
              vp,
            );

            // Verify only eligible adapter (pi) is listed and exclusions are explained.
            const exclusions = operatorCard.getByTestId("operator-exclusions");
            await exclusions.locator("summary").click();
            await expect(exclusions).toContainText("Claude Code");

            const enableBox = operatorCard.getByLabel("Enable operator");
            if (!(await enableBox.isChecked())) {
              await enableBox.check();
            }
            await operatorCard.getByLabel("Model", { exact: true }).fill("openrouter/vendor/model");
            const effortSelect = operatorCard.getByLabel("Effort");
            await effortSelect.selectOption("medium");
            await expect(effortSelect).toHaveValue("medium");
            // fake-agent's operator harness asserts exact CLI args without `--thinking`, so reset to Default before saving.
            await effortSelect.selectOption("");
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
            await assertThemeAndViewport(
              page,
              `home-${design}-${scheme}-${vp.name}`,
              design,
              scheme,
              vp,
            );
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

            // 3. Local Ctrl/Cmd+K: real typing/filtering, keyboard nav, ambiguous multiword safety,
            //    and Pause all routines confirm-first — zero operator.ask calls throughout.
            const beforeAskCount = wsSent.filter((s) => s.includes('"operator.ask"')).length;
            await page.keyboard.press("Control+k");
            const searchDialog = page.getByRole("dialog", { name: "Search workspace" });
            await expect(searchDialog).toBeVisible();
            const searchInput = searchDialog.getByRole("searchbox");
            await expect(
              searchDialog.getByRole("link", { name: /Morning check/ }),
            ).toBeVisible({ timeout: 10_000 });
            await expect(
              searchDialog.getByRole("link", { name: /Release Runbook/ }),
            ).toBeVisible();

            if (vp.isPhone) {
              await assertMobileOperatorTargets(page, `command-bar-${design}-${scheme}`, [
                '.workspace-mode-bar input[type="search"]',
                '[data-testid="command-bar-ask-plan"]',
                '[data-command-item="true"]',
              ]);
            }

            // Type to filter local results: Morning check stays visible while Release Runbook filters out.
            await searchInput.fill("Morning");
            await expect(searchDialog.getByRole("link", { name: /Morning check/ })).toBeVisible();
            await expect(searchDialog.getByRole("link", { name: /Release Runbook/ })).toHaveCount(0);

            // Unmatched ambiguous multi-word phrase on Enter must stay strictly local (no operator.ask).
            await searchInput.fill("quarterly payroll archive");
            await expect(searchDialog.getByTestId("operator-enter-hint")).toHaveCount(0);
            await searchInput.press("Enter");
            await expect(page.getByTestId("operator-panel")).toHaveCount(0);
            await expect(searchDialog).toBeVisible();

            // Type exact memory page title and press Enter to navigate locally without inference.
            await searchInput.fill("Release Runbook");
            await expect(searchDialog.getByRole("link", { name: /Release Runbook/ })).toBeVisible();
            await searchInput.press("Enter");
            await expect(searchDialog).toBeHidden();
            await expect(page).toHaveURL(/\/memory\/page\/knowledge\/runbook\.md/);
            await expect(page.getByRole("heading", { name: "Release Runbook" })).toBeVisible({
              timeout: 15_000,
            });
            await cspCheck.assertNoCspViolations(`memory-jump-${design}-${scheme}-${vp.name}`);

            // Re-open Ctrl+K: on mobile test unfiltered long-list Pause all routines scroll-into-view;
            // on desktop filter via keyboard. Verify confirm-first, Cancel focus, Escape, and zero mutations.
            const beforePauseCount = wsSent.filter((s) => s.includes('"routines.pause"')).length;
            await page.keyboard.press("Control+k");
            const searchDialog2 = page.getByRole("dialog", { name: "Search workspace" });
            await expect(searchDialog2).toBeVisible();
            if (vp.isPhone) {
              const pauseAction = searchDialog2.getByRole("button", { name: /Pause all routines/ });
              await pauseAction.scrollIntoViewIfNeeded();
              await pauseAction.click();
            } else {
              const searchInput2 = searchDialog2.getByRole("searchbox");
              await searchInput2.fill("pause all routines");
              await searchInput2.press("Enter");
            }
            const pauseConfirm = searchDialog2.getByTestId("pause-routines-confirm");
            await expect(pauseConfirm).toBeVisible();
            const cancelPauseBtn = pauseConfirm.getByRole("button", { name: "Cancel" });
            await expect(cancelPauseBtn).toBeFocused();
            if (vp.isPhone) {
              const confirmRect = await pauseConfirm.boundingBox();
              const cancelRect = await cancelPauseBtn.boundingBox();
              expect(confirmRect, "pause confirmation bounding box missing").not.toBeNull();
              expect(cancelRect, "Cancel button bounding box missing").not.toBeNull();
              expect(confirmRect!.y).toBeGreaterThanOrEqual(0);
              expect(confirmRect!.y + confirmRect!.height).toBeLessThanOrEqual(vp.height);
              expect(cancelRect!.y).toBeGreaterThanOrEqual(0);
              expect(cancelRect!.y + cancelRect!.height).toBeLessThanOrEqual(vp.height);
              await assertMobileOperatorTargets(page, `pause-confirm-${design}-${scheme}`, [
                '[data-testid="pause-routines-confirm"] .btn',
              ]);
            }
            await page.keyboard.press("Escape");
            await expect(pauseConfirm).toBeHidden();
            await page.keyboard.press("Escape");
            await expect(searchDialog2).toBeHidden();
            expect(wsSent.filter((s) => s.includes('"routines.pause"')).length).toBe(
              beforePauseCount,
            );

            const afterLocalAskCount = wsSent.filter((s) => s.includes('"operator.ask"')).length;
            expect(afterLocalAskCount).toBe(beforeAskCount);

            // Return to Home and open Operator via the Home Ask / Plan toggle.
            await page.goto(`${server.baseUrl}/`);
            await expect(page.getByTestId("home-ask-plan-toggle")).toBeVisible({ timeout: 15_000 });
            await page.getByTestId("home-ask-plan-toggle").click();
            const operatorPanel = page.getByTestId("operator-panel");
            await expect(operatorPanel).toBeVisible();

            if (vp.isPhone) {
              await assertMobileOperatorTargets(page, `operator-drawer-${design}-${scheme}`, [
                '[data-testid="operator-panel"] .operator-toolbar .btn',
                '[data-testid="operator-panel"] .operator-composer input',
                '[data-testid="operator-panel"] .operator-composer button',
              ]);
            }

            // 4a. Deterministic streaming + Stop verification using fake-agent "hang" prompt
            //     (emits an operator.delta chunk then waits until cancelled — no sleeps, no live calls).
            await operatorPanel.getByRole("textbox").fill("hang");
            await operatorPanel.getByRole("button", { name: "Ask" }).click();
            const streamingTurn = operatorPanel.getByTestId("operator-turn-streaming");
            const stopButton = operatorPanel.getByRole("button", { name: "Stop" });
            await expect(streamingTurn).toBeVisible({ timeout: 15_000 });
            await expect(stopButton).toBeVisible();
            await expect(operatorPanel.getByTestId("operator-answer-text")).toContainText(
              "........",
              { timeout: 25_000 },
            );
            // Streamed text is visible while Stop is still active.
            await expect(stopButton).toBeVisible();
            await stopButton.click();
            await expect(operatorPanel.getByTestId("operator-turn-cancelled")).toBeVisible({
              timeout: 15_000,
            });
            await expect(operatorPanel.getByText("Stopped.", { exact: true })).toBeVisible();
            await expect(operatorPanel.getByTestId("operator-live-announcement")).toHaveText(
              "Operator response stopped.",
            );
            await expect(stopButton).toHaveCount(0);

            // Reset after stopping before proceeding to completed plan/apply/receipt and promotion.
            await operatorPanel.getByRole("button", { name: "Reset" }).click();
            await expect(operatorPanel.getByTestId("operator-turn-counter")).toContainText(
              "0 / 6 turns",
            );

            // 4b. Completed Operator turn -> ActionProposalCard via UiBlockStream -> operator.apply_plan.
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
