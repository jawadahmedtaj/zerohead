import { chromium, expect, test, type Browser, type BrowserContext, type Locator, type Page } from "@playwright/test";
import { installLoopbackConnectCspSimulation } from "./connectCsp";
import { APPEARANCES, rpc, saveViewport, setAppearance, TOUCH_PHONES } from "./helpers";
import { FAKE_MICROPHONE, mockVoice, type MockVoice } from "./mockVoice";
import { startZeroheadServer, type RunningServer } from "./server";

let server: RunningServer;
let browser: Browser;
let signedIn: Awaited<ReturnType<BrowserContext["storageState"]>>;

test.beforeAll(async () => {
  server = await startZeroheadServer();
  browser = await chromium.launch({ args: FAKE_MICROPHONE });
  const context = await browser.newContext();
  const page = await context.newPage();
  await page.goto(`${server.baseUrl}/pair#code=${server.pairingCode}`);
  await expect(page.getByText("Create your first company")).toBeVisible();
  await rpc(page, "companies.create", { name: "North" });
  await page.goto(`${server.baseUrl}/tasks`);
  await expect(page.getByLabel("New task", { exact: true })).toBeVisible();
  signedIn = await context.storageState();
  await context.close();
});

test.afterAll(async () => {
  await browser?.close();
  await server?.stop();
  server?.cleanup();
});

const LINES = Array.from({ length: 12 }, (_, i) => `Line ${i + 1} checks that long text wraps before it reaches the microphone`).join("\n");

async function inside(part: Locator, field: Locator): Promise<void> {
  const [a, b] = [(await part.boundingBox())!, (await field.boundingBox())!];
  expect(a.x).toBeGreaterThanOrEqual(b.x - 0.5);
  expect(a.y).toBeGreaterThanOrEqual(b.y - 0.5);
  expect(a.x + a.width).toBeLessThanOrEqual(b.x + b.width + 0.5);
  expect(a.y + a.height).toBeLessThanOrEqual(b.y + b.height + 0.5);
}

async function big(target: Locator): Promise<void> {
  const { width, height } = (await target.boundingBox())!;
  expect(Math.min(width, height)).toBeGreaterThanOrEqual(43.5);
}

/** The right edge of the field's text area is left of the button. */
async function textClears(field: Locator, button: Locator): Promise<void> {
  const edge = await field.evaluate((el) => {
    const style = getComputedStyle(el);
    return el.getBoundingClientRect().right - parseFloat(style.borderRightWidth) - parseFloat(style.paddingRight);
  });
  expect(edge).toBeLessThanOrEqual((await button.boundingBox())!.x);
}

/** Idle, recording, transcribing, a refused transcription, a retry and the text it adds. */
async function dictate(page: Page, scope: Locator, field: Locator, name: string, voice: MockVoice, shot?: string) {
  const mic = scope.getByRole("button", { name, exact: true });
  await field.fill(LINES);
  await inside(mic, field);
  await big(mic);
  await textClears(field, mic);
  if (shot) await saveViewport(page, `${shot}.png`);

  await field.fill("Start");
  await field.press("End");
  const single = (await field.boundingBox())!.height;
  voice.error = "The transcription service refused the audio.";
  voice.hold = true;
  await mic.tap();
  const stop = scope.getByRole("button", { name: "Stop dictation" });
  const pill = scope.locator(".voice-dictate-pill");
  await expect(stop).toBeVisible();
  await inside(pill, field);
  await big(stop);
  await big(scope.getByRole("button", { name: "Cancel dictation" }));
  // The first line of text is above the controls.
  const textBottom = await field.evaluate((el) => {
    const style = getComputedStyle(el);
    return el.getBoundingClientRect().bottom - parseFloat(style.borderBottomWidth) - parseFloat(style.paddingBottom);
  });
  expect(textBottom).toBeLessThanOrEqual((await pill.boundingBox())!.y);
  if (shot) await saveViewport(page, `${shot}-recording.png`);
  await page.waitForTimeout(300);
  await stop.tap();
  await expect(scope.getByText("Transcribing…")).toBeVisible();
  await inside(pill, field);
  await big(scope.getByRole("button", { name: "Cancel transcription" }));
  voice.release();

  const alert = scope.locator(".voice-dictate-error");
  await expect(alert).toContainText("refused the audio");
  await expect(field).toHaveValue("Start");
  expect((await alert.boundingBox())!.y).toBeGreaterThanOrEqual((await field.boundingBox())!.y + single - 1);
  await big(scope.getByRole("button", { name: "Dismiss dictation error" }));
  await inside(mic, field);
  if (shot) await saveViewport(page, `${shot}-error.png`);

  voice.error = null;
  await mic.tap();
  await expect(alert).toBeHidden();
  await page.waitForTimeout(300);
  await stop.tap();
  await expect(field).toHaveValue("Start spoken words");
  await expect(field).toBeFocused();
  await inside(mic, field);
}

