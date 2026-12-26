import { expect, test, type Browser, type Page } from "@playwright/test";
import { botEntry, botRun, type FakeBotChats } from "../src/test/botChats";
import { answer, company, serveApp, working, type Computer } from "./chatsSite";
import { assertNothingCut, assertTouch, box, drag, entry, fromEnd, jump, pane, reading, settle, top, wheelBack } from "./chatChecks";
import { installLoopbackConnectCspSimulation } from "./connectCsp";
import { APPEARANCES, ensureScreenshotDirs, saveScreenshot, setAppearance, watchPage } from "./helpers";

/**
 * The page of Chats in the built app (`plan/51`, package V3), under the hosted app's policy. The test
 * answers the page's socket itself with a small stand-in for `bot_chats.*`, so it needs no zerohead
 * server and no agent. What depends on scrolling is tried with a real wheel and real touches.
 */

let site: Awaited<ReturnType<typeof serveApp>>;
test.beforeAll(async () => {
  site = await serveApp();
});
test.afterAll(() => site?.close());

const DESKTOP = { name: "desktop", width: 1280, height: 800 };
const PHONE = { name: "phone", width: 390, height: 844 };

async function start(browser: Browser, { width, height }: { width: number; height: number }, fake: FakeBotChats = company(), touch = false) {
  const context = await browser.newContext({
    viewport: { width, height }, reducedMotion: "reduce", hasTouch: touch, isMobile: touch, serviceWorkers: "block",
  });
  const page = await context.newPage();
  page.setDefaultTimeout(20_000);
  const watch = watchPage(page);
  watch.setAllowedHost(new URL(site.baseUrl).host);
  const computer = await answer(page, fake);
  const open = async (path: string) => {
    await page.goto(site.baseUrl + path);
    await expect(page.locator(".chats")).toBeVisible();
    await page.evaluate(() => document.fonts.ready);
  };
  return { page, context, watch, computer, open };
}

/** A company where Ada's chat has `count` messages, the last `unread` of them not read. */
function long(count: number, unread = 0): FakeBotChats {
  const fake = company();
  const from = Date.now() - count * 60_000;
  const chat = fake.chat("ada", "chat-ada", Array.from({ length: count }, (_, i) => {
    const seq = i + 1;
    const at = from + i * 60_000;
    return seq % 2
      ? botEntry(seq, "owner", { at, text: `Question ${seq}` })
      : botEntry(seq, "reply", { at, text: `Answer ${seq}. ${"It has a few more words. ".repeat((seq * 7) % 9)}`, run: botRun(`r-${seq}`) });
  }));
  Object.assign(chat.conversation, { last_read_seq: count - unread, unread: Math.ceil(unread / 2) });
  return fake;
}
const readTo = ({ fake }: Computer) =>
  fake.calls.filter((call) => call.method === "bot_chats.read").map((call) => call.params.through_seq as number);

