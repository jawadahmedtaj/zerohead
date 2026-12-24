import { expect, test } from "@playwright/test";
import { installLoopbackConnectCspSimulation } from "./connectCsp";
import { openSection, rpc, watchPage } from "./helpers";
import { startZeroheadServer } from "./server";

for (const design of ["classic", "alpine"]) {
  for (const theme of ["light", "dark"]) {
    for (const size of [{ width: 1280, height: 800 }, { width: 390, height: 844 }]) {
      test(`Views · ${design} ${theme} ${size.width}×${size.height}`, async ({ page }, info) => {
        const server = await startZeroheadServer({ connectHarnesses: false });
        try {
          const watch = watchPage(page);
          watch.setAllowedHost(new URL(server.baseUrl).host);
          await page.setViewportSize(size);
          const csp = await installLoopbackConnectCspSimulation(page, server.webDir, server.baseUrl);
          await page.addInitScript(({ design, theme }) => {
            localStorage.setItem("zerohead.design", design);
            localStorage.setItem("zerohead.theme", theme);
          }, { design, theme });
          await page.goto(server.baseUrl + "/pair#code=" + server.pairingCode);
          await expect(page.getByLabel("Company name")).toBeVisible();
          const { company } = await rpc<{ company: { id: string } }>(page, "companies.create", { name: "Studio" });
          await page.evaluate((id) => localStorage.setItem("zerohead.active_company_id", id), company.id);
          await rpc(page, "tasks.create", { company_id: company.id, title: "Read the brief" });
          // Leaving while a part of the page still loads would count as a failed request.
          await page.waitForLoadState("networkidle");
          await page.goto(server.baseUrl);
          await openSection(page, size.width === 390, "Views");
          const main = page.locator(".views-page");
          await main.getByText("New view").click();
          await main.getByLabel("Title", { exact: true }).fill("Morning review");
          await main.getByText("Add section").click();
          await main.getByLabel("Show").last().selectOption("spend_comparison");
          const controls = main.locator("button, select, input:not([type=checkbox]), .view-choices label");
          const meetsMinimum = (els: Element[]) => els.every((e) => {
            const r = e.getBoundingClientRect();
            return r.width >= 44 && r.height >= 44;
          });
          expect(await controls.evaluateAll(meetsMinimum)).toBe(true);
          await main.getByText("Save view").click();
          await expect(main.locator('[data-kind="entity_snapshot"]')).toContainText("Read the brief");
          await expect(main.locator('[data-kind="metric_table"]')).toContainText("No reports");
          expect(await main.locator("a, button").evaluateAll(meetsMinimum)).toBe(true);
          const layout = await main.locator(".ui-block-card").evaluateAll((cards) => {
            const [a,b] = cards.map((e) => e.getBoundingClientRect());
            return !!a && !!b && a.width <= 760 && a.left === b.left && a.width === b.width &&
              a.bottom <= b.top && b.right <= window.innerWidth && document.documentElement.scrollWidth <= window.innerWidth;
          });
          expect(layout).toBe(true);
          await expect(page.locator("html")).toHaveAttribute("data-theme", theme);
          expect(await page.locator("html").getAttribute("data-design") || "classic").toBe(design);
          await page.screenshot({ path: info.outputPath("view.png") });
          const home = page.getByRole("link", { name: "Home", exact: true });
          await home.click();
          const pinned = page.getByRole("region", { name: "Pinned views" });
          const link = pinned.getByRole("link", { name: "Morning review" });
          await expect(link).toBeVisible();
          expect(await link.evaluateAll(meetsMinimum)).toBe(true);
          await link.click();
          await expect(main.getByRole("heading", { name: "Morning review" })).toBeVisible();
          await main.getByText("Edit view").click();
          const question = "What changed this week?";
          await main.getByLabel("Title", { exact: true }).fill(question);
          await main.getByText("Save view").click();
          await expect(main.getByRole("heading", { name: question })).toBeVisible();
          await home.click();
          await expect(pinned.getByRole("link", { name: question })).toBeVisible();
          await page.keyboard.press("Control+k");
          const search = page.getByRole("dialog", { name: "Search workspace" });
          await search.getByRole("searchbox").fill(question);
          await expect(search.getByRole("link", { name: question })).toBeVisible();
          await search.getByRole("searchbox").press("Enter");
          await expect(main.getByRole("heading", { name: question })).toBeVisible();
          await main.getByText("Delete view").click();
          await main.getByText("Confirm delete").click();
          await expect(main.getByText("New view")).toBeVisible();
          await home.click();
          await expect(pinned).toHaveCount(0);
          await csp.assertNoCspViolations("Saved views");
          watch.assertClean();
        } finally {
          await server.stop();
          server.cleanup();
        }
      });
    }
  }
}
