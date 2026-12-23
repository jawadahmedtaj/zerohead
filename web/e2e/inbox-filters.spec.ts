import { expect, test } from "@playwright/test";
import {
  APPEARANCES,
  VIEWPORTS,
  assertScreenLayout,
  setAppearance,
  watchPage,
} from "./helpers";
import { startZeroheadServer, type RunningServer } from "./server";

for (const viewport of VIEWPORTS) {
  test(`inbox filter controls are keyboard-friendly and stable at ${viewport.name}`, async ({ browser }) => {
    test.setTimeout(300_000);
    let server: RunningServer | null = null;
    const context = await browser.newContext({
      viewport: { width: viewport.width, height: viewport.height },
      colorScheme: "light",
    });
    const page = await context.newPage();
    const watch = watchPage(page);
    try {
      server = await startZeroheadServer();
      watch.setAllowedHost(new URL(server.baseUrl).host);

      await page.goto(`${server.baseUrl}/pair#code=${server.pairingCode}`);
      await expect(page.getByText("Create your first company")).toBeVisible();
      await page.getByLabel("Company name").fill("Acme Robotics");
      await page.getByRole("button", { name: "Create company" }).click();

      for (const appearance of APPEARANCES) {
        await test.step(`${appearance.design} ${appearance.theme}`, async () => {
          await setAppearance(page, appearance);
          await page.reload();
          const nav = viewport.isPhone
            ? page.locator('nav[aria-label="Primary navigation"]')
            : page.locator('nav[aria-label="Main navigation"]');
          await nav.getByRole("link", { name: /^Inbox/ }).click();

          const search = page.getByRole("searchbox", { name: "Search inbox items" });
          const kind = page.getByRole("combobox", { name: "Filter inbox by kind" });
          const reset = page.getByRole("button", { name: "Reset filters" });

          await expect(search).toBeVisible();
          await expect(kind).toBeVisible();
          await expect(reset).toBeVisible();
          await expect(reset).toBeDisabled();
          await expect(page.getByTestId("inbox-empty")).toBeVisible();
          await expect(page.getByRole("button", { name: "Mark all read" })).toBeVisible();

          await search.focus();
          await page.keyboard.type("  release  ");
          await expect(page.getByTestId("inbox-no-matches")).toBeVisible();
          await expect(page.getByRole("button", { name: "Mark all read" })).toHaveCount(0);

          await kind.selectOption("review");
          await expect(page.getByTestId("inbox-no-matches")).toBeVisible();

          await reset.focus();
          await page.keyboard.press("Enter");
          await expect(search).toHaveValue("");
          await expect(kind).toHaveValue("all");
          await expect(page.getByTestId("inbox-empty")).toBeVisible();
          await expect(page.getByRole("button", { name: "Mark all read" })).toBeVisible();

          await assertScreenLayout(
            page,
            `inbox-filters-${viewport.name}-${appearance.design}-${appearance.theme}`,
            viewport,
            { targetWidth: viewport.isPhone },
          );
        });
      }

      watch.assertClean();
    } finally {
      await context.close();
      await server?.stop();
      server?.cleanup();
    }
  });
}