const SCREENS: { name: string; path: string; from?: () => FakeBotChats; set?: (fake: FakeBotChats) => void; then?: (page: Page, phone: boolean) => Promise<void> }[] = [
  { name: "list", path: "/chats" },
  { name: "chat", path: "/chats/ada" },
  { name: "thread", path: "/chats/ada/t-email" },
  { name: "work", path: "/chats/ada", from: working },
  { name: "own-thread", path: "/chats/ada/t-prices", from: working, then: (page) => page.getByRole("button", { name: /^Ada started this thread/ }).click() },
  { name: "bring", path: "/chats/ada/t-prices", from: working, then: (page) => page.locator(".chat-status").getByRole("button", { name: "Bring over" }).click() },
  { name: "stop-work", path: "/chats/ada/t-guests", from: working, then: (page) => page.getByRole("button", { name: "Stop Write the guest list" }).click() },
  { name: "working", path: "/chats/ada/t-printer" },
  { name: "question", path: "/chats/ada/t-party" },
  { name: "failed", path: "/chats/ada/t-form" },
  { name: "held", path: "/chats/cy" },
  { name: "paused", path: "/chats/dee" },
  { name: "panel", path: "/chats/ada?panel=1" },
  { name: "results", path: "/chats/ada?view=results" },
  { name: "archived", path: "/chats/ada?view=archived", set: (fake) => fake.change("t-email", { archived_at: Date.now() }) },
  { name: "gone", path: "/chats/ada/t-9" },
  { name: "not-ready", path: "/chats", set: (fake) => (fake.ready = false) },
  { name: "empty", path: "/chats", set: (fake) => fake.bots.clear() },
  { name: "stop", path: "/chats/ada/t-printer", then: (page) => page.locator(".chat-status").getByRole("button", { name: "Stop" }).click() },
  { name: "model", path: "/chats/ada", then: async (page, phone) => {
    if (!phone) return page.getByRole("button", { name: /^Model:/ }).click();
    await page.getByRole("button", { name: "More for Ada" }).click();
    await page.getByRole("menuitem", { name: /^Model/ }).click();
  } },
  { name: "menu", path: "/chats/ada", then: (page) => page.getByRole("button", { name: "More for Ada" }).click() },
  { name: "new-bot", path: "/chats", then: (page) => page.getByRole("button", { name: "New bot" }).click() },
];

for (const vp of [DESKTOP, PHONE]) {
  test(`every screen in both designs and themes, at ${vp.name}`, async ({ browser }) => {
    test.setTimeout(600_000);
    ensureScreenshotDirs();
    const phone = vp === PHONE;
    const { page, context, watch, computer, open } = await start(browser, vp, company(), phone);
    const csp = await installLoopbackConnectCspSimulation(page, site.dir, site.baseUrl);
    await open("/chats");
    for (const look of APPEARANCES) {
      await setAppearance(page, look);
      for (const { name, path, from, set, then } of SCREENS) {
        computer.use((from ?? company)());
        set?.(computer.fake);
        await open(path);
        await expect(page.locator('.chats [role="status"]', { hasText: /^(Loading|Opening)/ })).toHaveCount(0);
        await settle(page);
        await then?.(page, phone);
        await settle(page);
        const full = `chats-${name}-${look.design}-${look.theme}-${vp.name}`;
        await assertNothingCut(page, full);
        if (phone) await assertTouch(page, full);
        await csp.assertNoCspViolations(full);
        await saveScreenshot(page, `${full}.png`);
        // Nothing of Workspace stands around it.
        await expect(page.locator(".side, .tabs")).toHaveCount(0);
      }
    }
    watch.assertClean();
    await context.close();
  });
}

