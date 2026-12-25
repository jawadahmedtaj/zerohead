import { expect, test, type Browser, type Page } from "@playwright/test";
import { botEntry, botRun, type FakeBotChats } from "../src/test/botChats";
import { answer, company, serveApp, task } from "./chatsSite";
import { box, entry, fromEnd, pane, reading, settle, wheelBack } from "./chatChecks";
import { installLoopbackConnectCspSimulation } from "./connectCsp";
import { APPEARANCES, ensureScreenshotDirs, saveViewport, setAppearance, watchPage } from "./helpers";

/**
 * Chats and Workspace as two views of the built app (`plan/51` §3, package W): the switch, where each
 * view is left and found again, old addresses, links, a tapped notification, the first start, and a
 * computer from before chats. The page's socket is answered by the test, as in `chats-page.spec.ts`.
 */

let site: Awaited<ReturnType<typeof serveApp>>;
test.beforeAll(async () => {
  site = await serveApp();
});
test.afterAll(() => site?.close());

const DESKTOP = { name: "desktop", width: 1280, height: 800 };
const PHONE = { name: "phone", width: 390, height: 844 };
const SMALL = { name: "small phone", width: 360, height: 640 };

async function start(browser: Browser, { width, height }: { width: number; height: number }, fake: FakeBotChats = company(), touch = false) {
  const context = await browser.newContext({
    viewport: { width, height }, reducedMotion: "reduce", hasTouch: touch, isMobile: touch, serviceWorkers: "block",
  });
  const page = await context.newPage();
  page.setDefaultTimeout(20_000);
  const watch = watchPage(page);
  watch.setAllowedHost(new URL(site.baseUrl).host);
  const computer = await answer(page, fake);
  // Enough work that the lists of Workspace scroll.
  computer.rest["tasks.list"] = () => ({
    tasks: Array.from({ length: 60 }, (_, i) => ({ ...task(`w-${i}`, `Order poster ${i}`, "todo", i), number: i + 1 })),
  });
  computer.rest["tasks.get"] = ({ task_id }) => ({
    task: String(task_id).startsWith("w-")
      ? task(String(task_id), "Order poster", "todo", 1)
      : { ...task(String(task_id), "Launch email", "in_progress", 1), kind: "chat" },
  });
  const open = async (path: string) => {
    await page.goto(site.baseUrl + path);
    await expect(page.locator(".shell, .first-start")).toBeVisible();
    await page.evaluate(() => document.fonts.ready);
  };
  const path = () => new URL(page.url()).pathname + new URL(page.url()).search;
  return { page, context, watch, computer, open, path };
}

/** A chat long enough to read back in. */
function long(): FakeBotChats {
  const fake = company();
  fake.chat("ada", "chat-ada", Array.from({ length: 60 }, (_, i) =>
    i % 2
      ? botEntry(i + 1, "reply", { text: `Answer ${i + 1}. ${"A few more words. ".repeat(i % 7)}`, run: botRun(`r-${i}`) })
      : botEntry(i + 1, "owner", { text: `Question ${i + 1}` }),
  ));
  return fake;
}

const views = (page: Page) => page.getByRole("group", { name: "View" });
const switchTo = (page: Page, name: RegExp) => views(page).getByRole("button", { name }).click();
const workspace = (page: Page) => page.getByTestId("workspace-pane");
const scrolled = (page: Page) => workspace(page).evaluate((el) => el.scrollTop);

