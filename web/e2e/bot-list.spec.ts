import fs from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { expect, test, type Locator, type Page } from "@playwright/test";
import { build } from "vite";
import { installLoopbackConnectCspSimulation } from "./connectCsp";
import {
  APPEARANCES,
  VIEWPORTS,
  ensureScreenshotDirs,
  saveScreenshot,
  setAppearance,
  watchPage,
} from "./helpers";

/**
 * The parts of Chats before they are in the app (plan 51, package V1): the list with its thread
 * lines, the panel and the New bot sheet, on the page of `e2e/bots/` with made-up data, under the
 * hosted app's policy. It builds that page itself and needs no zerohead server.
 */

const TYPES: Record<string, string> = {
  ".html": "text/html",
  ".js": "text/javascript",
  ".css": "text/css",
  ".svg": "image/svg+xml",
  ".webp": "image/webp",
  ".woff2": "font/woff2",
};

let site = "";
let server: http.Server;
let baseUrl = "";

test.beforeAll(async () => {
  site = fs.mkdtempSync(path.join(os.tmpdir(), "zerohead-bots-page-"));
  await build({
    configFile: fileURLToPath(new URL("bots/vite.config.ts", import.meta.url)),
    build: { outDir: site, emptyOutDir: true },
    logLevel: "warn",
  });
  server = http.createServer((request, response) => {
    const name = decodeURIComponent(new URL(request.url!, "http://localhost").pathname);
    const file = path.join(site, name.endsWith("/") ? `${name}index.html` : name);
    if (!file.startsWith(site) || !fs.existsSync(file)) {
      response.writeHead(404).end();
      return;
    }
    response.writeHead(200, { "content-type": TYPES[path.extname(file)] ?? "application/octet-stream" });
    fs.createReadStream(file).pipe(response);
  });
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
  baseUrl = `http://127.0.0.1:${(server.address() as { port: number }).port}`;
});

test.afterAll(() => {
  server?.close();
  fs.rmSync(site, { recursive: true, force: true });
});

const rail = (page: Page) => page.getByRole("navigation", { name: "Chats" });
const panel = (page: Page) => page.getByRole("complementary");

async function open(page: Page, query: string) {
  await page.goto(`${baseUrl}/e2e/bots/?${query}`);
  // Not by its role: an open sheet hides the page behind it from the accessibility tree.
  await expect(page.locator(".page")).toBeVisible();
  await page.evaluate(() => document.fonts.ready);
}

/** Nothing wider than the window or its own list, and every row keeps its time and its word. */
async function assertNothingCut(page: Page, name: string) {
  const wrong = await page.evaluate(() => {
    const found: string[] = [];
    if (document.documentElement.scrollWidth > innerWidth) found.push("the page scrolls sideways");
    for (const list of document.querySelectorAll(".bot-list, .bot-panel")) {
      if (list.scrollWidth > list.clientWidth) found.push(`${list.className} scrolls sideways`);
    }
    for (const end of document.querySelectorAll(".bot-when, .thread-word, .panel-value, .bot-needs-count")) {
      const row = end.parentElement!.getBoundingClientRect();
      const box = end.getBoundingClientRect();
      if (box.right > row.right + 0.5 || box.left < row.left || end.scrollWidth > end.clientWidth + 1) {
        found.push(`"${end.textContent}" is off its row`);
      }
      const before = end.previousElementSibling?.getBoundingClientRect();
      if (before && before.right > box.left + 0.5) found.push(`"${end.textContent}" is covered`);
    }
    return found;
  });
  expect(wrong, name).toEqual([]);
}

async function heights(rows: Locator): Promise<number[]> {
  const all = await rows.evaluateAll((els) => els.map((el) => el.getBoundingClientRect().height));
  return [...new Set(all.map((height) => Math.round(height * 10) / 10))];
}

/** Every target but the thread rows of the list is at least 44 px high on a phone. */
async function assertTouch(scope: Locator, name: string) {
  const small = await scope.locator("button, a, label, select").evaluateAll((els) =>
    els
      .filter((el) => !el.classList.contains("thread-row") && el.getClientRects().length > 0)
      .filter((el) => !el.matches(".tk-body label"))
      .map((el) => ({ text: el.getAttribute("aria-label") ?? el.textContent, height: el.getBoundingClientRect().height }))
      .filter((target) => target.height < 43.5),
  );
  expect(small, `${name}: targets under 44 px`).toEqual([]);
}