test.describe("on a computer", () => {
  test("work the bot started: its state changes in place, and its result goes over once", async ({ browser }) => {
    const { page, context, watch, computer, open } = await start(browser, DESKTOP, working());
    // The screens above left the hosted app's policy in the page, which a dialog needs its nonce for.
    const csp = await installLoopbackConnectCspSimulation(page, site.dir, site.baseUrl);
    await open("/chats/ada");
    const card = page.locator(".chat-fleet", { hasText: "Ask for the hall" });
    await expect(card.getByText("Using an app · $0.03")).toBeVisible();
    await expect(card.getByText("Failed: Claude Code lost its connection.")).toBeVisible();
    await settle(page);
    const before = await top(card);
    computer.fake.setWork("t-guests-task", { step: "writing" });
    await expect(card.getByText("Writing · $0.03")).toBeVisible();
    await settle(page);
    expect(Math.abs((await top(card)) - before)).toBeLessThanOrEqual(1);

    await card.getByRole("button", { name: "Try Ask for the hall again" }).click();
    await expect(card.getByText("Working", { exact: true })).toBeVisible();
    await card.getByRole("button", { name: "Bring over the result of Compare five printers for the posters" }).click();
    const sheet = page.getByRole("dialog");
    await expect(sheet.getByRole("textbox", { name: "Text" })).toHaveValue(/Blue Press/);
    await sheet.getByRole("button", { name: "Bring over" }).dblclick();
    await expect(sheet).toHaveCount(0);
    await expect(page.getByText(/You brought this from the thread/).last()).toBeVisible();
    await expect(card.getByText("Done. The result is in this chat · $0.12")).toBeVisible();
    await page.getByRole("button", { name: "Continue as work" }).click();
    await expect(page.getByRole("list", { name: "Work of Ada" })).toBeVisible();
    const calls = (method: string) => computer.fake.calls.filter((call) => call.method === `bot_chats.${method}`);
    expect(calls("bring").map((call) => call.params.result_id)).toEqual(["t-prices-task:1"]);
    expect([calls("retry_work").length, calls("continue_as_work").length]).toEqual([1, 1]);
    expect(calls("looking")[0]?.params.task_id).toBe("chat-ada");
    await csp.assertNoCspViolations("work");
    watch.assertClean();
    await context.close();
  });

  test("older messages come by themselves, the line stays, and new ones wait behind a button", async ({ browser }) => {
    const { page, context, computer, open } = await start(browser, DESKTOP, long(240));
    await open("/chats/ada");
    await expect(entry(page, 240)).toBeInViewport();
    expect(await fromEnd(page)).toBeLessThan(1);
    computer.delay = 400;
    const loads = () => computer.fake.calls.filter((call) => call.params.before_seq !== undefined).length;
    await wheelBack(page, async () => loads() > 0);
    for (let n = 1; n < 4; n++) {
      const before = await reading(page);
      await expect.poll(async () => page.getByRole("button", { name: "Loading…" }).count()).toBe(0);
      await settle(page);
      expect(Math.abs((await top(entry(page, before.seq))) - before.y), `load ${n}`).toBeLessThanOrEqual(1);
      await wheelBack(page, async () => loads() > n);
    }
    await expect.poll(async () => page.getByRole("button", { name: "Loading…" }).count()).toBe(0);
    computer.delay = 0;
    await settle(page);
    const line = await reading(page);
    computer.fake.add("chat-ada", "reply", { text: "A new answer.", run: botRun("r-new") });
    await expect(jump(page)).toHaveText("1 new message");
    await settle(page);
    expect(Math.abs((await top(entry(page, line.seq))) - line.y)).toBeLessThanOrEqual(1);
    computer.fake.add("chat-ada", "reply", { text: "One more.", run: botRun("r-more") });
    await expect(jump(page)).toHaveText("2 new messages");
    // The button leads to the New line, and at the end what comes is followed.
    await jump(page).click();
    await expect(jump(page)).toHaveCount(0);
    await expect(page.locator(".chat-new")).toBeInViewport();
    await expect(entry(page, 242)).toBeInViewport();
    await expect(pane(page)).toBeFocused();
    computer.fake.add("chat-ada", "reply", { text: "And the last.", run: botRun("r-last") });
    await expect(entry(page, 243)).toBeInViewport();
    await expect(jump(page)).toHaveCount(0);
    // A message he sends takes him to the end.
    await wheelBack(page, async () => (await fromEnd(page)) > 700, -150);
    await box(page).fill("Go on");
    await box(page).press("Enter");
    await expect(entry(page, 244)).toBeInViewport();
    await expect.poll(() => fromEnd(page)).toBeLessThan(1);
    await context.close();
  });

  test("it opens where unread starts, and only what was on the screen is read", async ({ browser }) => {
    const { page, context, computer, open } = await start(browser, DESKTOP, long(200, 40));
    await page.clock.install();
    await open("/chats/ada");
    await expect(page.locator(".chat-new")).toBeInViewport();
    expect((await top(page.locator(".chat-new"))) - (await top(pane(page)))).toBeLessThan(60);
    await expect.poll(() => readTo(computer).length).toBeGreaterThan(0);
    const first = readTo(computer).at(-1)!;
    expect(first).toBeGreaterThan(160);
    expect(first).toBeLessThan(200);
    // Under the results nothing is read, though more of it would fit.
    await page.getByRole("button", { name: "More for Ada" }).click();
    await page.getByRole("menuitem", { name: /^Results/ }).click();
    const told = readTo(computer).length;
    computer.fake.add("chat-ada", "reply", { text: "While away.", run: botRun("r-new") });
    await settle(page);
    await page.clock.runFor(700);
    await settle(page);
    expect(readTo(computer)).toHaveLength(told);
    await page.goBack();
    await expect(page.locator(".chat-new")).toBeInViewport();
    await pane(page).focus();
    await page.keyboard.press("End");
    await expect.poll(() => readTo(computer).at(-1)).toBe(201);
    const all = readTo(computer);
    expect(all).toEqual([...all].sort((a, b) => a - b));
    await context.close();
  });

  test("a message found opens in the middle of its chat, and Back returns to the search", async ({ browser }) => {
    const { page, context, open } = await start(browser, DESKTOP, long(400));
    await open("/chats");
    await page.getByRole("searchbox").fill("Question 101");
    await page.getByRole("region", { name: "Messages found" }).getByRole("link").first().click();
    await expect(entry(page, 101)).toBeFocused();
    await expect(entry(page, 101)).toBeInViewport({ ratio: 1 });
    await expect(jump(page)).toHaveText("Go to the newest messages");
    await expect(page.getByRole("searchbox")).toHaveValue("Question 101");
    // Asked for again after he went on, it is there again.
    await wheelBack(page, async () => !(await entry(page, 101).isVisible()) || (await top(entry(page, 101))) > 900);
    await page.getByRole("region", { name: "Messages found" }).getByRole("link").first().click();
    await expect(entry(page, 101)).toBeInViewport({ ratio: 1 });
    await jump(page).click();
    await expect(entry(page, 400)).toBeInViewport();
    // Once for each time it was asked for.
    await page.goBack();
    await page.goBack();
    await expect(page).toHaveURL(/\/chats\?q=Question\+101$/);
    await context.close();
  });

  test("a message written without a connection goes out by itself, once", async ({ browser }) => {
    const { page, context, computer, open } = await start(browser, DESKTOP);
    await open("/chats/ada");
    await expect(entry(page, 8)).toBeVisible();
    await computer.cut();
    await expect(page.getByText(/Reconnecting|Connection lost/).first()).toBeVisible();
    // What was there stays to be read.
    await expect(entry(page, 8)).toBeVisible();
    await box(page).fill("Written on the train");
    await box(page).press("Enter");
    await expect(page.getByText("Waiting for the connection")).toBeVisible();
    await expect(box(page)).toHaveValue("");
    computer.back();
    await page.getByRole("button", { name: "Reconnect" }).click();
    await expect(page.getByText("Waiting for the connection")).toHaveCount(0);
    await expect(entry(page, 9)).toContainText("Written on the train");
    expect(computer.fake.of("chat-ada").entries.filter((e) => e.text === "Written on the train")).toHaveLength(1);
    await expect(page.locator(".chat-mine", { hasText: "Written on the train" })).toHaveCount(1);
    await context.close();
  });

  test("no word of one chat shows in another, however slow the computer is", async ({ browser }) => {
    const { page, context, computer, open } = await start(browser, DESKTOP);
    await open("/chats/ada");
    await expect(entry(page, 8)).toBeVisible();
    await box(page).fill("Only for Ada");
    // Every state the page is drawn in is looked at, not only the last one.
    await page.evaluate(() => {
      const w = window as unknown as { mixed: string[] };
      w.mixed = [];
      const look = () => {
        const chat = document.querySelector(".chats-chat");
        const name = chat?.getAttribute("aria-label") ?? "";
        const words = (chat?.textContent ?? "") + (chat?.querySelector("textarea")?.value ?? "");
        if (name.includes("Bo") && /launch email|Only for Ada/i.test(words)) w.mixed.push(words.slice(0, 200));
      };
      new MutationObserver(look).observe(document.body, { subtree: true, childList: true, characterData: true, attributes: true });
    });
    computer.delay = 500;
    await page.getByRole("link", { name: /^Bo/ }).click();
    await expect(page.getByRole("heading", { name: "Bo", level: 1 })).toBeVisible();
    await expect(box(page)).toHaveValue("");
    await expect(pane(page).getByText("Three prices are out of date.")).toBeVisible();
    await page.getByRole("link", { name: /^Ada, lead/ }).click();
    await expect(box(page)).toHaveValue("Only for Ada");
    expect(await page.evaluate(() => (window as unknown as { mixed: string[] }).mixed)).toEqual([]);
    await context.close();
  });

  test("a press of a key draws nothing but the box, also with a long chat", async ({ browser }) => {
    const { page, context, computer, open } = await start(browser, DESKTOP, long(400));
    await open("/chats/ada");
    await expect(entry(page, 400)).toBeVisible();
    await box(page).fill("a");
    await settle(page);
    const asked = computer.asked.length;
    const result = await box(page).evaluate(async (el: HTMLTextAreaElement) => {
      let changes = 0;
      const watch = new MutationObserver((list) => (changes += list.length));
      for (const part of document.querySelectorAll(".bot-rail, .bot-transcript, .bot-panel, .chat-top")) {
        watch.observe(part, { subtree: true, childList: true, characterData: true, attributes: true });
      }
      el.focus();
      const start = performance.now();
      for (let i = 0; i < 40; i++) {
        document.execCommand("insertText", false, "b");
        await new Promise((done) => requestAnimationFrame(done));
      }
      const ms = (performance.now() - start) / 40;
      watch.disconnect();
      return { changes, ms };
    });
    console.log(`one key with its frame: ${result.ms.toFixed(1)} ms`);
    expect(result.changes).toBe(0);
    expect(computer.asked).toHaveLength(asked);
    await context.close();
  });

  test("Ctrl+K opens the search of the app, and a chat needs no request per row", async ({ browser }) => {
    const { page, context, computer, open } = await start(browser, DESKTOP);
    await page.clock.install();
    await open("/chats/ada");
    await expect(entry(page, 8)).toBeVisible();
    await settle(page);
    const count = (method: string) => computer.asked.filter((one) => one === method).length;
    expect(count("bot_chats.list")).toBe(1);
    expect(count("bot_chats.entries")).toBe(1);
    expect(count("runs.log")).toBe(0);
    const quiet = computer.asked.length;
    await page.clock.runFor(3_000);
    await settle(page);
    expect(computer.asked.slice(quiet), "asks nothing while nothing happens").toEqual([]);
    await page.keyboard.press("Control+k");
    await expect(page.getByRole("dialog")).toBeVisible();
    await context.close();
  });

  test("the panel is as wide as he drags it, also after a reload", async ({ browser }) => {
    const { page, context, open } = await start(browser, { width: 1280, height: 800 });
    await open("/chats/ada");
    const wide = async () => (await page.locator(".bot-panel").boundingBox())!.width;
    const edge = page.getByRole("separator", { name: "Width of the panel" });
    const before = await wide();
    const at = (await edge.boundingBox())!;
    await page.mouse.move(at.x + 5, 400);
    await page.mouse.down();
    await page.mouse.move(at.x - 145, 400, { steps: 5 });
    await page.mouse.up();
    expect(await wide()).toBeCloseTo(before + 150, -1);
    await page.reload();
    await expect.poll(wide).toBeCloseTo(before + 150, -1);
    // The chat keeps its room, whatever he asks for.
    await edge.press("Home");
    expect((await page.locator(".chats-middle").boundingBox())!.width).toBeGreaterThanOrEqual(379);
    await edge.dblclick();
    await expect.poll(wide).toBe(before);
    await context.close();
  });

  test("below 1000 px the panel takes the place of the chat, which stays as it was", async ({ browser }) => {
    const { page, context, open } = await start(browser, { width: 800, height: 700 });
    await open("/chats/ada");
    await box(page).fill("Half a thought");
    await expect(page.locator(".bot-panel")).toHaveCount(0);
    await page.getByRole("button", { name: "Ada’s work and files" }).click();
    await expect(page.locator(".bot-panel")).toBeVisible();
    await expect(box(page)).toBeHidden();
    await expect(page).toHaveURL(/panel=1/);
    await page.goBack();
    await expect(page.locator(".bot-panel")).toHaveCount(0);
    await expect(box(page)).toHaveValue("Half a thought");
    await context.close();
  });
});

