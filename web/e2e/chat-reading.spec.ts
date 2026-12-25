import { chromium, expect, test, type Browser, type Locator, type Page } from "@playwright/test";
import { installLoopbackConnectCspSimulation } from "./connectCsp";
import { APPEARANCES, saveViewport, setAppearance, TOUCH_PHONES } from "./helpers";
import { FAKE_MICROPHONE } from "./mockVoice";
import { answer, company, serveApp } from "./chatsSite";

let server: Awaited<ReturnType<typeof serveApp>>;
let browser: Browser;
const longChat = "itinerary";
const shortChat = "packing";

const PNG = Buffer.from(
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==",
  "base64",
);

test.beforeAll(async () => {
  server = await serveApp();
  browser = await chromium.launch({ args: FAKE_MICROPHONE });
});

test.afterAll(async () => {
  await browser?.close();
  server?.close();
});

// The message box and reading mode belong to computers before Old chats.
async function olderComputer(page: Page) {
  const computer = await answer(page, company());
  computer.level = 76;
  const chats = [longChat, shortChat].map((id) => ({
    id, title: id === longChat ? "Itinerary" : "Packing", adapter: "claude_code",
    company_id: null, company_name: null, is_running: false, last_message_at: Date.now(), archived_at: null,
  }));
  computer.rest["standalone_chat.list"] = () => ({ chats });
  computer.rest["standalone_chat.get"] = ({ chat_id }) => ({
    chat: chats.find((chat) => chat.id === chat_id), has_more: false,
    messages: Array.from({ length: chat_id === longChat ? 8 : 1 }, (_, day) => ({
      id: String(day), chat_id, role: "user", status: "complete", created_at: day + 1,
      content: chat_id === shortChat ? "One rope." : `Day ${day + 1}\n` +
        "Walk the ridge, note the weather and pack for the next stop.\n\n".repeat(6),
    })),
  });
  computer.rest["standalone_chat.ui_blocks"] = () => [];
  computer.rest["standalone_chat.attachments"] = () => ({ attachments: [] });
  return computer;
}

async function phonePage(size: { width: number; height: number }): Promise<Page> {
  const context = await browser.newContext({
    viewport: size, isMobile: true, hasTouch: true, serviceWorkers: "block",
  });
  const page = await context.newPage();
  const computer = await olderComputer(page);
  computer.rest["attachments.upload_start"] = () => ({ upload_id: "photo", chunk_size: 65_536 });
  computer.rest["attachments.upload_chunk"] = () => ({ received_bytes: PNG.length });
  computer.rest["attachments.upload_abort"] = () => ({ aborted: true });
  return page;
}

const pane = (page: Page) => page.getByTestId("chat-messages");
const composer = (page: Page) => page.getByTestId("chat-composer");
const box = (page: Page) => page.getByLabel("Chat message");
const restore = (page: Page) => page.getByTestId("chat-restore");
const fromLatest = (page: Page) => pane(page).evaluate((el) => el.scrollHeight - el.clientHeight - el.scrollTop);
const height = async (el: Locator) => (await el.boundingBox())!.height;

async function openChat(page: Page, id = longChat): Promise<void> {
  await page.goto(`${server.baseUrl}/chat/${id}`);
  await expect(page.locator(".chat-owner").first()).toBeAttached();
  await expect(box(page)).toBeVisible();
  await page.evaluate(() => document.fonts.ready);
  await expect.poll(() => fromLatest(page)).toBeLessThanOrEqual(32);
}

/** A finger dragged over the messages: down (positive) reads back, up returns. */
async function drag(page: Page, distance: number): Promise<void> {
  const area = (await pane(page).boundingBox())!;
  const x = Math.round(area.x + area.width / 2);
  const start = Math.round(distance > 0 ? area.y + 16 : area.y + area.height - 16);
  const steps = Math.ceil(Math.abs(distance) / 12);
  const cdp = await page.context().newCDPSession(page);
  await cdp.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: [{ x, y: start }] });
  for (let i = 1; i <= steps; i++) {
    await cdp.send("Input.dispatchTouchEvent", { type: "touchMove", touchPoints: [{ x, y: start + (distance * i) / steps }] });
    await page.waitForTimeout(16);
  }
  // Rest before lifting, so there is no fling.
  await page.waitForTimeout(120);
  await cdp.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
  await cdp.detach();
}

async function readBack(page: Page): Promise<void> {
  for (let i = 0; i < 6 && !(await restore(page).isVisible()); i++) await drag(page, 200);
  await expect(restore(page)).toBeVisible();
}

async function returnToLatest(page: Page): Promise<void> {
  for (let i = 0; i < 40 && (await restore(page).isVisible()); i++) await drag(page, -240);
  await expect(composer(page)).toBeVisible();
}

/**
 * Records how far a message moves on screen across each change of mode alone. The place before is
 * read when the scroll or click event arrives, after the owner's own scrolling and before the page
 * handles it. The place after is read by the observer that runs as soon as the handler returns.
 */