for (const size of TOUCH_PHONES) {
  test(`the New task microphone sits inside its text box at ${size.width}px`, async () => {
    test.setTimeout(240_000);
    const context = await browser.newContext({
      storageState: signedIn, viewport: size, isMobile: true, hasTouch: true, serviceWorkers: "block",
    });
    const page = await context.newPage();
    const csp = await installLoopbackConnectCspSimulation(page, server.webDir, server.baseUrl);
    const voice = await mockVoice(page);
    await page.goto(`${server.baseUrl}/tasks`);
    for (const look of APPEARANCES) {
      await test.step(`${look.design} ${look.theme}`, async () => {
        await setAppearance(page, look);
        const shot = `${size.width}x${size.height}-${look.design}-${look.theme}`;
        for (const path of ["/", "/tasks"]) {
          await page.goto(server.baseUrl + path);
          await expect(page.locator("html")).toHaveAttribute("data-theme", look.theme);
          const dock = page.locator(".write[data-new-task]");
          const field = page.getByLabel("New task", { exact: true });
          if (path === "/") {
            await expect(field).toHaveRole("combobox");
            await dictate(page, dock, field, "Dictate", voice, `new-task-dock-${shot}`);
            // A personal todo takes no slash command, so the dock draws its plain box.
            await page.getByLabel("Assign task to").selectOption({ label: "Me (Personal todo)" });
          }
          await expect(field).toHaveRole("textbox");
          await dictatePlain(page, dock, field, voice, path === "/" ? undefined : `new-task-dock-plain-${shot}`);
        }
        await page.getByRole("button", { name: "Add details" }).tap();
        const sheet = page.getByRole("dialog", { name: "New task" });
        const title = sheet.getByLabel("Title", { exact: true });
        await inside(sheet.getByRole("button", { name: "Dictate title" }), title);
        await textClears(title, sheet.getByRole("button", { name: "Dictate title" }));
        await dictate(page, sheet, sheet.getByLabel("Description", { exact: true }), "Dictate description", voice, `new-task-sheet-${shot}`);
      });
    }
    await csp.assertNoCspViolations("New task dictation");
    await context.close();
  });
}

async function dictatePlain(page: Page, dock: Locator, field: Locator, voice: MockVoice, shot?: string) {
  const mic = dock.getByRole("button", { name: "Dictate task" });
  await field.fill("Buy rope");
  await inside(mic, field);
  await big(mic);
  await textClears(field, mic);
  if (shot) await saveViewport(page, `${shot}.png`);
  await mic.tap();
  const stop = dock.getByRole("button", { name: "Stop dictation" });
  await expect(stop).toBeVisible();
  await inside(dock.locator(".voice-dictate-pill"), field);
  await page.waitForTimeout(300);
  voice.transcript = "and tape";
  await stop.tap();
  await expect(field).toHaveValue("Buy rope and tape");
  voice.transcript = "spoken words";
}

test("a computer keeps the microphone beside the New task fields", async () => {
  const context = await browser.newContext({ storageState: signedIn, viewport: { width: 1280, height: 800 } });
  const page = await context.newPage();
  await mockVoice(page);
  await page.goto(`${server.baseUrl}/tasks`);
  for (const look of APPEARANCES) {
    await setAppearance(page, look);
    await page.goto(`${server.baseUrl}/tasks`);
    const field = (await page.getByLabel("New task", { exact: true }).boundingBox())!;
    const mic = (await page.locator(".write").getByRole("button", { name: "Dictate" }).boundingBox())!;
    expect(mic.x).toBeGreaterThanOrEqual(field.x + field.width);
    await page.getByRole("button", { name: "Add details" }).click();
    const sheet = page.getByRole("dialog", { name: "New task" });
    const description = (await sheet.getByLabel("Description", { exact: true }).boundingBox())!;
    const button = (await sheet.getByRole("button", { name: "Dictate description" }).boundingBox())!;
    expect(button.y + button.height).toBeLessThanOrEqual(description.y);
  }
  await context.close();
});