test.describe("on a phone", () => {
  test("the list, a chat, its panel, and Back through all of them", async ({ browser }) => {
    const { page, context, open } = await start(browser, PHONE, company(), true);
    await open("/chats");
    await expect(page.locator(".chats-main")).toBeHidden();
    await page.getByRole("link", { name: /^Ada, lead/ }).tap();
    await expect(page.locator(".bot-rail")).toBeHidden();
    await expect(page.locator(".chats-chat")).toBeFocused();
    await page.getByRole("button", { name: "Ada’s work and files" }).tap();
    await expect(page.locator(".bot-panel")).toBeInViewport();
    await expect(page.getByRole("button", { name: "Back to the chat" })).toBeFocused();
    await page.locator(".bot-panel").getByRole("link", { name: /Launch email/ }).tap();
    await expect(page.getByRole("heading", { name: "Launch email", level: 1 })).toBeVisible();
    await page.goBack();
    await expect(page.locator(".bot-panel")).toBeInViewport();
    await page.getByRole("button", { name: "Back to the chat" }).tap();
    await expect(page.locator(".bot-panel")).toHaveCount(0);
    await page.getByRole("button", { name: "Back to chats" }).tap();
    await expect(page.locator(".bot-rail")).toBeVisible();
    await expect(page).toHaveURL(/\/chats$/);
    await context.close();
  });

  test("reading back hides the top and the box, and moves nothing", async ({ browser }) => {
    const { page, context, computer, open } = await start(browser, PHONE, long(120), true);
    await open("/chats/ada");
    await expect(entry(page, 120)).toBeInViewport();
    await box(page).fill("Half a thought");
    await drag(page, 300);
    await drag(page, 300);
    const restore = page.getByTestId("chat-restore");
    await expect(page.locator(".chat-top")).toBeHidden();
    await expect(box(page)).toBeHidden();
    await expect(restore).toBeVisible();
    let before = await reading(page);
    const assertStays = async () => {
      await settle(page);
      expect(Math.abs((await top(entry(page, before.seq))) - before.y)).toBeLessThanOrEqual(1);
    };
    await page.waitForTimeout(400);
    await assertStays();

    // A new message while he reads: the button, and not a move.
    computer.fake.add("chat-ada", "reply", { text: "A new answer.", run: botRun("r-new") });
    await expect(jump(page)).toHaveText("1 new message");
    await assertStays();
    await expect(restore).toBeVisible();

    // Older ones load under his finger.
    computer.delay = 400;
    const loads = () => computer.fake.calls.filter((call) => call.params.before_seq !== undefined).length;
    const oldest = () => page.locator(".bot-transcript [data-seq]").first().getAttribute("data-seq");
    const first = await oldest();
    await pane(page).evaluate((el) => { el.scrollTop = 1_500; });
    for (let i = 0; i < 10 && loads() === 0; i++) await drag(page, 300);
    expect(loads()).toBeGreaterThan(0);
    before = await reading(page);
    await expect(page.getByRole("button", { name: "Loading…" })).toHaveCount(0);
    expect(Number(await oldest())).toBeLessThan(Number(first));
    await assertStays();

    // The rows come back around the same line, with what was typed.
    await restore.tap();
    await expect(page.locator(".chat-top")).toBeVisible();
    await expect(box(page)).toHaveValue("Half a thought");
    await assertStays();
    await jump(page).tap();
    await expect(entry(page, 121)).toBeInViewport();
    await expect(jump(page)).toHaveCount(0);
    await context.close();
  });
});
