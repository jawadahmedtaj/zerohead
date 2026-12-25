import { expect, test, type Browser, type Page } from "@playwright/test";
import { FakeHandoffs, inWork, wireApproval, wireAsk } from "../src/test/handoffsComputer";
import { botRun } from "../src/test/botChats";
import { answer, company, serveApp, type Computer } from "./chatsSite";
import { assertNothingCut, assertTouch, box, drag, entry, pane, settle, top } from "./chatChecks";
import { installLoopbackConnectCspSimulation } from "./connectCsp";
import { APPEARANCES, ensureScreenshotDirs, saveScreenshot, setAppearance, watchPage } from "./helpers";

/**
 * Bots that ask each other in the built app (`plan/51` §5), under the hosted app's policy. The test
 * answers the page's socket itself as a computer with API level 78, so no server and no agent is
 * needed. `handoffs-server.spec.ts` tries it with a real one.
 */

let site: Awaited<ReturnType<typeof serveApp>>;
test.beforeAll(async () => {
  site = await serveApp();
});
test.afterAll(() => site?.close());

const DESKTOP = { name: "desktop", width: 1280, height: 800 };
const NARROW = { name: "narrow", width: 860, height: 800 };
const PHONE = { name: "phone", width: 390, height: 844 };
const ADA = [{ agent_id: "ada", name: "Ada" }];
const LETTER = "Good morning,\n\nwe would like to print 200 posters in A2. When could they be ready?\n\nBest,\nAda";
const PRICES = "Three of 18 prices are out of date.\n\n| Page | On the site | In the list |\n|---|---|---|\n| Poster A2 | €24 | €27 |\n| Mug | €12 | €14 |";

/** Ada asked three bots in one reply, one of them needs the owner, and she wants to ask a fourth. */
function asking(): FakeHandoffs {
  const chats = company();
  const fake = new FakeHandoffs(chats);
  fake.logs.set("run-bo", [
    { seq: 1, at: Date.now() - 200_000, event: { type: "text", text: "I read every page first and compare them after that." } },
    { seq: 2, at: Date.now() - 190_000, event: { type: "tool_call", name: "Read", summary: "prices.md" } },
    { seq: 3, at: Date.now() - 180_000, event: { type: "tool_result", name: "Read", ok: true, summary: "" } },
  ] as never);
  fake.ask(wireAsk("h1", { step: "reading" }), {
    done_when: "You have looked at all 18 pages.",
    runs: [botRun("run-bo", { status: "running", purpose: undefined, finished_at: undefined, cost_e7: undefined })],
  });
  const letter = fake.ask(
    wireAsk("h2", { bot: "cy", what: "Ask the printer for a date", task: { id: "task-h2", number: 42, title: "Ask the printer for a date", kind: "work", status: "blocked" } }),
  );
  fake.request(
    wireApproval("ap-mail", {
      title: "Send an email to Blue Press", agent_id: "cy", task_id: "task-h2",
      external: { connector_id: "c", connector_name: "Gmail", tool: "send", exposed_name: "x_gmail_send", arguments_summary: "{…}", arguments_digest: "d" },
      handoff: inWork(letter, ADA, "Gmail, to print@bluepress.example"),
    }),
    [{ label: "subject", text: "200 posters in A2" }, { label: "body", text: LETTER }],
  );
  fake.set("h2:1", { state: "needs", needs: { kind: "approval", item_id: "item-ap-mail", title: "Send an email to Blue Press", approval_id: "ap-mail" } });
  fake.ask(wireAsk("h3", { bot: "dee", what: "Find out which font loads faster" }));
  fake.returns("h3:1", "Figtree is 12 kB smaller.");
  fake.question("h4", {}, { bot: "dee", what: "Answer the open questions of customers" });
  return fake;
}

/** One that is over, with everything about it. */
function finished(): FakeHandoffs {
  const fake = new FakeHandoffs(company());
  fake.ask(wireAsk("h1"), { runs: [botRun("run-bo", { purpose: undefined, cost_e7: 4_200_000 })] });
  fake.returns("h1:1", PRICES);
  return fake;
}

function use(computer: Computer, fake: FakeHandoffs) {
  computer.use(fake.chats);
  for (const method of [
    "handoffs.settings", "handoffs.configure", "handoffs.revoke", "handoffs.decide", "handoffs.get", "handoffs.stop",
    "approvals.list", "approvals.get", "approvals.payload", "approvals.decide", "inbox.list", "inbox.answer", "runs.log",
  ]) {
    computer.rest[method] = (params) => fake.answer(method, params);
  }
}

