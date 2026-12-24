import { expect, test, type Browser, type Locator, type Page } from "@playwright/test";
import { doubleText, serveBotsSite, type BotsSite } from "./botsSite";
import { installLoopbackConnectCspSimulation } from "./connectCsp";
import { APPEARANCES, TOUCH_PHONES, VIEWPORTS, ensureScreenshotDirs, saveScreenshot, setAppearance, watchPage } from "./helpers";

/**
 * One conversation of Chats before it is in the app (plan 51, package V2): the top row, the
 * messages, the message box, Bring over, the search and the results, on the page of `e2e/bots/`
 * with made-up data, under the hosted app's policy. What depends on scrolling is tried with a real
 * wheel and real touches. It needs no zerohead server.
 */

let site: BotsSite;
test.beforeAll(async () => {
  site = await serveBotsSite();
});
test.afterAll(() => site?.close());

const pane = (page: Page) => page.getByRole("region", { name: /^Messages with/ });
const box = (page: Page) => page.getByRole("textbox", { name: /^(Message|Write in this thread)/ });
const jump = (page: Page) => page.locator(".chat-jump");
const entry = (page: Page, seq: number) => page.locator(`[data-seq="${seq}"]`);
const fromEnd = (page: Page) => pane(page).evaluate((el) => el.scrollHeight - el.clientHeight - el.scrollTop);
const top = async (el: Locator) => (await el.boundingBox())!.y;

/** Two frames: the layout, its observers, and what they changed. */
const settle = (page: Page) =>
  page.evaluate(() => new Promise<void>((done) => requestAnimationFrame(() => requestAnimationFrame(() => done()))));

/** The first entry that begins in view, by number and place: the line being read. */
const reading = (page: Page) =>
  pane(page).evaluate((el) => {
    const area = el.getBoundingClientRect();
    const seen = [...el.querySelectorAll<HTMLElement>("[data-seq]")].find((e) => e.getBoundingClientRect().top >= area.top)!;
    return { seq: Number(seen.dataset.seq), y: seen.getBoundingClientRect().top };
  });

/** Turns the wheel up until `done`, as fast as a person does. */
async function wheelBack(page: Page, done: () => Promise<boolean>, step = -400, turns = 200): Promise<void> {
  await pane(page).hover();
  for (let i = 0; i < turns && !(await done()); i++) {
    await page.mouse.wheel(0, step);
    await page.waitForTimeout(30);
  }
  expect(await done()).toBe(true);
  // The wheel may still be moving the page.
  await expect.poll(async () => {
    const before = await pane(page).evaluate((el) => el.scrollTop);
    await page.waitForTimeout(120);
    return (await pane(page).evaluate((el) => el.scrollTop)) - before;
  }).toBe(0);
}

/** A finger dragged over the messages: down (positive) reads back. It rests before it lifts. */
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
  await page.waitForTimeout(120);
  await cdp.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
  await cdp.detach();
}

/** Nothing wider than its place, no text over its box, and every button in reach. */
async function assertNothingCut(page: Page, name: string) {
  const wrong = await page.evaluate(() => {
    const found: string[] = [];
    if (document.documentElement.scrollWidth > innerWidth) found.push("the page scrolls sideways");
    if (document.documentElement.scrollHeight > innerHeight) found.push("the page itself scrolls, and not only the messages");
    for (const pane of document.querySelectorAll(".chat-transcript, .bot-list, .page-results")) {
      if (pane.scrollWidth > pane.clientWidth) found.push(`${pane.className} scrolls sideways`);
    }
    const parts = document.querySelectorAll<HTMLElement>(
      ".chat-top, .chat-box, .chat-line, .chat-card, .chat-fleet li, .chat-start, .chat-status, .chat-composer-row, .chat-note, .chat-ended, .chat-result",
    );
    for (const part of parts) {
      if (part.getClientRects().length === 0) continue;
      const edge = part.getBoundingClientRect();
      if (edge.right > innerWidth + 0.5 || edge.left < -0.5) found.push(`${part.className} is off the page`);
      for (const inner of part.querySelectorAll<HTMLElement>("button, a, p, small, b, time, span")) {
        // A table, code and one-line text cut or scroll in their own box.
        if (inner.closest("pre, table, .bots-cut, .sr-only") || inner.getClientRects().length === 0) continue;
        const at = inner.getBoundingClientRect();
        if (at.right > edge.right + 1 || at.left < edge.left - 10) found.push(`“${inner.textContent?.slice(0, 30)}” leaves ${part.className}`);
      }
    }
    return found;
  });
  expect(wrong, name).toEqual([]);
}

