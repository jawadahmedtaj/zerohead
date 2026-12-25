import { expect, test, type Browser, type BrowserContext, type Locator, type Page } from "@playwright/test";
import { installLoopbackConnectCspSimulation } from "./connectCsp";
import { assertScreenLayout, ensureScreenshotDirs, openSection, rpc, saveScreenshot, watchPage, onlyCompany } from "./helpers";
import { FAKE_AGENT_BIN, startZeroheadServer } from "./server";

// Graph against the real server with a made-up company: one agent runs, one waits on the owner, the
// rest are paused. Every page is served under the hosted app's Content-Security-Policy. Pictures
// of both designs in light and dark, on a computer and a phone, go to e2e/screenshots.

const DESKTOP = { name: "desktop", width: 1440, height: 900, isPhone: false };
const PHONE = { name: "phone", width: 390, height: 844, isPhone: true };
const LOOKS = [
  { design: "classic", theme: "light" },
  { design: "classic", theme: "dark" },
  { design: "alpine", theme: "light" },
  { design: "alpine", theme: "dark" },
] as const;

const node = (page: Page, name: RegExp) => page.locator("[data-node]").and(page.getByRole("button", { name }));
const kinds = (page: Page) => page.getByRole("group", { name: "Show on the graph" });

async function seed(page: Page, projectDir: string) {
  const { companies } = await rpc<{ companies: { id: string }[] }>(page, "companies.list");
  const company_id = companies[0]!.id;
  const agent = async (name: string, title: string, { team_id, ...extra }: Record<string, unknown> = {}) => {
    const { agent: made } = await rpc<{ agent: { id: string } }>(page, "agents.create", {
      company_id,
      name,
      title,
      adapter: "claude_code",
      adapter_config: { command: FAKE_AGENT_BIN, env: { ZEROHEAD_FAKE_SCENARIO: "hang", GRAPH_SECRET: "never-shown" } },
      instructions: "private-instructions",
      ...extra,
    });
    if (team_id) await rpc(page, "agents.update", { company_id, agent_id: made.id, team_id });
    return made.id;
  };
  const team = async (name: string, place: Record<string, unknown>) =>
    (await rpc<{ team: { id: string } }>(page, "teams.create", { company_id, name, place })).team.id;
  const project = async (name: string) =>
    (
      await rpc<{ project: { id: string } }>(page, "projects.create", {
        company_id,
        name,
        path: projectDir,
        environment: "local",
        workspace_mode: "in_place",
      })
    ).project.id;
  const task = async (title: string, extra: Record<string, unknown> = {}) =>
    (await rpc<{ task: { id: string } }>(page, "tasks.create", { company_id, title, ...extra })).task.id;

  const website = await project("Website");
  const app = await project("Mobile app");
  await project("Archive tooling");
  const cora = await agent("Cora", "Chief of staff", { paused: true, project_ids: [website, app] });
  const design = await team("Design", { agent_id: cora });
  const engineering = await team("Engineering", { agent_id: cora });
  const platform = await team("Platform", { team_id: engineering });
  const dee = await agent("Dee", "Designer", { paused: true, team_id: design, project_ids: [website] });
  await agent("Uma", "Researcher", { paused: true, team_id: design });
  const eli = await agent("Eli", "Engineer", { team_id: engineering, project_ids: [app] });
  await agent("Pat", "Platform engineer", { paused: true, team_id: platform });
  const max = await agent("Max", "Release editor", {
    reports_to: cora,
    adapter_config: { command: FAKE_AGENT_BIN, env: { ZEROHEAD_FAKE_SCENARIO: "ask_approval" } },
  });
  await agent("Sol", "Personal assistant", { paused: true, independent: true });

  const launch = await task("Launch the new website", { assignee_agent_id: dee, project_id: website });
  const palette = await task("Choose the palette", { assignee_agent_id: dee, project_id: website, parent_task_id: launch });
  await task("Draw the pricing page", { assignee_team_id: design, project_id: website, blocked_by: [palette] });
  await task("Fix the sign-in screen", { assignee_agent_id: eli, project_id: app });
  await task("Publish the release notes", { assignee_agent_id: max });
  await task("Compare hosting costs");
  await task("Buy a birthday card", { kind: "personal" });
  await rpc(page, "memory.write", {
    company_id,
    path: "people/alice.md",
    content: "---\nname: Alice Chen\nrole: Design advisor\nemail: alice-secret@example.test\n---\n# Alice Chen\n\nprivate-person-body\n",
  });
  await rpc(page, "memory.write", {
    company_id,
    path: "decisions/palette.md",
    content: "# Palette Decision\n\nReviewed with [[Alice Chen]].\n\nprivate-memory-body\n",
  });
  await rpc(page, "memory.write", {
    company_id,
    path: "notes/2026-12-20-sync.md",
    content:
      "---\ncaptured_at: 2026-12-20T10:00:00Z\nsource: manual\npeople:\n  - people/alice.md\ntags:\n  - design\n---\n# Design Sync\n\nSee [palette](../decisions/palette.md).\n",
  });
  return { company_id };
}