async function start(browser: Browser, { width, height }: { width: number; height: number }, fake: FakeHandoffs = asking(), touch = false) {
  const context = await browser.newContext({
    viewport: { width, height }, reducedMotion: "reduce", hasTouch: touch, isMobile: touch, serviceWorkers: "block",
  });
  const page = await context.newPage();
  page.setDefaultTimeout(20_000);
  const watch = watchPage(page);
  watch.setAllowedHost(new URL(site.baseUrl).host);
  const computer = await answer(page, fake.chats);
  computer.level = 78;
  Object.assign(computer.rest, {
    "companies.settings": () => ({ settings: { outside_calls_need_approval: true } }),
    "attachments.list": () => ({ attachments: [] }),
    "lenses.list": () => [],
    "ui_blocks.list": () => [],
    "browser.sessions": () => ({ sessions: [] }),
    "tasks.get": () => ({ task: { ...wireAsk("h1").task, description: "", priority: "medium", project_id: null, assignee_agent_id: "bo", parent_task_id: null, created_by: "agent:ada", checkout_run_id: null, blocked_by: [], status_version: 1, created_at: 1, updated_at: 1 } }),
    "tasks.comments": () => ({ comments: [] }),
    "trackers.links_list": () => ({ links: {} }),
    "trackers.list": () => ({ integrations: [] }),
    "templates.list": () => ({ templates: [] }),
    "fallback.cooldowns": () => ({ cooldowns: [] }),
  });
  use(computer, fake);
  const open = async (path: string) => {
    await page.goto(site.baseUrl + path);
    // The page itself, and not the word that it is on its way.
    await expect(page.locator("#root")).not.toBeEmpty();
    await expect(page.locator('[role="status"]', { hasText: /^(Loading|Opening)/ })).toHaveCount(0);
    await page.evaluate(() => document.fonts.ready);
    await settle(page);
  };
  return { page, context, watch, computer, fake, open };
}

const work = (page: Page, asked = /asked/) => page.getByRole("complementary", { name: asked });
const line = (page: Page, bot: string) => pane(page).getByRole("link", { name: `Open what Ada asked ${bot}` });
const calls = (fake: FakeHandoffs, method: string) => fake.calls.filter((call) => call.method === method).map((call) => call.params);

/** What the checks of a chat do not look at: the open work, the cards elsewhere and the setting. */
async function assertParts(page: Page, name: string, phone: boolean) {
  const wrong = await page.evaluate((touch) => {
    const found: string[] = [];
    for (const part of document.querySelectorAll<HTMLElement>(".handoff-open, .handoff-group, .chat-card, #handoffs, .tk-body, .handoff-words")) {
      if (part.getClientRects().length === 0) continue;
      if (part.scrollWidth > part.clientWidth + 1) found.push(`${part.className} scrolls sideways`);
      const edge = part.getBoundingClientRect();
      if (edge.right > innerWidth + 0.5 || edge.left < -0.5) found.push(`${part.className} is off the page`);
    }
    if (touch) {
      for (const el of document.querySelectorAll<HTMLElement>(":is(.handoff-open, .chat-card, #handoffs) :is(button, a, summary, textarea), .handoffs-mode")) {
        if (el.getClientRects().length === 0 || el.closest(".chat-prose, .story")) continue;
        const { width, height } = el.getBoundingClientRect();
        if (width < 43.5 || height < 43.5) found.push(`“${el.textContent?.slice(0, 30)}” is ${Math.round(width)} by ${Math.round(height)}`);
      }
    }
    return found;
  }, phone);
  expect(wrong, name).toEqual([]);
}

const SCREENS: { name: string; path: string; from?: () => FakeHandoffs; then?: (page: Page) => Promise<unknown> }[] = [
  { name: "chat", path: "/chats/ada" },
  { name: "open", path: "/chats/ada?work=h1%3A1" },
  { name: "open-needs", path: "/chats/ada?work=h2%3A1" },
  { name: "open-asking", path: "/chats/ada?work=h4%3A1" },
  { name: "open-done", path: "/chats/ada?work=h1%3A1", from: finished },
  { name: "open-gone", path: "/chats/ada?work=none%3A1" },
  { name: "stop", path: "/chats/ada", then: (page) => page.getByRole("button", { name: "Stop the work of Bo" }).click() },
  { name: "approve", path: "/chats/ada", then: (page) => page.getByRole("region", { name: "Send an email to Blue Press" }).getByRole("button", { name: "Approve" }).click() },
  { name: "home", path: "/" },
  { name: "inbox", path: "/inbox" },
  { name: "approvals", path: "/approvals" },
  { name: "approval-question", path: "/approvals/ap-h4" },
  { name: "approval-outside", path: "/approvals/ap-mail" },
  { name: "setting", path: "/settings/company#handoffs" },
];