/** On a phone every target is at least 44 px high, and wide where it is only a picture. */
async function assertTouch(page: Page, name: string) {
  const small = await page.locator(".page-chat :is(button, a, summary, textarea), .menu-item, [role=dialog] button").evaluateAll((els) =>
    els
      .filter((el) => el.getClientRects().length > 0 && !el.closest(".chat-prose"))
      .map((el) => {
        const { width, height } = el.getBoundingClientRect();
        return { text: el.getAttribute("aria-label") ?? el.textContent, width, height };
      })
      .filter(({ width, height }) => height < 43.5 || width < 43.5),
  );
  expect(small, `${name}: targets under 44 px`).toEqual([]);
}

const SCENES = [
  "chat=main", "chat=email", "chat=party", "chat=printer", "chat=failed-thread", "chat=new", "chat=rule", "chat=every",
  "chat=hard", "chat=hello", "chat=error", "chat=results", "chat=main&quote&file", "chat=main&status=budget&only",
  "chat=main&status=archived", "chat=email&status=always",
];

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
    await site.open(page, "chat=main");

    for (const look of APPEARANCES) {
      await setAppearance(page, look);
      const shot = async (name: string) => {
        const full = `chat-${name}-${look.design}-${look.theme}-${vp.name}`;
        // A colour that is still changing would be in the picture.
        await page.evaluate(() => Promise.allSettled(document.getAnimations().filter((a) => a instanceof CSSTransition).map((a) => a.finished)));
        await assertNothingCut(page, full);
        if (vp.isPhone) await assertTouch(page, full);
        await csp.assertNoCspViolations(full);
        await saveScreenshot(page, `${full}.png`);
      };
      for (const scene of SCENES) {
        // As in the mockup: on a computer the panel stands beside the chat.
        await site.open(page, vp.isPhone || scene.includes("every") ? scene : `${scene}&panel`);
        await settle(page);
        await shot(scene.replace(/\W+/g, "-").replace("chat-", ""));
        if (scene === "chat=main") {
          await pane(page).evaluate((el) => { el.scrollTop = 0; });
          await settle(page);
          await shot("main-top");
        }
        if (scene === "chat=party" || scene === "chat=email") {
          await page.locator(".chat-start-row").click();
          await shot(`${scene.slice(5)}-open`);
        }
        if (scene === "chat=every") {
          for (const [i, place] of [0, 0.33, 0.66].entries()) {
            await pane(page).evaluate((el, part) => { el.scrollTop = el.scrollHeight * part; }, place);
            await settle(page);
            await shot(`every-${i}`);
          }
        }
      }
      for (const kind of ["bot", "own", "long"]) {
        await site.open(page, `chat=email&bring=${kind}`);
        const sheet = page.getByRole("dialog", { name: "Bring this to the main chat?" });
        await expect(sheet.getByLabel("Text")).toBeFocused();
        await expect(sheet.getByRole("button", { name: "Bring over" })).toBeInViewport({ ratio: 1 });
        await shot(`bring-${kind}`);
      }
      for (const hits of ["found", "none", "failed"]) {
        await site.open(page, `search=launch&hits=${hits}`);
        await shot(`search-${hits}`);
      }
    }
    await csp.assertNoCspViolations("the end");
    watch.assertClean();
    await context.close();
  });

  test(`text at 200 percent stays readable, at ${vp.name}`, async ({ browser }) => {
    const context = await browser.newContext({ viewport: { width: vp.width, height: vp.height }, reducedMotion: "reduce" });
    const page = await context.newPage();
    for (const scene of ["chat=every", "chat=hard", "chat=party", "chat=main&status=budget&quote&file", "chat=results", "chat=email&bring=bot"]) {
      await site.open(page, scene);
      await doubleText(page);
      await settle(page);
      await assertNothingCut(page, `${scene} at 200 percent`);
      await saveScreenshot(page, `chat-200-${scene.replace(/\W+/g, "-")}-${vp.name}.png`);
    }
    await context.close();
  });
}

