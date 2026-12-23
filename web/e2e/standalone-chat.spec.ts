import { expect, test, type Locator, type Page } from "@playwright/test";
import { installLoopbackConnectCspSimulation } from "./connectCsp";
import { rpc, VIEWPORTS } from "./helpers";
import { HARNESS_NAMES, startZeroheadServer } from "./server";

test("Chat shows read-only memory until the owner disconnects", async ({ page }) => {
  const server = await startZeroheadServer();
  try {
    await page.goto(`${server.baseUrl}/pair#code=${server.pairingCode}`);
    await expect(page.getByText("Create your first company")).toBeVisible();
    await rpc(page, "companies.create", { name: "North" });
    const { chat } = await rpc<{ chat: { id: string } }>(page, "standalone_chat.create", {
      adapter: "claude_code",
    });
    await page.goto(`${server.baseUrl}/chat/${chat.id}`);
    const pill = page.getByTestId("company-context-pill");
    for (const { width, height } of VIEWPORTS) {
      await page.setViewportSize({ width, height });
      await expect(pill).toHaveText("Independent");
      await pill.click();
      await page.getByRole("menuitem", { name: "North" }).click();
      await expect(pill).toContainText("North");
      await expect(pill.getByText(/Read-only/)).toBeVisible();
      await expect(pill).toBeInViewport({ ratio: 1 });
      await expect(page.getByTestId("context-notice")).toContainText("read-only access to company memory");
      await pill.click();
      await page.getByRole("menuitem", { name: /Disconnect/ }).click();
      await expect(pill).toHaveText("Independent");
      await expect(page.getByTestId("context-notice")).toContainText("fresh independent session");
    }
  } finally {
    await server.stop();
    server.cleanup();
  }
});

const scrollTop = (pane: Locator) => pane.evaluate((el) => el.scrollTop);
const maxScroll = (pane: Locator) => pane.evaluate((el) => Math.max(0, el.scrollHeight - el.clientHeight));

async function expectStationaryShell(page: Page) {
  const wrappers = page.locator(".shell, .side, .main, .main-area, main > div, main aside, main section");
  expect(await wrappers.evaluateAll((els) => ({
    windowY: window.scrollY,
    overflow: document.documentElement.scrollHeight - innerHeight,
    scrolled: els.filter((el) => el.scrollTop !== 0).map((el) => el.className),
  }))).toEqual({ windowY: 0, overflow: 0, scrolled: [] });
}

async function checkChatPanes(page: Page, isPhone: boolean) {
  const messages = page.getByTestId("chat-messages");
  const list = page.getByTestId("chat-list");
  const header = page.locator('section[aria-label="Conversation"] header');
  const composer = page.getByLabel("Chat message");
  const rail = page.getByLabel("Chats", { exact: true });
  const search = page.getByLabel("Search chats");

  await expect(header).toContainText("Itinerary");
  await page.evaluate(() => document.fonts.ready);
  await expect.poll(() => scrollTop(messages)).toBeGreaterThan(0);
  await expectStationaryShell(page);
  const anchors = [header, composer, page.locator(".side"), ...(isPhone ? [] : [rail, search])];
  for (const anchor of anchors) await expect(anchor).toBeInViewport({ ratio: 1 });
  const positions = () => Promise.all(anchors.map((el) => el.boundingBox()));
  const before = await positions();
  const bottom = await scrollTop(messages);
  await messages.hover();
  await page.mouse.wheel(0, -300);
  await expect.poll(() => scrollTop(messages)).toBeLessThan(bottom);
  if (isPhone) {
    // Reading back hides the controls. `chat-reading.spec.ts` covers the rest of that mode.
    await page.getByRole("button", { name: "Show message box" }).click();
  }
  expect(await positions()).toEqual(before);
  await expectStationaryShell(page);

  if (isPhone) {
    const tabs = await page.locator(".tabs").boundingBox();
    const box = await composer.boundingBox();
    expect(box!.y + box!.height).toBeLessThanOrEqual(tabs!.y);
    await page.getByRole("button", { name: "Back to chats" }).click();
    await expect(page).toHaveURL(/\/chat$/);
  }
  await expect(list.getByRole("link")).toHaveCount(21);
  await expect(list).toBeInViewport({ ratio: 1 });
  expect(await scrollTop(list)).toBe(0);
  const messageTop = await scrollTop(messages);
  const listBottom = await maxScroll(list);
  await list.hover();
  await page.mouse.wheel(0, 300);
  await expect.poll(() => scrollTop(list)).toBeGreaterThan(0);
  expect(await scrollTop(messages)).toBe(messageTop);
  await list.hover();
  await page.mouse.wheel(0, 12_000);
  await expect.poll(() => scrollTop(list)).toBe(listBottom);
  expect(await scrollTop(messages)).toBe(messageTop);
  await list.hover();
  await page.mouse.wheel(0, -12_000);
  await expect.poll(() => scrollTop(list)).toBe(0);
  expect(await scrollTop(messages)).toBe(messageTop);
  await expectStationaryShell(page);

  await search.fill("Itinerary");
  await expect(list.getByRole("link")).toHaveCount(1);
  expect(await list.evaluate((el) => el.scrollHeight === el.clientHeight)).toBe(true);
  await list.hover();
  await page.mouse.wheel(0, 300);
  expect(await scrollTop(list)).toBe(0);
  expect(await scrollTop(messages)).toBe(messageTop);
  await list.hover();
  await page.mouse.wheel(0, -300);
  expect(await scrollTop(list)).toBe(0);
  expect(await scrollTop(messages)).toBe(messageTop);
  if (!isPhone) expect(await positions()).toEqual(before);
  await expectStationaryShell(page);
}