const placeOf = (page: Page) => page.getByTestId("graph-scene").getAttribute("transform");
const zoomIn = async (page: Page) => Number(/scale\((\S+)\)/.exec((await placeOf(page))!)![1]);

/** The made-up company's Graph, under the hosted app's policy, for one test of how it is worked. */
async function withGraph(
  browser: Browser,
  viewport: typeof DESKTOP,
  work: (page: Page, context: BrowserContext, company_id: string) => Promise<void>,
) {
  test.setTimeout(60_000);
  ensureScreenshotDirs();
  const server = await startZeroheadServer();
  const context = await browser.newContext({
    viewport,
    colorScheme: "light",
    reducedMotion: "reduce",
    hasTouch: viewport.isPhone,
    isMobile: viewport.isPhone,
  });
  context.setDefaultTimeout(20_000);
  try {
    const page = await context.newPage();
    const watch = watchPage(page);
    watch.setAllowedHost(new URL(server.baseUrl).host);
    const csp = await installLoopbackConnectCspSimulation(page, server.webDir, server.baseUrl);
    await page.goto(`${server.baseUrl}/pair#code=${server.pairingCode}`);
    await onlyCompany(page);
    await page.getByLabel("Company name").fill("Fieldnotes");
    await page.getByRole("button", { name: "Create company" }).click();
    await expect(page.getByRole("heading", { name: "All quiet." })).toBeVisible();
    const { company_id } = await seed(page, server.projectDir);
    await openSection(page, viewport.isPhone, "Graph");
    await expect(node(page, /^Agent Cora/)).toBeVisible();
    await work(page, context, company_id);
    await csp.assertNoCspViolations("graph");
    watch.assertClean();
  } finally {
    await context.close();
    await server.stop();
    server.cleanup();
  }
}

