import { expect, test, type Page } from "@playwright/test";
import { box, pane } from "./chatChecks";
import { createAgent, rpc, schedulerPass, watchPage, onlyCompany } from "./helpers";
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
      (await rpc<{ runs: { status: string; purpose?: string; effective_effort?: string }[] }>(page, "runs.list", { company_id, agent_id })).runs;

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
    const effort = page.locator(".chat-top").getByRole("button", { name: /^Reasoning effort: / });
    await effort.click();
    await page.getByRole("dialog").getByRole("button", { name: "High", exact: true }).click();
    await expect(effort).toHaveAccessibleName("Reasoning effort: High");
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
    await send(page, "Plan the launch");
    await expect(page.getByRole("heading", { name: "Plan the launch", level: 1 })).toBeVisible();
    await expect(said(page, HELLO)).toHaveCount(1, { timeout: 60_000 });
    // Written to, it got its summary and answered. The empty thread ran nothing before that.
    expect((await runs(ada)).slice(0, -before).map((run) => run.purpose)).toEqual(["chat", "summary"]);
    await expect(said(page, "And again")).toHaveCount(0);
    await menu(page, "More for this thread", /^Bring over/);
    const over = page.getByRole("dialog");
    await over.getByRole("textbox").fill("The launch is on Friday.");
    const ran = (await runs(ada)).length;
    await over.getByRole("button", { name: /^Bring/ }).click();
    await page.getByRole("link", { name: "Open the main chat" }).click();
    await expect(said(page, "The launch is on Friday.")).toBeVisible();
    await schedulerPass(page);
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

const PNG = Buffer.from(
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==",
  "base64",
);

