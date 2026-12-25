import { expect, test, type Page } from "@playwright/test";
import {
  APPEARANCES,
  assertScreenLayout,
  createAgent,
  ensureScreenshotDirs,
  rpc,
  saveScreenshot,
  setAppearance,
  watchPage,
  onlyCompany,
} from "./helpers";
import { FAKE_AGENT_BIN, startZeroheadServer } from "./server";

// One agent with several runs at once (`plan/51` §4). The agents and tasks are the server's; every
// agent there is paused, so nothing runs. The page's socket answers for the runs, and says that the
// agents are active. Pictures of both designs in light and dark, on a computer and on a phone.

const DESKTOP = { name: "desktop", width: 1280, height: 800, isPhone: false };
const PHONE = { name: "phone", width: 390, height: 844, isPhone: true };
const MIN = 60_000;

interface MockRun {
  id: string;
  agent_id: string;
  task_id: string | null;
  status: string;
  started_at: number;
  [key: string]: unknown;
}

const run = (id: string, agent_id: string, task_id: string | null, ago: number, extra: Record<string, unknown> = {}) => {
  const at = Date.now() - ago;
  return {
    id, agent_id, task_id, status: "running", started_at: at, finished_at: null, exit_code: null,
    error: null, session_id: null, result_text: null, input_tokens: null, output_tokens: null,
    cost_e7: null, created_at: at, updated_at: at, ...extra,
  } satisfies MockRun;
};

/** Answers for runs in the page's socket; everything else goes to the server. */
async function mockRuns(page: Page) {
  const mock = { runs: [] as MockRun[], steps: {} as Record<string, string>, stopped: [] as string[] };
  await page.routeWebSocket(/\/ws$/, (socket) => {
    const server = socket.connectToServer();
    server.onMessage((message) => {
      const text = String(message);
      const agents = text.includes('"agents":[') || text.includes('"agent":{');
      socket.send(agents ? text.replaceAll('"status":"paused"', '"status":"active"') : text);
    });
    socket.onMessage((message) => {
      const { id, method, params } = JSON.parse(String(message)) as {
        id: string;
        method: string;
        params: { agent_id?: string; run_id?: string; unseen_failed?: boolean; limit?: number };
      };
      const answer = (result: unknown) => socket.send(JSON.stringify({ id, ok: true, result }));
      if (method === "runs.list") {
        const runs = params.unseen_failed ? [] : mock.runs.filter((r) => !params.agent_id || r.agent_id === params.agent_id);
        answer({ runs: runs.slice(0, params.limit ?? 50) });
      } else if (method === "runs.log") {
        const text = mock.steps[params.run_id!];
        answer({ entries: text ? [{ seq: 1, at: Date.now(), event: { type: "text", text } }] : [] });
      } else if (method === "runs.cancel") {
        mock.stopped.push(params.run_id!);
        mock.runs = mock.runs.map((r) =>
          r.id === params.run_id ? { ...r, status: "cancelled", finished_at: Date.now() } : r,
        );
        answer({});
      } else server.send(message);
    });
  });
  return mock;
}

