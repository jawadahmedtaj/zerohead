import { readFileSync } from "node:fs";
import http from "node:http";
import path from "node:path";
import { expect, test, type Browser, type Page, type WebSocketRoute } from "@playwright/test";
import { FakeAppSignIn, isFailure, SAID, signedInConnector } from "../src/test/appSignIn";
import { ADA, COMPANY, serveApp } from "./chatsSite";
import { installLoopbackConnectCspSimulation } from "./connectCsp";
import { APPEARANCES, assertScreenLayout, ensureScreenshotDirs, saveScreenshot, setAppearance, VIEWPORTS, watchPage, type Viewport } from "./helpers";
import { REPO_ROOT } from "./server";

/**
 * Signing in to an app in the built app (`plan/52`, package S2), under the hosted app's policy. The
 * test answers the page's socket itself with a small stand-in for `app_sign_in.*`, and the app's own
 * page is a stand-in on loopback, so nothing outside this computer is asked for anything.
 */

const TECHNICAL = /\b(API|keys?|tokens?|OAuth|MCP|webhooks?|servers?|credentials?|slug)\b/i;

let site: Awaited<ReturnType<typeof serveApp>>;
let appPage: { base: string; asked: { url: string; referer?: string }[]; close: () => void };
/** What the app's page does when the owner says yes or no there. */
let decide: (answer: string) => void = () => {};

test.beforeAll(async () => {
  site = await serveApp();
  ensureScreenshotDirs();
  const asked: { url: string; referer?: string }[] = [];
  const server = http.createServer((request, response) => {
    asked.push({ url: request.url!, referer: request.headers.referer });
    const said = new URL(request.url!, "http://localhost").searchParams.get("say");
    if (said) decide(said);
    response.writeHead(200, { "content-type": "text/html" });
    response.end(said ? "<h1>You can close this window</h1>" : `<title>Linear</title><h1>Linear</h1><p id="opener"></p><a href="?say=yes">Allow</a> <a href="?say=no">No</a>`);
  });
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
  appPage = { base: `http://127.0.0.1:${(server.address() as { port: number }).port}`, asked, close: () => server.close() };
});
test.afterAll(() => {
  site?.close();
  appPage?.close();
});

test("the stand-in for the computer says the words the computer says", () => {
  // The strings of a Rust file, with a line that goes on after a backslash put together again.
  const rust = (file: string) => readFileSync(path.join(REPO_ROOT, file), "utf8").replace(/\\\n\s*/g, "");
  const listed = rust("crates/connectors/src/apps.rs").split("pub fn apps()")[0]!;
  const { apps } = new FakeAppSignIn();
  const words = apps.flatMap((app) => [app.id, app.name, app.summary, ...app.can, ...(app.note ? [app.note] : [])]);
  for (const text of words) expect(listed).toContain(`"${text}"`);
  const strings = [...listed.matchAll(/"([^"]+)"/g)].map(([, text]) => text!).filter((text) => !text.startsWith("https://"));
  expect([...new Set(strings)].sort()).toEqual([...new Set(words)].sort());

  const server = rust("crates/server/src/app_sign_in.rs") + rust("crates/connectors/src/sign_in.rs");
  for (const said of Object.values(SAID)) {
    // Rust leaves a hole where the app's name goes.
    for (const part of typeof said === "string" ? [said] : said("|").split("|")) expect(server).toContain(part);
  }
});