for (const vp of [DESKTOP, PHONE]) {
  test(`every screen in both designs and themes, at ${vp.name}`, async ({ browser }) => {
    test.setTimeout(600_000);
    ensureScreenshotDirs();
    const phone = vp === PHONE;
    const { page, context, watch, computer, open } = await start(browser, vp, asking(), phone);
    const csp = await installLoopbackConnectCspSimulation(page, site.dir, site.baseUrl);
    await open("/chats");
    for (const look of APPEARANCES) {
      await setAppearance(page, look);
      for (const { name, path, from, then } of SCREENS) {
        const fake = (from ?? asking)();
        fake.settings = { mode: "team", paused: false, pairs: [{ from_id: "ada", to_id: "cy" }], revision: 3, held: 0 };
        use(computer, fake);
        await open(path);
        await then?.(page);
        await settle(page);
        const full = `handoffs-app-${name}-${look.design}-${look.theme}-${vp.name}`;
        if (path.startsWith("/chats")) {
          await assertNothingCut(page, full);
          if (phone) await assertTouch(page, full);
        }
        await assertParts(page, full, phone);
        // One main button that can be seen, a dialog on top of it aside.
        const mains = await page.locator(".btn-main:not([role=dialog] *)").evaluateAll((els) => els.filter((el) => el.checkVisibility({ visibilityProperty: true })).length);
        expect(mains, full).toBeLessThanOrEqual(1);
        await csp.assertNoCspViolations(full);
        await saveScreenshot(page, `${full}.png`);
      }
    }
    csp.restore();
    watch.assertClean();
    await context.close();
  });
}

test("on a computer the work stands beside the chat, and its line stays where it is", async ({ browser }) => {
  const { page, context, watch, fake, open } = await start(browser, DESKTOP);
  await open("/chats/ada");
  const group = pane(page).getByRole("region", { name: /^What Ada asked/ });
  await expect(group).toBeVisible();
  const before = await top(line(page, "Bo"));
  await line(page, "Bo").click();
  await expect(page).toHaveURL(/\?work=h1%3A1$/);
  await expect(work(page)).toBeFocused();
  await expect(box(page)).toBeVisible();
  // The panel had the same place, and is back with Back.
  await expect(page.locator(".bot-panel")).toHaveCount(0);
  expect(Math.abs((await top(line(page, "Bo"))) - before)).toBeLessThanOrEqual(1);
  await expect(work(page).getByText("I read every page first and compare them after that.")).toBeVisible();

  // It goes on while it is looked at, in both places.
  fake.set("h1:1", { step: "writing" });
  await expect(work(page).getByText(/^Working, .*: Writing$/)).toBeVisible();
  await expect(group.getByText(/^Working, .*: Writing$/)).toBeVisible();
  await page.goBack();
  await expect(work(page)).toHaveCount(0);
  await expect(page.locator(".bot-panel")).toBeVisible();
  await expect(line(page, "Bo")).toBeFocused();
  expect(calls(fake, "handoffs.get").every((params) => params.handoff_id === "h1:1"), "no request for a line").toBe(true);
  watch.assertClean();
  await context.close();
});

test("below 1000 px and on a phone it lies over the chat, which keeps its place and its draft", async ({ browser }) => {
  for (const vp of [NARROW, PHONE]) {
    const phone = vp === PHONE;
    const { page, context, watch, open } = await start(browser, vp, asking(), phone);
    await open("/chats/ada");
    await box(page).fill("Not sent yet");
    if (phone) await drag(page, 160);
    await settle(page);
    await line(page, "Bo").scrollIntoViewIfNeeded();
    await settle(page);
    const before = await top(line(page, "Bo"));
    await line(page, "Bo").click();
    await expect(work(page)).toBeVisible();
    await expect(pane(page), vp.name).toBeHidden();
    // Hidden, and not taken away.
    await expect(page.locator(".chats-chat")).toHaveCount(1);
    await work(page).getByRole("button", { name: "Back to Ada’s chat" }).click();
    await expect(work(page)).toHaveCount(0);
    expect(Math.abs((await top(line(page, "Bo"))) - before), vp.name).toBeLessThanOrEqual(1);
    await expect(box(page)).toHaveValue("Not sent yet");
    // An address that was sent to somebody has no chat to go back to in the history.
    await open("/chats/ada?work=h1%3A1");
    await work(page).getByRole("button", { name: "Back to Ada’s chat" }).click();
    await expect(page).toHaveURL(/\/chats\/ada$/);
    watch.assertClean();
    await context.close();
  }
});

