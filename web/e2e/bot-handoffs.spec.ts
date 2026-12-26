import { expect, test, type Page } from "@playwright/test";
import { doubleText, serveBotsSite, type BotsSite } from "./botsSite";
import { assertNothingCut, assertTouch, pane, settle } from "./chatChecks";
import { installLoopbackConnectCspSimulation } from "./connectCsp";
import { APPEARANCES, VIEWPORTS, ensureScreenshotDirs, saveScreenshot, setAppearance, watchPage } from "./helpers";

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