test("an agent that works and answers at once, on every screen and look", async ({ browser }) => {
  test.setTimeout(300_000);
  ensureScreenshotDirs();
  const server = await startZeroheadServer();
  const context = await browser.newContext({ viewport: DESKTOP, colorScheme: "light", reducedMotion: "reduce" });
  try {
    const page = await context.newPage();
    page.setDefaultTimeout(15_000);
    const watch = watchPage(page);
    watch.setAllowedHost(new URL(server.baseUrl).host);
    const mock = await mockRuns(page);
    await page.goto(`${server.baseUrl}/pair#code=${server.pairingCode}`);
    await onlyCompany(page);
    await page.getByLabel("Company name").fill("Fieldnotes");
    await page.getByRole("button", { name: "Create company" }).click();
    await expect(page.getByRole("heading", { name: "All quiet." })).toBeVisible();

    const company_id = (await rpc<{ companies: { id: string }[] }>(page, "companies.list")).companies[0]!.id;
    const agents: Record<string, string> = {};
    for (const [name, title] of [["Ada", "Engineer"], ["Bo", "Designer"], ["Cy", "Researcher"], ["Dee", "Support"]] as const) {
      agents[name] = await createAgent(page, { name, title, command: FAKE_AGENT_BIN });
      await rpc(page, "agents.update", { company_id, agent_id: agents[name], status: "paused" });
    }
    const task = async (title: string, agent: string) =>
      (await rpc<{ task: { id: string } }>(page, "tasks.create", { company_id, title, assignee_agent_id: agents[agent] })).task.id;
    const login = await task("Fix the login redirect", "Ada");
    const prices = await task("Check the prices on the pricing page", "Ada");
    const launch = await task("Draw the launch page and every picture it needs", "Bo");
    mock.runs = [
      run("run-9", agents.Ada!, "chat-ada", MIN, { purpose: "chat" }),
      run("run-8", agents.Cy!, "chat-cy", 2 * MIN, { purpose: "chat" }),
      run("run-7", agents.Ada!, prices, 6 * MIN),
      run("run-6", agents.Bo!, launch, 9 * MIN),
      run("run-5", agents.Bo!, "chat-bo", 3 * MIN, { purpose: "chat" }),
      run("run-4", agents.Ada!, login, 22 * MIN),
      run("run-3", agents.Ada!, "chat-ada", 40 * MIN, {
        purpose: "chat", status: "succeeded", finished_at: Date.now() - 39 * MIN, cost_e7: 380_000,
        result_text: "The prices are on the board.",
      }),
      run("run-2", agents.Ada!, login, 90 * MIN, {
        status: "succeeded", finished_at: Date.now() - 80 * MIN, cost_e7: 2_100_000, result_text: "Found the cause.",
      }),
    ];
    mock.steps = {
      "run-9": "Writing the answer about the launch date.",
      "run-7": "Reading the pricing page.",
      "run-4": "Changing src/auth/session.rs.",
      "run-6": "Drawing the first picture.",
    };

    const sidebar = page.getByRole("complementary", { name: "Sidebar" });
    const main = page.getByRole("main");
    const ada = "Check the prices on the pricing page and 1 more · also answering";
    for (const viewport of [DESKTOP, PHONE]) {
      await page.setViewportSize(viewport);
      for (const look of APPEARANCES) {
        const name = (screen: string) => `several-runs-${viewport.name}-${look.design}-${look.theme}-${screen}`;
        const shoot = async (screen: string) => {
          await page.evaluate(() => document.fonts.ready);
          await assertScreenLayout(page, name(screen), viewport, { targetWidth: viewport.isPhone });
          await saveScreenshot(page, `${name(screen)}.png`);
        };
        await setAppearance(page, look);
        await page.goto(server.baseUrl);

        // ---- Home: three agents at work, a row for each run ----
        await expect(page.getByRole("heading", { level: 1, name: "Three agents are at work." })).toBeVisible();
        const running = main.getByRole("region", { name: "Running now" });
        await expect(running.locator(".run-title")).toHaveText([
          "Ada is answering",
          "Cy is answering",
          "Bo is answering",
          "Ada is working on Check the prices on the pricing page",
          "Bo is working on Draw the launch page and every picture it needs",
          "Ada is working on Fix the login redirect",
        ]);
        await expect(running.getByText("Changing src/auth/session.rs.")).toBeVisible();
        if (viewport.isPhone) {
          await expect(sidebar.getByRole("link", { name: `Ada: ${ada}` })).toBeVisible();
        } else {
          // A title too long for the sidebar is cut, and what follows it stays in view.
          const line = sidebar.getByTitle("Draw the launch page and every picture it needs · also answering");
          const more = line.getByText(" · also answering");
          await expect(more).toBeVisible();
          const [box, end] = [(await line.boundingBox())!, (await more.boundingBox())!];
          expect(end.x + end.width).toBeLessThanOrEqual(box.x + box.width + 1);
          expect(await more.evaluate((el) => el.scrollWidth <= el.clientWidth), "the end is whole").toBe(true);
          expect(box.height, "one line").toBeLessThan(20);
          await expect(sidebar.getByTitle("Answering", { exact: true })).toBeVisible();
        }
        await shoot("home");

        // ---- Team ----
        await page.goto(`${server.baseUrl}/agents`);
        await expect(main.getByRole("list", { name: "Your team" }).getByRole("link").filter({ hasText: "Engineer" })).toContainText(ada);
        await shoot("team");

        // ---- The agent: each running run has its own Stop, in the column of the costs ----
        await page.goto(`${server.baseUrl}/agents/${agents.Ada}`);
        const runs = main.getByRole("list", { name: "Recent runs" });
        await expect(runs.getByRole("listitem")).toHaveCount(5);
        await expect(runs.getByRole("button", { name: /^Stop/ })).toHaveCount(3);
        const states = await runs.locator(".task-state").evaluateAll((all) => all.map((el) => Math.round(el.getBoundingClientRect().left)));
        if (!viewport.isPhone) expect(new Set(states).size, `states line up: ${states.join(", ")}`).toBe(1);
        await runs.evaluate((el) => el.scrollIntoView({ block: "center" }));
        await shoot("agent");

        await runs.getByRole("button", { name: "Stop the run on Fix the login redirect" }).click();
        const dialog = page.getByRole("dialog", { name: "Stop Ada's run?" });
        await expect(dialog).toContainText("Its run on Fix the login redirect ends now.");
        await expect(dialog).toContainText("Ada's two other runs go on.");
        await saveScreenshot(page, `${name("stop")}.png`);
        await dialog.getByRole("button", { name: "Go back" }).click();
        await expect(dialog).toBeHidden();
        expect(mock.stopped).toEqual([]);

        // ---- Runs ----
        await page.goto(`${server.baseUrl}/runs`);
        await expect(page.getByRole("heading", { level: 1, name: "Six runs are going." })).toBeVisible();
        await expect(main.getByText("Cy, in a chat")).toBeVisible();
        await shoot("runs");
      }
    }

    // ---- With the keyboard: the run that was picked ends, and the other two go on ----
    await page.setViewportSize(DESKTOP);
    await page.goto(`${server.baseUrl}/agents/${agents.Ada}`);
    await main.getByRole("button", { name: "Stop the run on Fix the login redirect" }).focus();
    await page.keyboard.press("Enter");
    const dialog = page.getByRole("dialog", { name: "Stop Ada's run?" });
    await expect(dialog.getByRole("button", { name: "Go back" })).toBeFocused();
    await dialog.getByRole("button", { name: "Stop the run" }).focus();
    await page.keyboard.press("Enter");
    await expect(dialog).toBeHidden();
    expect(mock.stopped).toEqual(["run-4"]);
    await expect(main.getByRole("button", { name: /^Stop/ })).toHaveCount(2);
    await expect(main.getByRole("list", { name: "Recent runs" })).toContainText("Stopped just now");
    await expect(sidebar.getByTitle("Check the prices on the pricing page · also answering")).toBeVisible();
    watch.assertClean();
  } finally {
    await context.close();
    await server.stop();
    server.cleanup();
  }
});