test.describe("reading on a computer, with the wheel", () => {
  test("older messages come by themselves and do not move the line being read", async ({ page }) => {
    await site.open(page, "chat=paged");
    expect(await fromEnd(page)).toBeLessThan(1);
    // The page takes 700 ms to load older ones. The place is read while it does.
    await wheelBack(page, () => page.evaluate(() => window.chat.loads > 0));
    for (let loads = 1; loads < 5; loads++) {
      const before = await reading(page);
      await expect(page.getByRole("button", { name: "Loading…" }), "still loading").toHaveCount(1, { timeout: 1 });
      await expect(page.getByRole("button", { name: "Loading…" })).toHaveCount(0);
      await settle(page);
      expect(Math.abs((await top(entry(page, before.seq))) - before.y), `load ${loads}`).toBeLessThanOrEqual(1);
      await wheelBack(page, () => page.evaluate((n) => window.chat.loads > n, loads));
    }
    await wheelBack(page, async () => (await entry(page, 1).count()) > 0 && (await pane(page).evaluate((el) => el.scrollTop)) === 0);
    await expect(page.getByRole("button", { name: /earlier/ })).toHaveCount(0);
    expect(await page.evaluate(() => window.chat.loads)).toBe(5);
  });

  test("the line stays through every load while the wheel keeps turning", async ({ page }) => {
    await site.open(page, "chat=paged");
    await pane(page).hover();
    // Between two frames an entry moves by what was scrolled, and by nothing else.
    await page.evaluate(() => {
      const pane = document.querySelector<HTMLElement>(".chat-transcript")!;
      const w = window as unknown as { jumps: number[] };
      w.jumps = [];
      let last: { el: HTMLElement; y: number } | null = null;
      const look = () => {
        if (last?.el.isConnected) w.jumps.push(last.el.getBoundingClientRect().top - last.y);
        const area = pane.getBoundingClientRect();
        const el = [...pane.querySelectorAll<HTMLElement>("[data-seq]")].find((e) => e.getBoundingClientRect().top >= area.top + 200);
        last = el ? { el, y: el.getBoundingClientRect().top } : null;
        requestAnimationFrame(look);
      };
      requestAnimationFrame(look);
    });
    for (let i = 0; i < 120; i++) {
      await page.mouse.wheel(0, -120);
      await page.waitForTimeout(16);
    }
    expect(await page.evaluate(() => window.chat.loads)).toBeGreaterThan(1);
    const jumps = await page.evaluate(() => (window as unknown as { jumps: number[] }).jumps);
    // Up only, and never by a page of messages.
    expect(Math.min(...jumps)).toBeGreaterThanOrEqual(-1);
    expect(Math.max(...jumps)).toBeLessThan(700);
  });

  test("new messages wait behind a button while he reads back, and begin at the New line", async ({ page }) => {
    await site.open(page, "chat=paged");
    await wheelBack(page, async () => (await fromEnd(page)) > 700, -150);
    const before = await reading(page);
    await page.evaluate(() => window.chat.arrive(3));
    await expect(jump(page)).toHaveText("3 new messages");
    await settle(page);
    expect(Math.abs((await top(entry(page, before.seq))) - before.y)).toBeLessThanOrEqual(1);
    await page.evaluate(() => window.chat.arrive(1));
    await expect(jump(page)).toHaveText("4 new messages");
    await jump(page).click();
    await expect(jump(page)).toHaveCount(0);
    await expect(page.locator(".chat-new")).toBeInViewport();
    await expect(entry(page, 304)).toBeInViewport();
    await expect(pane(page)).toBeFocused();
    // At the end again, so what comes now is followed and gets no button.
    await page.evaluate(() => window.chat.arrive(2));
    await expect(entry(page, 306)).toBeInViewport();
    await expect(jump(page)).toHaveCount(0);
  });

  test("a reply being written is followed at the end, and nothing above moves the page", async ({ page }) => {
    await site.open(page, "chat=paged");
    for (let i = 1; i < 30; i++) {
      await page.evaluate((n) => window.chat.write("Three prices are out of date. ".repeat(n)), i * 3);
      await settle(page);
      expect(await fromEnd(page)).toBeLessThan(1);
    }
    await wheelBack(page, async () => (await fromEnd(page)) > 900, -150);
    const before = await reading(page);
    await page.evaluate(() => window.chat.write("It went on. ".repeat(300)));
    await page.evaluate((seq) => window.chat.grow(seq), before.seq - 2);
    await settle(page);
    expect(Math.abs((await top(entry(page, before.seq))) - before.y)).toBeLessThanOrEqual(1);
  });

  test("a reply that is being written does not hold the wheel back, however slowly it turns", async ({ page }) => {
    await site.open(page, "chat=paged");
    await pane(page).hover();
    await page.evaluate(() => {
      let words = "";
      const write = () => {
        words += "one more word ";
        window.chat.write(words);
        if (words.length < 20_000) requestAnimationFrame(write);
      };
      write();
    });
    await page.waitForTimeout(200);
    expect(await fromEnd(page)).toBeLessThan(60);
    const at = () => pane(page).evaluate((el) => el.scrollTop);
    const before = await at();
    for (let i = 0; i < 15; i++) {
      await page.mouse.wheel(0, -12);
      await page.waitForTimeout(30);
    }
    await page.waitForTimeout(200);
    // The reply grew under him the whole time, and he got the 180 px he asked for.
    expect(before - (await at())).toBeGreaterThan(80);
    const line = await reading(page);
    await page.waitForTimeout(400);
    expect(Math.abs((await top(entry(page, line.seq))) - line.y)).toBeLessThanOrEqual(1);
  });

  test("what he opens stays under the pointer, also at the end", async ({ page }) => {
    await site.open(page, "chat=paged");
    const fold = entry(page, 299).locator("summary");
    await fold.scrollIntoViewIfNeeded();
    await settle(page);
    const before = await top(fold);
    await fold.click();
    await expect(entry(page, 299).locator("details")).toHaveAttribute("open", "");
    await settle(page);
    expect(Math.abs((await top(fold)) - before)).toBeLessThanOrEqual(1);
  });

  test("it opens where unread starts, tells what was read, and goes to the end when he sends", async ({ page }) => {
    await site.open(page, "chat=unread");
    const line = page.locator(".chat-new");
    await expect(line).toBeInViewport();
    const area = (await pane(page).boundingBox())!;
    expect((await top(line)) - area.y).toBeLessThan(60);
    const read = () => page.evaluate(() => window.chat.read);
    await expect.poll(async () => (await read()).length).toBeGreaterThan(0);
    const first = (await read()).at(-1)!;
    expect(first).toBeGreaterThan(96);
    expect(first).toBeLessThan(120);
    // One more arrives before he got to the end: unread still starts where it did.
    await page.evaluate(() => window.chat.arrive(1));
    await expect(jump(page)).toHaveText("1 new message");
    await expect(line).toHaveCount(1);
    await expect(line).toBeInViewport();
    await box(page).fill("Go on");
    await box(page).press("Enter");
    await expect(entry(page, 122)).toBeInViewport();
    await expect(line).toHaveCount(0);
    await expect.poll(async () => (await read()).at(-1)).toBe(122);
    const all = await read();
    expect(all).toEqual([...all].sort((a, b) => a - b));
  });

  test("a message found is brought into the middle, marked and focused, and again when asked again", async ({ page }) => {
    await site.open(page, "chat=long&at=700");
    const found = entry(page, 700);
    await expect(found).toBeFocused();
    await expect(found).toBeInViewport({ ratio: 1 });
    await wheelBack(page, async () => !(await found.isVisible()) || (await top(found)) > 900);
    await page.evaluate(() => window.chat.go(700));
    await expect(found).toBeInViewport({ ratio: 1 });
    await page.evaluate(() => window.chat.go(1500));
    await expect(entry(page, 1500)).toBeFocused();
    await expect(entry(page, 1500)).toBeInViewport({ ratio: 1 });
  });

  test("from the middle of a chat, newer messages load too, and the newest are one press or one message away", async ({ page }) => {
    await site.open(page, "chat=middle&at=125");
    await expect(entry(page, 125)).toBeInViewport({ ratio: 1 });
    await expect(jump(page)).toHaveText("Go to the newest messages");
    await wheelBack(page, async () => (await entry(page, 170).count()) > 0, 150);
    const before = await reading(page);
    await page.waitForTimeout(800);
    expect(Math.abs((await top(entry(page, before.seq))) - before.y)).toBeLessThanOrEqual(1);
    await jump(page).click();
    await expect(entry(page, 300)).toBeInViewport();
    await expect.poll(() => fromEnd(page)).toBeLessThan(1);
    await expect(jump(page)).toHaveCount(0);

    await site.open(page, "chat=middle&at=125");
    await expect(entry(page, 125)).toBeFocused();
    await box(page).fill("Go on");
    await box(page).press("Enter");
    await expect(entry(page, 301)).toBeInViewport();
    await expect.poll(() => fromEnd(page)).toBeLessThan(1);
  });

  test("2,000 messages: only some are drawn, in both directions", async ({ page }) => {
    test.setTimeout(120_000);
    await site.open(page, "chat=long");
    const drawn = () => page.locator(".chat-entry").count();
    expect(await drawn()).toBe(80);
    let most = 0;
    await wheelBack(page, async () => {
      most = Math.max(most, await drawn());
      return (await entry(page, 1).count()) > 0 && (await pane(page).evaluate((el) => el.scrollTop)) === 0;
    }, -4000, 1000);
    expect(most).toBeLessThanOrEqual(240);
    await pane(page).focus();
    for (let i = 0; i < 12; i++) await page.keyboard.press("PageDown");
    await expect.poll(async () => (await reading(page)).seq).toBeGreaterThan(20);
    expect(await drawn()).toBeLessThanOrEqual(240);
    // From far back, one key in the box is not felt.
    const slow = await box(page).evaluate(async (el: HTMLTextAreaElement) => {
      el.focus();
      const start = performance.now();
      for (let i = 0; i < 20; i++) {
        document.execCommand("insertText", false, "a");
        await new Promise((done) => requestAnimationFrame(done));
      }
      return (performance.now() - start) / 20;
    });
    console.log(`one key with 2,000 messages: ${slow.toFixed(1)} ms with its frame`);
    expect(slow).toBeLessThan(100);
  });

  test("a wider or narrower window keeps the line, and the end stays the end", async ({ page }) => {
    await page.setViewportSize({ width: 1280, height: 800 });
    await site.open(page, "chat=paged");
    await page.setViewportSize({ width: 700, height: 500 });
    await settle(page);
    expect(await fromEnd(page)).toBeLessThan(1);
    await page.setViewportSize({ width: 1280, height: 800 });
    await wheelBack(page, async () => (await fromEnd(page)) > 900, -150);
    const before = await reading(page);
    await page.setViewportSize({ width: 700, height: 600 });
    await settle(page);
    expect(Math.abs((await top(entry(page, before.seq))) - before.y)).toBeLessThanOrEqual(1);
  });
});