test("the first start, files, questions, two windows and a restart with a real server", async ({ browser }) => {
  test.setTimeout(300_000);
  const server = await startZeroheadServer({ fakeScenario: "text_only" });
  const context = await browser.newContext({ viewport: { width: 1280, height: 800 }, reducedMotion: "reduce" });
  try {
    const page = await context.newPage();
    page.setDefaultTimeout(20_000);
    const watch = watchPage(page);
    watch.setAllowedHost(new URL(server.baseUrl).host);
    const rail = page.getByRole("navigation", { name: "Chats" });
    const openBot = async (name: string) => {
      await rail.getByRole("link", { name: new RegExp(`^${name}`) }).first().click();
      await expect(page.getByRole("heading", { name, level: 1 })).toBeVisible();
      await expect(box(page)).toBeEnabled();
    };

    // ---- One press makes a company and a bot, and nothing runs until he writes ----
    await page.goto(`${server.baseUrl}/pair#code=${server.pairingCode}`);
    await page.getByLabel("Bot’s name").fill("Ada");
    await page.getByLabel("What should it help with?").fill("Plan the week");
    await expect(page.getByLabel("Company name")).toHaveValue("Personal");
    await page.getByRole("button", { name: "Start chatting" }).click();
    await expect(page.getByRole("heading", { name: "Ada", level: 1 })).toBeVisible();
    await expect(box(page)).toBeFocused();
    const { companies } = await rpc<{ companies: { id: string; name: string }[] }>(page, "companies.list");
    expect(companies.map((company) => company.name)).toEqual(["Personal"]);
    const company_id = companies[0]!.id;
    const { agents } = await rpc<{ agents: { id: string; name: string; instructions: string }[] }>(page, "agents.list", { company_id });
    expect(agents.map((agent) => agent.name)).toEqual(["Ada"]);
    const ada = agents[0]!.id;
    const runs = async (agent_id: string) =>
      (await rpc<{ runs: { status: string }[] }>(page, "runs.list", { company_id, agent_id })).runs.map((run) => run.status);
    expect(await runs(ada), "a first start runs nothing").toEqual([]);

    // ---- A file goes with the message, and is still there after a reload ----
    await page.getByLabel("Files to add").setInputFiles({ name: "desk.png", mimeType: "image/png", buffer: PNG });
    await send(page, "What is on this picture?");
    await expect(said(page, HELLO)).toHaveCount(1);
    const picture = mine(page, "What is on this picture?").locator("img");
    await expect(picture).toHaveCount(1);
    await expect.poll(() => picture.evaluate((img: HTMLImageElement) => img.naturalWidth)).toBe(1);
    await page.reload();
    await expect(picture).toHaveCount(1);
    expect(await runs(ada), "only what he wrote ran").toEqual(["succeeded"]);

    // ---- A thread from one message, whose summary cannot be written, is written by the owner ----
    const threadFrom = async () => {
      const reply = page.locator("[data-seq]", { hasText: HELLO });
      await reply.getByRole("button", { name: "More for this message" }).click();
      await page.getByRole("menuitem", { name: /^Start a thread here/ }).click();
      await expect(pane(page).getByText(/starts with a short summary of the main chat/)).toBeVisible();
      await send(page, "Only the picture");
      await expect(said(page, HELLO)).toHaveCount(1, { timeout: 60_000 });
    };
    // The stand-in for Claude Code writes lines nobody knows, and a summary allows none.
    await threadFrom();
    await expect(pane(page).getByText(/^The summary of Ada’s chat could not be written/)).toBeVisible();
    await page.getByRole("button", { name: "Write it myself" }).click();
    await page.getByRole("dialog").getByLabel("Points").fill("The picture is of a desk.");
    await page.getByRole("dialog").getByRole("button", { name: "Save" }).click();
    const starts = pane(page).getByRole("button", { name: /^Starts from .* · 1 point/ });
    await starts.click();
    await expect(page.locator(".chat-points")).toHaveText("The picture is of a desk.");
    expect(await runs(ada), "its own words run nothing").toEqual(["succeeded", "failed", "succeeded"]);

    // ---- Who is in Chats: the team, one on its own, and no program ----
    const make = async (name: string, more: Record<string, unknown> = {}, env: Record<string, string> = {}) =>
      (await rpc<{ agent: { id: string } }>(page, "agents.create", {
        company_id, name, title: "Helper", adapter: "claude_code", adapter_config: { command: FAKE_AGENT_BIN, env }, trust: "trusted", ...more,
      })).agent.id;
    const cy = await make("Cy", { reports_to: ada }, {
      ZEROHEAD_FAKE_SCENARIO: "use_connector",
      ZEROHEAD_FAKE_CONNECTOR_TOOL: "flag_for_owner",
      ZEROHEAD_FAKE_CONNECTOR_ARGS: JSON.stringify({ kind: "decision", title: "Which day suits you?", options: ["Monday", "Friday"] }),
    });
    const sol = await make("Sol", { independent: true }, { ZEROHEAD_FAKE_SCENARIO: "ask_approval", ZEROHEAD_FAKE_APPROVAL_TITLE: "Send the invitation" });
    const pat = await make("Pat", { adapter: "process", adapter_config: { command: FAKE_AGENT_BIN } });
    const old = await make("Old");
    await expect(rail.getByRole("link", { name: /^Cy/ })).toBeVisible();
    await expect(rail.getByRole("link", { name: /^Sol/ })).toBeVisible();
    await openBot("Old");
    await send(page, "Hello Old");
    await expect(said(page, HELLO)).toHaveCount(1);
    await rpc(page, "agents.archive", { company_id, agent_id: old });
    // Its chat can be read and not written in.
    await expect(box(page)).toBeDisabled();
    await expect(said(page, HELLO)).toHaveCount(1);
    await page.goto(`${server.baseUrl}/chats`);
    await expect(rail.getByRole("link", { name: /^Cy/ })).toBeVisible();
    // With something said in it, an archived one stays at the end of the list. A program is never in it.
    await expect(rail.getByRole("link", { name: /^Old, Archived/ })).toBeVisible();
    await expect(rail.getByRole("link", { name: /^Pat/ })).toHaveCount(0);
    await page.goto(`${server.baseUrl}/agents/${pat}`);
    await expect(page.getByRole("heading", { name: "Pat", level: 1 })).toBeVisible();
    await expect(page.getByRole("link", { name: "Talk to Pat" })).toHaveCount(0);

    // ---- A thread with a summary ----
    await rpc(page, "agents.create", { company_id, name: "Dot", title: "Helper", adapter: "codex", adapter_config: { command: FAKE_AGENT_BIN }, trust: "trusted" });
    await page.goto(`${server.baseUrl}/chats`);
    await openBot("Dot");
    await send(page, "What is on this picture?");
    await expect(said(page, HELLO)).toHaveCount(1);
    await threadFrom();
    await starts.click();
    // The stand-in says the same to everything, so that is its summary.
    await expect(page.locator(".chat-points")).toHaveText(HELLO);

    // ---- A question and its answer ----
    await page.goto(`${server.baseUrl}/chats`);
    await openBot("Cy");
    await send(page, "Plan a call");
    const asks = pane(page).getByRole("region", { name: /Which day suits you/ });
    await expect(asks.getByRole("button", { name: "Friday" })).toBeVisible();
    await expect.poll(() => runs(cy)).toEqual(["succeeded"]);
    // It says it needs him in the list, in the Inbox and here.
    await expect(rail.getByRole("link", { name: /^Needs you/ })).toBeVisible();
    // It would ask again on every run.
    await rpc(page, "agents.update", { company_id, agent_id: cy, adapter_config: { command: FAKE_AGENT_BIN, env: { ZEROHEAD_FAKE_SCENARIO: "text_only" } } });
    await asks.getByRole("button", { name: "Friday" }).click();
    await expect(asks).toHaveCount(0);
    await expect(pane(page).getByText("Friday").last()).toBeVisible();
    await expect.poll(() => runs(cy)).toEqual(["succeeded", "succeeded"]);
    await expect(said(page, HELLO)).toHaveCount(1);

    // ---- An approval, decided in the chat, with its confirmation ----
    await openBot("Sol");
    await send(page, "Invite them");
    const request = pane(page).getByRole("region", { name: /Send the invitation/ });
    await expect(request).toBeVisible();
    await expect.poll(() => runs(sol)).toEqual(["succeeded"]);
    await rpc(page, "agents.update", { company_id, agent_id: sol, adapter_config: { command: FAKE_AGENT_BIN, env: { ZEROHEAD_FAKE_SCENARIO: "text_only" } } });
    await request.getByRole("button", { name: /^Approve/ }).click();
    await page.getByRole("dialog").getByRole("button", { name: "Confirm approval" }).click();
    await expect(request.getByRole("button", { name: /^Approve/ })).toHaveCount(0);
    await expect.poll(() => runs(sol)).toEqual(["succeeded", "succeeded"]);

    // ---- Two windows show the same ----
    const second = await context.newPage();
    second.setDefaultTimeout(20_000);
    await second.goto(page.url());
    await expect(mine(second, "Invite them")).toHaveCount(1);
    await send(page, "Written in the first");
    await expect(mine(second, "Written in the first")).toHaveCount(1);
    await expect.poll(() => runs(sol)).toHaveLength(3);
    await send(second, "Written in the second");
    await expect(mine(page, "Written in the second")).toHaveCount(1);
    await expect.poll(() => runs(sol)).toEqual(Array(4).fill("succeeded"));
    const lines = (at: Page) => pane(at).locator("[data-seq]").evaluateAll((els) => els.map((el) => (el as HTMLElement).dataset.seq));
    await expect.poll(async () => (await lines(second)).join()).toBe("1,2,3,4,5,6,7,8");
    // Each window hears of it by itself, so one can be a moment behind the other.
    await expect.poll(async () => (await lines(page)).join()).toBe("1,2,3,4,5,6,7,8");
    await second.close();

    // ---- The server starts again in the middle of a reply: it says so, and answers once asked again ----
    await rpc(page, "agents.update", { company_id, agent_id: sol, adapter_config: { command: FAKE_AGENT_BIN, env: { ZEROHEAD_FAKE_SCENARIO: "hang" } } });
    await send(page, "Take your time");
    await expect(page.locator(".chat-status").getByRole("button", { name: "Stop" })).toBeVisible();
    await expect.poll(async () => (await runs(sol))[0]).toBe("running");
    // From here the page loses its connection, which the browser writes in its console.
    watch.assertClean();
    await server.restart();
    const again = pane(page).getByRole("button", { name: /^(Retry|Try again)$/ });
    await expect(again).toHaveCount(1, { timeout: 60_000 });
    await expect(mine(page, "Take your time")).toHaveCount(1);
    await expect(page.locator(".chat-status").getByRole("button", { name: "Stop" })).toHaveCount(0);
    await expect(pane(page).getByText("This reply was stopped.")).toBeVisible();
    await schedulerPass(page);
    expect(await runs(sol), "nothing answers by itself").toEqual(["cancelled", ...Array(4).fill("succeeded")]);
    await rpc(page, "agents.update", { company_id, agent_id: sol, adapter_config: { command: FAKE_AGENT_BIN, env: { ZEROHEAD_FAKE_SCENARIO: "text_only" } } });
    await again.click();
    await expect.poll(async () => (await runs(sol)).slice(0, 2)).toEqual(["succeeded", "cancelled"]);
    await expect(mine(page, "Take your time")).toHaveCount(1);

    // ---- To Workspace and back, with the count of what he has not read ----
    await page.getByRole("group", { name: "View" }).getByRole("button", { name: /^Workspace/ }).click();
    await expect(page.getByRole("heading", { name: "Pat", level: 1 })).toBeVisible();
    await page.getByRole("group", { name: "View" }).getByRole("button", { name: /^Chats/ }).click();
    await expect(page.getByRole("heading", { name: "Sol", level: 1 })).toBeVisible();
    await expect(mine(page, "Take your time")).toBeVisible();
  } finally {
    await context.close();
    await server.stop();
    server.cleanup();
  }
});
