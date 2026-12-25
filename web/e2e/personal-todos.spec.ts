import { expect, test } from "@playwright/test";
import { assertScreenLayout, rpc, watchPage, onlyCompany } from "./helpers";
import { FAKE_AGENT_BIN, startZeroheadServer } from "./server";

for (const design of ["classic", "alpine"]) {
  for (const colorScheme of ["light", "dark"] as const) {
    for (const isPhone of [false, true]) {
      const size = isPhone ? { width: 390, height: 844 } : { width: 1280, height: 800 };
      const name = `${design} ${colorScheme} ${size.width}`;
      test(`Personal todos in ${name}`, async ({ page }, info) => {
        const server = await startZeroheadServer({ connectHarnesses: false });
        const watch = watchPage(page);
        try {
          watch.setAllowedHost(new URL(server.baseUrl).host);
          await page.setViewportSize(size);
          await page.emulateMedia({ colorScheme, reducedMotion: "reduce" });
          await page.addInitScript((value) => localStorage.setItem("zerohead.design", value), design);
          await page.goto(`${server.baseUrl}/pair#code=${server.pairingCode}`);
          await onlyCompany(page);
          await page.getByLabel("Company name").fill("Studio");
          await page.getByRole("button", { name: "Create company" }).click();
          await expect(page.getByRole("heading", { name: "All quiet." })).toBeVisible();
          const { companies } = await rpc<{ companies: { id: string }[] }>(page, "companies.list");
          const company_id = companies[0]!.id;
          const { agent } = await rpc<{ agent: { id: string } }>(page, "agents.create", {
            company_id, name: "Editor", title: "Writer", adapter: "process", adapter_config: { command: FAKE_AGENT_BIN }, paused: true,
          });
          await rpc(page, "tasks.create", { company_id, title: "Write release notes" });
          await page.goto(`${server.baseUrl}/tasks?view=board`);
          const board = page.getByRole("region", { name: "Task board" });
          const add = board.getByRole("button", { name: "+ Add todo" });
          await expect(add).toHaveCount(5);
          await add.first().click();
          const input = board.getByRole("textbox");
          await input.fill("Cancel me");
          await input.press("Escape");
          await expect(input).toHaveCount(0);
          await add.first().click();
          await input.fill("Book train tickets");
          await assertScreenLayout(page, name, { ...size, isPhone }, { targetWidth: true });
          await input.press("Enter");
          const card = board.getByRole("link", { name: /Book train tickets/ });
          await expect(card).toContainText("Personal");
          const audit = async (stage: string) => {
            await assertScreenLayout(page, stage, { ...size, isPhone }, { targetWidth: true });
            await page.screenshot({ path: info.outputPath(stage + ".png"), animations: "disabled" });
          };
          await audit("board");
          // Drop on the visible leading edge of the adjacent column on narrow boards.
          await card.dragTo(board.getByRole("region", { name: "To do 1" }), {
            sourcePosition: { x: 62, y: 35 }, targetPosition: { x: 14, y: 30 },
          });
          await expect(board.getByRole("region", { name: "To do 2" })).toContainText("Book train tickets");
          const move = board.getByRole("button", { name: "Move Book train tickets" });
          await page.mouse.move(0, 0);
          await expect(move).toBeEnabled();
          await move.focus();
          await page.keyboard.press("Enter");
          await expect(page.getByRole("menuitem", { name: "In progress" })).toBeFocused();
          await page.keyboard.press("Enter");
          await expect(board.getByRole("region", { name: "In progress 1" })).toContainText("Book train tickets");
          const main = page.getByRole("main");
          await main.getByRole("link", { name: "My todos" }).click();
          await expect(page).toHaveURL(/show=personal/);
          await expect(board.getByRole("link")).toHaveCount(1);
          await board.getByRole("button", { name: "Mark Book train tickets done" }).click();
          await expect(card).toHaveCount(0);
          await main.getByRole("link", { name: "Finished", exact: true }).click();
          await main.getByRole("button", { name: "List", exact: true }).click();
          const reopen = main.getByRole("button", { name: "Reopen Book train tickets" });
          await expect(reopen).toBeVisible();
          await audit("list");
          await reopen.click();
          await expect(reopen).toHaveCount(0);
          await main.getByRole("link", { name: "All", exact: true }).click();
          await main.getByText("More filters", { exact: true }).click();
          const owner = main.getByLabel("Filter by assignee");
          await owner.selectOption({ label: "Personal (Me)" });
          await expect(main.locator(".task-row")).toHaveText([/Book train tickets/]);
          await owner.selectOption({ label: "Nobody yet" });
          await expect(main.locator(".task-row")).toHaveText([/Write release notes/]);
          await page.keyboard.press("Control+.");
          const sheet = page.getByRole("dialog", { name: "Quick Capture" });
          await sheet.getByRole("textbox", { name: "Note" }).fill("Check the timetable");
          await sheet.getByLabel("Hand off to").selectOption({ label: "Personal todo (for me)" });
          await audit("capture");
          await sheet.getByRole("button", { name: "Save", exact: true }).click();
          await sheet.getByRole("link", { name: "Open personal todo" }).click();
          await expect(page).toHaveURL(/\/tasks\/[^/?]+/);
          await main.getByRole("button", { name: "Delegate to agent…" }).click();
          await main.getByLabel("Delegate to").selectOption(agent.id);
          await audit("delegate");
          await main.getByRole("button", { name: "Confirm delegation" }).click();
          await expect(main.getByText("A personal todo never runs an agent.")).toHaveCount(0);
          const { task } = await rpc<{ task: { kind: string; assignee_agent_id: string } }>(page, "tasks.get", {
            company_id, task_id: new URL(page.url()).pathname.split("/").pop(),
          });
          expect(task).toMatchObject({ kind: "work", assignee_agent_id: agent.id });
          watch.assertClean();
        } finally {
          await server.stop();
          server.cleanup();
        }
      });
    }
  }
}