test.describe("reading on a phone, with a finger", () => {
  async function phonePage(browser: Browser, size: { width: number; height: number }) {
    const context = await browser.newContext({ viewport: size, isMobile: true, hasTouch: true });
    return context.newPage();
  }
  const restore = (page: Page) => page.getByTestId("chat-restore");

  for (const size of TOUCH_PHONES) {
    test(`reading back hides the rows around, and loads without moving, at ${size.width} px`, async ({ browser }) => {
      const page = await phonePage(browser, size);
      await site.open(page, "chat=paged");
      await box(page).fill("Half a thought");
      for (let i = 0; i < 6 && !(await restore(page).isVisible()); i++) await drag(page, 220);
      await expect(restore(page)).toBeVisible();
      await expect(page.locator(".chat-top")).toBeHidden();
      await expect(box(page)).toBeHidden();

      // New messages while he reads: the button, and not a move.
      let before = await reading(page);
      await page.evaluate(() => window.chat.arrive(3));
      await expect(jump(page)).toHaveText("3 new messages");
      await settle(page);
      expect(Math.abs((await top(entry(page, before.seq))) - before.y)).toBeLessThanOrEqual(1);
      await expect(restore(page)).toBeVisible();

      for (let i = 0; i < 60 && (await page.evaluate(() => window.chat.loads)) === 0; i++) await drag(page, 300);
      expect(await page.evaluate(() => window.chat.loads)).toBeGreaterThan(0);
      before = await reading(page);
      await expect(page.getByRole("button", { name: "Loading…" })).toHaveCount(0);
      await page.waitForTimeout(300);
      expect(Math.abs((await top(entry(page, before.seq))) - before.y)).toBeLessThanOrEqual(1);

      // The rows come back around the same line, with what was typed.
      before = await reading(page);
      await restore(page).tap();
      await expect(box(page)).toHaveValue("Half a thought");
      await settle(page);
      expect(Math.abs((await top(entry(page, before.seq))) - before.y)).toBeLessThanOrEqual(1);

      await jump(page).tap();
      await expect(entry(page, 303)).toBeInViewport();
      await expect(jump(page)).toHaveCount(0);
      await page.context().close();
    });
  }

  test("a keyboard that opens keeps the newest message in view", async ({ browser }) => {
    const page = await phonePage(browser, TOUCH_PHONES[0]);
    await site.open(page, "chat=paged");
    await page.setViewportSize({ width: 375, height: 380 });
    await settle(page);
    expect(await fromEnd(page)).toBeLessThan(1);
    await box(page).fill("One\nTwo\nThree\nFour");
    await settle(page);
    expect(await fromEnd(page)).toBeLessThan(1);
    await page.context().close();
  });
});

