import { expect, test, type Page } from "@playwright/test";
import { FAKE_AGENT_BIN, startZeroheadServer, type RunningServer } from "./server";
import { createAgent, rpc, watchPage } from "./helpers";

async function pairAndCreateCompany(page: Page, server: RunningServer, name: string) {
  await page.goto(`${server.baseUrl}/pair#code=${server.pairingCode}`);
  await expect(page.getByText("Create your first company")).toBeVisible();
  await page.getByLabel("Company name").fill(name);
  await page.getByRole("button", { name: "Create company" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "All quiet." })).toBeVisible();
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

  test("supports Split-Cap Trigger, grouped cross-tool search, and Compact -> Full mode expansion in Standalone Chat", async ({
    page,
  }) => {
    const watcher = watchPage(page);
    watcher.setAllowedHost(new URL(server.baseUrl).host);
    await page.setViewportSize({ width: 1280, height: 800 });

    await page.goto(`${server.baseUrl}/pair#code=${server.pairingCode}`);
    await expect(page.getByText("Create your first company")).toBeVisible();
    await page.goto(`${server.baseUrl}/chat`);

    // Split-Cap Trigger left segment opens Full Model Sheet with readable named tabs.
    const leftCap = page.locator(".ems-split-left");
    const rightCap = page.locator(".ems-split-right");
    await expect(leftCap).toBeVisible();
    await expect(rightCap).toBeVisible();

    await leftCap.click();
    const popover = page.locator('[data-ums-popover="true"]');
    await expect(popover).toBeVisible();
    await expect(popover.getByRole("tab", { name: "Pinned" })).toBeVisible();
    await expect(popover.getByRole("tab", { name: "Claude" })).toBeVisible();
    await expect(popover.getByRole("tab", { name: "Codex" })).toBeVisible();

    // Grouped cross-tool search finds models across multiple tools and uses a single
    // borderless hairline focus state (zero inner input outline, monochrome clear button).
    const filterInput = popover.getByLabel("Filter models");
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
    await page.mouse.move(consoleHighBox.x + consoleHighBox.width / 2, consoleHighBox.y + consoleHighBox.height / 2, { steps: 2 });
    await expect(consoleRegion).toContainText("Opus");
    await consoleHigh.click();
    await expect(popover).toBeHidden();
    await expect(leftCap).toContainText("Claude Opus");
    await expect(rightCap).toContainText("High");

    watcher.assertClean();
  });

  test("renders >=44x44px touch targets with zero overflow on mobile effort sheet (including Pi 7 stops)", async ({
    page,
  }) => {
    const watcher = watchPage(page);
    watcher.setAllowedHost(new URL(server.baseUrl).host);
    await page.setViewportSize({ width: 390, height: 844 });

    await page.goto(`${server.baseUrl}/pair#code=${server.pairingCode}`);
    await expect(page.getByText("Create your first company")).toBeVisible();
    await page.goto(`${server.baseUrl}/chat`);

    const newChatBtn = page.getByRole("button", { name: /New chat/i });
    await expect(newChatBtn).toBeVisible();
    await newChatBtn.click();

    // Open unified model bottom sheet, switch to Pi, and pick its default model (7 effort stops).
    await page.locator(".ems-split-left").click();
    const modelSheet = page.getByRole("dialog", { name: "Select model" });
    await expect(modelSheet).toBeVisible();
    await modelSheet.getByRole("tab", { name: "Pi", exact: true }).click();
    await modelSheet.getByRole("option").nth(1).click();
    await expect(modelSheet).toBeHidden();

    // Open Compact Tuning Mode bottom sheet via right Split-Cap segment and audit every stop box.
    await page.locator(".ems-split-right").click();
    const effortSheet = page.getByRole("dialog", { name: "Reasoning effort" });
    await expect(effortSheet).toBeVisible();

    const audit = await effortSheet.evaluate((sheetEl) => {
      const stops = Array.from(sheetEl.querySelectorAll<HTMLButtonElement>(".ems-seg"));
      const boxes = stops.map((btn) => {
        const r = btn.getBoundingClientRect();
        return {
          name: btn.getAttribute("aria-label") || btn.textContent?.trim() || "",
          width: Math.round(r.width * 10) / 10,
          height: Math.round(r.height * 10) / 10,
        };
      });
      return {
        count: stops.length,
        boxes,
        scrollWidth: document.documentElement.scrollWidth,
        innerWidth: window.innerWidth,
      };
    });

    expect(audit.count).toBeGreaterThanOrEqual(5);
    expect(audit.scrollWidth).toBeLessThanOrEqual(audit.innerWidth);
    for (const box of audit.boxes) {
      expect(box.name, "stop has full accessible name, never '·'").not.toBe("·");
      expect(box.width, `${box.name} width >= 44px`).toBeGreaterThanOrEqual(43.5);
      expect(box.height, `${box.name} height >= 44px`).toBeGreaterThanOrEqual(43.5);
    }

    // 2D drag across wrapped rows on 390px mobile: drag from "Off" (row 1) down to "Max" (row 2).
    const offBox = (await effortSheet.getByRole("button", { name: "Off" }).boundingBox())!;
    const maxBox = (await effortSheet.getByRole("button", { name: "Max" }).boundingBox())!;
    expect(maxBox.y, "Pi 7 stops wrap to a second row on 390px mobile").toBeGreaterThan(offBox.y + 10);
    await page.mouse.move(offBox.x + offBox.width / 2, offBox.y + offBox.height / 2);
    await page.mouse.down();
    await page.mouse.move(maxBox.x + maxBox.width / 2, maxBox.y + maxBox.height / 2, { steps: 4 });
    await expect(effortSheet.getByTestId("effort-console-active-label")).toHaveText("Max");
    await page.mouse.up();
    await page.keyboard.press("Escape");
    await expect(page.locator(".ems-split-right")).toContainText("Max");

    watcher.assertClean();
  });
});