const EMPTY: Record<string, unknown> = {
  "events.subscribe": {}, "companies.list": { companies: [COMPANY] }, "tasks.list": { tasks: [] }, "runs.list": { runs: [] },
  "projects.list": { projects: [] }, "teams.list": { teams: [] }, "memory.list": { pages: [] }, "memory.proposals": { proposals: [] },
  "approvals.list": { approvals: [] }, "budgets.list": { budgets: [] }, "costs.summary": { rows: [] }, "usage.windows": { windows: [] },
  "harness.list": { harnesses: [] }, "harness.models": { catalogs: [] }, "inbox.list": { items: [], unread_count: 0, needs_count: 0 },
  "routines.list": { routines: [] }, "remotes.list": { remotes: [], local_name: "This computer" }, "triggers.list": { triggers: [] },
  "update.status": { mode: "off", running: "0.9.0", phase: { state: "idle" }, runs_going: 0, can_update: false },
  "openrouter.status": { key: { set: false } }, "voice.status": { mode: "off", provider: "whisper_cli", ready: false, checks: [], model_presets: [] },
  "standalone_chat.list": { chats: [] }, "slash.catalog": { entries: [] }, "skills.list": { skills: [] },
  "bot_chats.list": { ready: true, bots: [], conversations: [] }, "connectors.presets": { presets: [] }, "connectors.grants": { grants: [] },
  "companies.settings": { settings: { granular_connector_access: false, agents_use_all_connectors: true, outside_calls_need_approval: true, default_fallback_chain: [] } },
  "composio.status": { key: { set: false } }, "composio.accounts": { accounts: [], month: "2026-12", calls_this_month: 0 },
  "composio.cli_status": {
    platform: "linux", offered: true, found: false, version_ok: false, needed_version: "0.6.6", phase: "missing", calls: "none", key: { set: false },
    install: { output: [], command: "curl -fsSL https://composio.example/install | sh" },
  },
  "connectors.calls": {
    calls: [{
      id: "call-1", run_id: "r", agent_id: "ada", exposed_name: "x_clickup_search", connector_id: "c-1", tool: "search", started_at: Date.now() - 60_000,
      duration_ms: 320, status: "ok", detail: null, approved: false, approval_id: null, arguments_digest: "d", arguments_summary: "query: \"launch\"",
      result_summary: "3 tasks", result_bytes: 10, created_at: Date.now() - 60_000,
    }],
  },
  "connectors.test": {
    ok: true, skipped: [], skipped_total: 0,
    tools: [
      { name: "search", exposed_name: "x_clickup_search", description: "Finds tasks.", needs_approval: false, read_only: true },
      { name: "create_task", exposed_name: "x_clickup_create_task", description: "Makes a task.", needs_approval: true, read_only: false },
    ],
  },
};

