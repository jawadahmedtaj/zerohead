import { expect, test, type Page } from "@playwright/test";
import { doubleText, serveBotsSite, type BotsSite } from "./botsSite";
import { assertNothingCut, assertTouch, drag, entry, pane, settle, top, wheelBack } from "./chatChecks";
import { installLoopbackConnectCspSimulation } from "./connectCsp";
import { APPEARANCES, TOUCH_PHONES, VIEWPORTS, ensureScreenshotDirs, saveScreenshot, setAppearance, watchPage } from "./helpers";

/**
 * Bots that ask each other, before it is in the app (plan 51, package H2): the lines in the chat,
 * the question, a step outside, the work beside the chat, and the setting. On the page of
 * `e2e/bots/` with made-up data, under the hosted app's policy. It needs no zerohead server.
 */

let site: BotsSite;
test.beforeAll(async () => {
  site = await serveBotsSite();
});
test.afterAll(() => site?.close());

const SCENES = [
  "flow", "ask", "script", "states", "group", "hard", "limit", "two",
  "flow&open=needs", "group&open=work", "group&open=done", "hard&open=hard", "ask&open=asking", "group&open=failed",
  "flow&dialog=approve", "flow&dialog=stop", "settings", "settings&off&long", "settings&paused&none",
];
const calls = (page: Page) => page.evaluate(() => window.handoffs.calls);
const work = (page: Page) => page.getByRole("complementary", { name: /asked/ });

/** What `assertNothingCut` and `assertTouch` ask of a chat, for the parts of this package. */
async function assertOwnParts(page: Page, name: string, phone: boolean) {
  const wrong = await page.evaluate((touch) => {
    const found: string[] = [];
    for (const pane of document.querySelectorAll(".handoff-open, .page-settings, .page-two, .tk-body")) {
      if (pane.scrollWidth > pane.clientWidth) found.push(`${pane.className} scrolls sideways`);
    }
    for (const part of document.querySelectorAll<HTMLElement>(".handoff-group, .handoff-row, .handoff-open, .handoff-words, .handoffs-part, .handoffs-mode")) {
      const edge = part.getBoundingClientRect();
      for (const inner of part.querySelectorAll<HTMLElement>("button, a, p, b, span, h2, h3, dd, li")) {
        if (inner.closest("table, .sr-only") || inner.getClientRects().length === 0) continue;
        const at = inner.getBoundingClientRect();
        if (at.right > edge.right + 1 || at.left < edge.left - 10) found.push(`“${inner.textContent?.slice(0, 30)}” leaves ${part.className}`);
      }
    }
    if (touch) {
      for (const el of document.querySelectorAll<HTMLElement>(".handoff-open :is(button, a, summary), .handoffs-mode")) {
        if (el.getClientRects().length === 0 || el.closest(".chat-prose")) continue;
        const { width, height } = el.getBoundingClientRect();
        if (width < 43.5 || height < 43.5) found.push(`“${el.textContent?.slice(0, 30)}” is ${Math.round(width)} by ${Math.round(height)}`);
      }
    }
    return found;
  }, phone);
  expect(wrong, name).toEqual([]);
}

for (const vp of VIEWPORTS) {
  test(`every part in both designs and themes, at ${vp.name}`, async ({ browser }) => {
    test.setTimeout(300_000);
    ensureScreenshotDirs();
    const context = await browser.newContext({
      viewport: { width: vp.width, height: vp.height },
      reducedMotion: "reduce",
      hasTouch: vp.isPhone,
    });
    const page = await context.newPage();
    const watch = watchPage(page);
    watch.setAllowedHost(new URL(site.baseUrl).host);
    const csp = await installLoopbackConnectCspSimulation(page, site.pageDir, site.baseUrl);
    await site.open(page, "handoffs=flow");

    for (const look of APPEARANCES) {
      await setAppearance(page, look);
      const shot = async (name: string) => {
        const full = `handoffs-${name}-${look.design}-${look.theme}-${vp.name}`;
        await page.evaluate(() => Promise.allSettled(document.getAnimations().filter((a) => a instanceof CSSTransition).map((a) => a.finished)));
        await assertNothingCut(page, full);
        if (vp.isPhone) await assertTouch(page, full);
        await assertOwnParts(page, full, vp.isPhone);
        // One main button on the screen, a dialog on top of it aside.
        expect(await page.locator(".page .btn-main").count(), full).toBeLessThanOrEqual(1);
        await csp.assertNoCspViolations(full);
        await saveScreenshot(page, `${full}.png`);
      };
      for (const scene of SCENES) {
        await site.open(page, `handoffs=${scene}`);
        await settle(page);
        const name = scene.replace(/\W+/g, "-");
        await shot(name);
        if (scene === "states") {
          for (const [i, place] of [0, 0.33, 0.66].entries()) {
            await pane(page).evaluate((el, part) => { el.scrollTop = el.scrollHeight * part; }, place);
            await settle(page);
            await shot(`${name}-${i}`);
          }
        }
        if (scene.includes("open=") && !scene.includes("failed")) {
          await work(page).evaluate((el) => { el.scrollTop = el.scrollHeight; });
          await settle(page);
          await shot(`${name}-end`);
        }
      }
    }
    await csp.assertNoCspViolations("the end");
    watch.assertClean();
    await context.close();
  });

  test(`text at 200 percent stays readable, at ${vp.name}`, async ({ browser }) => {
    const context = await browser.newContext({ viewport: { width: vp.width, height: vp.height }, reducedMotion: "reduce" });
    const page = await context.newPage();
    for (const scene of ["states", "group", "ask", "hard", "flow&open=needs", "group&open=done", "hard&open=hard", "flow&dialog=approve", "settings&long"]) {
      await site.open(page, `handoffs=${scene}`);
      await doubleText(page);
      await settle(page);
      const name = `${scene} at 200 percent`;
      await assertNothingCut(page, name);
      await assertOwnParts(page, name, false);
      await saveScreenshot(page, `handoffs-200-${scene.replace(/\W+/g, "-")}-${vp.name}.png`);
    }
    await context.close();
  });
}