test("Chat scrolls messages and chat cards independently", async ({ page }) => {
  const server = await startZeroheadServer({ fakeScenario: "text_only" });
  try {
    const csp = await installLoopbackConnectCspSimulation(page, server.webDir, server.baseUrl);
    await page.goto(`${server.baseUrl}/pair#code=${server.pairingCode}`);
    await expect(page.getByText("Create your first company")).toBeVisible();
    const adapter = HARNESS_NAMES[0];
    for (let i = 0; i < 20; i++) {
      await rpc(page, "standalone_chat.create", { adapter, title: `Notes ${i}` });
    }
    const { chat } = await rpc<{ chat: { id: string } }>(page, "standalone_chat.create", {
      adapter, title: "Itinerary", initial_message: "A day in the mountains.\n".repeat(100),
    });
    await expect.poll(async () => {
      const result = await rpc<{ chat: { is_running: boolean } }>(page, "standalone_chat.get", { chat_id: chat.id });
      return result.chat.is_running;
    }).toBe(false);

    for (const design of ["classic", "alpine"]) {
      for (const theme of ["light", "dark"]) {
        await page.evaluate(({ design, theme }) => {
          localStorage.setItem("zerohead.design", design);
          localStorage.setItem("zerohead.theme", theme);
        }, { design, theme });
        for (const { width, height, isPhone } of VIEWPORTS) {
          await test.step(`${design} ${theme} at ${width}px`, async () => {
            await page.setViewportSize({ width, height });
            await page.goto(`${server.baseUrl}/chat/${chat.id}`);
            await expect(page.locator("html")).toHaveAttribute("data-theme", theme);
            expect(await page.locator("html").getAttribute("data-design") ?? "classic").toBe(design);
            await checkChatPanes(page, isPhone);
          });
        }
      }
    }
    await csp.assertNoCspViolations("Chat");

    await page.setViewportSize({ width: 390, height: 500 });
    await page.goto(`${server.baseUrl}/settings/general`);
    await page.getByRole("heading", { name: "Appearance" }).hover();
    const pane = page.getByTestId("workspace-pane");
    const side = page.locator(".side");
    const sideBefore = await side.boundingBox();
    const paneBefore = await pane.boundingBox();
    expect(await page.evaluate(() => window.scrollY)).toBe(0);
    await pane.hover();
    await page.mouse.wheel(0, 300);
    await expect.poll(() => pane.evaluate((el) => el.scrollTop)).toBeGreaterThan(0);
    expect(await page.evaluate(() => window.scrollY)).toBe(0);
    expect(await page.evaluate(() => document.documentElement.scrollTop)).toBe(0);
    expect(await side.boundingBox()).toEqual(sideBefore);
    expect(await pane.boundingBox()).toEqual(paneBefore);
  } finally {
    await server.stop();
    server.cleanup();
  }
});