for (const vp of [DESKTOP, PHONE]) {
  test(`the switch brings him back to where he was in both views, at ${vp.name}`, async ({ browser }) => {
    const phone = vp === PHONE;
    const { page, context, watch, open, path } = await start(browser, vp, long(), phone);
    await open("/tasks?show=all");
    await expect(page.getByRole("link", { name: /Order poster 40/ })).toBeVisible();
    await workspace(page).hover();
    await page.mouse.wheel(0, 900);
    await expect.poll(() => scrolled(page)).toBeGreaterThan(500);
    await page.waitForTimeout(300);
    const at = await scrolled(page);

    await switchTo(page, /^Chats/);
    await page.getByRole("navigation", { name: "Chats" }).getByRole("link", { name: /^Ada/ }).click();
    await expect(box(page)).toBeEnabled();
    await expect.poll(() => fromEnd(page)).toBeLessThan(2);
    await box(page).fill("Not sent yet");
    await wheelBack(page, async () => (await fromEnd(page)) > 900);
    let read = await reading(page);
    const chat = path();

    // In a chat on a phone the way to the switch is the list.
    if (phone) {
      // Reading back hid the top of the chat. One button brings it back.
      await page.getByTestId("chat-restore").click();
      await expect(box(page)).toBeVisible();
      await settle(page);
      // The top takes a line of the messages, so this is the place he leaves.
      read = await reading(page);
      await page.getByRole("button", { name: "Back to chats" }).click();
    }
    await switchTo(page, /^Workspace/);
    expect(path()).toBe("/tasks?show=all");
    await expect.poll(() => scrolled(page)).toBeCloseTo(at, -0.5);

    if (phone) await page.goBack().then(() => page.goBack());
    else await switchTo(page, /^Chats/);
    await expect.poll(path).toBe(chat);
    await expect(entry(page, read.seq)).toBeVisible();
    await settle(page);
    const again = await reading(page);
    expect(again.seq).toBe(read.seq);
    expect(Math.abs(again.y - read.y)).toBeLessThan(3);
    // On a phone the box waits behind the button while he reads back.
    const show = page.getByTestId("chat-restore");
    if (phone && (await show.isVisible())) await show.click();
    await expect(box(page)).toHaveValue("Not sent yet");

    // Back goes to Workspace at the same place, not through a page in between.
    if (!phone) {
      await page.goBack();
      expect(path()).toBe("/tasks?show=all");
      await expect.poll(() => scrolled(page)).toBeCloseTo(at, -0.5);
      await page.goForward();
      await expect.poll(async () => (await reading(page)).seq).toBe(read.seq);
    }
    watch.assertClean();
    await context.close();
  });
}

test("the panel stays as he left it on the other side of a switch", async ({ browser }) => {
  const { page, context, open, path } = await start(browser, { width: 820, height: 900 });
  await open("/chats/ada?panel=1");
  await expect(page.locator(".bot-panel")).toBeVisible();
  await page.getByRole("link", { name: "Open in Workspace" }).click();
  expect(path()).toBe("/agents/ada");
  await switchTo(page, /^Chats/);
  await expect(page.locator(".bot-panel")).toBeVisible();
  expect(path()).toBe("/chats/ada?panel=1");
  await context.close();
});

test("the choice decides where the app starts, and only that", async ({ browser }) => {
  const { page, context, open, path } = await start(browser, DESKTOP);
  await open("/");
  await expect(page.getByRole("complementary", { name: "Sidebar" })).toBeVisible();
  await open("/settings/general");
  await page.getByRole("button", { name: "Open with Chats" }).click();
  await expect(page.getByRole("button", { name: "Open with Workspace" })).toBeVisible();
  expect(path()).toBe("/settings/general");

  // As from the home screen of a phone.
  const next = await context.newPage();
  await answer(next, company());
  await next.goto(`${site.baseUrl}/`);
  await expect(next.getByRole("navigation", { name: "Chats" })).toBeVisible();
  expect(new URL(next.url()).pathname).toBe("/chats");
  // Home is still an address of its own, and Back does not bounce off it.
  await next.goto(`${site.baseUrl}/tasks`);
  await expect(next.getByRole("complementary", { name: "Sidebar" })).toBeVisible();
  await next.getByRole("link", { name: /^Home/ }).first().click();
  await expect(next.getByRole("heading", { level: 1 })).toBeVisible();
  expect(new URL(next.url()).pathname).toBe("/");
  await next.goBack();
  await expect.poll(() => new URL(next.url()).pathname).toBe("/tasks");
  await context.close();
});

test("old addresses and a tapped notification open the chat", async ({ browser }) => {
  const { page, context, open, path, computer } = await start(browser, DESKTOP);
  const said = (text: string) => pane(page).getByText(text).first();
  await open("/assistants/ada/t-email");
  await expect(said("Write a short email for the launch.")).toBeVisible();
  expect(path()).toBe("/chats/ada/t-email");
  // Tapped while the app is closed: the browser opens the address. A chat may be named as a task.
  await open("/tasks/t-party");
  await expect(said("Plan a small party.")).toBeVisible();
  expect(path()).toBe("/chats/ada/t-party");

  // Tapped while it is open: the service worker asks the page to go there.
  const tap = (url: string) =>
    page.evaluate((to) => navigator.serviceWorker.dispatchEvent(new MessageEvent("message", { data: { type: "zerohead:navigate", url: to } })), url);
  await tap("/chats/ada?at=2");
  await expect(entry(page, 2)).toBeInViewport();
  expect(path()).toBe("/chats/ada?at=2");
  await page.goto(`${site.baseUrl}/tasks`);
  await expect(page.getByRole("complementary", { name: "Sidebar" })).toBeVisible();
  await tap("/tasks/t-email");
  await expect(said("Write a short email for the launch.")).toBeVisible();
  await page.goBack();
  await expect.poll(path).toBe("/tasks");
  expect(computer.asked.filter((method) => method === "bot_chats.send")).toHaveLength(0);
  await context.close();
});

