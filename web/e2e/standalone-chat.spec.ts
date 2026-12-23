import { expect, test } from "@playwright/test";
import { rpc, VIEWPORTS } from "./helpers";
import { startZeroheadServer } from "./server";

test("Chat shows read-only memory until the owner disconnects", async ({ page }) => {
  const server = await startZeroheadServer();
  try {
    await page.goto(`${server.baseUrl}/pair#code=${server.pairingCode}`);
    await expect(page.getByText("Create your first company")).toBeVisible();
    await rpc(page, "companies.create", { name: "North" });
    const { chat } = await rpc<{ chat: { id: string } }>(page, "standalone_chat.create", {
      adapter: "claude_code",
    });
    await page.goto(`${server.baseUrl}/chat/${chat.id}`);
    const pill = page.getByTestId("company-context-pill");
    for (const { width, height } of VIEWPORTS) {
      await page.setViewportSize({ width, height });
      await expect(pill).toHaveText("Independent");
      await pill.click();
      await page.getByRole("menuitem", { name: "North" }).click();
      await expect(pill).toContainText("North");
      await expect(pill.getByText(/Read-only/)).toBeVisible();
      await expect(pill).toBeInViewport({ ratio: 1 });
      await expect(page.getByTestId("context-notice")).toContainText("read-only access to company memory");
      await pill.click();
      await page.getByRole("menuitem", { name: /Disconnect/ }).click();
      await expect(pill).toHaveText("Independent");
      await expect(page.getByTestId("context-notice")).toContainText("fresh independent session");
    }
  } finally {
    await server.stop();
    server.cleanup();
  }
});
