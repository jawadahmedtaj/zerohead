import fs from "node:fs";
import path from "node:path";
import { expect, test, type Locator, type Page } from "@playwright/test";
import { installLoopbackConnectCspSimulation } from "./connectCsp";
import {
  APPEARANCES,
  VIEWPORTS,
  assertScreenLayout,
  ensureScreenshotDirs,
  keepAgentSettingsOpen,
  rpc,
  saveScreenshot,
  setAppearance,
  watchPage,
  onlyCompany,
} from "./helpers";
import { FAKE_AGENT_BIN, startZeroheadServer, type RunningServer } from "./server";

/**
 * An agent's own files (`plan/51` §6) against the real server, its folder on disk and the fake
 * agent, under the hosted app's policy: the owner edits both, a file is changed on the computer
 * and used, changed and put back, a low-trust agent suggests a note, and an agent on its own gets
 * to read company memory. Pictures in both designs and themes.
 */

const main = (page: Page) => page.getByRole("main");

/** The dialog's buttons are in the window, inside its stub, whatever the text above them. */
async function assertStubInView(page: Page, dialog: Locator, name: string) {
  const window = page.viewportSize()!;
  const stub = (await dialog.locator(".tk-stub").boundingBox())!;
  expect(stub.y + stub.height, `${name}: the stub ends in the window`).toBeLessThanOrEqual(window.height);
  for (const button of await dialog.locator(".tk-stub").getByRole("button").all()) {
    const box = (await button.boundingBox())!;
    expect(box.x, `${name}: a button inside its stub`).toBeGreaterThanOrEqual(stub.x);
    expect(box.x + box.width, `${name}: a button inside its stub`).toBeLessThanOrEqual(stub.x + stub.width);
  }
}

