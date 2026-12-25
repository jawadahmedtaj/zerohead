import fs from "node:fs";
import path from "node:path";
import { expect, test, type Page } from "@playwright/test";
import { box } from "./chatChecks";
import { FAKE_AGENT_BIN, startZeroheadServer, type RunningServer } from "./server";
import { createAgent, rpc, watchPage, onlyCompany } from "./helpers";

async function pairAndCreateCompany(page: Page, server: RunningServer, name: string) {
  await page.goto(`${server.baseUrl}/pair#code=${server.pairingCode}`);
  await onlyCompany(page);
  await page.getByLabel("Company name").fill(name);
  await page.getByRole("button", { name: "Create company" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "All quiet." })).toBeVisible();
}

/** The chat of a new bot, Ada, on Claude Code. Its top row has the choice of tool, model and level. */
async function openAdasChat(page: Page, server: RunningServer): Promise<string> {
  await pairAndCreateCompany(page, server, "Acme");
  const agentId = await createAgent(page, { name: "Ada", title: "Engineer", command: FAKE_AGENT_BIN });
  await page.goto(`${server.baseUrl}/chats/${agentId}`);
  await expect(box(page)).toBeEnabled();
  return agentId;
}

/** On a phone the top row has no room for it, and it opens from the menu. */
const chatMenu = (page: Page) => page.locator(".chat-top").getByRole("button", { name: "More for Ada" });
async function openModelFromMenu(page: Page, said: RegExp = /^Model: /) {
  await chatMenu(page).click();
  await page.getByRole("menuitem", { name: said }).click();
}

/** What the computer kept: the choice of this chat, and that the bot itself was not changed. */
async function savedChoice(page: Page, agent_id: string) {
  const company_id = (await rpc<{ companies: { id: string }[] }>(page, "companies.list")).companies[0]!.id;
  const { chat } = await rpc<{ chat: { adapter_override?: string; model: { model?: string; effort?: string; effort_from?: string } } }>(
    page, "bot_chats.open", { company_id, agent_id },
  );
  const { agent } = await rpc<{ agent: { adapter: string; adapter_config: Record<string, unknown> } }>(page, "agents.get", { company_id, agent_id });
  expect(agent, "a choice in a chat changes nothing of the bot").toMatchObject({ adapter: "claude_code" });
  expect(Object.keys(agent.adapter_config), "a choice in a chat changes nothing of the bot").toEqual(["command"]);
  return { tool: chat.adapter_override ?? agent.adapter, model: chat.model.model, effort: chat.model.effort_from === "chat" ? chat.model.effort : undefined };
}

async function assertElementInsideViewport(page: Page, selector: string, label: string) {
  const bounds = await page.locator(selector).first().evaluate((el) => {
    const r = el.getBoundingClientRect();
    return {
      left: r.left,
      top: r.top,
      right: r.right,
      bottom: r.bottom,
      width: r.width,
      height: r.height,
      vw: window.innerWidth,
      vh: window.innerHeight,
    };
  });
  expect(bounds.width, `${label}: non-zero width`).toBeGreaterThan(20);
  expect(bounds.height, `${label}: non-zero height`).toBeGreaterThan(16);
  expect(bounds.left, `${label}: left >= 0`).toBeGreaterThanOrEqual(-0.5);
  expect(bounds.top, `${label}: top >= 0`).toBeGreaterThanOrEqual(-0.5);
  expect(bounds.right, `${label}: right <= vw`).toBeLessThanOrEqual(bounds.vw + 1);
  expect(bounds.bottom, `${label}: bottom <= vh`).toBeLessThanOrEqual(bounds.vh + 1);
}