test("Graph shows a company, its work and every look", async ({ browser }) => {
  test.setTimeout(300_000);
  ensureScreenshotDirs();
  const server = await startZeroheadServer();
  const context = await browser.newContext({ viewport: DESKTOP, colorScheme: "light", reducedMotion: "reduce" });
  try {
    context.setDefaultTimeout(20_000);
    const page = await context.newPage();
    page.setDefaultTimeout(10_000);
    const watch = watchPage(page);
    watch.setAllowedHost(new URL(server.baseUrl).host);
    const csp = await installLoopbackConnectCspSimulation(page, server.webDir, server.baseUrl);
    await page.goto(`${server.baseUrl}/pair#code=${server.pairingCode}`);
    await onlyCompany(page);
    await page.getByLabel("Company name").fill("Fieldnotes");
    await page.getByRole("button", { name: "Create company" }).click();
    await expect(page.getByRole("heading", { name: "All quiet." })).toBeVisible();
    await seed(page, server.projectDir);

    // ---- The way in, from the sidebar ----
    await openSection(page, false, "Graph");
    await expect(page.getByRole("heading", { level: 1, name: "Fieldnotes has seven agents and three teams." })).toBeVisible();
    await expect(node(page, /^Agent Eli\..*Fix the sign-in screen/)).toBeVisible();
    await expect(node(page, /^Agent Max\..*Waiting on you/)).toBeVisible();

    // Nothing private is on the page, at any point below.
    const assertPrivate = async () => {
      const html = await page.locator(".graph-page").innerHTML();
      for (const secret of [
        server.projectDir,
        "never-shown",
        "private-instructions",
        "birthday card",
        "alice-secret@example.test",
        "private-person-body",
        "private-memory-body",
      ]) {
        expect(html.includes(secret), `the page has "${secret}"`).toBe(false);
      }
      expect(/\sstyle="[^"]/.test(html), "an inline style").toBe(false);
    };

    for (const viewport of [DESKTOP, PHONE]) {
      await page.setViewportSize(viewport);
      for (const { design, theme } of LOOKS) {
        await page.evaluate(
          ([d, t]) => {
            localStorage.setItem("zerohead.design", d!);
            localStorage.setItem("zerohead.theme", t!);
          },
          [design, theme] as const,
        );
        await page.reload();
        await expect(node(page, /^Agent Eli/)).toBeVisible();
        await page.evaluate(() => document.fonts.ready);
        const name = `graph-${viewport.name}-${design}-${theme}`;
        await assertScreenLayout(page, name, viewport, { targetWidth: true });
        await saveScreenshot(page, `${name}-overview.png`);

        await kinds(page).getByRole("button", { name: /^Tasks/ }).click();
        await expect(node(page, /^Task .*Compare hosting costs\. Unassigned/)).toBeAttached();
        if (!viewport.isPhone) await saveScreenshot(page, `${name}-work.png`);
        await page.getByLabel("Search the graph").fill("choose the");
        await page.getByLabel("Search the graph").press("Enter");
        const details = page.getByRole("region", { name: /Choose the palette/ });
        await expect(details).toContainText("Subtask of");
        await expect(details).toContainText("Blocks");
        await assertScreenLayout(page, `${name}-selected`, viewport, { targetWidth: true });
        await saveScreenshot(page, `${name}-selected.png`);
        await assertPrivate();
        await csp.assertNoCspViolations(name);
      }
      await page.getByRole("button", { name: "Close details" }).click();
      await page.getByRole("button", { name: /^Filters/ }).click();
      await expect(page.getByRole("region", { name: "Filters and key" })).toBeVisible();
      await assertScreenLayout(page, `graph-${viewport.name}-filters`, viewport, { targetWidth: true });
      await saveScreenshot(page, `graph-${viewport.name}-alpine-dark-filters.png`);
    }
    watch.assertClean();
  } finally {
    await context.close();
    await server.stop();
    server.cleanup();
  }
});