/** One fake computer. Every page that is opened on it hears its events. */
class Computer {
  fake = new FakeAppSignIn();
  asked: string[] = [];
  down = false;
  #open = new Set<WebSocketRoute>();
  #seq = 0;
  constructor() {
    this.use(this.fake);
  }
  use(fake: FakeAppSignIn) {
    this.fake = fake;
    fake.base = appPage.base;
    fake.onEvent = (event, data) => {
      const frame = JSON.stringify({ event, company_id: COMPANY.id, seq: ++this.#seq, data });
      for (const socket of this.#open) socket.send(frame);
    };
  }
  async cut() {
    this.down = true;
    for (const socket of this.#open) await socket.close({ code: 1006 }).catch(() => socket.close());
    this.#open.clear();
  }
  async serve(page: Page) {
    await page.routeWebSocket(/\/ws$/, (socket) => {
      if (this.down) return void socket.close();
      this.#open.add(socket);
      socket.onClose(() => void this.#open.delete(socket));
      socket.onMessage((message) => {
        const { id, method, params = {} } = JSON.parse(String(message)) as { id: string; method: string; params?: Record<string, unknown> };
        this.asked.push(method);
        const reply = (frame: object) => this.#open.has(socket) && socket.send(JSON.stringify({ id, ...frame }));
        if (method === "auth.login") {
          return reply({ ok: true, result: { device: { id: "dev-1", name: "Test", created_at: 1, last_seen_at: 1, revoked_at: null }, server: { version: "0.9.0", api_level: 76, min_app_level: 1 } } });
        }
        try {
          const result = method.startsWith("app_sign_in.") || method === "connectors.list"
            ? this.fake.answer(method, params)
            : method === "agents.list" ? { agents: params.archived || params.deleted ? [] : [ADA] } : EMPTY[method];
          if (result === undefined) return reply({ ok: false, error: { code: "not_found", message: `The test does not answer ${method}.` } });
          reply({ ok: true, result });
        } catch (error) {
          if (!isFailure(error)) throw error;
          reply({ ok: false, error });
        }
      });
    });
    await page.addInitScript((id) => {
      localStorage.setItem("zerohead.device_token", "tok-1");
      localStorage.setItem("zerohead.active_company_id", id);
    }, COMPANY.id);
  }
}

async function start(browser: Browser, vp: Viewport, computer = new Computer()) {
  const context = await browser.newContext({
    viewport: { width: vp.width, height: vp.height }, reducedMotion: "reduce", serviceWorkers: "block", hasTouch: vp.isPhone, isMobile: vp.isPhone,
  });
  const page = await context.newPage();
  page.setDefaultTimeout(20_000);
  const watch = watchPage(page);
  watch.setAllowedHost(new URL(site.baseUrl).host);
  await computer.serve(page);
  const open = async (to: string) => {
    await page.goto(site.baseUrl + to);
    await expect(page.locator("main h1")).toBeVisible();
    await page.evaluate(() => document.fonts.ready);
  };
  return { context, page, watch, computer, open };
}

const phone = VIEWPORTS.find((v) => v.isPhone)!;
const desktop = VIEWPORTS.find((v) => !v.isPhone)!;
const sheet = (page: Page) => page.getByRole("dialog");
const settle = (page: Page) =>
  page.evaluate(() => new Promise<void>((done) => requestAnimationFrame(() => requestAnimationFrame(() => done()))));

/** Inside the dialog: nothing is cut or outside of it, and on a phone every target is big enough. */
async function assertSheet(page: Page, name: string, isPhone: boolean) {
  const wrong = await sheet(page).evaluate((box, isPhone) => {
    const found: string[] = [];
    const edge = box.getBoundingClientRect();
    if (edge.left < 0 || edge.right > innerWidth || edge.top < 0 || edge.bottom > innerHeight) found.push("the dialog leaves the window");
    for (const el of box.querySelectorAll<HTMLElement>("a, button, p:not(.sr-only), li, h2, dd, dt")) {
      const at = el.getBoundingClientRect();
      if (at.width === 0) continue;
      if (at.left < edge.left - 0.5 || at.right > edge.right + 0.5) found.push(`“${el.textContent?.slice(0, 30)}” leaves the dialog`);
      if (el.scrollWidth > el.clientWidth + 1 && getComputedStyle(el).display !== "inline") found.push(`“${el.textContent?.slice(0, 30)}” is cut`);
      if (isPhone && el.matches(".btn, summary") && at.height < 43.5) found.push(`“${el.textContent}” is ${at.height} px high`);
    }
    return found;
  }, isPhone);
  expect(wrong, name).toEqual([]);
}

const signedOut = () => {
  const fake = new FakeAppSignIn();
  fake.connectors = [
    signedInConnector("c-1", "clickup", "ClickUp", {
      sign_in: { app_id: "clickup", account: "Acme workspace", needs_sign_in: false, signed_in_at: 1, calls_last_day: 42, free_calls_per_day: 100 },
    }),
    signedInConnector("c-2", "linear", "Linear", { sign_in: { app_id: "linear", account: "Acme", needs_sign_in: true, signed_in_at: 1 } }),
  ];
  return fake;
};
const waiting = async (page: Page) => {
  const [popup] = await Promise.all([page.context().waitForEvent("page"), sheet(page).getByRole("link", { name: "Sign in to Linear" }).click()]);
  await popup.close();
  await expect(sheet(page).getByText(/Go on in the window that opened/)).toBeVisible();
};

const SCREENS: { name: string; path: string; fake?: () => FakeAppSignIn; then?: (page: Page, fake: FakeAppSignIn) => Promise<unknown>; plain?: boolean }[] = [
  { name: "list", path: "/connectors", plain: true },
  { name: "list-connected", path: "/connectors", fake: signedOut, plain: true },
  { name: "advanced", path: "/connectors", then: (page) => page.getByText("Advanced", { exact: true }).click() },
  { name: "dialog", path: "/connectors?app=linear", then: (page) => expect(sheet(page).getByRole("link")).toBeVisible(), plain: true },
  { name: "dialog-note", path: "/connectors?app=clickup", then: (page) => expect(sheet(page).getByRole("link")).toBeVisible() },
  { name: "waiting", path: "/connectors?app=linear", then: waiting, plain: true },
  { name: "connected", path: "/connectors?app=linear", then: async (page, fake) => {
    await waiting(page);
    fake.finish();
    await expect(sheet(page).getByRole("heading", { name: "Linear is connected" })).toBeVisible();
  }, plain: true },
  { name: "refused", path: "/connectors?app=linear", then: async (page, fake) => {
    await waiting(page);
    fake.refuse();
    await expect(sheet(page).getByRole("button", { name: "Try again" })).toBeVisible();
  }, plain: true },
  { name: "failed", path: "/connectors?app=linear", then: async (page, fake) => {
    await waiting(page);
    fake.fail("Linear did not answer in time. Try again in a few minutes.");
    await expect(sheet(page).getByRole("alert")).toBeVisible();
  }, plain: true },
  { name: "unavailable", path: "/connectors?app=linear", fake: () => {
    const fake = new FakeAppSignIn();
    fake.unavailable = SAID.notHere;
    return fake;
  }, then: (page) => expect(sheet(page).getByText(/turn on Remote access/)).toBeVisible(), plain: true },
  { name: "through-composio", path: "/connectors?app=composio:gmail", then: (page) => expect(sheet(page).getByRole("button", { name: "Install it" })).toBeVisible(), plain: true },
  { name: "page", path: "/connectors/c-1", fake: signedOut, then: (page) => page.getByRole("button", { name: "Show the list" }).click() },
  { name: "page-signed-out", path: "/connectors/c-2", fake: signedOut, plain: true },
  { name: "again", path: "/connectors/c-2", fake: signedOut, then: async (page) => {
    await page.getByRole("button", { name: "Sign in to Linear again" }).click();
    await expect(sheet(page).getByRole("link", { name: "Sign in to Linear" })).toBeVisible();
  }, plain: true },
  { name: "add-account", path: "/connectors/c-1?add=account", fake: signedOut, then: (page) => expect(sheet(page).getByText(/This adds another account/)).toBeVisible() },
  { name: "two-accounts", path: "/connectors/c-1", fake: () => {
    const fake = signedOut();
    fake.connectors.push(signedInConnector("c-3", "clickup", "ClickUp 2", { sign_in: { app_id: "clickup", account: "Family", needs_sign_in: false, signed_in_at: 1 } }));
    return fake;
  }, then: (page) => expect(page.getByText(/^Your other account:/)).toBeVisible() },
  { name: "remove", path: "/connectors/c-1", fake: signedOut, then: (page) => page.getByRole("button", { name: "Remove" }).click(), plain: true },
];

for (const vp of [desktop, phone]) {
  test(`every screen in both designs and themes, on a ${vp.name}`, async ({ browser }) => {
    test.setTimeout(600_000);
    const { page, context, watch, computer, open } = await start(browser, vp);
    const csp = await installLoopbackConnectCspSimulation(page, site.dir, site.baseUrl);
    await open("/connectors");
    for (const look of APPEARANCES) {
      await setAppearance(page, look);
      for (const { name, path: to, fake, then, plain } of SCREENS) {
        computer.use(fake?.() ?? new FakeAppSignIn());
        await page.evaluate(() => sessionStorage.clear());
        await open(to);
        await expect(page.getByText(/^Loading/)).toHaveCount(0);
        await then?.(page, computer.fake);
        await settle(page);
        const full = `${name}-${look.design}-${look.theme}-${vp.name}`;
        if ((await sheet(page).count()) > 0) {
          await assertSheet(page, full, vp.isPhone);
          if (plain) expect(await sheet(page).evaluate(withoutDetails), full).not.toMatch(TECHNICAL);
        } else {
          await assertScreenLayout(page, full, vp);
          if (plain) expect(await page.locator("main").evaluate(withoutDetails), full).not.toMatch(TECHNICAL);
        }
        await csp.assertNoCspViolations(full);
        await saveScreenshot(page, `app-sign-in-${full}.png`);
      }
    }
    watch.assertClean();
    await context.close();
  });
}

function withoutDetails(el: Element): string {
  const copy = el.cloneNode(true) as Element;
  copy.querySelectorAll("details").forEach((d) => d.remove());
  return copy.textContent ?? "";
}

test("the whole way, with the app's own page, by keyboard", async ({ browser }) => {
  const { page, context, computer, open } = await start(browser, desktop);
  decide = (answer) => (answer === "yes" ? void computer.fake.finish() : computer.fake.refuse());
  await open("/connectors");
  await page.getByRole("button", { name: "Linear", exact: true }).focus();
  await page.keyboard.press("Enter");
  const go = sheet(page).getByRole("link", { name: "Sign in to Linear" });
  await expect(go).toBeVisible();
  await expect(sheet(page).getByRole("button", { name: "Cancel" })).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(go).toBeFocused();
  const [popup] = await Promise.all([context.waitForEvent("page"), page.keyboard.press("Enter")]);
  await popup.waitForLoadState();
  // The app's page learns nothing of zerohead, and cannot reach back into it.
  expect(await popup.evaluate(() => window.opener)).toBeNull();
  expect(appPage.asked.at(-1)!.referer).toBeUndefined();
  await expect(sheet(page).getByText(/Go on in the window that opened/)).toBeVisible();

  await popup.getByRole("link", { name: "No" }).click();
  await expect(sheet(page).getByRole("heading", { name: "Linear is not connected" })).toBeVisible();
  await sheet(page).getByRole("button", { name: "Try again" }).click();
  await expect(go).toBeVisible();
  const [second] = await Promise.all([context.waitForEvent("page"), go.click()]);
  await second.getByRole("link", { name: "Allow" }).click();
  await expect(sheet(page).getByRole("status")).toHaveText("Linear is connected.");
  await sheet(page).getByRole("button", { name: "Done" }).click();
  await expect(sheet(page)).toHaveCount(0);
  // The app has moved up to what is connected, and the focus with it.
  await expect(page.getByRole("button", { name: "Linear", exact: true })).toHaveCount(0);
  await expect(page.getByRole("list", { name: "Connected apps" }).getByRole("link", { name: "Linear" })).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("app-state")).toHaveText("Signed in as Acme.");
  expect(computer.fake.asked("app_sign_in.start")).toHaveLength(2);
  expect(computer.fake.asked("app_sign_in.cancel")).toHaveLength(0);
  await context.close();
});

test("a reload, a second window, a lost connection and a phone all go on with the same sign-in", async ({ browser }) => {
  const { page, context, computer, open } = await start(browser, desktop);
  await open("/connectors");
  await page.getByRole("button", { name: "Linear", exact: true }).click();
  await waiting(page);
  // Its address is in the link and nowhere else.
  const kept = () => page.evaluate(() => JSON.stringify([{ ...localStorage }, { ...sessionStorage }, location.href, document.body.innerText]));
  expect(await kept()).not.toContain("secret-");
  await page.reload();
  await expect(sheet(page).getByText(/Go on in the window that opened/)).toBeVisible();

  // Another device finds it waiting, and does not start or end one of its own.
  const other = await start(browser, phone, computer);
  await other.open("/connectors?app=linear");
  await expect(sheet(other.page).getByRole("link", { name: "Sign in to Linear" })).toBeVisible();
  expect(computer.fake.asked("app_sign_in.start")).toHaveLength(1);

  await computer.cut();
  await expect(sheet(page).getByText(/The connection to your computer is lost/)).toBeVisible();
  computer.fake.finish();
  computer.down = false;
  await expect(sheet(page).getByRole("heading", { name: "Linear is connected" })).toBeVisible();
  await expect(sheet(other.page).getByRole("heading", { name: "Linear is connected" })).toBeVisible();
  expect(computer.fake.asked("app_sign_in.start")).toHaveLength(1);
  expect(computer.fake.asked("app_sign_in.cancel")).toHaveLength(0);
  await other.context.close();
  await context.close();
});

test("nothing is asked again and again while it waits", async ({ browser }) => {
  const { page, context, computer, open } = await start(browser, desktop);
  await page.clock.install();
  await open("/connectors?app=linear");
  await waiting(page);
  await page.clock.runFor(500);
  await settle(page);
  const before = computer.asked.length;
  await page.clock.runFor(4_000);
  await settle(page);
  expect(computer.asked.slice(before).filter((m) => m.startsWith("app_sign_in") || m.startsWith("connectors"))).toEqual([]);
  await context.close();
});

for (const vp of [desktop, phone]) {
  test(`with the text twice as large, on a ${vp.name}`, async ({ browser }) => {
    // Zoom in a browser is a window of half the size.
    const half: Viewport = { ...vp, width: Math.max(320, vp.width / 2), height: Math.round(vp.height / (vp.isPhone ? 1.2 : 2)) } as unknown as Viewport;
    const { page, context, computer, open } = await start(browser, half);
    computer.use(signedOut());
    for (const to of ["/connectors", "/connectors/c-1", "/connectors?app=notion"]) {
      await open(to);
      await settle(page);
      expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), to).toBe(true);
    }
    await expect(sheet(page).getByRole("link", { name: "Sign in to Notion" })).toBeInViewport({ ratio: 1 });
    await assertSheet(page, `large-${vp.name}`, vp.isPhone);
    await saveScreenshot(page, `app-sign-in-large-dialog-${vp.name}.png`);
    await context.close();
  });
}
