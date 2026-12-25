import { expect, test, type Browser, type Locator, type Page } from "@playwright/test";
import { botEntry, botRun, type FakeBotChats } from "../src/test/botChats";
import { answer, company, serveApp, type Computer } from "./chatsSite";
import { assertNothingCut, assertTouch, box, drag, entry, fromEnd, pane, reading, settle, top, wheelBack } from "./chatChecks";
import { installLoopbackConnectCspSimulation } from "./connectCsp";
import { APPEARANCES, ensureScreenshotDirs, saveScreenshot, setAppearance, watchPage } from "./helpers";

/**
 * The rest of today's Chat in a bot's chat (`plan/51`, package G2), in the built app under the hosted
 * app's policy. As in `chats-page.spec.ts` the test answers the page's socket itself, here as a
 * computer with API level 77. The wheel, the touches, the paste and the drop are real events.
 */

let site: Awaited<ReturnType<typeof serveApp>>;
test.beforeAll(async () => {
  site = await serveApp();
});
test.afterAll(() => site?.close());

const DESKTOP = { name: "desktop", width: 1280, height: 800 };
const PHONE = { name: "phone", width: 360, height: 740 };
const connected = (harness: string) => ({ harness, state: "connected", install: {}, sign_in: { state: "unknown" } });
const old = (id: string, title: string, last_message_at: number, company_id: string | null = "acme") => ({
  id, title, adapter: "claude_code", model: null, effort: null, company_id, company_name: company_id && "Acme", archived_at: null,
  created_at: 1, updated_at: 1, last_message_at, last_preview: null, is_running: false,
});

function setUp(computer: Computer) {
  let made = 0;
  computer.level = 77;
  Object.assign(computer.rest, {
    "harness.list": () => ({ harnesses: [connected("claude_code"), connected("codex"), connected("antigravity")] }),
    "standalone_chat.list": () => ({
      chats: [
        old("o-1", "Names for the shop", Date.now() - 86_400_000),
        old("o-2", "A trip along the coast in spring, with two children and a dog", Date.now() - 3 * 86_400_000, null),
        old("o-3", "Posters", Date.now() - 40 * 86_400_000),
      ],
    }),
    "attachments.upload_start": () => ({ upload_id: `up-${++made}`, chunk_size: 262_144 }),
    "attachments.upload_chunk": (p: Record<string, unknown>) => ({
      received_bytes: (p.offset as number) + Buffer.from(p.data_base64 as string, "base64").length,
    }),
    "attachments.upload_abort": () => ({}),
  });
}

async function start(browser: Browser, { width, height }: { width: number; height: number }, fake: FakeBotChats = company(), touch = false) {
  const context = await browser.newContext({
    viewport: { width, height }, reducedMotion: "reduce", hasTouch: touch, isMobile: touch, serviceWorkers: "block",
  });
  const page = await context.newPage();
  page.setDefaultTimeout(20_000);
  const watch = watchPage(page);
  watch.setAllowedHost(new URL(site.baseUrl).host);
  const computer = await answer(page, fake);
  setUp(computer);
  const open = async (path: string) => {
    await page.goto(site.baseUrl + path);
    await expect(page.locator(".chats")).toBeVisible();
    await expect(page.locator('.chats [role="status"]', { hasText: /^(Loading|Opening)/ })).toHaveCount(0);
    await page.evaluate(() => document.fonts.ready);
  };
  return { page, context, watch, computer, open };
}

/** Ada's chat with `count` messages, all of them read. */
function long(count: number): FakeBotChats {
  const fake = company();
  const from = Date.now() - count * 60_000;
  fake.chat("ada", "chat-ada", Array.from({ length: count }, (_, i) => {
    const seq = i + 1;
    const at = from + i * 60_000;
    return seq % 2
      ? botEntry(seq, "owner", { at, text: `Question ${seq}` })
      : botEntry(seq, "reply", { at, text: `Answer ${seq}. ${"It has a few more words. ".repeat((seq * 7) % 9)}`, run: botRun(`r-${seq}`) });
  }));
  return fake;
}

