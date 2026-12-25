import { expect, test, type Page } from "@playwright/test";
import { box, pane } from "./chatChecks";
import { onlyCompany, rpc, watchPage } from "./helpers";
import { FAKE_AGENT_BIN, startZeroheadServer } from "./server";
import { startStandin } from "./standin";

/**
 * Bots that ask each other with a real zerohead server and the fake agent (`plan/51` §5): the owner
 * is asked whether Ada may ask Bo, Bo's step outside stops for him with its exact words, is made
 * once, and what Bo says comes back to Ada once. The outside service is a program on this computer.
 */

const HELLO = "Hello from the fake agent.";
const WORDS = "200 posters in A2, please.\n\nWhen could they be ready?";
const BRIEF = "Ask the printer when 200 posters could be ready.\n\nDon’t order anything.";

const env = (more: Record<string, string>) => ({ command: FAKE_AGENT_BIN, env: more });
const TALKS = env({ ZEROHEAD_FAKE_SCENARIO: "text_only" });
const calls = (tool: string, args: object) =>
  env({ ZEROHEAD_FAKE_SCENARIO: "use_connector", ZEROHEAD_FAKE_CONNECTOR_TOOL: tool, ZEROHEAD_FAKE_CONNECTOR_ARGS: JSON.stringify(args) });
const send = async (page: Page, text: string) => {
  await box(page).fill(text);
  await box(page).press("Enter");
};

test("one bot asks another, an outside step waits for the owner, and the result comes back once", async ({ browser }) => {
  test.setTimeout(300_000);
  const outside = await startStandin();
  const server = await startZeroheadServer();
  const context = await browser.newContext({ viewport: { width: 1280, height: 800 }, reducedMotion: "reduce" });
  try {
    const page = await context.newPage();
    page.setDefaultTimeout(30_000);
    const watch = watchPage(page);
    watch.setAllowedHost(new URL(server.baseUrl).host);
    await page.goto(`${server.baseUrl}/pair#code=${server.pairingCode}`);
    await onlyCompany(page);
    await page.getByLabel("Company name").fill("Fieldnotes");
    await page.getByRole("button", { name: "Create company" }).click();
    await expect(page.getByRole("heading", { name: "All quiet." })).toBeVisible();
    const company_id = (await rpc<{ companies: { id: string }[] }>(page, "companies.list")).companies[0]!.id;
    const make = async (name: string) =>
      (await rpc<{ agent: { id: string } }>(page, "agents.create", {
        company_id, name, title: "Helper", adapter: "claude_code", adapter_config: TALKS, trust: "trusted",
      })).agent.id;
    const set = (agent_id: string, adapter_config: object) => rpc(page, "agents.update", { company_id, agent_id, adapter_config });
    const runs = async (agent_id: string) =>
      (await rpc<{ runs: { status: string }[] }>(page, "runs.list", { company_id, agent_id })).runs.map((run) => run.status);
    const ada = await make("Ada");
    const bo = await make("Bo");

    // Bo has a service outside, where ordinary work may call it without a question.
    const { connector } = await rpc<{ connector: { id: string } }>(page, "connectors.create", {
      company_id, slug: "stand", name: "Printer", url: outside.url, auth: { type: "none" },
    });
    await rpc(page, "connectors.test", { company_id, connector_id: connector.id });
    await rpc(page, "connectors.update", { company_id, connector_id: connector.id, approval: { type: "never" } });
    await rpc(page, "connectors.grant", { company_id, connector_id: connector.id, agent_id: bo, scope: { type: "connector" } });
    await set(bo, calls("x_stand_echo", { text: WORDS }));
    await set(ada, calls("ask_bot", { bot: bo, brief: BRIEF, done_when: "There is a date.", reply: "result" }));

    // ---- The question: Bo is in no team of Ada ----
    await page.goto(`${server.baseUrl}/chats/${ada}`);
    await expect(box(page)).toBeEnabled();
    await send(page, "When could the posters be ready?");
    const question = pane(page).getByRole("region", { name: "Ada wants to ask Bo" });
    await expect(question).toBeVisible({ timeout: 60_000 });
    await expect(question.locator(".chat-as-typed").first()).toHaveText(BRIEF, { useInnerText: true });
    await expect.poll(() => runs(ada)).toEqual(["succeeded"]);
    // From here Ada only talks, or she would ask again with every reply.
    await set(ada, TALKS);
    expect(await runs(bo), "nothing runs before his yes").toEqual([]);
    await question.getByRole("button", { name: "Always allow" }).click();
    await expect(question).toHaveCount(0);
    await expect(pane(page).getByText(/^Ada asked Bo/)).toHaveCount(1);

    // ---- The step outside, word for word ----
    const step = pane(page).locator(".chat-card").filter({ hasText: "Bo, for Ada" });
    await expect(step).toHaveCount(1, { timeout: 60_000 });
    await expect(step.locator(".chat-as-typed").first()).toHaveText(WORDS, { useInnerText: true });
    expect(outside.calls.filter((call) => call.startsWith("echo")), "nothing went out").toEqual([]);
    await step.getByRole("button", { name: "Approve" }).click();
    const sheet = page.getByRole("dialog");
    await expect(sheet.locator(".tk-quote").first()).toHaveText(WORDS, { useInnerText: true });
    await sheet.getByRole("button", { name: "Confirm approval" }).click();
    await expect(sheet).toHaveCount(0);
    await expect.poll(() => outside.calls.filter((call) => call.startsWith("echo")).length, { timeout: 60_000 }).toBe(1);

    // ---- What came back, once, and Ada's one answer about it ----
    const back = pane(page).getByRole("link", { name: "Open the result of Bo" });
    await expect(back).toHaveCount(1, { timeout: 60_000 });
    await expect.poll(() => runs(ada), { timeout: 60_000 }).toEqual(["succeeded", "succeeded"]);
    await expect(pane(page).getByText(HELLO).filter({ visible: true }).last()).toBeVisible();
    await page.waitForTimeout(2_000);
    expect(await runs(ada), "a result starts one reply").toHaveLength(2);
    await expect(back).toHaveCount(1);
    expect(outside.calls.filter((call) => call.startsWith("echo"))).toHaveLength(1);

    // ---- Everything about it, also from its address ----
    await back.click();
    const work = page.getByRole("complementary", { name: "What Ada asked Bo" });
    await expect(work.locator(".chat-as-typed").first()).toHaveText(BRIEF, { useInnerText: true });
    await expect(work.getByText("There is a date.")).toBeVisible();
    await expect(work.getByRole("heading", { name: "Result" })).toBeVisible();
    await page.reload();
    await expect(work).toBeVisible();
    await work.getByRole("button", { name: "Back to Ada’s chat" }).click();
    await expect(work).toHaveCount(0);

    // ---- The pair is in the setting, and Remove takes it away ----
    await page.goto(`${server.baseUrl}/settings/company#handoffs`);
    const setting = page.getByTestId("handoffs-card");
    await setting.getByRole("button", { name: "Remove: Ada may ask Bo" }).click();
    await page.getByRole("dialog").getByRole("button", { name: "Remove" }).click();
    await expect(setting.getByText(/^Nobody yet\./)).toBeVisible();
    await setting.getByRole("radio", { name: "Off" }).check();
    await expect.poll(async () => (await rpc<{ mode: string }>(page, "handoffs.settings", { company_id })).mode).toBe("off");
    watch.assertClean();
  } finally {
    await context.close();
    await server.stop();
    server.cleanup();
    await outside.stop();
  }
});