test("Open stands beside the chat, and Back returns to the same line", async ({ page }) => {
  await site.open(page, "handoffs=long");
  const line = entry(page, 60);
  await expect(line).toBeInViewport({ ratio: 1 });
  await wheelBack(page, async () => (await top(line)) > 420, -40);
  await line.getByRole("button", { name: "Open what Ada asked Bo" }).focus();
  const before = await top(line);
  await page.keyboard.press("Enter");
  await expect(work(page)).toBeFocused();
  // Beside it: the line can still be read.
  await expect(line).toBeInViewport();
  await work(page).getByRole("button", { name: "Back to Ada’s chat" }).press("Enter");
  await expect(work(page)).toHaveCount(0);
  await expect(line.getByRole("button", { name: "Open what Ada asked Bo" })).toBeFocused();
  await settle(page);
  expect(Math.abs((await top(line)) - before)).toBeLessThanOrEqual(1);
});

for (const size of TOUCH_PHONES) {
  test(`on a phone the work is the whole screen, and Back returns to the same line, at ${size.width} px`, async ({ browser }) => {
    const context = await browser.newContext({ viewport: size, isMobile: true, hasTouch: true });
    const page = await context.newPage();
    await site.open(page, "handoffs=long");
    const line = entry(page, 60);
    await expect(line).toBeInViewport({ ratio: 1 });
    await drag(page, 90);
    await settle(page);
    const before = await top(line);
    await line.getByRole("button", { name: "Open what Ada asked Bo" }).tap();
    const box = (await work(page).boundingBox())!;
    expect([box.x, box.y, box.width, box.height].map(Math.round)).toEqual([0, 0, size.width, size.height]);
    await expect(pane(page)).toBeHidden();
    await work(page).getByRole("button", { name: "Back to Ada’s chat" }).tap();
    await expect(work(page)).toHaveCount(0);
    await settle(page);
    expect(Math.abs((await top(line)) - before)).toBeLessThanOrEqual(1);
    await context.close();
  });
}

test("one press is one call, and the answer stays in place of the question", async ({ page }) => {
  await site.open(page, "handoffs=ask");
  await page.getByRole("button", { name: "Always allow" }).dblclick();
  const said = page.getByText("You let Ada always ask Bo.");
  await expect(said).toBeFocused();
  expect(await calls(page)).toEqual(["always"]);

  await site.open(page, "handoffs=limit");
  await page.getByRole("button", { name: "Continue" }).focus();
  await page.keyboard.press("Enter");
  await page.keyboard.press("Enter");
  await expect(page.getByText("You let the work go on, up to 12 more times.")).toBeFocused();
  expect(await calls(page)).toEqual(["continue"]);
});

test("Stop asks what stops with it, and stops once", async ({ page }) => {
  await site.open(page, "handoffs=long");
  const stop = page.getByRole("button", { name: "Stop the work of Bo" });
  await stop.press("Enter");
  const sheet = page.getByRole("dialog", { name: "Stop Bo’s work?" });
  await expect(sheet.getByText(/Bo asked Cy and Dee for help, and their work stops too/)).toBeVisible();
  // It starts on the way out, so Enter held down stops nothing.
  await expect(sheet.getByRole("button", { name: "Go back" })).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(sheet).toHaveCount(0);
  await expect(stop).toBeFocused();
  expect(await calls(page)).toEqual([]);
  await stop.click();
  await sheet.getByRole("button", { name: "Stop the work" }).dblclick();
  await expect(page.getByText(/^You stopped this after 4 min/)).toBeVisible();
  expect(await calls(page)).toEqual(["stop"]);
});

test("the same request in two places is answered in one and says so in the other", async ({ page }) => {
  await site.open(page, "handoffs=two");
  await page.getByRole("region", { name: "Needs you" }).getByRole("button", { name: "Approve" }).click();
  expect(await calls(page)).toEqual([]);
  await page.getByRole("button", { name: "Confirm approval" }).click();
  await expect(page.getByRole("region", { name: "Ada’s chat" })).toContainText("You approved this in Needs you, 9:42.");
  await expect(page.getByRole("region", { name: "Needs you" })).toContainText("You approved this, 9:42.");
  await expect(page.getByRole("button", { name: "Approve" })).toHaveCount(0);
  expect(await calls(page)).toEqual(["approve"]);
});

test("the setting works from the keyboard, and removing a pair keeps the place", async ({ page }) => {
  await site.open(page, "handoffs=settings");
  const team = page.getByRole("radio", { name: /^Its team/ });
  await team.focus();
  await page.keyboard.press("ArrowDown");
  await expect(page.getByRole("radio", { name: /^Anyone in the company/ })).toBeChecked();
  await page.getByRole("button", { name: "Remove: Ada may ask Cy" }).press("Enter");
  await page.keyboard.press("Tab");
  await page.keyboard.press("Enter");
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await expect(page.getByRole("heading", { name: "Always allowed" })).toBeFocused();
  await expect(page.getByText("Ada may ask Cy")).toHaveCount(0);
  await page.getByRole("button", { name: "Pause all" }).press("Enter");
  await expect(page.getByRole("status")).toContainText("2 results wait for you to resume.");
  await expect(page.getByRole("button", { name: "Resume" })).toBeFocused();
  expect(await calls(page)).toEqual([{ mode: "company" }, { pairs: [{ from_id: "dee", to_id: "bo" }] }, { paused: true }]);
});