test("On a phone, a tapped item stays clear of the zoom buttons, and a project opens at its row", async ({ browser }) => {
  test.setTimeout(120_000);
  ensureScreenshotDirs();
  const server = await startZeroheadServer();
  const context = await browser.newContext({ viewport: PHONE, colorScheme: "light", reducedMotion: "reduce", hasTouch: true, isMobile: true });
  context.setDefaultTimeout(20_000);
  try {
    const page = await context.newPage();
    const watch = watchPage(page);
    watch.setAllowedHost(new URL(server.baseUrl).host);
    await page.goto(`${server.baseUrl}/pair#code=${server.pairingCode}`);
    await onlyCompany(page);
    await page.getByLabel("Company name").fill("Fieldnotes");
    await page.getByRole("button", { name: "Create company" }).tap();
    await expect(page.getByRole("heading", { name: "All quiet." })).toBeVisible();
    const { company_id } = await seed(page, server.projectDir);
    // Enough projects that the last one starts below the fold.
    for (let i = 1; i <= 12; i += 1) {
      await rpc(page, "projects.create", { company_id, name: `Side project ${i}`, path: server.projectDir, environment: "local", workspace_mode: "in_place" });
    }
    await openSection(page, true, "Graph");
    await expect(node(page, /^Agent Cora/)).toBeVisible();

    const rect = async (of: Locator) => (await of.boundingBox())!;
    const zoomBar = page.getByRole("group", { name: "Zoom" });
    const assertControls = async () => {
      for (const button of [page.getByRole("button", { name: /^Filters/ }), ...(await kinds(page).getByRole("button").all()), ...(await zoomBar.getByRole("button").all())]) {
        const r = await rect(button);
        expect(Math.min(r.width, r.height)).toBeGreaterThanOrEqual(43.5);
        expect(r.x).toBeGreaterThanOrEqual(0);
        expect(r.x + r.width).toBeLessThanOrEqual(PHONE.width);
      }
    };
    /** Whole in the map, or at least from its start when it is wider, and above the zoom buttons. */
    const assertClear = async (picked: Locator) => {
      await expect(picked).toHaveAttribute("aria-pressed", "true");
      await expect(picked).toHaveAttribute("data-state", "spot");
      await expect(async () => {
        const [n, bar, map] = [await rect(picked), await rect(zoomBar), await rect(page.locator(".graph-canvas"))];
        expect(Math.min(n.width, n.height)).toBeGreaterThanOrEqual(43.5);
        expect(n.y).toBeGreaterThanOrEqual(map.y);
        expect(n.y + n.height).toBeLessThanOrEqual(bar.y);
        expect(n.x).toBeGreaterThanOrEqual(map.x - 1);
        if (n.width <= map.width) expect(n.x + n.width).toBeLessThanOrEqual(map.x + map.width + 1);
        else expect(n.x).toBeLessThanOrEqual(map.x + 1);
      }).toPass();
    };
    await assertControls();
    await saveScreenshot(page, "graph-phone-touch-overview.png");

    // Opening the details shrinks the map around the picked agent.
    const uma = node(page, /^Agent Uma/);
    const before = await rect(uma);
    await page.touchscreen.tap(before.x + before.width / 2, before.y + before.height / 2);
    await expect(page.getByRole("region", { name: "Uma" })).toBeVisible();
    await assertClear(uma);
    await assertControls();
    await saveScreenshot(page, "graph-phone-touch-selected.png");
    for (let i = 0; i < 2; i += 1) {
      await page.getByRole("button", { name: "Zoom in" }).tap();
      await assertClear(uma);
    }
    await saveScreenshot(page, "graph-phone-touch-zoomed.png");
    await page.getByRole("button", { name: "Reset the graph" }).tap();
    await expect(page.getByRole("region", { name: "Uma" })).toHaveCount(0);

    // An agent in no team says so.
    const cora = await rect(node(page, /^Agent Cora/));
    await page.touchscreen.tap(cora.x + cora.width / 2, cora.y + cora.height / 2);
    await expect(page.getByRole("region", { name: "Cora" })).toContainText("Not in a team.");
    await saveScreenshot(page, "graph-phone-touch-no-team.png");

    await page.getByLabel("Search the graph").fill("side project 12");
    await page.getByRole("list", { name: "Search results" }).getByRole("button", { name: /Side project 12/ }).tap();
    await assertClear(node(page, /^Project Side project 12/));
    await page.getByRole("link", { name: "Open project" }).tap();
    const row = page.getByRole("group", { name: "Side project 12", exact: true });
    await expect(row).toBeFocused();
    await expect(row).toBeInViewport({ ratio: 1 });
    await expect(page.getByRole("dialog")).toHaveCount(0);
    await page.screenshot({ path: "e2e/screenshots/graph-phone-touch-project-row.png" });
    watch.assertClean();
  } finally {
    await context.close();
    await server.stop();
    server.cleanup();
  }
});