for (const vp of VIEWPORTS) {
  test(`the list, the panel and the sheet in both designs and themes, at ${vp.name}`, async ({ browser }) => {
    ensureScreenshotDirs();
    const context = await browser.newContext({
      viewport: { width: vp.width, height: vp.height },
      reducedMotion: "reduce",
    });
    const page = await context.newPage();
    const watch = watchPage(page);
    watch.setAllowedHost(new URL(baseUrl).host);
    const csp = await installLoopbackConnectCspSimulation(page, path.join(site, "e2e/bots"), baseUrl);
    await open(page, "scene=list");

    for (const look of APPEARANCES) {
      await setAppearance(page, look);
      const shot = async (name: string) => {
        const full = `bots-${name}-${look.design}-${look.theme}-${vp.name}`;
        await assertNothingCut(page, full);
        await csp.assertNoCspViolations(full);
        await saveScreenshot(page, `${full}.png`);
      };

      // As in the mockup: on a computer the panel stands beside the list.
      await open(page, vp.isPhone ? "scene=list" : "scene=list&panel");
      expect(await heights(rail(page).locator(".thread-row"))).toEqual([vp.isPhone ? 28 : 22]);
      if (vp.isPhone) await assertTouch(rail(page), "list");
      await shot("list");

      // Every state, long names and other scripts, with all threads open.
      await open(page, vp.isPhone ? "scene=many" : "scene=many&panel");
      await expect(rail(page).getByRole("link", { name: "Which font loads faster?, thread with Ada, Done", exact: true })).toBeVisible();
      await shot("many-closed");
      const toggle = rail(page).getByRole("button", { name: "4 more, threads of Ada" });
      await toggle.click();
      await expect(rail(page).getByRole("button", { name: "Show less, threads of Ada" })).toBeFocused();
      await shot("many-open");

      if (vp.isPhone) {
        await open(page, "scene=many&panel");
        await expect(panel(page).getByRole("button", { name: "Back to the chat" })).toBeVisible();
        await expect(panel(page).getByRole("button", { name: "Close" })).toBeHidden();
        await assertTouch(panel(page), "panel");
        await shot("panel");
      }
      expect(await heights(panel(page).locator(".panel-thread"))).toEqual([vp.isPhone ? 44 : 28]);

      await open(page, "scene=many&search=preis");
      await expect(rail(page).getByText("Nothing found for “preis”.")).toBeVisible();
      await rail(page).getByLabel("Search bots and messages").fill("find");
      await expect(rail(page).getByRole("link", { name: "Find a printer Thread with Ada" })).toBeVisible();
      await shot("search");

      for (const scene of ["empty", "failed"]) {
        await open(page, `scene=${scene}${vp.isPhone ? "" : "&panel"}`);
        await shot(scene);
      }

      await open(page, "scene=list&sheet=tools");
      const sheet = page.getByRole("dialog", { name: "New bot" });
      await expect(sheet.getByLabel("Name")).toBeFocused();
      if (vp.isPhone) await assertTouch(sheet, "sheet");
      await shot("sheet");
      await sheet.getByLabel("Model").click();
      await expect(page.getByRole("option", { name: /Sonnet 5\.6/ })).toBeVisible();
      await csp.assertNoCspViolations("the model selector");
      await open(page, "scene=list&sheet=none");
      await expect(page.getByRole("link", { name: "Open Agent tools" })).toBeVisible();
      await shot("sheet-no-tool");
    }

    // The menu, from the keyboard.
    await open(page, "scene=list");
    await rail(page).getByRole("button", { name: "Menu of Acme" }).press("Enter");
    await expect(page.getByRole("menuitem", { name: "Company memory" })).toBeFocused();
    await saveScreenshot(page, `bots-menu-${vp.name}.png`);
    await page.keyboard.press("Escape");
    await expect(rail(page).getByRole("button", { name: "Menu of Acme" })).toBeFocused();

    await csp.assertNoCspViolations("the end");
    watch.assertClean();
    await context.close();
  });

  test(`text at 200 percent stays readable, at ${vp.name}`, async ({ browser }) => {
    const context = await browser.newContext({ viewport: { width: vp.width, height: vp.height }, reducedMotion: "reduce" });
    const page = await context.newPage();
    for (const query of ["scene=many", "scene=many&panel", "scene=list&sheet=tools"]) {
      await open(page, query);
      // As a browser that enlarges only text: every size is read before any is changed.
      await page.evaluate(() => {
        const all = [...document.querySelectorAll<HTMLElement>("body *")].map((el) => [el, parseFloat(getComputedStyle(el).fontSize)] as const);
        for (const [el, size] of all) if (!(el instanceof SVGElement)) el.style.fontSize = `${size * 2}px`;
      });
      await assertNothingCut(page, `${query} at 200 percent`);
      const over = await page.locator(".thread-row:visible, .bot-row:visible, .panel-row:visible").evaluateAll((rows) =>
        rows.filter((row) => row.scrollHeight > row.clientHeight + 1).map((row) => row.textContent),
      );
      expect(over, `${query}: text out of its row`).toEqual([]);
      await saveScreenshot(page, `bots-200-${query.replace(/\W+/g, "-")}-${vp.name}.png`);
    }
    await context.close();
  });
}

test("only a working thread moves, and nothing with reduced motion", async ({ page }) => {
  const moving = () =>
    page.locator(".bot-threads line").evaluateAll((lines) =>
      lines.filter((line) => line.getAnimations().length > 0).map((line) => line.getAttribute("data-tone")),
    );
  await page.emulateMedia({ reducedMotion: "no-preference" });
  await open(page, "scene=list");
  // Ada's main line and the branch of her working thread. Cy's threads are still.
  expect(await moving()).toEqual(["working", "working"]);
  await page.emulateMedia({ reducedMotion: "reduce" });
  expect(await moving()).toEqual([]);
});

test("a branch leaves the main line at one of its dots, and the line ends at the last thread", async ({ page }) => {
  for (const { width, height } of VIEWPORTS) {
    await page.setViewportSize({ width, height });
    await open(page, "scene=list");
    const lines = await rail(page).locator(".thread-wires").evaluateAll((wires) =>
      wires.map((wire) => {
        const trunk = wire.querySelector(".thread-trunk")!.getBoundingClientRect();
        const dots = parseFloat(getComputedStyle(wire).getPropertyValue("--dots"));
        const middles = [...wire.querySelectorAll("li")].map((row) => {
          const box = row.getBoundingClientRect();
          return (box.top + box.height / 2 - trunk.top) / dots;
        });
        return { middles, end: trunk.height / dots };
      }),
    );
    expect(lines).toHaveLength(2);
    for (const { middles, end } of lines) {
      for (const middle of middles) expect(middle).toBeCloseTo(Math.round(middle), 1);
      expect(end).toBeCloseTo(middles.at(-1)!, 0);
    }
  }
});