const more = (page: Page) => page.getByRole("button", { name: "More for Ada" });
const only = (page: Page) => page.getByRole("button", { name: "Answer only", exact: true });
const inMenu = async (page: Page, item: RegExp) => {
  await more(page).click();
  await page.getByRole("menuitem", { name: item }).click();
};
const model = async (page: Page, phone: boolean) => {
  if (phone) return inMenu(page, /^Model/);
  await page.locator(".chat-top").getByRole("button", { name: /^Model: / }).click();
};

/** Pastes or drops real files on what is there. The page must take them, or the browser would open them. */
async function transfer(target: Locator, action: "paste" | "drop", name: string) {
  const taken = await target.evaluate(async (element, { action, name }) => {
    const canvas = document.createElement("canvas");
    canvas.width = canvas.height = 8;
    canvas.getContext("2d")!.fillRect(0, 0, 8, 8);
    const image = await new Promise<Blob>((done) => canvas.toBlob((blob) => done(blob!)));
    const data = new DataTransfer();
    data.items.add(new File([image], name, { type: "image/png" }));
    const init = { bubbles: true, cancelable: true };
    return !element.dispatchEvent(
      action === "paste" ? new ClipboardEvent("paste", { ...init, clipboardData: data }) : new DragEvent("drop", { ...init, dataTransfer: data }),
    );
  }, { action, name });
  expect(taken).toBe(true);
}

const SCREENS: { name: string; path?: string; set?: (fake: FakeBotChats) => void; then?: (page: Page, phone: boolean) => Promise<void> }[] = [
  { name: "chat" },
  { name: "answer-only", set: (fake) => fake.change("chat-ada", { answer_only: true }) },
  { name: "own-tool", set: (fake) => fake.change("chat-ada", { adapter_override: "codex", model: { model: "gpt-6-luna", model_from: "chat", effort: "high", effort_from: "chat" } }) },
  { name: "tools", then: model },
  { name: "menu", then: (page) => more(page).click() },
  { name: "thread", path: "/chats/ada/t-email", set: (fake) => fake.change("t-email", { answer_only: true }) },
  { name: "live", set: (fake) => {
    fake.begin("chat-ada", "r-live");
    fake.write("chat-ada", "I looked at five printers.\n\n- **Blue Press** is the cheapest\n- North Print is the fastest");
  } },
  { name: "delete", then: (page) => inMenu(page, /^Delete the messages/) },
  { name: "old-chats", then: async (page) => {
    await inMenu(page, /old chat/);
    await page.getByRole("radio", { name: /A trip along the coast/ }).check();
  } },
  { name: "count", then: (page) => box(page).fill("One long line of text. ".repeat(2_700)) },
];

for (const vp of [DESKTOP, PHONE]) {
  test(`what is new, in both designs and themes, at ${vp.name}`, async ({ browser }) => {
    test.setTimeout(600_000);
    ensureScreenshotDirs();
    const phone = vp === PHONE;
    const { page, context, watch, computer, open } = await start(browser, vp, company(), phone);
    const csp = await installLoopbackConnectCspSimulation(page, site.dir, site.baseUrl);
    await open("/chats");
    for (const look of APPEARANCES) {
      await setAppearance(page, look);
      for (const { name, path = "/chats/ada", set, then } of SCREENS) {
        computer.use(company());
        set?.(computer.fake);
        await open(path);
        await settle(page);
        await then?.(page, phone);
        await settle(page);
        const full = `chat-parity-${name}-${look.design}-${look.theme}-${vp.name}`;
        await assertNothingCut(page, full);
        if (phone) await assertTouch(page, full);
        await csp.assertNoCspViolations(full);
        await saveScreenshot(page, `${full}.png`);
      }
    }
    watch.assertClean();
    await context.close();
  });
}