test("By touch, one finger pans, two pinch, and a tap right after picks and opens the agent", async ({ browser }) => {
  await withGraph(browser, PHONE, async (page, context) => {
    const place = () => placeOf(page);
    const zoomOf = () => zoomIn(page);
    const box = (await page.locator(".graph-canvas").boundingBox())!;
    const at = (x: number, y: number, id = 0) => ({ x: box.x + x, y: box.y + y, id });
    const touch = await context.newCDPSession(page);
    const send = (type: "touchStart" | "touchMove" | "touchEnd", touchPoints: ReturnType<typeof at>[]) =>
      touch.send("Input.dispatchTouchEvent", { type, touchPoints });
    // What the page hears of the last touch on Cora.
    await page.evaluate(() => {
      for (const type of ["pointerdown", "pointerup", "click"]) {
        document.addEventListener(
          type,
          (event) => {
            const root = document.documentElement;
            if (type === "pointerdown") root.dataset.presses = "";
            root.dataset.presses = `${root.dataset.presses ?? ""} ${type}`;
          },
          true,
        );
      }
    });
    const presses = async () => ((await page.locator("html").getAttribute("data-presses")) ?? "").trim().split(" ");
    const untouched = await place();
    const cora = (await node(page, /^Agent Cora/).boundingBox())!;
    await send("touchStart", [at(200, 250)]);
    await send("touchMove", [at(200, 200)]);
    await send("touchMove", [at(200, 150)]);
    await send("touchEnd", []);
    await expect.poll(place).not.toBe(untouched);
    await expect(page.getByRole("button", { name: "Close details" })).toHaveCount(0);
    const before = await zoomOf();
    await send("touchStart", [at(150, 120, 0), at(200, 120, 1)]);
    await send("touchMove", [at(120, 120, 0), at(230, 120, 1)]);
    await send("touchMove", [at(100, 120, 0), at(260, 120, 1)]);
    await send("touchEnd", []);
    await expect.poll(zoomOf).toBeGreaterThan(before);
    // At once: Chromium often sends no click for a tap this close to a pinch.
    await page.getByRole("button", { name: "Reset the graph" }).tap();
    expect(await place()).toBe(untouched);
    await page.touchscreen.tap(cora.x + cora.width / 2, cora.y + cora.height / 2);
    await expect(page.getByRole("region", { name: "Cora" })).toBeVisible();
    await expect(node(page, /^Agent Cora/)).toHaveAttribute("aria-pressed", "true");
    // The lift picked. No click follows it, so nothing is picked twice or pressed in the details.
    expect(await presses()).toEqual(["pointerdown", "pointerup"]);
    await page.getByRole("link", { name: "Open agent" }).tap();
    await expect(page.getByRole("heading", { level: 1, name: "Cora" })).toBeVisible();
  });
});

test("By mouse and keys, Graph pans, zooms, picks, follows a live change and starts afresh", async ({ browser }) => {
  await withGraph(browser, DESKTOP, async (page, _context, company_id) => {
    const place = () => placeOf(page);
    const zoomOf = () => zoomIn(page);
    const start = await place();
    const map = (await page.locator(".graph-canvas").boundingBox())!;
    await page.mouse.move(map.x + 40, map.y + 40);
    await page.mouse.down();
    await page.mouse.move(map.x + 140, map.y + 90, { steps: 4 });
    await page.mouse.up();
    await expect.poll(place).not.toBe(start);
    await expect(page.getByRole("button", { name: "Close details" })).toHaveCount(0);
    const mouseZoom = await zoomOf();
    await page.keyboard.down("Control");
    await page.mouse.wheel(0, -100);
    await page.keyboard.up("Control");
    await expect.poll(zoomOf).toBeGreaterThan(mouseZoom);
    await page.getByRole("button", { name: "Reset the graph" }).click();
    await expect.poll(place).toBe(start);
    await node(page, /^Company Fieldnotes/).focus();
    await page.keyboard.press("Enter");
    await expect(page.getByRole("region", { name: "Fieldnotes" })).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(page.getByRole("region", { name: "Fieldnotes" })).toHaveCount(0);

    // ---- A live change arrives with no reload ----
    await kinds(page).getByRole("button", { name: /^Tasks/ }).click();
    await rpc(page, "tasks.create", { company_id, title: "Order the stickers" });
    await expect(node(page, /^Task .*Order the stickers\. Unassigned/)).toBeAttached();

    // ---- A team opens in its own sheet ----
    await node(page, /^Team Design/).click();
    await page.getByRole("link", { name: "Open team" }).click();
    await expect(page.getByRole("dialog").getByLabel("Name")).toHaveValue("Design");
    await page.getByRole("dialog").getByRole("button", { name: "Cancel" }).click();

    // ---- Another company starts afresh ----
    await openSection(page, false, "Graph");
    await node(page, /^Agent Cora/).click();
    await rpc(page, "companies.create", { name: "Second company" });
    await page.locator(".company-btn").click();
    await page.getByRole("menuitem", { name: /Second company/ }).click();
    await expect(page.getByRole("heading", { level: 1, name: "Second company has no agents yet." })).toBeVisible();
    await expect(page.locator(".graph-page")).not.toContainText("Cora");
    await expect(page.locator("[data-node]")).toHaveCount(1);
  });
});