for (const vp of VIEWPORTS) {
  test(`an agent's soul.md, notes and memory, at ${vp.name}`, async ({ browser }) => {
    test.setTimeout(420_000);
    ensureScreenshotDirs();
    let server: RunningServer | null = null;
    const context = await browser.newContext({
      viewport: { width: vp.width, height: vp.height },
      reducedMotion: "reduce",
    });
    await keepAgentSettingsOpen(context);
    const page = await context.newPage();
    page.setDefaultTimeout(30_000);
    const watch = watchPage(page);
    try {
      server = await startZeroheadServer();
      const { baseUrl, homeDir } = server;
      watch.setAllowedHost(new URL(baseUrl).host);
      const csp = await installLoopbackConnectCspSimulation(page, server.webDir, baseUrl);
      await page.goto(`${baseUrl}/pair#code=${server.pairingCode}`);
      await onlyCompany(page);
      await page.getByLabel("Company name").fill("Acme Robotics");
      await page.getByRole("button", { name: "Create company" }).click();
      await expect(page.getByRole("heading", { level: 1, name: "All quiet." })).toBeVisible();
      const company_id = await page.evaluate(() => localStorage.getItem("zerohead.active_company_id")!);

      const make = async (name: string, title: string, env: Record<string, string>, extra: Record<string, unknown>) =>
        (
          await rpc<{ agent: { id: string } }>(page, "agents.create", {
            company_id,
            name,
            title,
            adapter: "claude_code",
            adapter_config: { command: FAKE_AGENT_BIN, env },
            ...extra,
          })
        ).agent.id;
      const ada = await make("Ada", "Engineer", { ZEROHEAD_FAKE_SCENARIO: "text_only" }, {
        instructions: "Be brief.\nAsk before you spend money.\nWrite tests first.",
      });
      const lo = await make(
        "Lo",
        "Researcher",
        {
          ZEROHEAD_FAKE_SCENARIO: "write_memory",
          ZEROHEAD_FAKE_MEMORY_PATH: "memory.md",
          ZEROHEAD_FAKE_MEMORY_TEXT: "The owner reads reports on Monday.\nInvoices go out on the first of the month.",
          ZEROHEAD_FAKE_MEMORY_WHY: "You said so twice this week.",
          ZEROHEAD_FAKE_MEMORY_SCOPE: "mine",
        },
        { trust: "low" },
      );
      const sol = await make("Sol", "Assistant", { ZEROHEAD_FAKE_SCENARIO: "text_only" }, { independent: true });
      const folder = (agent: string) => path.join(homeDir, "companies", company_id, "agents", agent, "memory");
      await rpc(page, "memory.write", {
        company_id,
        path: "knowledge/tea.md",
        content: "# Tea at the office\n\nThe company drinks oolong.\n",
      });
      for (const agent_id of [ada, sol]) {
        await rpc(page, "memory.write", {
          company_id,
          agent_id,
          path: "knowledge/tea.md",
          content: "# Tea for the owner\n\nOolong, and cold.\n",
        });
      }

      /** The same screen in every design and theme, with its layout and the policy checked. */
      const shoot = async (name: string, dialog?: Locator) => {
        for (const look of APPEARANCES) {
          await setAppearance(page, look);
          await page.evaluate(({ design, theme }) => {
            document.documentElement.dataset.design = design;
            document.documentElement.dataset.theme = theme;
          }, look);
          const full = `bot-files-${name}-${look.design}-${look.theme}-${vp.name}`;
          await assertScreenLayout(page, full, vp);
          if (dialog) await assertStubInView(page, dialog, full);
          await csp.assertNoCspViolations(full);
          await saveScreenshot(page, `${full}.png`);
        }
      };
      const openAgent = async (id: string, name: string) => {
        await page.goto(`${baseUrl}/agents/${id}`);
        await expect(main(page).getByRole("heading", { level: 1, name, exact: true })).toBeVisible();
        await expect(main(page).getByTestId("file-soul.md")).toBeVisible();
      };
      const save = () => main(page).getByRole("button", { name: "Save", exact: true });
      const questions = () => main(page).getByRole("list", { name: "Files that wait for you" });

      // ---- The owner edits both. The files follow ----
      await openAgent(ada, "Ada");
      await expect(main(page).getByTestId("file-soul.md")).toContainText("Saved on the computer.");
      await main(page).getByRole("button", { name: "Instructions. Press to change." }).click();
      await main(page).getByRole("textbox", { name: "Instructions" }).fill("Be brief.\nAsk before you spend money.");
      await save().click();
      await expect(main(page).getByRole("button", { name: "Instructions. Press to change." })).toBeVisible();
      await expect.poll(() => fs.readFileSync(path.join(folder(ada), "soul.md"), "utf8")).toBe(
        "Be brief.\nAsk before you spend money.",
      );
      await main(page).getByRole("button", { name: "Notes. Press to change." }).click();
      const field = main(page).getByRole("textbox", { name: "Notes" });
      await field.fill("x".repeat(8_001));
      await expect(main(page).getByText(/^This has 8,001 characters, which is long\./)).toBeVisible();
      await field.fill("I like short answers.");
      await expect(main(page).getByText(/which is long/)).toHaveCount(0);
      await shoot("edit");
      await save().click();
      await expect(main(page).getByRole("button", { name: "Notes. Press to change." })).toContainText(
        "I like short answers.",
      );
      await expect.poll(() => fs.readFileSync(path.join(folder(ada), "memory.md"), "utf8")).toBe("I like short answers.");
      await expect(main(page).getByTestId("agent-memory")).toContainText(
        "Ada has a memory of its own, with 1 page. Only Ada reads it. It uses company memory as well.",
      );
      await shoot("agent");

      // ---- A file changed on the computer changes nothing until it is used ----
      const soul = path.join(folder(ada), "soul.md");
      fs.writeFileSync(soul, "Be brief.\nAsk before you spend more than ten dollars.\nNever work on Sunday.");
      await openAgent(ada, "Ada");
      await expect(questions()).toContainText("Ada's soul.md was changed outside zerohead.");
      await expect(main(page).getByRole("button", { name: "Instructions. Press to change." })).toContainText(
        "Ask before you spend money.",
      );
      await shoot("question");

      // Home, the sidebar and Team know it too, once it was read here.
      const nav = vp.isPhone ? "Primary navigation" : "Main navigation";
      await page.locator(`nav[aria-label="${nav}"]`).getByRole("link", { name: /^Home/ }).click();
      const needs = main(page).getByRole("region", { name: "What needs you" });
      await expect(needs).toContainText("Ada's soul.md was changed outside zerohead.");
      await expect(main(page).getByRole("heading", { level: 1 })).toHaveText("One thing needs you.");
      await shoot("home");
      await needs.getByRole("link", { name: "Look at it" }).click();

      await questions().getByRole("button", { name: "Look at it" }).click();
      const changed = page.getByRole("dialog", { name: "Ada's soul.md was changed" });
      await expect(changed.getByRole("button", { name: "Not now" })).toBeFocused();
      await expect(changed).toContainText("Never work on Sunday.");
      await shoot("changed", changed);

      // It changes once more behind the dialog: the answer is refused, and the new text is shown.
      fs.writeFileSync(soul, "Be brief.\nNever work on Sunday.");
      await changed.getByRole("button", { name: "Use it" }).click();
      await expect(changed).toContainText("This changed in the meantime. Here is how it is now.");
      await expect(changed).not.toContainText("ten dollars");
      await shoot("conflict", changed);
      await changed.getByRole("button", { name: "Use it" }).click();
      await expect(changed).toBeHidden();
      await expect(questions()).toHaveCount(0);
      await expect(main(page).getByRole("button", { name: "Instructions. Press to change." })).toHaveText(
        /Be brief\.\s*Never work on Sunday\./,
      );

      // ---- And put back ----
      fs.writeFileSync(path.join(folder(ada), "memory.md"), "Send me everything by post.");
      await openAgent(ada, "Ada");
      await questions().getByRole("button", { name: "Look at it" }).click();
      await page.getByRole("dialog").getByRole("button", { name: "Put it back" }).click();
      await expect(page.getByRole("dialog")).toBeHidden();
      expect(fs.readFileSync(path.join(folder(ada), "memory.md"), "utf8")).toBe("I like short answers.");

      // ---- Deleted, and put back ----
      fs.rmSync(soul);
      await openAgent(ada, "Ada");
      await questions().getByRole("button", { name: "Look at it" }).click();
      const deleted = page.getByRole("dialog", { name: "Ada's soul.md was deleted" });
      await shoot("deleted", deleted);
      await deleted.getByRole("button", { name: "Put it back" }).click();
      await expect(deleted).toBeHidden();
      expect(fs.readFileSync(soul, "utf8")).toBe("Be brief.\nNever work on Sunday.");

      // ---- A low-trust agent suggests a note, heard of without its page being open ----
      await page.goto(baseUrl);
      await expect(main(page).getByRole("heading", { level: 1 })).toBeVisible();
      await rpc(page, "tasks.create", { company_id, title: "Note what you learned", assignee_agent_id: lo });
      const card = main(page).getByText(/suggests a change to its memory\.md/);
      await expect(card).toBeVisible({ timeout: 90_000 });
      await openAgent(lo, "Lo");
      await questions().getByRole("button", { name: "Look at it" }).click();
      const suggested = page.getByRole("dialog", { name: "Lo suggests a change to memory.md" });
      await expect(suggested).toContainText("You said so twice this week.");
      await shoot("suggested", suggested);
      expect(fs.readFileSync(path.join(folder(lo), "memory.md"), "utf8")).toBe("");
      await suggested.getByRole("button", { name: "Use it" }).click();
      await expect(suggested).toBeHidden();
      await expect(main(page).getByRole("button", { name: "Notes. Press to change." })).toContainText(
        "The owner reads reports on Monday.",
      );
      await expect.poll(() => fs.readFileSync(path.join(folder(lo), "memory.md"), "utf8")).toContain("Monday");

      // ---- Company access of an agent on its own ----
      await openAgent(sol, "Sol");
      await expect(main(page).getByTestId("agent-memory")).toContainText("It does not read company memory.");
      const search = async () => {
        await page.goto(`${baseUrl}/agents/${sol}/memory`);
        await main(page).getByRole("searchbox", { name: "Search memory" }).fill("oolong");
        return main(page).getByRole("list", { name: "Pages matching oolong" });
      };
      await expect((await search()).getByRole("link")).toHaveCount(1);
      await openAgent(sol, "Sol");
      await main(page).getByRole("button", { name: /^Reads company memory/ }).click();
      await main(page).getByRole("switch", { name: "Reads company memory" }).check({ force: true });
      await shoot("access");
      await save().click();
      await expect(main(page).getByTestId("agent-memory")).toContainText("You let it read company memory as well.");
      const hits = await search();
      await expect(hits.getByRole("link")).toHaveCount(2);
      await expect(hits.getByRole("link", { name: /Tea at the office/ })).toContainText("Company memory");
      await expect(hits.getByRole("link", { name: /Tea for the owner/ })).toContainText("Only Sol reads it");
      await shoot("search");

      watch.assertClean();
    } finally {
      await context.close();
      await server?.stop();
      server?.cleanup();
    }
  });
}
