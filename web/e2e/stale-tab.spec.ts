import { expect, test } from "@playwright/test";
import { onlyCompany } from "./helpers";
import { startZeroheadServer } from "./server";

/** A tab that was open during an update asks for a file the new version no longer has. */
test("a tab left open during an update loads the new version by itself", async ({ browser }) => {
  const server = await startZeroheadServer();
  const context = await browser.newContext({ serviceWorkers: "block" });
  try {
    const page = await context.newPage();
    await page.goto(`${server.baseUrl}/pair#code=${server.pairingCode}`);
    await onlyCompany(page);
    await page.getByLabel("Company name").fill("Fieldnotes");
    await page.getByRole("button", { name: "Create company" }).click();
    const nav = page.locator('nav[aria-label="Main navigation"]');
    await expect(nav.getByRole("link", { name: /^Inbox/ })).toBeVisible();

    // The real server answers for a file it does not have.
    const gone = await context.request.get(`${server.baseUrl}/assets/InboxPage-old.js`);
    expect(gone.status()).toBe(404);

    let missing = true;
    await page.route(/\/assets\/InboxPage-.*\.js/, (route) =>
      missing ? route.fulfill({ response: gone }) : route.continue(),
    );
    const loads: string[] = [];
    page.on("load", () => {
      loads.push(page.url());
      missing = false;
    });
    await nav.getByRole("link", { name: /^Inbox/ }).click();
    await expect.poll(() => loads).toEqual([`${server.baseUrl}/inbox`]);
    await expect(page.getByRole("main").getByRole("heading", { level: 1, name: /inbox/i })).toBeVisible();
  } finally {
    await context.close();
    await server.stop();
  }
});
