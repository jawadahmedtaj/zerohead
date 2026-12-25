import { expect, test } from "@playwright/test";
import { answer, company, serveApp } from "./chatsSite";
import { installLoopbackConnectCspSimulation } from "./connectCsp";
import { VIEWPORTS } from "./helpers";

for (const { name, width, height } of VIEWPORTS) {
  test(`Old chats on ${name} — read, continue and delete`, async ({ page }) => {
    const site = await serveApp();
    try {
      await page.setViewportSize({ width, height });
      const csp = await installLoopbackConnectCspSimulation(page, site.dir, site.baseUrl);
      const computer = await answer(page, company());
      computer.level = 76;
      const chat = {
        id: "trip", title: "Packing list", adapter: "claude_code", archived_at: 3,
        company_id: null, company_name: null, last_preview: "Map and compass", last_message_at: Date.now(),
      };
      let deleted = false;
      computer.rest["standalone_chat.list"] = (p) => ({ chats: p.include_archived && !deleted ? [chat] : [] });
      computer.rest["standalone_chat.get"] = () => ({ chat, has_more: false, messages: [
        { id: "one", chat_id: chat.id, role: "user", status: "complete", content: "What do I need?", created_at: 1 },
        { id: "two", chat_id: chat.id, role: "assistant", status: "complete", content: "Map and compass", created_at: 2 },
      ] });
      const saved = { chat_id: chat.id, turn_id: "two", status: "active", created_at: 2 };
      computer.rest["standalone_chat.ui_blocks"] = () => [
        { ...saved, id: "metrics", kind: "metric_table", payload: {
          kind: "metric_table", title: "Standalone latency matrix",
          columns: ["Endpoint Path", "Environment", "P50 Latency", "P99 Latency", "Error Rate"],
          rows: [["/api/v1/checkout/confirm", "production-primary", "14.2ms", "52.9ms", "0.01%"]],
          footnote: "Local measurement",
        } },
        { ...saved, id: "steps", kind: "checklist_card", payload: {
          kind: "checklist_card", title: "Standalone steps", interactive: true,
          items: [
            { label: "Run local verification", checked: false, note: "Before push" },
            { label: "Check bundle size", checked: true, note: null },
          ],
        } },
      ];
      computer.rest["standalone_chat.attachments"] = () => ({ attachments: [
        { id: "file", chat_id: chat.id, message_id: "two", kind: "link", title: "Map", url: "https://example.org/map" },
      ] });
      computer.rest["standalone_chat.delete"] = (p) => {
        deleted = p.chat_id === chat.id;
        return { deleted };
      };
      await page.goto(site.baseUrl + "/chats");
      const menu = page.getByRole("button", { name: "Menu of Acme" });
      await menu.click();
      await page.getByRole("menuitem", { name: "Old chats" }).click();
      const search = page.getByRole("searchbox", { name: "Search old chats" });
      await search.fill("weather");
      await expect(page.getByText("No matching chats.")).toBeVisible();
      await search.fill("compass");
      await page.getByRole("link", { name: /Packing list/ }).click();
      await expect(page).toHaveURL(/\/chat\/trip$/);
      await expect(page.getByTestId("chat-messages")).toContainText("Map and compass");
      await expect(page.getByTestId("chat-messages").getByRole("link", { name: /Map/ })).toHaveAttribute("href", "https://example.org/map");
      await expect(page.getByText("Standalone latency matrix")).toBeVisible();
      const checklist = page.locator('[data-kind="checklist_card"]');
      await expect(checklist).toContainText("Run local verification");
      await expect(checklist.getByRole("checkbox")).toHaveCount(0);
      expect(computer.asked).not.toContain("standalone_chat.resolve_ui_block");
      await expect(page.getByTestId("chat-composer")).toHaveCount(0);
      expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(width);
      await page.getByRole("button", { name: "Continue with a bot" }).click();
      await page.getByLabel("Bot in Acme").selectOption("ada");
      await expect(page.getByText(/Ada will see a summary/)).toBeVisible();
      await page.getByRole("button", { name: "Start thread" }).click();
      await expect(page).toHaveURL(/\/chats\/ada\/thread-/);
      const created = computer.fake.calls.filter((call) => call.method === "bot_chats.create_thread");
      expect(created).toHaveLength(1);
      expect(created[0]!.params.from).toEqual({ at: "old_chat", chat_id: chat.id });
      expect(computer.asked).not.toContain("bot_chats.send");
      await page.goto(site.baseUrl + "/chat/trip");
      const remove = page.getByRole("button", { name: "Delete chat" });
      await remove.click();
      await page.getByRole("button", { name: "Go back" }).click();
      expect(deleted).toBe(false);
      await remove.click();
      await page.getByRole("dialog").getByRole("button", { name: "Delete chat" }).click();
      await expect(page).toHaveURL(/\/chats$/);
      await menu.click();
      await expect(page.getByRole("menuitem", { name: "Old chats" })).toHaveCount(0);
      expect(deleted).toBe(true);
      await csp.assertNoCspViolations("Old chats");
    } finally {
      site.close();
    }
  });
}