test("a computer from before chats looks as before", async ({ browser }) => {
  const { page, context, open, path, computer } = await start(browser, DESKTOP);
  computer.level = 72;
  await page.addInitScript(() => localStorage.setItem("zerohead.view", "chats"));
  await open("/");
  await expect(page.getByRole("complementary", { name: "Sidebar" })).toBeVisible();
  expect(path()).toBe("/");
  await expect(views(page)).toHaveCount(0);
  await open("/chats/ada/t-email");
  await expect.poll(path).toBe("/assistants/ada/t-email");
  await open("/settings/general");
  await expect(page.getByRole("button", { name: /^Switch to/ }).first()).toBeVisible();
  await expect(page.getByRole("button", { name: "Open with Chats" })).toHaveCount(0);
  expect(computer.asked.filter((method) => method.startsWith("bot_chats."))).toEqual([]);
  await context.close();
});

for (const vp of [DESKTOP, PHONE, SMALL]) {
  test(`the changed screens in both designs and themes, at ${vp.name}`, async ({ browser }) => {
    test.setTimeout(400_000);
    ensureScreenshotDirs();
    const phone = vp !== DESKTOP;
    const { page, context, watch, computer, open } = await start(browser, vp, company(), phone);
    const csp = await installLoopbackConnectCspSimulation(page, site.dir, site.baseUrl);
    const companies = () => ({ companies: [] });
    const run = { ...botRun("r-e"), agent_id: "ada", task_id: "t-email", exit_code: 0, session_id: null, result_text: "Here it is.", updated_at: 1, input_tokens: null, output_tokens: null, cost_e7: 200_000 };
    const agent = (await import("./chatsSite")).ADA;
    Object.assign(computer.rest, {
      "agents.get": () => ({ agent }),
      "runs.get": () => ({ run }),
      "instance.settings": () => ({ settings: { max_runs: 2, runs_per_hour: 12 } }),
    });
    const tools = (state: string) => () => ({ harnesses: [{ harness: "claude_code", state, install: {}, sign_in: { state: "unknown" } }] });
    const screens: { name: string; path: string; none?: boolean; tool?: string; then?: () => Promise<void> }[] = [
      { name: "home", path: "/" },
      { name: "tasks", path: "/tasks" },
      { name: "agent", path: "/agents/ada" },
      { name: "run", path: "/runs/r-e" },
      { name: "appearance", path: "/settings/general#appearance" },
      { name: "search", path: "/tasks", then: async () => {
        await page.keyboard.press("Control+k");
        await page.getByRole("searchbox").fill("launch");
        await expect(page.getByRole("region", { name: "Messages" }).getByRole("link").first()).toBeVisible();
      } },
      { name: "first-start", path: "/", none: true },
      { name: "first-start-no-tool", path: "/", none: true, tool: "found" },
      { name: "agent-tools", path: "/settings/agent-tools", none: true, tool: "found" },
    ];
    await open("/");
    for (const look of APPEARANCES) {
      await setAppearance(page, look);
      for (const { name, path, none, tool, then } of screens) {
        if (none) computer.rest["companies.list"] = companies;
        else delete computer.rest["companies.list"];
        computer.rest["harness.list"] = tools(tool ?? "connected");
        await open(path);
        await expect(page.locator("main, .first-start").first()).toBeVisible();
        await settle(page);
        await then?.();
        await settle(page);
        const full = `${name}-${look.design}-${look.theme}-${vp.name.replace(" ", "-")}`;
        await saveViewport(page, `w-${full}.png`);
        expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), `${full} scrolls sideways`).toBe(true);
        if (phone) {
          const small = await page.locator(".view-switch button, .first-start :is(button, a, input), .company-btn, .brand").evaluateAll((els) =>
            els.filter((el) => el.getClientRects().length > 0 && !el.closest(".tk-note"))
              .map((el) => ({ text: el.textContent, h: el.getBoundingClientRect().height, w: el.getBoundingClientRect().width }))
              .filter(({ h, w }) => h < 43.5 || w < 27),
          );
          expect(small, `${full}: targets under 44 px`).toEqual([]);
        }
        await csp.assertNoCspViolations(full);
      }
    }
    watch.assertClean();
    await context.close();
  });
}