test.describe("on a computer", () => {
  test("a reply that is written moves nothing he reads, and its end neither", async ({ browser }) => {
    const { page, context, computer, open } = await start(browser, DESKTOP, long(80));
    await open("/chats/ada");
    await expect(entry(page, 80)).toBeInViewport();
    const run = computer.fake.begin("chat-ada");
    for (let i = 0; i < 6; i++) computer.fake.write("chat-ada", `Part ${i} of the answer. `);
    await expect(pane(page).getByText(/Part 5 of the answer/).first()).toBeVisible();
    // At the end it follows.
    computer.fake.write("chat-ada", "A new line.\n\n".repeat(30));
    await expect.poll(() => fromEnd(page)).toBeLessThanOrEqual(1);
    await expect(page.locator(".chat-time", { hasText: "Writing…" })).toBeInViewport();

    // He reads back with the wheel, and it goes on under him.
    await wheelBack(page, async () => (await fromEnd(page)) > 1_500);
    const before = await reading(page);
    for (let i = 0; i < 10; i++) {
      computer.fake.write("chat-ada", `More ${i}.\n\n`);
      await page.waitForTimeout(60);
    }
    await expect(pane(page).getByText("More 9.")).toBeAttached();
    expect(Math.abs((await top(entry(page, before.seq))) - before.y)).toBeLessThanOrEqual(1);
    computer.fake.end("chat-ada", "This is the whole answer.", { id: run });
    await expect(pane(page).getByText("This is the whole answer.", { exact: true })).toBeAttached();
    await expect(page.getByText("Writing…")).toHaveCount(0);
    await settle(page);
    expect(Math.abs((await top(entry(page, before.seq))) - before.y)).toBeLessThanOrEqual(1);
    await context.close();
  });

  test("the finished answer stands where its words stood", async ({ browser }) => {
    const { page, context, computer, open } = await start(browser, DESKTOP, long(40));
    await open("/chats/ada");
    computer.fake.begin("chat-ada");
    computer.fake.write("chat-ada", "Blue Press is the cheapest.");
    const words = pane(page).getByText("Blue Press is the cheapest.", { exact: true });
    await expect(words).toBeVisible();
    await settle(page);
    // Every frame is looked at: a gap would show for a moment only.
    await page.evaluate(() => {
      const seen: boolean[] = [];
      Object.assign(window, { seen });
      const look = () => {
        seen.push([...document.querySelectorAll(".bot-transcript .chat-box")].some((el) => el.textContent?.includes("Blue Press is the cheapest.")));
        requestAnimationFrame(look);
      };
      look();
    });
    computer.fake.end("chat-ada", "Blue Press is the cheapest.");
    await expect(page.getByText("Writing…")).toHaveCount(0);
    await settle(page);
    expect(await page.evaluate(() => (window as unknown as { seen: boolean[] }).seen.every(Boolean))).toBe(true);
    expect(await fromEnd(page)).toBeLessThanOrEqual(1);
    await context.close();
  });

  test("files are pasted into the box and dropped on the messages, and go without a word", async ({ browser }) => {
    const { page, context, computer, open } = await start(browser, DESKTOP);
    await open("/chats/ada");
    await box(page).focus();
    await transfer(box(page), "paste", "pasted.png");
    await transfer(pane(page), "drop", "dropped.png");
    const chips = page.getByRole("list", { name: "Goes with your message" });
    await expect(chips.getByRole("listitem")).toHaveCount(2);
    // Refused once: the files are still there, with the reason.
    computer.fake.refuse.set("bot_chats.send", { code: "invalid", message: "This tool takes no pictures." });
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText("This tool takes no pictures.")).toBeVisible();
    await expect(chips.getByRole("listitem")).toHaveCount(2);
    await page.getByRole("button", { name: "Send" }).click();
    await expect(chips).toHaveCount(0);
    await expect.poll(() => computer.fake.calls.filter((call) => call.method === "bot_chats.send").at(-1)?.params).toMatchObject({
      body: "", staged_upload_ids: ["up-3", "up-4"],
    });
    await context.close();
  });

  test("another tool is chosen for this chat with the keyboard alone, and the menu leads back", async ({ browser }) => {
    const { page, context, computer, open } = await start(browser, DESKTOP);
    await open("/chats/ada");
    const trigger = page.locator(".chat-top").getByRole("button", { name: /^Model: / });
    await trigger.focus();
    await page.keyboard.press("Enter");
    const sheet = page.getByRole("dialog", { name: "Model" });
    await sheet.getByRole("tab", { name: "Codex" }).press("Enter");
    await sheet.getByRole("option", { name: /GPT-5\.6 Luna/ }).press("Enter");
    await expect(page.getByText("Ada answers with Codex in this chat now.")).toBeVisible();
    await expect(trigger).toBeFocused();
    expect(computer.fake.of("chat-ada").conversation).toMatchObject({ adapter_override: "codex", model: { model: "gpt-5.6-luna", model_from: "chat" } });
    await inMenu(page, /own tool and model/);
    await expect(page.getByText("Ada answers with Claude Code here again.")).toBeVisible();
    expect(computer.fake.of("chat-ada").conversation.adapter_override).toBeUndefined();
    await context.close();
  });
});