async function watchShifts(page: Page): Promise<void> {
  await page.evaluate(() => {
    const w = window as unknown as { shifts: { reading: boolean; px: number }[] };
    w.shifts = [];
    const root = document.querySelector(".chat-page")!;
    const messages = document.querySelector('[data-testid="chat-messages"]')!;
    let seen: { el: Element; top: number } | null = null;
    const look = () => {
      const area = messages.getBoundingClientRect();
      const el = [...messages.firstElementChild!.children].find((m) => m.getBoundingClientRect().bottom > area.top + area.height / 2);
      seen = el ? { el, top: el.getBoundingClientRect().top } : null;
    };
    addEventListener("scroll", look, true);
    addEventListener("click", look, true);
    new MutationObserver(() => {
      if (seen) w.shifts.push({ reading: root.hasAttribute("data-reading"), px: seen.el.getBoundingClientRect().top - seen.top });
    }).observe(root, { attributes: true, attributeFilter: ["data-reading"] });
  });
}
const shifts = (page: Page) =>
  page.evaluate(() => (window as unknown as { shifts: { reading: boolean; px: number }[] }).shifts);

for (const size of TOUCH_PHONES) {
  test(`reading back gives the messages the screen at ${size.width}px`, async () => {
    const page = await phonePage(size);
    const csp = await installLoopbackConnectCspSimulation(page, server.dir, server.baseUrl);
    await openChat(page);
    for (const look of APPEARANCES) {
      await test.step(`${look.design} ${look.theme}`, async () => {
        await setAppearance(page, look);
        await openChat(page);
        await expect(page.locator("html")).toHaveAttribute("data-theme", look.theme);
        // One row above and one below by default, every control one tap away.
        expect(await height(pane(page))).toBeGreaterThan(size.height * 0.55);
        const settings = page.getByRole("button", { name: "Model and company" });
        await expect(page.getByTestId("company-context-pill")).toBeHidden();
        await settings.tap();
        await expect(page.getByTestId("company-context-pill")).toBeInViewport({ ratio: 1 });
        await settings.tap();
        for (const target of await page.locator(".chat-head button, .chat-composer button").all()) {
          if (!(await target.isVisible())) continue;
          const { width, height } = (await target.boundingBox())!;
          expect(Math.min(width, height)).toBeGreaterThanOrEqual(43.5);
        }

        await box(page).fill("First line\nSecond line");
        await page.locator('input[type="file"]').setInputFiles({ name: "ridge.png", mimeType: "image/png", buffer: PNG });
        await expect(composer(page).getByText(/ridge\.png/)).toBeVisible();
        await pane(page).evaluate((el) => { el.scrollTop = el.scrollHeight; });
        await watchShifts(page);
        const before = await height(pane(page));

        await readBack(page);
        for (const hidden of [composer(page), page.locator(".chat-head"), page.locator(".side"), page.locator(".workspace-bar")]) {
          await expect(hidden).toBeHidden();
        }
        expect(await height(pane(page))).toBeGreaterThan(before + 180);
        expect(await height(pane(page))).toBeGreaterThan(size.height * 0.8);
        expect(await height(restore(page))).toBeGreaterThanOrEqual(44);
        await saveViewport(page, `reading-${size.width}x${size.height}-${look.design}-${look.theme}.png`);
        // Nothing brings the controls back by itself.
        await page.waitForTimeout(500);
        expect(await shifts(page)).toHaveLength(1);

        await restore(page).tap();
        await expect(composer(page)).toBeVisible();
        await expect(box(page)).toHaveValue("First line\nSecond line");
        await expect(composer(page).getByText(/ridge\.png/)).toBeVisible();
        expect(await fromLatest(page)).toBeGreaterThan(80);
        await saveViewport(page, `restored-${size.width}x${size.height}-${look.design}-${look.theme}.png`);
        await page.waitForTimeout(400);
        const moved = await shifts(page);
        console.log(`shift ${size.width}x${size.height} ${look.design} ${look.theme}:`, JSON.stringify(moved));
        expect(moved.map((s) => s.reading)).toEqual([true, false]);
        for (const { px } of moved) expect(Math.abs(px)).toBeLessThanOrEqual(1);

        // A small scroll leaves the controls the owner asked for. A deliberate one hides them.
        await box(page).blur();
        await drag(page, 60);
        await page.waitForTimeout(400);
        await expect(composer(page)).toBeVisible();
        await readBack(page);
        await returnToLatest(page);
        await page.waitForTimeout(500);
        await expect(composer(page)).toBeVisible();
        expect(await fromLatest(page)).toBeLessThanOrEqual(32);
        await expect(box(page)).toHaveValue("First line\nSecond line");
        await expect(composer(page).getByText(/ridge\.png/)).toBeVisible();
        // Close to the latest message there is no switching back and forth.
        await drag(page, 40);
        await drag(page, -40);
        await page.waitForTimeout(300);
        expect(await shifts(page)).toHaveLength(4);
      });
    }
    await csp.assertNoCspViolations("Chat reading");
    await page.context().close();
  });
}