test("the question is answered in the chat and is gone from Needs you", async ({ browser }) => {
  const { page, context, watch, fake, open } = await start(browser, DESKTOP);
  await open("/chats/ada");
  const question = pane(page).getByRole("region", { name: "Ada wants to ask Dee" });
  await expect(question.getByRole("button")).toHaveText(["Allow once", "Always allow", "No"]);
  await question.getByRole("button", { name: "Allow once" }).dblclick();
  // The line that it was asked says it from here on.
  await expect(question).toHaveCount(0);
  expect(calls(fake, "handoffs.decide")).toEqual([{ company_id: "acme", approval_id: "ap-h4", decision: "once" }]);
  await expect(pane(page).getByText(/^Working/).last()).toBeVisible();
  await open("/inbox");
  await expect(page.getByRole("region", { name: "Ada wants to ask Dee" })).toHaveCount(0);
  await open("/approvals");
  await expect(page.getByTestId("approvals-waiting-count")).toHaveText("1");
  expect(calls(fake, "approvals.decide")).toEqual([]);
  watch.assertClean();
  await context.close();
});

test("an outside step is approved with its exact words, once, and what came back is one line", async ({ browser }) => {
  const { page, context, watch, fake, open } = await start(browser, DESKTOP);
  await open("/chats/ada");
  const card = pane(page).getByRole("region", { name: "Send an email to Blue Press" });
  await expect(card.locator(".chat-as-typed")).toHaveText(["200 posters in A2", LETTER], { useInnerText: true });
  await expect(card.getByText("Cy, for Ada")).toBeVisible();
  await card.getByRole("button", { name: "Approve" }).click();
  const sheet = page.getByRole("dialog");
  await expect(sheet.locator(".tk-quote")).toHaveText(["200 posters in A2", LETTER], { useInnerText: true });
  await expect(sheet.getByText("Gmail, to print@bluepress.example")).toBeVisible();
  expect(calls(fake, "approvals.decide")).toEqual([]);
  await sheet.getByRole("button", { name: "Confirm approval" }).dblclick();
  await expect(sheet).toHaveCount(0);
  expect(calls(fake, "approvals.decide")).toEqual([{ company_id: "acme", approval_id: "ap-mail", decision: "approved" }]);
  fake.returns("h2:1", "They print it by Tuesday.");
  await expect(pane(page).getByText("They print it by Tuesday.")).toHaveCount(1);
  await expect(card).toHaveCount(0);
  watch.assertClean();
  await context.close();
});

test("Stop asks first and stops once, and a message found in a group is found", async ({ browser }) => {
  const { page, context, watch, fake, open } = await start(browser, DESKTOP);
  // The first of the three stands in the group of all of them.
  const first = fake.chats.of("chat-ada").entries.find((one) => one.handoff?.id === "h1:1")!.seq;
  await open(`/chats/ada?at=${first}`);
  await expect(pane(page).locator("[data-marked]")).toHaveCount(1);
  await expect(entry(page, first + 2).or(pane(page).locator("[data-marked]")).first()).toBeInViewport();
  await pane(page).getByRole("button", { name: "Stop the work of Bo" }).click();
  const sheet = page.getByRole("dialog", { name: "Stop Bo’s work?" });
  await expect(sheet.getByRole("button", { name: "Go back" })).toBeFocused();
  expect(calls(fake, "handoffs.stop")).toEqual([]);
  await sheet.getByRole("button", { name: "Stop the work" }).dblclick();
  await expect(sheet).toHaveCount(0);
  await expect(pane(page).getByText(/^You stopped this/)).toBeVisible();
  expect(calls(fake, "handoffs.stop")).toHaveLength(1);
  watch.assertClean();
  await context.close();
});

test("an older computer is asked nothing of this and shows nothing of it", async ({ browser }) => {
  const fake = new FakeHandoffs(company());
  const { page, context, watch, computer, open } = await start(browser, DESKTOP, fake);
  computer.level = 77;
  await open("/chats/ada?work=h1%3A1");
  await expect(box(page)).toBeVisible();
  await expect(page.locator(".chats-work")).toHaveCount(0);
  await open("/settings/company");
  await expect(page.getByText("Agents that ask each other")).toHaveCount(0);
  expect(computer.asked.filter((method) => method.startsWith("handoffs.") || method === "approvals.payload")).toEqual([]);
  watch.assertClean();
  await context.close();
});