test.describe("on a phone", () => {
  test("Answer only is one tap, stays visible, and goes away with the top while he reads back", async ({ browser }) => {
    const { page, context, open } = await start(browser, PHONE, long(120), true);
    await open("/chats/ada");
    await only(page).tap();
    const line = page.locator(".chat-only");
    await expect(line).toBeVisible();
    await expect(only(page)).toHaveAttribute("aria-pressed", "true");
    await expect(entry(page, 120)).toBeInViewport();
    await settle(page);
    await drag(page, 300);
    await drag(page, 300);
    await expect(line).toBeHidden();
    await expect(page.locator(".chat-top")).toBeHidden();
    const before = await reading(page);
    await page.waitForTimeout(400);
    expect(Math.abs((await top(entry(page, before.seq))) - before.y)).toBeLessThanOrEqual(1);
    await page.getByTestId("chat-restore").tap();
    await expect(line).toBeVisible();
    await line.getByRole("button", { name: "Turn off" }).tap();
    await expect(line).toHaveCount(0);
    await context.close();
  });

  test("the model is chosen in a sheet, and the focus comes back to the menu", async ({ browser }) => {
    const { page, context, computer, open } = await start(browser, PHONE, company(), true);
    await open("/chats/ada");
    await more(page).tap();
    await page.getByRole("menuitem", { name: /^Model/ }).tap();
    const sheet = page.locator("dialog.ems-sheet");
    await expect(sheet).toBeVisible();
    await sheet.getByRole("tab", { name: "Codex" }).tap();
    await sheet.getByRole("option", { name: /GPT-5\.6 Luna/ }).tap();
    await expect(sheet).toHaveCount(0);
    await expect(page.locator(".chat-who")).toContainText("Codex");
    expect(computer.fake.of("chat-ada").conversation.adapter_override).toBe("codex");
    await expect(more(page)).toBeFocused();
    await context.close();
  });

  test("with the keyboard open the box stands at the bottom, and nothing is under it", async ({ browser }) => {
    const fake = long(30);
    fake.change("chat-ada", { answer_only: true });
    const { page, context, open } = await start(browser, PHONE, fake, true);
    await open("/chats/ada");
    await box(page).tap();
    // As a phone does it that makes the page smaller.
    await page.setViewportSize({ width: PHONE.width, height: 400 });
    await settle(page);
    const place = await page.locator(".bot-composer").evaluate((el) => ({ bottom: el.getBoundingClientRect().bottom, page: innerHeight }));
    expect(place.bottom).toBeLessThanOrEqual(place.page + 0.5);
    expect(place.page - place.bottom).toBeLessThanOrEqual(1);
    await expect(box(page)).toBeInViewport({ ratio: 1 });
    expect(await fromEnd(page)).toBeLessThanOrEqual(1);
    await assertNothingCut(page, "keyboard");
    await context.close();
  });

  test("the messages are deleted after a question, and the chat goes on", async ({ browser }) => {
    const { page, context, computer, open } = await start(browser, PHONE, long(30), true);
    await open("/chats/ada");
    await more(page).tap();
    await page.getByRole("menuitem", { name: /^Delete the messages/ }).tap();
    const sheet = page.getByRole("dialog", { name: "Delete the messages?" });
    await expect(sheet.getByRole("button", { name: "Go back" })).toBeFocused();
    await sheet.getByRole("button", { name: "Delete the messages" }).tap();
    await expect(sheet).toHaveCount(0);
    await expect(pane(page).getByText("This chat starts here.")).toBeVisible();
    await expect(pane(page).getByText("Question 29")).toHaveCount(0);
    await box(page).fill("Hello again");
    await page.getByRole("button", { name: "Send" }).tap();
    await expect(pane(page).getByText("Hello again")).toBeVisible();
    expect(computer.fake.calls.filter((call) => call.method === "bot_chats.clear")).toHaveLength(1);
    await context.close();
  });
});
