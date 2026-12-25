import { expect, test, type Page } from "@playwright/test";
import { box, pane } from "./chatChecks";
import { createAgent, rpc, watchPage, onlyCompany } from "./helpers";
import { FAKE_AGENT_BIN, startZeroheadServer } from "./server";

/**
 * Chats against a real zerohead server with the fake agent. How the page looks and scrolls is in
 * `chats-page.spec.ts`, which answers the socket itself. Here both sides have to mean the same.
 */

const HELLO = "Hello from the fake agent.";

const send = async (page: Page, text: string) => {
  await box(page).fill(text);
  await box(page).press("Enter");
};
const mine = (page: Page, text: string) => page.locator(".chat-mine", { hasText: text });
const said = (page: Page, text: string | RegExp) => pane(page).getByText(text).filter({ visible: true });
const menu = async (page: Page, of: string, item: string | RegExp) => {
  await page.getByRole("button", { name: of }).click();
  await page.getByRole("menuitem", { name: item }).click();
};

test("a chat, a thread, a stop, a retry and a fresh start with a real server", async ({ browser }) => {
  test.setTimeout(240_000);
  const server = await startZeroheadServer();
  const context = await browser.newContext({ viewport: { width: 1280, height: 800 }, reducedMotion: "reduce" });
  try {
    const page = await context.newPage();
    page.setDefaultTimeout(20_000);
    const watch = watchPage(page);
    watch.setAllowedHost(new URL(server.baseUrl).host);
    await page.goto(`${server.baseUrl}/pair#code=${server.pairingCode}`);
    await onlyCompany(page);
    await page.getByLabel("Company name").fill("Fieldnotes");
    await page.getByRole("button", { name: "Create company" }).click();
    await expect(page.getByRole("heading", { name: "All quiet." })).toBeVisible();
    const company_id = (await rpc<{ companies: { id: string }[] }>(page, "companies.list")).companies[0]!.id;
    const make = async (name: string, scenario: string) => {
      const agent_id = await createAgent(page, { name, title: "Engineer", command: FAKE_AGENT_BIN });
      await rpc(page, "agents.update", {
        company_id, agent_id, adapter_config: { command: FAKE_AGENT_BIN, env: { ZEROHEAD_FAKE_SCENARIO: scenario } },
      });
      return agent_id;
    };
    const ada = await make("Ada", "text_only");
    const bo = await make("Bo", "hang");
    const cy = await make("Cy", "fail");
    const runs = async (agent_id: string) =>
      (await rpc<{ runs: { status: string; effective_effort?: string }[] }>(page, "runs.list", { company_id, agent_id })).runs;

    // ---- The list, and a main chat that is made when it is first opened ----
    await page.goto(`${server.baseUrl}/chats`);
    const rail = page.getByRole("navigation", { name: "Chats" });
    await rail.getByRole("link", { name: /^Ada/ }).click();
    await expect(page.getByRole("heading", { name: "Ada", level: 1 })).toBeVisible();
    await expect(box(page)).toBeEnabled();
    expect(await runs(ada), "opening a chat runs nothing").toEqual([]);

    // ---- One message, one answer, also after a reload ----
    await send(page, "Hello Ada");
    await expect(mine(page, "Hello Ada")).toHaveCount(1);
    await expect(said(page, HELLO)).toHaveCount(1);
    await page.reload();
    await expect(said(page, HELLO)).toHaveCount(1);
    await expect(mine(page, "Hello Ada")).toHaveCount(1);
    expect(await runs(ada)).toHaveLength(1);
    await expect(rail.getByRole("link", { name: /^Ada/ })).toContainText(HELLO);

    // ---- A thinking level for this chat only ----
    await page.getByRole("button", { name: /^Model:/ }).click();
    const model = page.getByRole("dialog", { name: "How Ada answers in this chat" });
    await model.getByLabel("Thinking").selectOption("high");
    await model.getByRole("button", { name: "Save" }).click();
    await expect(page.getByRole("button", { name: /^Model: .*High/ })).toBeVisible();
    const agent = (await rpc<{ agent: { adapter_config: Record<string, unknown> } }>(page, "agents.get", { company_id, agent_id: ada })).agent;
    expect(agent.adapter_config.effort).toBeUndefined();
    await send(page, "And again");
    await expect(said(page, HELLO)).toHaveCount(2);
    expect((await runs(ada))[0]!.effective_effort).toBe("high");

    // ---- A thread that starts from nothing said to it, and what comes over from it ----
    await page.locator(".chat-top").getByRole("button", { name: "New thread" }).click();
    await expect(page).toHaveURL(new RegExp(`/chats/${ada}/`));
    await expect(box(page)).toBeFocused();
    const before = (await runs(ada)).length;
    await page.waitForTimeout(1_000);
    expect(await runs(ada), "an empty thread runs nothing").toHaveLength(before);
    await send(page, "Plan the launch");
    await expect(page.getByRole("heading", { name: "Plan the launch", level: 1 })).toBeVisible();
    await expect(said(page, HELLO)).toHaveCount(1, { timeout: 60_000 });
    await expect(said(page, "And again")).toHaveCount(0);
    await menu(page, "More for this thread", /^Bring over/);
    const over = page.getByRole("dialog");
    await over.getByRole("textbox").fill("The launch is on Friday.");
    const ran = (await runs(ada)).length;
    await over.getByRole("button", { name: /^Bring/ }).click();
    await page.getByRole("link", { name: "Open the main chat" }).click();
    await expect(said(page, "The launch is on Friday.")).toBeVisible();
    await page.waitForTimeout(1_000);
    expect(await runs(ada), "bringing over runs nothing").toHaveLength(ran);

    // ---- Archive, restore and delete the thread ----
    await rail.getByRole("link", { name: /Plan the launch/ }).click();
    await menu(page, "More for this thread", /^Archive thread/);
    await expect(rail.getByRole("link", { name: /Plan the launch/ })).toHaveCount(0);
    await menu(page, "More for Ada", /^Archived threads/);
    await page.locator(".chats-over").getByRole("link", { name: /Plan the launch/ }).click();
    await page.getByRole("button", { name: "Restore" }).first().click();
    await expect(rail.getByRole("link", { name: /Plan the launch/ })).toBeVisible();
    await menu(page, "More for this thread", /^Archive thread/);
    await menu(page, "More for Ada", /^Archived threads/);
    await page.locator(".chats-over").getByRole("link", { name: /Plan the launch/ }).click();
    await menu(page, "More for this thread", /^Delete thread/);
    await page.getByRole("dialog").getByRole("button", { name: "Delete thread" }).click();
    await expect(page.getByText("The thread is deleted.")).toBeVisible();

    // ---- Start fresh keeps the messages ----
    await menu(page, "More for Ada", /^Start fresh/);
    await page.getByRole("dialog").getByRole("button", { name: "Start fresh" }).click();
    await expect(page.locator(".chat-rule", { hasText: "Fresh start." })).toBeVisible();
    await expect(mine(page, "Hello Ada")).toHaveCount(1);

    // ---- A reply that is stopped, and asked for again ----
    await rail.getByRole("link", { name: /^Bo/ }).click();
    await expect(page.getByRole("heading", { name: "Bo", level: 1 })).toBeVisible();
    await expect(box(page)).toBeEnabled();
    await send(page, "Count to a million");
    const status = page.locator(".chat-status");
    await status.getByRole("button", { name: "Stop" }).click();
    await page.getByRole("dialog").getByRole("button", { name: "Stop the reply" }).click();
    await expect.poll(async () => (await runs(bo)).map((run) => run.status)).toEqual(["cancelled"]);
    await pane(page).getByRole("button", { name: /^(Retry|Try again)$/ }).click();
    await expect.poll(async () => (await runs(bo)).map((run) => run.status)).toEqual(["running", "cancelled"]);
    await status.getByRole("button", { name: "Stop" }).click();
    await page.getByRole("dialog").getByRole("button", { name: "Stop everything" }).click();
    await expect.poll(async () => (await runs(bo)).map((run) => run.status)).toEqual(["cancelled", "cancelled"]);

    // ---- One that fails says so, once ----
    await rail.getByRole("link", { name: /^Cy/ }).click();
    await expect(page.getByRole("heading", { name: "Cy", level: 1 })).toBeVisible();
    await expect(box(page)).toBeEnabled();
    await send(page, "Try this");
    await expect(pane(page).getByRole("button", { name: /^(Retry|Try again)$/ })).toHaveCount(1);
    expect((await runs(cy)).map((run) => run.status)).toEqual(["failed"]);

    // ---- Found again by its words ----
    await page.getByRole("searchbox").fill("Friday");
    await page.getByRole("region", { name: "Messages found" }).getByRole("link").first().click();
    await expect(said(page, "The launch is on Friday.")).toBeInViewport();
    watch.assertClean();
  } finally {
    await context.close();
    await server.stop();
    server.cleanup();
  }
});