test.describe("Editorial Instrument Sheet model and effort selector", () => {
  let server: RunningServer;

  test.beforeEach(async () => {
    server = await startZeroheadServer({ connectHarnesses: true });
  });

  test.afterEach(async () => {
    await server.stop();
    server.cleanup();
  });

  test("positions model and effort popovers inside viewport within centered TaskCreateSheet and handles Escape cleanly", async ({
    page,
  }) => {
    const watcher = watchPage(page);
    watcher.setAllowedHost(new URL(server.baseUrl).host);
    await page.setViewportSize({ width: 1280, height: 800 });

    await pairAndCreateCompany(page, server, "Acme");
    const agentId = await createAgent(page, {
      name: "Ada",
      title: "Engineer",
      command: FAKE_AGENT_BIN,
    });

    await page.goto(`${server.baseUrl}/tasks`);
    await page.getByRole("button", { name: "New task" }).click();
    const sheet = page.getByRole("dialog", { name: "New task" });
    await expect(sheet).toBeVisible();

    const titleInput = sheet.getByRole("textbox", { name: "Title" });
    await titleInput.fill("Keep draft safe");
    await sheet.getByLabel("Assignee").selectOption(agentId);
    await sheet.getByText("More options").click();

    // Open Model override popover inside translated centered TaskCreateSheet.
    const modelBtn = sheet.getByLabel("Model override");
    await modelBtn.click();
    const modelPopover = page.locator('[data-ums-popover="true"]');
    await expect(modelPopover).toBeVisible();
    await assertElementInsideViewport(page, '[data-ums-popover="true"]', "TaskCreateSheet Model popover");
    await assertElementInsideViewport(page, '[data-ums-popover="true"] .ems-utility-row', "TaskCreateSheet utility row");
    await assertElementInsideViewport(page, '[data-ums-popover="true"] .ems-console', "TaskCreateSheet Effort Console");

    // Escape closes ONLY the model popover, preserving the sheet & draft and restoring focus.
    await page.keyboard.press("Escape");
    await expect(modelPopover).toBeHidden();
    await expect(sheet).toBeVisible();
    await expect(titleInput).toHaveValue("Keep draft safe");
    await expect(modelBtn).toBeFocused();

    // Open Effort override popover inside translated centered TaskCreateSheet.
    const effortBtn = sheet.getByLabel("Effort override");
    await effortBtn.click();
    const effortPopover = page.locator('[data-ums-popover="true"]');
    await expect(effortPopover).toBeVisible();
    await assertElementInsideViewport(page, '[data-ums-popover="true"]', "TaskCreateSheet Effort popover");

    // Escape closes ONLY the effort popover, preserving the sheet & draft and restoring focus.
    await page.keyboard.press("Escape");
    await expect(effortPopover).toBeHidden();
    await expect(sheet).toBeVisible();
    await expect(titleInput).toHaveValue("Keep draft safe");
    await expect(effortBtn).toBeFocused();

    watcher.assertClean();
  });

  test("keeps TaskDetailPage Model override utility row (Other model…) and docked Effort Console unclipped at 1280x800", async ({
    page,
  }) => {
    const watcher = watchPage(page);
    watcher.setAllowedHost(new URL(server.baseUrl).host);
    await page.setViewportSize({ width: 1280, height: 800 });

    await pairAndCreateCompany(page, server, "Acme");
    const agentId = await createAgent(page, {
      name: "Ada",
      title: "Engineer",
      command: FAKE_AGENT_BIN,
    });
    const companies = await rpc<{ companies: { id: string }[] }>(page, "companies.list");
    const madeTask = await rpc<{ task: { id: string } }>(page, "tasks.create", {
      company_id: companies.companies[0]!.id,
      title: "Verify override popover bounds",
      assignee_agent_id: agentId,
      status: "todo",
      priority: "high",
    });

    await page.goto(`${server.baseUrl}/tasks/${madeTask.task.id}`);
    await page.locator("summary", { hasText: "Details" }).click();
    const modelBtn = page.getByLabel("Model override");
    await modelBtn.scrollIntoViewIfNeeded();
    await modelBtn.click();

    const popover = page.locator('[data-ums-popover="true"]');
    await expect(popover).toBeVisible();
    await assertElementInsideViewport(page, '[data-ums-popover="true"]', "TaskDetail Model popover");
    await assertElementInsideViewport(
      page,
      '[data-ums-popover="true"] .ems-utility-row',
      "TaskDetail utility row (Other model…)",
    );
    await assertElementInsideViewport(
      page,
      '[data-ums-popover="true"] .ems-console',
      "TaskDetail docked Effort Console",
    );

    watcher.assertClean();
  });

  test("supports Split-Cap Trigger, grouped cross-tool search, and Compact -> Full mode expansion in a bot's chat", async ({
    page,
  }) => {
    const watcher = watchPage(page);
    watcher.setAllowedHost(new URL(server.baseUrl).host);
    await page.setViewportSize({ width: 1280, height: 800 });

    const agentId = await openAdasChat(page, server);

    // Split-Cap Trigger left segment opens Full Model Sheet with readable named tabs.
    const leftCap = page.locator(".chat-top .ems-split-left");
    const rightCap = page.locator(".chat-top .ems-split-right");
    await expect(leftCap).toBeVisible();
    await expect(rightCap).toBeVisible();

    await leftCap.click();
    const popover = page.locator('[data-ums-popover="true"]');
    await expect(popover).toBeVisible();
    await expect(popover.getByRole("tab", { name: "Pinned" })).toBeVisible();
    await expect(popover.getByRole("tab", { name: "Claude" })).toBeVisible();
    await expect(popover.getByRole("tab", { name: "Codex" })).toBeVisible();

    // Tool strip overflow affordance & roving keyboard navigation:
    // If the strip overflows horizontally (5+ tools), Scroll tools right reveals OpenCode/Pi,
    // and End / ArrowLeft navigate across tabs with roving tabIndex.
    const scrollRightBtn = popover.getByRole("button", { name: "Scroll tools right" });
    if (await scrollRightBtn.isVisible()) {
      await scrollRightBtn.click();
    }
    const claudeTab = popover.getByRole("tab", { name: "Claude" });
    await claudeTab.focus();
    await page.keyboard.press("End");
    const piTab = popover.getByRole("tab", { name: "Pi", exact: true });
    await expect(piTab).toBeFocused();
    await expect(piTab).toHaveAttribute("aria-selected", "true");
    // Return to Claude tab before filter input checks.
    await page.keyboard.press("Home");
    await page.keyboard.press("ArrowRight");
    await expect(claudeTab).toHaveAttribute("aria-selected", "true");

    // Grouped cross-tool search finds models across multiple tools and uses a single
    // borderless hairline focus state (zero inner input outline, monochrome clear button).
    const filterInput = popover.getByLabel("Filter models");
    await filterInput.focus();
    await expect(filterInput).toBeFocused();
    const focusAudit = await filterInput.evaluate((input) => {
      const inputStyle = getComputedStyle(input);
      const row = input.closest<HTMLElement>(".ems-filter-row")!;
      const rowStyle = getComputedStyle(row);
      const rootTextColor = getComputedStyle(document.documentElement).color;
      return {
        outlineStyle: inputStyle.outlineStyle,
        outlineWidth: inputStyle.outlineWidth,
        rowBorderBottomColor: rowStyle.borderBottomColor,
        rowBorderBottomWidth: rowStyle.borderBottomWidth,
        rootTextColor,
      };
    });
    expect(focusAudit.outlineStyle, "filter input has no inner outline").toBe("none");
    expect(focusAudit.rowBorderBottomWidth, "filter row has a visible bottom hairline").toBe("1px");
    expect(focusAudit.rowBorderBottomColor, "filter row hairline reflects active --text").toBe(
      focusAudit.rootTextColor,
    );

    await filterInput.fill("complex");
    await expect(popover.getByRole("button", { name: "Clear filter" })).toBeVisible();
    const listbox = popover.getByRole("listbox", { name: "Model" });
    await expect(listbox.getByText("Claude", { exact: true })).toBeVisible();
    await expect(listbox.getByText("Codex", { exact: true })).toBeVisible();

    // Escape closes popover and returns focus to left split button.
    await page.keyboard.press("Escape");
    await expect(popover).toBeHidden();
    await expect(leftCap).toBeFocused();

    // Right segment opens Compact Tuning Mode and Switch model expands seamlessly to Full sheet.
    await rightCap.click();
    await expect(popover).toBeVisible();
    await expect(popover).toHaveAttribute("data-ems-density", "compact");

    // Verify aria-valuetext never duplicates Default (Medium) (Medium).
    const compactSlider = popover.getByRole("slider", { name: "Reasoning effort" });
    const initialValuetext = await compactSlider.getAttribute("aria-valuetext");
    expect(initialValuetext ?? "").not.toMatch(/\(([^)]+)\)\s*\(\1\)/);

    // Real pointer drag starting directly on visible "Low" stop button -> drag across stops -> release on "Max".
    const lowStop = popover.getByRole("button", { name: "Low", exact: true });
    const highStop = popover.getByRole("button", { name: "High", exact: true });
    const maxStop = popover.getByRole("button", { name: "Max", exact: true });
    const lowBox = (await lowStop.boundingBox())!;
    const highBox = (await highStop.boundingBox())!;
    const maxBox = (await maxStop.boundingBox())!;

    await page.mouse.move(lowBox.x + lowBox.width / 2, lowBox.y + lowBox.height / 2);
    await page.mouse.down();
    await page.mouse.move(highBox.x + highBox.width / 2, highBox.y + highBox.height / 2, { steps: 4 });
    await expect(popover.getByTestId("effort-console-active-label")).toHaveText("High");
    // While still dragging, the Split-Cap Trigger has NOT committed yet.
    await expect(rightCap).not.toContainText("High");
    await page.mouse.move(maxBox.x + maxBox.width / 2, maxBox.y + maxBox.height / 2, { steps: 4 });
    await expect(popover.getByTestId("effort-console-active-label")).toHaveText("Max");
    await page.mouse.up();
    // On release, final effort commits once as Max.
    await expect(rightCap).toContainText("Max");

    await popover.getByRole("button", { name: /Switch model/ }).click();
    await expect(popover).toHaveAttribute("data-ems-density", "full");
    await expect(popover.getByRole("listbox", { name: "Model" })).toBeVisible();

    // Hover Opus, then move mouse straight down across intervening rows into the docked Effort Console:
    // dwell protects the intended preview so clicking High applies (opus, high) atomically.
    const opusOpt = popover.getByRole("option", { name: /^Claude Opus/ });
    const opusBox = (await opusOpt.boundingBox())!;
    const consoleRegion = popover.getByRole("region", { name: "Reasoning effort" });
    const consoleHigh = consoleRegion.getByRole("button", { name: "High", exact: true });
    const consoleHighBox = (await consoleHigh.boundingBox())!;
    await page.mouse.move(opusBox.x + 60, opusBox.y + opusBox.height / 2);
    await expect(consoleRegion).toContainText("Opus");
    await page.mouse.move(consoleHighBox.x + consoleHighBox.width / 2, consoleHighBox.y + consoleHighBox.height / 2, { steps: 10 });
    await expect(consoleRegion).toContainText("Opus");
    await consoleHigh.click();
    await expect(popover).toBeHidden();
    await expect(leftCap).toContainText("Opus");
    await expect(rightCap).toContainText("High");
    await expect.poll(() => savedChoice(page, agentId)).toMatchObject({ tool: "claude_code", model: expect.stringContaining("opus"), effort: "high" });

    watcher.assertClean();
  });

  test("renders >=44x44px touch targets with zero overflow across complete full and compact mobile sheets (including Pi 7 stops)", async ({
    page,
  }) => {
    const watcher = watchPage(page);
    watcher.setAllowedHost(new URL(server.baseUrl).host);
    await page.setViewportSize({ width: 390, height: 844 });

    const agentId = await openAdasChat(page, server);

    async function auditInteractiveControls(sheetLocator: ReturnType<Page["getByRole"]>, label: string) {
      const result = await sheetLocator.evaluate((sheetEl) => {
        const els = Array.from(
          sheetEl.querySelectorAll<HTMLElement>(
            'button, a[href], input, [role="tab"], [role="option"], [role="slider"]',
          ),
        );
        const items: Array<{ name: string; tag: string; cls: string; width: number; height: number }> = [];
        for (const el of els) {
          const style = getComputedStyle(el);
          if (style.display === "none" || style.visibility === "hidden") continue;
          const r = el.getBoundingClientRect();
          if (r.width === 0 && r.height === 0) continue;
          // Skip elements scrolled fully outside the sheet viewport horizontally
          const sheetRect = sheetEl.getBoundingClientRect();
          if (r.right < sheetRect.left || r.left > sheetRect.right) continue;
          items.push({
            name:
              el.getAttribute("aria-label") ||
              el.textContent?.trim().slice(0, 40) ||
              el.getAttribute("placeholder") ||
              el.tagName.toLowerCase(),
            tag: el.tagName.toLowerCase(),
            cls: el.className?.toString().slice(0, 40) || "",
            width: r.width,
            height: r.height,
          });
        }
        return {
          items,
          scrollWidth: document.documentElement.scrollWidth,
          innerWidth: window.innerWidth,
        };
      });
      expect(result.items.length, `${label}: audited interactive controls`).toBeGreaterThan(3);
      expect(result.scrollWidth, `${label}: zero horizontal page overflow`).toBeLessThanOrEqual(
        result.innerWidth,
      );
      for (const item of result.items) {
        expect(item.name, `${label}: accessible name never '·'`).not.toBe("·");
        expect(item.width, `${label} -> ${item.name} (${item.cls}) width >= 44px`).toBeGreaterThanOrEqual(44);
        expect(item.height, `${label} -> ${item.name} (${item.cls}) height >= 44px`).toBeGreaterThanOrEqual(44);
      }
    }

    // Open Full Model Sheet on mobile and audit every visible interactive control (default view + Clear filter).
    await openModelFromMenu(page);
    const modelSheet = page.getByRole("dialog", { name: "Select model" });
    await expect(modelSheet).toBeVisible();
    await auditInteractiveControls(modelSheet, "Full mobile sheet (default)");

    // Type into filter so the Clear filter button becomes visible, then audit it too.
    const mobileFilter = modelSheet.getByLabel("Filter models");
    await mobileFilter.fill("opus");
    const clearFilterBtn = modelSheet.getByRole("button", { name: "Clear filter" });
    await expect(clearFilterBtn).toBeVisible();
    await auditInteractiveControls(modelSheet, "Full mobile sheet (filtered)");
    await clearFilterBtn.click();

    // Switch to Pi and pick a model of it (7 effort stops). The focus goes back to the menu.
    await modelSheet.getByRole("tab", { name: "Pi", exact: true }).click();
    await modelSheet.getByRole("option").nth(1).click();
    await expect(modelSheet).toBeHidden();
    await expect(chatMenu(page)).toBeFocused();
    await expect.poll(async () => (await savedChoice(page, agentId)).tool).toBe("pi");

    // 2D drag across wrapped rows on a 390px phone: drag from "Off" (row 1) down to "Max" (row 2).
    async function dragOffToMax(sheet: ReturnType<Page["getByRole"]>) {
      const offBox = (await sheet.getByRole("button", { name: "Off" }).boundingBox())!;
      const maxBox = (await sheet.getByRole("button", { name: "Max" }).boundingBox())!;
      await page.mouse.move(offBox.x + offBox.width / 2, offBox.y + offBox.height / 2);
      await page.mouse.down();
      await page.mouse.move(maxBox.x + maxBox.width / 2, maxBox.y + maxBox.height / 2, { steps: 4 });
      await expect(sheet.getByTestId("effort-console-active-label")).toHaveText("Max");
      await page.mouse.up();
      return { offBox, maxBox };
    }
    await openModelFromMenu(page, /^Model: Pi · /);
    await expect(modelSheet).toBeVisible();
    expect(await modelSheet.locator(".ems-seg").count()).toBeGreaterThanOrEqual(5);
    await auditInteractiveControls(modelSheet, "Full mobile sheet (Pi 7 stops)");
    const { offBox, maxBox } = await dragOffToMax(modelSheet);
    expect(maxBox.y, "Pi 7 stops wrap to a second row on 390px mobile").toBeGreaterThan(offBox.y + 10);
    await expect(modelSheet).toBeHidden();
    await expect.poll(() => savedChoice(page, agentId)).toMatchObject({ tool: "pi", effort: "max" });
    await chatMenu(page).click();
    await expect(page.getByRole("menuitem", { name: /^Model: Pi · .* · Max/ })).toBeVisible();
    await page.keyboard.press("Escape");

    // From 600 to 640px the split trigger has room and its choices still open as bottom sheets.
    // Compact Tuning Mode via the right Split-Cap segment: audit ALL interactive controls.
    await page.setViewportSize({ width: 620, height: 844 });
    const leftCap = page.locator(".chat-top .ems-split-left");
    const rightCap = page.locator(".chat-top .ems-split-right");
    await expect(rightCap).toContainText("Max");
    await rightCap.click();
    const effortSheet = page.getByRole("dialog", { name: "Reasoning effort" });
    await expect(effortSheet).toBeVisible();
    await auditInteractiveControls(effortSheet, "Compact mobile effort sheet (Pi 7 stops)");
    expect(await effortSheet.locator(".ems-seg").count()).toBeGreaterThanOrEqual(5);
    // It stays open while a level is saved, so the next one is a press away.
    await effortSheet.getByRole("button", { name: "Low", exact: true }).click();
    await expect.poll(async () => (await savedChoice(page, agentId)).effort).toBe("low");
    await expect(effortSheet).toBeVisible();
    await dragOffToMax(effortSheet);
    await expect.poll(async () => (await savedChoice(page, agentId)).effort).toBe("max");
    await expect(effortSheet).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(rightCap).toContainText("Max");
    await expect(rightCap).toBeFocused();

    // Detached-trigger transition: open right Split-Cap effort sheet -> Switch model -> pick
    // Claude Haiku (no effort levels -> right segment unmounts) -> focus must fall back to left cap!
    await rightCap.click();
    await expect(effortSheet).toBeVisible();
    await effortSheet.getByRole("button", { name: /Switch model/ }).click();
    await expect(modelSheet).toBeVisible();
    await modelSheet.getByRole("tab", { name: "Claude", exact: true }).click();
    await modelSheet.getByRole("option", { name: /^Claude Haiku/ }).click();
    await expect(modelSheet).toBeHidden();
    await expect(rightCap).toHaveCount(0);
    await expect(leftCap).toContainText("Haiku");
    await expect(leftCap).toBeFocused();

    watcher.assertClean();
  });

  test("passes enforced hosted Connect CSP with production nonce path, audits runtime [style] mutations, and verifies Classic/Alpine × light/dark × 4 company states", async ({
    page,
    context,
  }) => {
    const watcher = watchPage(page);
    const origin = new URL(server.baseUrl).origin;
    watcher.setAllowedHost(new URL(server.baseUrl).host);

    // Grant local-network-access only to this isolated loopback test origin so route interception
    // never blocks WebSocket pairing on Chromium.
    try {
      await context.grantPermissions(["local-network-access"], { origin });
    } catch {
      // Older Chromium builds that do not expose this permission ignore it cleanly.
    }

    // Exact Connect CSP policy from connect/src/hosted-app.ts::contentSecurityPolicy(origin, nonce).
    const nonce = "zh-e2e-connect-nonce-7f4a2c";
    const wsOrigin = origin.replace(/^http/, "ws");
    const connectCsp = [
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
      "frame-ancestors 'none'",
      "object-src 'none'",
    ].join("; ");

    // Mirror connect/src/hosted-app.ts + web/vite.config.ts hosted HTML transform on the test's
    // isolated webDir copy: strip the local meta CSP and inject `<meta name="csp-nonce">`.
    const indexPath = path.join(server.webDir, "index.html");
    const origHtml = fs.readFileSync(indexPath, "utf8");
    const hostedHtml = origHtml
      .replace(/\s*<meta\s+http-equiv="Content-Security-Policy"[^>]*>/i, "")
      .replace(/(<meta charset="UTF-8"\s*\/>)/i, `$1\n    <meta name="csp-nonce" content="${nonce}" />`);
    expect(hostedHtml).not.toBe(origHtml);
    fs.writeFileSync(indexPath, hostedHtml, "utf8");

    // Enforce the exact Connect CSP as a real HTTP response header on document requests.
    await page.route(`${origin}/**`, async (route) => {
      const req = route.request();
      if (req.resourceType() === "document") {
        const resp = await route.fetch();
        const headers = { ...resp.headers(), "content-security-policy": connectCsp };
        await route.fulfill({ response: resp, headers });
        return;
      }
      await route.continue();
    });

    interface CspViolation {
      url: string;
      directive: string;
      blocked: string;
      source: string;
      sample: string;
    }
    interface StyleMutation {
      phase: string;
      tag: string;
      role: string;
      cls: string;
      value: string | null;
      isEms: boolean;
      isMenu: boolean;
    }
    interface InjectedStyleTag {
      phase: string;
      nonceAttr: string | null;
      nonceProp: string;
      preview: string;
    }

    const cspViolations: CspViolation[] = [];
    await page.exposeFunction("__zhRecordCspViolation", (v: CspViolation) => {
      cspViolations.push(v);
    });

    await page.addInitScript(() => {
      const w = window as unknown as {
        __zhPhase: string;
        __zhStyleMutations: StyleMutation[];
        __zhInjectedStyles: InjectedStyleTag[];
        __zhRecordCspViolation?: (v: CspViolation) => void;
      };
      w.__zhPhase = "boot";
      w.__zhStyleMutations = [];
      w.__zhInjectedStyles = [];

      document.addEventListener("securitypolicyviolation", (e) => {
        w.__zhRecordCspViolation?.({
          url: window.location.pathname,
          directive: e.violatedDirective,
          blocked: e.blockedURI,
          source: e.sourceFile,
          sample: e.sample,
        });
      });

      const recordElementStyle = (el: Element) => {
        const val = el.getAttribute("style");
        if (val === null) return;
        const cls = typeof el.className === "string" ? el.className : "";
        w.__zhStyleMutations.push({
          phase: w.__zhPhase,
          tag: el.tagName.toLowerCase(),
          role: el.getAttribute("role") ?? "",
          cls: cls.slice(0, 80),
          value: val,
          isEms: cls.includes("ems-") || el.hasAttribute("data-ums-popover"),
          isMenu: el.hasAttribute("data-radix-focus-guard") || el.closest("[data-radix-popper-content-wrapper]") !== null,
        });
      };

      const obs = new MutationObserver((records) => {
        for (const rec of records) {
          if (rec.type === "attributes" && rec.attributeName === "style" && rec.target instanceof Element) {
            recordElementStyle(rec.target);
          } else if (rec.type === "childList") {
            for (const node of Array.from(rec.addedNodes)) {
              if (node instanceof HTMLStyleElement) {
                w.__zhInjectedStyles.push({
                  phase: w.__zhPhase,
                  nonceAttr: node.getAttribute("nonce"),
                  nonceProp: node.nonce || "",
                  preview: (node.textContent ?? "").slice(0, 120),
                });
              } else if (node instanceof Element) {
                recordElementStyle(node);
                for (const styleEl of Array.from(node.querySelectorAll("style"))) {
                  w.__zhInjectedStyles.push({
                    phase: w.__zhPhase,
                    nonceAttr: styleEl.getAttribute("nonce"),
                    nonceProp: styleEl.nonce || "",
                    preview: (styleEl.textContent ?? "").slice(0, 120),
                  });
                }
                for (const styled of Array.from(node.querySelectorAll("[style]"))) {
                  recordElementStyle(styled);
                }
              }
            }
          }
        }
      });
      obs.observe(document, {
        subtree: true,
        childList: true,
        attributes: true,
        attributeFilter: ["style"],
      });
    });

    const setPhase = async (phase: string) => {
      await page.evaluate((p) => {
        (window as unknown as { __zhPhase: string }).__zhPhase = p;
      }, phase);
    };

    // 1. Mobile lifecycle under enforced Connect CSP: open -> interact -> close -> reopen
    //    for BOTH Full Model Sheet and Compact Tuning Sheet.
    await page.setViewportSize({ width: 390, height: 844 });
    await openAdasChat(page, server);

    // Reset audit buffers right before exercising the selector so any baseline page boot is separated.
    const resetAudit = () =>
      page.evaluate(() => {
        const w = window as unknown as {
          __zhStyleMutations: StyleMutation[];
          __zhInjectedStyles: InjectedStyleTag[];
        };
        w.__zhStyleMutations = [];
        w.__zhInjectedStyles = [];
      });
    await resetAudit();

    // On a phone: from the menu of the chat, pick, reopen, and close with Escape. The menu places
    // itself with inline styles, so here only what it does not draw is held to none.
    const fullSheet = page.getByRole("dialog", { name: "Select model" });
    await setPhase("phone-open-1");
    await openModelFromMenu(page);
    await expect(fullSheet).toBeVisible();
    await expect(page.getByRole("menu")).toHaveCount(0);
    expect(
      await page.evaluate(() => [document.body.getAttribute("style"), getComputedStyle(document.body).overflow]),
      "scroll lock uses static CSS, never body.style",
    ).toEqual([null, "hidden"]);
    await fullSheet.getByLabel("Filter models").fill("sonnet");
    await fullSheet.getByRole("option", { name: /^Claude Sonnet/ }).first().click();
    await expect(fullSheet).toBeHidden();
    await expect(chatMenu(page)).toBeFocused();
    await setPhase("phone-reopen-2");
    await openModelFromMenu(page, /^Model: .*Sonnet/);
    await expect(fullSheet).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(fullSheet).toBeHidden();
    await expect(chatMenu(page)).toBeFocused();
    expect(
      await page.evaluate(() => [document.body.getAttribute("style"), getComputedStyle(document.body).pointerEvents]),
    ).toEqual([null, "auto"]);
    const phoneAudit = await page.evaluate(() => {
      const w = window as unknown as { __zhStyleMutations: StyleMutation[]; __zhInjectedStyles: InjectedStyleTag[] };
      return [...w.__zhStyleMutations.filter((one) => !one.isMenu), ...w.__zhInjectedStyles];
    });
    expect(phoneAudit, "the sheets of a phone set no style of their own").toEqual([]);

    // Between a phone and a desktop both sheets open from the split trigger, with no menu before them.
    await page.setViewportSize({ width: 620, height: 844 });
    const leftCap = page.locator(".chat-top .ems-split-left");
    const rightCap = page.locator(".chat-top .ems-split-right");
    await expect(leftCap).toBeVisible();
    await resetAudit();

    // Full Mobile Sheet cycle 1: open -> verify static CSS :modal scroll lock -> interact -> close
    await setPhase("full-open-1");
    await leftCap.click();
    await expect(fullSheet).toBeVisible();
    const bodyWhileFullOpen = await page.evaluate(() => ({
      styleAttr: document.body.getAttribute("style"),
      overflow: getComputedStyle(document.body).overflow,
    }));
    expect(bodyWhileFullOpen.styleAttr, "scroll lock uses static CSS, never body.style").toBeNull();
    expect(bodyWhileFullOpen.overflow, "body scroll locked via :has(dialog.ems-sheet:modal)").toBe("hidden");

    await setPhase("full-interact-1");
    await fullSheet.getByLabel("Filter models").fill("opus");
    await expect(fullSheet.getByRole("button", { name: "Clear filter" })).toBeVisible();
    await fullSheet.getByRole("button", { name: "Clear filter" }).click();
    await fullSheet.getByRole("option", { name: /^Claude Opus/ }).click();
    await expect(fullSheet).toBeHidden();
    await expect(leftCap).toContainText("Opus");
    await expect(leftCap).toBeFocused();

    // Body scroll/pointer restoration check after Full Sheet close
    const bodyAfterFullClose = await page.evaluate(() => ({
      styleAttr: document.body.getAttribute("style"),
      pointerEvents: getComputedStyle(document.body).pointerEvents,
      overflow: getComputedStyle(document.body).overflow,
    }));
    expect(bodyAfterFullClose.styleAttr).toBeNull();
    expect(bodyAfterFullClose.pointerEvents).not.toBe("none");
    expect(bodyAfterFullClose.overflow).not.toBe("hidden");

    // Full Mobile Sheet cycle 2: reopen -> close via Escape -> verify focus & body restoration
    await setPhase("full-reopen-2");
    await leftCap.click();
    await expect(fullSheet).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(fullSheet).toBeHidden();
    await expect(leftCap).toBeFocused();

    // Compact Tuning Sheet cycle 1: open -> verify scroll lock -> pointer click High -> close -> reopen -> Escape
    await setPhase("compact-open-1");
    await rightCap.click();
    const compactSheet = page.getByRole("dialog", { name: "Reasoning effort" });
    await expect(compactSheet).toBeVisible();
    const bodyWhileCompactOpen = await page.evaluate(() => ({
      styleAttr: document.body.getAttribute("style"),
      overflow: getComputedStyle(document.body).overflow,
    }));
    expect(bodyWhileCompactOpen.styleAttr).toBeNull();
    expect(bodyWhileCompactOpen.overflow).toBe("hidden");

    await setPhase("compact-interact-1");
    await compactSheet.getByRole("button", { name: "High", exact: true }).click();
    await expect(rightCap).toContainText("High");
    await page.keyboard.press("Escape");
    await expect(compactSheet).toBeHidden();
    await expect(rightCap).toBeFocused();

    await setPhase("compact-reopen-2");
    await rightCap.click();
    await expect(compactSheet).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(compactSheet).toBeHidden();
    await expect(rightCap).toBeFocused();

    const bodyAfterCompactClose = await page.evaluate(() => ({
      styleAttr: document.body.getAttribute("style"),
      pointerEvents: getComputedStyle(document.body).pointerEvents,
      overflow: getComputedStyle(document.body).overflow,
    }));
    expect(bodyAfterCompactClose.styleAttr).toBeNull();
    expect(bodyAfterCompactClose.pointerEvents).not.toBe("none");
    expect(bodyAfterCompactClose.overflow).not.toBe("hidden");

    // Audit all recorded CSP violations, [style] mutations, and injected <style> tags (ZERO exemptions!).
    const audit = await page.evaluate(() => {
      const w = window as unknown as {
        __zhStyleMutations: StyleMutation[];
        __zhInjectedStyles: InjectedStyleTag[];
      };
      return {
        styleMutations: w.__zhStyleMutations,
        injectedStyles: w.__zhInjectedStyles,
      };
    });

    expect(cspViolations, `Connect CSP violations: ${JSON.stringify(cspViolations)}`).toEqual([]);
    expect(
      audit.styleMutations,
      `Zero runtime [style] mutations permitted during Full/Compact mobile sheets: ${JSON.stringify(audit.styleMutations)}`,
    ).toEqual([]);
    expect(
      audit.injectedStyles,
      `Zero runtime <style> injections permitted during Full/Compact mobile sheets: ${JSON.stringify(audit.injectedStyles)}`,
    ).toEqual([]);

    console.log(
      JSON.stringify({
        cspAudit: {
          violations: cspViolations.length,
          styleMutations: audit.styleMutations.length,
          injectedStyleTags: audit.injectedStyles.length,
          bodyWhileFullOpen,
          bodyAfterFullClose,
          bodyWhileCompactOpen,
          bodyAfterCompactClose,
        },
      }),
    );

    // 2. Classic & Alpine × light & dark × desktop (1280×800) & mobile (390×844) × 4 company states
    //    (quiet, working, needs, stopped) visual & token matrix verification.
    const matrixResults: Array<{
      viewport: string;
      design: string;
      theme: string;
      state: string;
      ok: boolean;
    }> = [];

    for (const vp of [
      { name: "desktop", width: 1280, height: 800 },
      { name: "mobile", width: 390, height: 844 },
    ] as const) {
      await page.setViewportSize({ width: vp.width, height: vp.height });
      if (vp.name === "desktop") await leftCap.click();
      else await openModelFromMenu(page);
      const surface =
        vp.name === "desktop"
          ? page.locator('[data-ums-popover="true"]')
          : page.getByRole("dialog", { name: "Select model" });
      await expect(surface).toBeVisible();

      for (const design of ["classic", "alpine"] as const) {
        for (const theme of ["light", "dark"] as const) {
          for (const state of ["quiet", "working", "needs", "stopped"] as const) {
            const metrics = await surface.evaluate(
              (el, [d, t, s]) => {
                document.documentElement.dataset.design = d;
                document.documentElement.dataset.theme = t;
                document.documentElement.setAttribute("data-agents-state", s);
                const r = el.getBoundingClientRect();
                const cs = getComputedStyle(el);
                const rootCs = getComputedStyle(document.documentElement);
                const lightToken = rootCs.getPropertyValue("--light").trim();
                const consoleEl = el.querySelector<HTMLElement>(".ems-console");
                const consoleBg = consoleEl ? getComputedStyle(consoleEl).backgroundColor : "";
                const surfaceStyleAttr = el.getAttribute("style");
                const childInlineStyles = Array.from(el.querySelectorAll("[style]")).map((n) => ({
                  cls: typeof n.className === "string" ? n.className : "",
                  style: n.getAttribute("style"),
                }));
                return {
                  left: r.left,
                  top: r.top,
                  right: r.right,
                  bottom: r.bottom,
                  vw: window.innerWidth,
                  vh: window.innerHeight,
                  overflowX: document.documentElement.scrollWidth > window.innerWidth,
                  boxShadow: cs.boxShadow,
                  bg: cs.backgroundColor,
                  consoleBg,
                  lightToken,
                  surfaceStyleAttr,
                  childInlineStyles,
                };
              },
              [design, theme, state] as const,
            );

            expect(metrics.overflowX, `${vp.name}/${design}/${theme}/${state}: zero horizontal overflow`).toBe(false);
            expect(metrics.boxShadow, `${vp.name}/${design}/${theme}/${state}: zero drop shadow`).toBe("none");
            expect(metrics.surfaceStyleAttr, `${vp.name}/${design}/${theme}/${state}: zero inline style`).toBeNull();
            expect(
              metrics.childInlineStyles,
              `${vp.name}/${design}/${theme}/${state}: zero inline styles on sheet descendants`,
            ).toEqual([]);
            expect(metrics.left, `${vp.name}/${design}/${theme}/${state}: left >= 0`).toBeGreaterThanOrEqual(-0.5);
            expect(metrics.top, `${vp.name}/${design}/${theme}/${state}: top >= 0`).toBeGreaterThanOrEqual(-0.5);
            expect(metrics.right, `${vp.name}/${design}/${theme}/${state}: right <= vw`).toBeLessThanOrEqual(
              metrics.vw + 1,
            );
            expect(metrics.bottom, `${vp.name}/${design}/${theme}/${state}: bottom <= vh`).toBeLessThanOrEqual(
              metrics.vh + 1,
            );
            expect(metrics.bg, `${vp.name}/${design}/${theme}/${state}: opaque surface`).not.toBe(
              "rgba(0, 0, 0, 0)",
            );
            expect(metrics.consoleBg, `${vp.name}/${design}/${theme}/${state}: stepped console surface`).not.toBe(
              metrics.bg,
            );

            matrixResults.push({ viewport: vp.name, design, theme, state, ok: true });
          }
        }
      }

      await page.keyboard.press("Escape");
      await expect(surface).toBeHidden();
    }

    expect(matrixResults).toHaveLength(32); // 2 viewports × 2 designs × 2 themes × 4 company states
    expect(cspViolations, `Connect CSP violations after 32-cell matrix: ${JSON.stringify(cspViolations)}`).toEqual([]);

    watcher.assertClean();
  });

  test("handles nested mobile Model & Effort sheets inside TaskCreateSheet with zero selector style mutations, clean Escape isolation, and backdrop dismissal", async ({
    page,
  }) => {
    const watcher = watchPage(page);
    watcher.setAllowedHost(new URL(server.baseUrl).host);
    await page.setViewportSize({ width: 390, height: 844 });

    await pairAndCreateCompany(page, server, "Acme");
    const agentId = await createAgent(page, {
      name: "Ada",
      title: "Engineer",
      command: FAKE_AGENT_BIN,
    });

    await page.goto(`${server.baseUrl}/tasks`);
    await page.getByRole("button", { name: "New task" }).click();
    const taskSheet = page.getByRole("dialog", { name: "New task" });
    await expect(taskSheet).toBeVisible();

    const titleInput = taskSheet.getByRole("textbox", { name: "Title" });
    await titleInput.fill("Keep mobile draft safe");
    await taskSheet.getByLabel("Assignee").selectOption(agentId);
    await taskSheet.getByText("More options").click();

    // Start observing AFTER the parent Radix TaskCreateSheet is already open so baseline parent
    // mutations are separated from any mutations caused by our selector sheets.
    await page.evaluate(() => {
      const w = window as unknown as {
        __nestedStyleMutations: Array<{ tag: string; cls: string; value: string | null }>;
        __nestedInjectedStyles: string[];
      };
      w.__nestedStyleMutations = [];
      w.__nestedInjectedStyles = [];
      const obs = new MutationObserver((records) => {
        for (const rec of records) {
          if (rec.type === "attributes" && rec.attributeName === "style" && rec.target instanceof Element) {
            w.__nestedStyleMutations.push({
              tag: rec.target.tagName.toLowerCase(),
              cls: typeof rec.target.className === "string" ? rec.target.className.slice(0, 60) : "",
              value: rec.target.getAttribute("style"),
            });
          } else if (rec.type === "childList") {
            for (const node of Array.from(rec.addedNodes)) {
              if (node instanceof HTMLStyleElement) {
                w.__nestedInjectedStyles.push((node.textContent ?? "").slice(0, 80));
              } else if (node instanceof Element) {
                if (node.getAttribute("style") !== null) {
                  w.__nestedStyleMutations.push({
                    tag: node.tagName.toLowerCase(),
                    cls: typeof node.className === "string" ? node.className.slice(0, 60) : "",
                    value: node.getAttribute("style"),
                  });
                }
                for (const s of Array.from(node.querySelectorAll("style"))) {
                  w.__nestedInjectedStyles.push((s.textContent ?? "").slice(0, 80));
                }
                for (const styled of Array.from(node.querySelectorAll("[style]"))) {
                  w.__nestedStyleMutations.push({
                    tag: styled.tagName.toLowerCase(),
                    cls: typeof styled.className === "string" ? styled.className.slice(0, 60) : "",
                    value: styled.getAttribute("style"),
                  });
                }
              }
            }
          }
        }
      });
      obs.observe(document, { subtree: true, childList: true, attributes: true, attributeFilter: ["style"] });
    });

    // Nested Model override mobile sheet: open -> filter -> Escape closes ONLY nested sheet, preserving draft.
    const modelBtn = taskSheet.getByLabel("Model override");
    await modelBtn.scrollIntoViewIfNeeded();
    await modelBtn.click();
    const modelSheet = page.getByRole("dialog", { name: "Select model" });
    await expect(modelSheet).toBeVisible();
    await modelSheet.getByLabel("Filter models").fill("sonnet");
    await page.keyboard.press("Escape");
    await expect(modelSheet).toBeHidden();
    await expect(taskSheet).toBeVisible();
    await expect(titleInput).toHaveValue("Keep mobile draft safe");
    await expect(modelBtn).toBeFocused();

    // Nested Effort override mobile sheet: open -> pick High -> Escape -> reopen -> backdrop click dismiss.
    const effortBtn = taskSheet.getByLabel("Effort override");
    await effortBtn.scrollIntoViewIfNeeded();
    await effortBtn.click();
    const effortSheet = page.getByRole("dialog", { name: "Reasoning effort" });
    await expect(effortSheet).toBeVisible();
    await effortSheet.getByRole("button", { name: "High", exact: true }).click();
    await page.keyboard.press("Escape");
    await expect(effortSheet).toBeHidden();
    await expect(taskSheet).toBeVisible();
    await expect(titleInput).toHaveValue("Keep mobile draft safe");
    await expect(effortBtn).toContainText("High");
    await expect(effortBtn).toBeFocused();

    // Reopen Effort sheet and dismiss by clicking the ::backdrop area above the bottom sheet.
    await effortBtn.click();
    await expect(effortSheet).toBeVisible();
    await page.mouse.click(195, 24);
    await expect(effortSheet).toBeHidden();
    await expect(taskSheet).toBeVisible();
    await expect(effortBtn).toBeFocused();

    // Audit mobile TaskCreateSheet reset control ("Reset override to default") has strict >=44x44 raw box.
    const createResetBtn = taskSheet.getByRole("button", { name: "Reset override to default" });
    await createResetBtn.scrollIntoViewIfNeeded();
    const createResetBox = await createResetBtn.boundingBox();
    expect(createResetBox, "Reset override to default visible").not.toBeNull();
    expect(createResetBox!.width, "TaskCreateSheet reset width >= 44").toBeGreaterThanOrEqual(44);
    expect(createResetBox!.height, "TaskCreateSheet reset height >= 44").toBeGreaterThanOrEqual(44);

    // Close TaskCreateSheet, open a TaskDetailPage on mobile, set an override, and audit "Clear override" >= 44x44.
    const companies = await rpc<{ companies: { id: string }[] }>(page, "companies.list");
    const madeTask = await rpc<{ task: { id: string } }>(page, "tasks.create", {
      company_id: companies.companies[0]!.id,
      title: "Mobile task reset target audit",
      assignee_agent_id: agentId,
      status: "todo",
      priority: "high",
      model_override: "sonnet",
    });

    const nestedAudit = await page.evaluate(() => {
      const w = window as unknown as {
        __nestedStyleMutations: Array<{ tag: string; cls: string; value: string | null }>;
        __nestedInjectedStyles: string[];
      };
      return {
        styleMutations: w.__nestedStyleMutations,
        injectedStyles: w.__nestedInjectedStyles,
      };
    });
    expect(
      nestedAudit.styleMutations,
      `Nested mobile sheets caused zero [style] mutations: ${JSON.stringify(nestedAudit.styleMutations)}`,
    ).toEqual([]);
    expect(
      nestedAudit.injectedStyles,
      `Nested mobile sheets caused zero <style> injections: ${JSON.stringify(nestedAudit.injectedStyles)}`,
    ).toEqual([]);

    await page.goto(`${server.baseUrl}/tasks/${madeTask.task.id}`);
    await page.locator("summary", { hasText: "Details" }).click();
    const detailClearBtn = page.getByRole("button", { name: "Clear override" });
    await detailClearBtn.scrollIntoViewIfNeeded();
    const detailClearBox = await detailClearBtn.boundingBox();
    expect(detailClearBox, "TaskDetailPage Clear override visible").not.toBeNull();
    expect(detailClearBox!.width, "TaskDetailPage Clear override width >= 44").toBeGreaterThanOrEqual(44);
    expect(detailClearBox!.height, "TaskDetailPage Clear override height >= 44").toBeGreaterThanOrEqual(44);

    watcher.assertClean();
  });
});
