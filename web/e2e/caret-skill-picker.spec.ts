import { expect, test, type Locator, type Page } from "@playwright/test";
import { installLoopbackConnectCspSimulation } from "./connectCsp";
import { rpc, VIEWPORTS, onlyCompany } from "./helpers";
import { startZeroheadServer } from "./server";

type Call = { method: string; params: Record<string, unknown> };

/** Every write the page itself sends, apart from the calls the test makes to set things up. */
const WRITES = ["slash.execute", "standalone_chat.send", "bot_chats.send", "tasks.comment", "tasks.create"];

async function draft(input: Locator) {
  return input.evaluate((el: HTMLTextAreaElement) =>
    el.value.slice(0, el.selectionStart) + "|" + el.value.slice(el.selectionEnd));
}

async function checkMenu(page: Page, input: Locator, isPhone: boolean) {
  const menu = page.getByRole("listbox", { name: "Slash commands" });
  await expect(menu.getByRole("option")).toHaveCount(1);
  const box = (await menu.boundingBox())!;
  const field = (await input.boundingBox())!;
  const { width } = page.viewportSize()!;
  expect(box.y).toBeGreaterThanOrEqual(0);
  expect(box.y + box.height).toBeLessThanOrEqual(field.y + 1);
  expect(box.x).toBeGreaterThanOrEqual(0);
  expect(box.x + box.width).toBeLessThanOrEqual(width);
  const option = menu.getByRole("option");
  // Nothing covers the option.
  await option.click({ trial: true });
  if (isPhone) expect((await option.boundingBox())!.height).toBeGreaterThanOrEqual(44);
  expect(await page.evaluate(() => document.documentElement.scrollWidth > innerWidth)).toBe(false);
  return option;
}