test("only the owner's scroll starts reading", async () => {
  const page = await phonePage(TOUCH_PHONES[0]);
  await openChat(page);
  await pane(page).evaluate((el) => { el.scrollTop -= 900; });
  await page.waitForTimeout(400);
  await expect(composer(page)).toBeVisible();
  for (const height of [420, 667]) {
    await page.setViewportSize({ width: 375, height });
    await page.waitForTimeout(400);
    await expect(composer(page)).toBeVisible();
  }
  await box(page).fill("One\nTwo\nThree\nFour");
  await page.waitForTimeout(300);
  await expect(composer(page)).toBeVisible();

  // Reading survives a resize, and leaving the phone layout ends it.
  await readBack(page);
  await page.setViewportSize({ width: 375, height: 500 });
  await page.waitForTimeout(400);
  await expect(restore(page)).toBeVisible();
  await page.setViewportSize({ width: 1024, height: 700 });
  await expect(composer(page)).toBeVisible();
  await page.setViewportSize({ width: 375, height: 667 });
  await expect(composer(page)).toBeVisible();
  await expect(box(page)).toHaveValue("One\nTwo\nThree\nFour");

  await openChat(page, shortChat);
  await drag(page, 200);
  await page.waitForTimeout(400);
  await expect(composer(page)).toBeVisible();
  await page.context().close();
});

test("the keyboard can start and leave reading", async () => {
  const page = await phonePage(TOUCH_PHONES[1]);
  await openChat(page);
  await box(page).fill("Half a thought");
  await pane(page).focus();
  await page.keyboard.press("PageUp");
  await expect(restore(page)).toBeVisible();
  const place = await fromLatest(page);
  await page.keyboard.press("Tab");
  while (!(await restore(page).evaluate((el) => el === document.activeElement))) await page.keyboard.press("Tab");
  await page.keyboard.press("Enter");
  await expect(box(page)).toBeFocused();
  expect(await fromLatest(page)).toBeGreaterThanOrEqual(place - 1);
  await page.keyboard.type(", finished");
  await expect(box(page)).toHaveValue("Half a thought, finished");
  // Writing keeps the box, even when the owner scrolls to check something.
  await drag(page, 240);
  await page.waitForTimeout(300);
  await expect(box(page)).toBeFocused();
  await page.context().close();
});

test("dictation carries on while the owner reads back", async () => {
  const context = await browser.newContext({ viewport: TOUCH_PHONES[0], isMobile: true, hasTouch: true });
  const page = await context.newPage();
  const computer = await olderComputer(page);
  const voice = Promise.withResolvers<void>();
  computer.rest["capture.audio_start"] = () => ({ upload_id: "audio", chunk_size: 65_536 });
  computer.rest["capture.audio_chunk"] = ({ offset, data_base64 }) => ({
    received_bytes: Number(offset) + Buffer.from(String(data_base64), "base64").length,
  });
  computer.rest["capture.audio_finish"] = async () => {
    await voice.promise;
    return { transcript: "spoken words", duration_s: 1, people_matches: [] };
  };
  await openChat(page);
  await box(page).fill("Note:");
  await composer(page).getByRole("button", { name: "Dictate" }).tap();
  await expect(composer(page).getByRole("button", { name: "Stop dictation" })).toBeVisible();
  await readBack(page);
  await expect(restore(page)).toHaveText(/Recording.*Show message box/);
  await expect(restore(page).locator(".chat-restore-dot")).toBeVisible();
  await page.waitForTimeout(1200);
  await restore(page).tap();
  await expect(composer(page).getByRole("timer")).not.toHaveText("0:00");

  await composer(page).getByRole("button", { name: "Stop dictation" }).tap();
  await expect(composer(page).getByRole("button", { name: "Cancel transcription" })).toBeVisible();
  await box(page).blur();
  await readBack(page);
  await expect(restore(page)).toHaveText(/Transcribing.*Show message box/);
  voice.resolve();
  await expect(restore(page).getByText(/Transcribing/)).toBeHidden();
  await restore(page).tap();
  await expect(box(page)).toHaveValue("Note: spoken words");
  await page.context().close();
});

test("a computer keeps every control while reading back", async () => {
  const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
  const page = await context.newPage();
  await olderComputer(page);
  await openChat(page);
  for (const look of APPEARANCES) {
    await setAppearance(page, look);
    await openChat(page);
    const parts = [pane(page), composer(page), page.locator(".chat-head"), page.locator(".workspace-bar")];
    const places = () => Promise.all(parts.map((part) => part.boundingBox()));
    const before = await places();
    await pane(page).hover();
    await page.mouse.wheel(0, -900);
    await expect.poll(() => fromLatest(page)).toBeGreaterThan(500);
    await page.waitForTimeout(300);
    expect(await places()).toEqual(before);
    await expect(restore(page)).toHaveCount(0);
    await expect(page.getByTestId("company-context-pill")).toBeVisible();
    await expect(page.getByRole("button", { name: "Model and company" })).toHaveCount(0);
  }
  await context.close();
});