test("everything works from the keyboard", async ({ page }) => {
  await site.open(page, "chat=main");
  await page.getByRole("button", { name: "More for Ada" }).press("Enter");
  await expect(page.getByRole("menuitem", { name: /^Start fresh/ })).toBeFocused();
  await page.keyboard.press("Escape");
  await page.getByRole("button", { name: "Ada’s work and files" }).focus();
  await page.keyboard.press("Tab");
  await expect(pane(page)).toBeFocused();
  await page.keyboard.press("Home");
  await expect(entry(page, 1)).toBeInViewport();

  // The menu of his own message shows itself when the keyboard reaches it.
  await page.keyboard.press("Tab");
  const more = entry(page, 1).getByRole("button", { name: "More for your message" });
  await expect(more).toBeFocused();
  await expect(more).toHaveCSS("opacity", "1");
  await page.keyboard.press("Enter");
  await page.keyboard.press("ArrowDown");
  await expect(page.getByRole("menuitem", { name: "Reply" })).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(page.getByText("Reply to yourself: Can you write a plan for the launch?")).toBeVisible();

  await expect(box(page)).toBeFocused();
  await page.keyboard.type("The second page");
  await page.keyboard.press("Enter");
  const quoted = page.getByRole("button", { name: "Reply to you: Can you write a plan for the launch?" });
  await expect(quoted).toBeInViewport();
  await quoted.press("Enter");
  await expect(entry(page, 1)).toBeFocused();
  await expect(entry(page, 1)).toBeInViewport({ ratio: 1 });
});

test("nothing moves with reduced motion", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await site.open(page, "chat=every");
  const moving = await page.locator(".page-chat").evaluate((el) =>
    el.getAnimations({ subtree: true }).filter((a) => a.playState === "running" && (a.effect?.getTiming().iterations ?? 1) === Infinity).length,
  );
  expect(moving).toBe(0);
});