test("picks skills at the caret on every message box", async ({ page }) => {
  test.setTimeout(300_000);
  const calls: Call[] = [];
  page.on("websocket", (socket) => socket.on("framesent", ({ payload }) => {
    const call = JSON.parse(String(payload)) as Call;
    if (WRITES.includes(call.method)) calls.push(call);
  }));
  const server = await startZeroheadServer({ fakeScenario: "text_only" });
  try {
    const csp = await installLoopbackConnectCspSimulation(page, server.webDir, server.baseUrl);
    await page.goto(`${server.baseUrl}/pair#code=${server.pairingCode}`);
    await onlyCompany(page);
    await page.getByLabel("Company name").fill("Studio");
    await page.getByRole("button", { name: "Create company" }).click();
    await expect(page.getByRole("heading", { name: "All quiet." })).toBeVisible();
    const { companies } = await rpc<{ companies: { id: string }[] }>(page, "companies.list");
    const company_id = companies[0]!.id;
    await rpc(page, "personal_skills.save", {
      path: "skills/weekly-digest.md",
      frontmatter: { name: "Weekly digest", description: "Sum up a week", triggers: [],
        applies_to: { agents: [], teams: [] }, required_connectors: [] },
      body: "Sum up: $ARGUMENTS",
    });
    const { agent } = await rpc<{ agent: { id: string } }>(page, "agents.create", {
      company_id, name: "Sol", title: "Assistant", adapter: "claude_code", independent: true,
    });
    const { thread } = await rpc<{ thread: { id: string } }>(page, "assistants.create_thread", {
      company_id, agent_id: agent.id, message: "Hello",
    });
    const { chat } = await rpc<{ chat: { id: string } }>(page, "standalone_chat.create", {
      adapter: "claude_code", title: "Notes",
    });
    const { task } = await rpc<{ task: { id: string } }>(page, "tasks.create", { company_id, title: "Plan the week" });

    const surfaces = [
      { name: "Chat", path: `/chat/${chat.id}`, label: "Chat message", write: "standalone_chat.send", body: "content" },
      { name: "Chats", path: `/chats/${agent.id}/${thread.id}`, label: /^(Message Sol|Write in this thread)/,
        write: "bot_chats.send", body: "body" },
      { name: "New task", path: "/", label: "New task", write: "tasks.create", body: "title" },
      { name: "Task reply", path: `/tasks/${task.id}`, label: "Write a comment on this task",
        write: "tasks.comment", body: "body" },
    ];

    async function send(input: Locator, surface: (typeof surfaces)[number]) {
      calls.length = 0;
      await input.press("Enter");
      await expect(input).toHaveValue("");
      await expect.poll(() => calls.filter((c) => c.method === surface.write).length).toBe(1);
      return calls.map((c) => ({ method: c.method, text: c.params.input ?? c.params[surface.body] }));
    }

    for (const design of ["classic", "alpine"]) {
      for (const theme of ["light", "dark"]) {
        await page.evaluate(({ design, theme }) => {
          localStorage.setItem("zerohead.design", design);
          localStorage.setItem("zerohead.theme", theme);
        }, { design, theme });
        for (const { width, height, isPhone, name } of VIEWPORTS) {
          await page.setViewportSize({ width, height });
          for (const surface of surfaces) {
            await test.step(`${surface.name} · ${design} ${theme} ${name}`, async () => {
              await page.goto(server.baseUrl + surface.path);
              await expect(page.locator("html")).toHaveAttribute("data-theme", theme);
              const input = page.getByRole("combobox", { name: surface.label, exact: false })
                .and(page.locator("textarea"));
              await expect(input).toBeEnabled();
              await expect(page.getByRole("button", { name: "Show slash commands" })).toHaveCount(0);

              // On a later line, right before a word.
              await input.fill("Look back\nSummarize the week");
              await input.press("Home");
              for (let i = 0; i < "Summarize ".length; i++) await input.press("ArrowRight");
              await input.pressSequentially("/weekly");
              const before = await draft(input);
              expect(before).toBe("Look back\nSummarize /weekly|the week");
              calls.length = 0;
              const option = await checkMenu(page, input, isPhone);
              if (isPhone) await option.click();
              else await input.press("Enter");
              const after = await draft(input);
              expect(after).toBe("/weekly-digest Look back\nSummarize |the week");
              await expect(input).toBeFocused();
              expect(calls).toEqual([]);
              await input.press("End");
              await input.pressSequentially("end");
              const edited = await input.inputValue();
              expect(edited).toBe("/weekly-digest Look back\nSummarize the weekend");
              const sent = await send(input, surface);
              expect(sent).toEqual([
                ...(["New task", "Chats"].includes(surface.name) ? [] : [{ method: "slash.execute", text: edited }]),
                { method: surface.write, text: edited },
              ]);

              // Home and Chats send the text itself, and the computer resolves the skill as it writes it.
              const stored = async (title: string) => {
                const { tasks } = await rpc<{ tasks: { title: string; invocation?: unknown }[] }>(
                  page, "tasks.list", { company_id });
                return tasks.filter((t) => t.title === title).map((t) => t.invocation ?? null);
              };
              const invocations = surface.name === "New task" ? await stored(edited) : undefined;
              for (const invocation of invocations ?? [])
                expect(JSON.stringify(invocation)).toContain("weekly-digest");
              if (invocations) expect(invocations.length).toBeGreaterThan(0);

              // Dismissed and never offered tokens are sent as written.
              await page.goto(server.baseUrl + surface.path);
              await expect(input).toBeEnabled();
              await input.pressSequentially("Explain /weekly");
              await expect(page.getByRole("listbox")).toBeVisible();
              await input.press("Escape");
              await input.pressSequentially("-digest and /model fast");
              await expect(page.getByRole("listbox")).toHaveCount(0);
              const literal = await send(input, surface);
              expect(literal).toEqual([
                { method: surface.write, text: "Explain /weekly-digest and /model fast" },
              ]);
              if (surface.name === "New task")
                for (const invocation of await stored("Explain /weekly-digest and /model fast"))
                  expect(invocation).toBeNull();
              if (design === "classic" && theme === "light" && !isPhone)
                console.log(JSON.stringify({ surface: surface.name, before, after, edited, sent, invocations, literal }, null, 1));
            });
          }
        }
      }
    }
    await csp.assertNoCspViolations("message boxes");
  } finally {
    await server.stop();
    server.cleanup();
  }
});
