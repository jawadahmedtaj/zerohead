import { expect, test, type Locator, type Page } from "@playwright/test";
import { openSection, VIEWPORTS, rpc } from "./helpers";
import { FAKE_AGENT_BIN, startZeroheadServer } from "./server";

const scrollTop = (node: Locator) => node.evaluate((el) => el.scrollTop);
const scrollLeft = (node: Locator) => node.evaluate((el) => el.scrollLeft);

async function waitForPhoneFrameReady(page: Page) {
  const strip = page.locator(".strip-agents");
  if ((await strip.count()) > 0) {
    await expect(strip.first()).toBeVisible({ timeout: 15_000 });
  }
}

async function assertStationaryFrame(page: Page, name: string) {
  expect(await page.evaluate(() => window.scrollY), `${name}: window should not scroll`).toBe(0);
  expect(await page.evaluate(() => document.documentElement.scrollTop), `${name}: html should not scroll`).toBe(0);
}

async function wheelToBottom(node: Locator) {
  for (let i = 0; i < 10; i += 1) {
    await node.hover();
    await node.page().mouse.wheel(0, 900);
  }
}

async function wheelToTop(node: Locator) {
  for (let i = 0; i < 10; i += 1) {
    await node.hover();
    await node.page().mouse.wheel(0, -900);
  }
}

async function assertPaneScrolls(page: Page, name: string, isPhone: boolean) {
  const pane = page.getByTestId("workspace-pane");
  const side = page.locator(".side");
  if (isPhone) {
    await waitForPhoneFrameReady(page);
  }
  await expect(pane).toBeVisible();
  await pane.evaluate((el) => {
    el.scrollTop = 0;
  });
  const sideBefore = await side.boundingBox();
  const paneBefore = await pane.boundingBox();
  const before = await scrollTop(pane);
  await pane.hover();
  await page.mouse.wheel(0, 600);
  await expect.poll(() => scrollTop(pane), {
    timeout: 12_000,
    message: `${name}: workspace pane should scroll`,
  }).toBeGreaterThan(before);
  await assertStationaryFrame(page, name);
  const sideAfter = await side.boundingBox();
  if (isPhone) {
    expect(sideAfter?.x, `${name}: top bar x should stay anchored`).toBe(sideBefore?.x);
    expect(sideAfter?.y, `${name}: top bar y should stay anchored`).toBe(sideBefore?.y);
  } else {
    expect(sideAfter, `${name}: top frame must stay anchored`).toEqual(sideBefore);
  }
  expect(await pane.boundingBox(), `${name}: pane frame must stay anchored`).toEqual(paneBefore);
}

async function assertLastListRowVisible(list: Locator, name: string) {
  const scoped = list.first();
  const rows = scoped.getByRole("listitem");
  const count = await rows.count();
  expect(count, `${name}: expected at least one list item`).toBeGreaterThan(0);
  await wheelToBottom(scoped);
  await expect(rows.nth(count - 1)).toBeInViewport();
}

test("Workspace pane scrolling stays isolated across shell routes", async ({ page }) => {
  test.setTimeout(360_000);
  page.setDefaultTimeout(20_000);
  page.setDefaultNavigationTimeout(30_000);
  const server = await startZeroheadServer({ fakeScenario: "busy_log" });
  try {
    await page.goto(`${server.baseUrl}/pair#code=${server.pairingCode}`);
    await expect(page.getByText("Create your first company")).toBeVisible();
    const { company } = await rpc<{ company: { id: string } }>(page, "companies.create", {
      name: "North",
    });

    const { agent } = await rpc<{ agent: { id: string } }>(page, "agents.create", {
      company_id: company.id,
      name: "Ada",
      title: "Engineer",
      adapter: "claude_code",
      adapter_config: {
        command: FAKE_AGENT_BIN,
        env: { ZEROHEAD_FAKE_SCENARIO: "busy_log" },
      },
    });
    for (const [name, title] of [
      ["Bo", "Designer"],
      ["Cy", "Operator"],
      ["Di", "Reviewer"],
    ] as const) {
      await rpc(page, "agents.create", {
        company_id: company.id,
        name,
        title,
        adapter: "claude_code",
        adapter_config: { command: FAKE_AGENT_BIN },
        paused: true,
      });
    }
    const { agent: assistant } = await rpc<{ agent: { id: string } }>(page, "agents.create", {
      company_id: company.id,
      name: "Maya",
      title: "Personal Assistant",
      adapter: "claude_code",
      adapter_config: { command: FAKE_AGENT_BIN },
      independent: true,
      paused: true,
    });
    await rpc(page, "assistants.create_thread", {
      company_id: company.id,
      agent_id: assistant.id,
      message: "Seed assistant thread",
    });

    for (let i = 0; i < 22; i += 1) {
      await rpc(page, "tasks.create", {
        company_id: company.id,
        title: `Task ${String(i + 1).padStart(2, "0")}`,
        assignee_agent_id: agent.id,
      });
    }

    const { task } = await rpc<{ task: { id: string } }>(page, "tasks.create", {
      company_id: company.id,
      title: "Task detail route",
      description: "Body\n".repeat(60),
    });
    for (let i = 0; i < 26; i += 1) {
      await rpc(page, "tasks.comment", {
        company_id: company.id,
        task_id: task.id,
        body: `Comment number ${String(i + 1).padStart(2, "0")}: https://example.test/task-links/${String(i + 1).padStart(2, "0")}?route=${i + 1}`,
      });
    }

    for (let i = 0; i < 34; i += 1) {
      await rpc(page, "memory.write", {
        company_id: company.id,
        path: `notes/scroll-${String(i + 1).padStart(2, "0")}.md`,
        content: `# Note ${i + 1}\n\n${"line\n".repeat(10)}`,
      });
    }
    for (let i = 0; i < 20; i += 1) {
      await rpc(page, "memory.write", {
        company_id: company.id,
        path: `skills/scroll-skill-${String(i + 1).padStart(2, "0")}.md`,
        content: `# Scroll Skill ${i + 1}\n\n${"- step\n".repeat(6)}`,
      });
    }

    await expect.poll(async () => {
      const { runs } = await rpc<{ runs: Array<{ id: string }> }>(page, "runs.list", {
        company_id: company.id,
      });
      return runs.length;
    }, { timeout: 20_000 }).toBeGreaterThan(4);
    const { runs } = await rpc<{ runs: Array<{ id: string }> }>(page, "runs.list", {
      company_id: company.id,
    });
    const runId = runs[0]!.id;

    for (const design of ["classic", "alpine"] as const) {
      for (const theme of ["light", "dark"] as const) {
        await page.evaluate(({ design, theme }) => {
          localStorage.setItem("zerohead.design", design);
          localStorage.setItem("zerohead.theme", theme);
        }, { design, theme });

        for (const { width, height, isPhone } of VIEWPORTS) {
          await test.step(`${design}/${theme} ${width}x${height}`, async () => {
            await page.setViewportSize({ width, height });
            const desktopSettingsHeight = !isPhone && height > 340 ? 260 : height;
            if (!isPhone) await page.setViewportSize({ width, height: desktopSettingsHeight });

            await page.goto(`${server.baseUrl}/settings/tools`);
            await expect(page.locator("html")).toHaveAttribute("data-theme", theme);
            expect((await page.locator("html").getAttribute("data-design")) ?? "classic").toBe(design);
            if (isPhone) {
              await assertPaneScrolls(page, "Settings", isPhone);
            } else {
              const settingsShell = page.locator(".settings-shell");
              const settingsNav = page.locator(".settings-nav");
              const settingsContent = page.locator(".settings-content");
              const pane = page.getByTestId("workspace-pane");
              await expect(settingsShell).toBeVisible();
              await expect(settingsNav).toBeVisible();
              await expect(settingsContent).toBeVisible();
              const shellBox = await settingsShell.boundingBox();
              const navBox = await settingsNav.boundingBox();
              const contentBox = await settingsContent.boundingBox();
              expect(shellBox, "settings shell bounds missing").not.toBeNull();
              expect(navBox, "settings nav bounds missing").not.toBeNull();
              expect(contentBox, "settings content bounds missing").not.toBeNull();
              const shellLeft = shellBox!.x;
              const shellRight = shellBox!.x + shellBox!.width;
              const navLeft = navBox!.x;
              const navRight = navBox!.x + navBox!.width;
              const contentLeft = contentBox!.x;
              const contentRight = contentBox!.x + contentBox!.width;
              expect(navLeft, "settings nav should stay inside shell").toBeGreaterThanOrEqual(shellLeft - 1);
              expect(navRight, "settings nav should stay inside shell").toBeLessThanOrEqual(shellRight + 1);
              expect(contentLeft, "settings content should stay inside shell").toBeGreaterThanOrEqual(shellLeft - 1);
              expect(contentRight, "settings content should stay inside shell").toBeLessThanOrEqual(shellRight + 1);
              const contentMax = await settingsContent.evaluate((el) => Math.max(0, el.scrollHeight - el.clientHeight));
              await settingsContent.hover();
              await page.waitForTimeout(80);
              const beforePane = await scrollTop(pane);
              const beforeContent = await scrollTop(settingsContent);
              const navBeforeY = (await settingsNav.boundingBox())?.y ?? 0;
              await page.mouse.wheel(0, 600);
              if (contentMax > 0) {
                await expect.poll(() => scrollTop(settingsContent), {
                  timeout: 12_000,
                  message: "Settings content column should scroll on desktop",
                }).toBeGreaterThan(beforeContent);
              } else {
                await page.waitForTimeout(80);
                expect(
                  await scrollTop(settingsContent),
                  "Short desktop settings content should stay still when it fits",
                ).toBe(beforeContent);
              }
              expect(
                await scrollTop(pane),
                "Desktop settings should scroll inside .settings-content, not the outer pane",
              ).toBe(beforePane);
              const navAfterY = (await settingsNav.boundingBox())?.y ?? 0;
              expect(Math.round(navAfterY), "Settings nav should stay anchored while content scrolls").toBe(
                Math.round(navBeforeY),
              );
              await assertStationaryFrame(page, "Settings");
            }

            if (!isPhone) {
              const pane = page.getByTestId("workspace-pane");
              const nav = page.locator(".settings-nav");
              const settingsContent = page.locator(".settings-content");
              const paneBefore = await scrollTop(pane);
              const contentBefore = await scrollTop(settingsContent);
              const navBeforeY = (await nav.boundingBox())?.y ?? 0;
              await nav.hover();
              await page.mouse.wheel(0, 600);
              await page.waitForTimeout(80);
              expect(await scrollTop(pane), "Settings nav wheel should not move outer pane").toBe(paneBefore);
              expect(await scrollTop(settingsContent), "Settings nav wheel should not move settings content").toBe(contentBefore);
              expect(Math.round((await nav.boundingBox())?.y ?? 0), "Settings nav stays anchored on wheel").toBe(
                Math.round(navBeforeY),
              );
              await assertStationaryFrame(page, "Settings nav");
            }

            if (!isPhone) await page.setViewportSize({ width, height });

            await openSection(page, isPhone, "Tasks");
            await expect(page.getByRole("heading", { level: 1, name: /tasks/i })).toBeVisible();
            await assertPaneScrolls(page, "Tasks list", isPhone);
            await assertLastListRowVisible(page.locator(".task-list"), "Tasks list");

            await page.getByRole("button", { name: "Board" }).click();
            const board = page.locator(".tasks-board");
            await expect(board).toBeVisible();
            const boardBefore = await scrollLeft(board);
            const boardBox = await board.boundingBox();
            if (!boardBox) throw new Error("Board is not visible for pointer checks");
            await page.mouse.move(boardBox.x + Math.min(120, Math.max(16, boardBox.width - 16)), boardBox.y + 32);
            await page.waitForTimeout(80);
            const paneBeforeBoard = await scrollTop(page.getByTestId("workspace-pane"));
            await page.mouse.wheel(700, 0);
            await expect.poll(() => scrollLeft(board), {
              timeout: 12_000,
              message: "Board should scroll horizontally",
            }).toBeGreaterThan(boardBefore);
            expect(
              await scrollTop(page.getByTestId("workspace-pane")),
              "Board horizontal wheel should not move outer vertical pane",
            ).toBe(paneBeforeBoard);
            await assertStationaryFrame(page, "Tasks board");

            await page.goto(`${server.baseUrl}/tasks/${task.id}`);
            await expect(page.getByRole("heading", { level: 1, name: "Task detail route" })).toBeVisible();
            await assertPaneScrolls(page, "Task detail", isPhone);
            if (!isPhone) {
              const side = page.locator(".task-side");
              await expect(side).toBeVisible();
              const sideBefore = await scrollTop(side);
              const sideMax = await side.evaluate((el) => Math.max(0, el.scrollHeight - el.clientHeight));
              const paneBefore = await scrollTop(page.getByTestId("workspace-pane"));
              const linksRegion = page.getByRole("complementary", { name: "Links" });
              if (await linksRegion.isVisible()) {
                const linksToggle = linksRegion.getByRole("button", { name: /^Links ·/ });
                await linksToggle.click();
                const linksList = linksRegion.locator(".task-links-list");
                await expect(linksList).toBeVisible();
                const links = linksList.getByRole("link");
                const linkCount = await links.count();
                expect(linkCount, "Expected many task links in the side rail").toBeGreaterThan(10);
                await wheelToBottom(side);
                await expect(links.nth(linkCount - 1)).toBeInViewport();
                await page.waitForTimeout(80);
              }
              await wheelToBottom(side);
              if (sideMax > 0) {
                await expect.poll(() => scrollTop(side), {
                  timeout: 12_000,
                  message: "Task side should scroll independently",
                }).toBeGreaterThan(sideBefore);
              } else {
                await page.waitForTimeout(80);
                expect(await scrollTop(side), "Task side with fitting content should stay still").toBe(sideBefore);
              }
              expect(await scrollTop(page.getByTestId("workspace-pane")), "Task side scroll should not move pane").toBe(paneBefore);
              await wheelToTop(side);
              await expect.poll(() => scrollTop(side), { timeout: 12_000 }).toBe(0);
            }

            await page.goto(`${server.baseUrl}/runs`);
            await expect(page.getByRole("navigation", { name: "Show runs" })).toBeVisible();
            await assertPaneScrolls(page, "Runs list", isPhone);

            await page.goto(`${server.baseUrl}/runs/${runId}?view=raw`);
            await expect(page.getByRole("link", { name: "Raw log", exact: true })).toHaveAttribute("aria-current", "true");
            const runPane = page.getByTestId("workspace-pane");
            const runMax = await runPane.evaluate((el) => Math.max(0, el.scrollHeight - el.clientHeight));
            const runTop = await scrollTop(runPane);
            await runPane.hover();
            await page.mouse.wheel(0, 600);
            if (runMax > 0) {
              await expect.poll(() => scrollTop(runPane), {
                timeout: 12_000,
                message: "Run detail should scroll when raw log is long",
              }).toBeGreaterThan(runTop);
            } else {
              await page.waitForTimeout(80);
              expect(await scrollTop(runPane), "Run detail with fitting content should stay still on wheel").toBe(runTop);
            }
            await assertStationaryFrame(page, "Run detail raw");

            await page.goto(`${server.baseUrl}/memory`);
            await expect(page.getByRole("heading", { level: 1, name: /Memory/i })).toBeVisible();
            const showAllPages = page.getByRole("button", { name: /Show all/i }).first();
            if (await showAllPages.isVisible()) {
              await showAllPages.click();
            }
            await assertPaneScrolls(page, "Memory pages", isPhone);
            await assertLastListRowVisible(page.locator(".task-list"), "Memory pages list");

            await page.goto(`${server.baseUrl}/memory/search`);
            await expect(page.getByRole("heading", { level: 1, name: /Search memory/i })).toBeVisible();
            await page.getByRole("searchbox", { name: "Search memory pages" }).fill("line");
            const searchResults = page.locator("ul.divide-y").first();
            await expect(searchResults).toBeVisible();
            await expect.poll(() => searchResults.locator("li").count(), { timeout: 12_000 }).toBeGreaterThan(10);
            await assertPaneScrolls(page, "Memory search", isPhone);

            await page.goto(`${server.baseUrl}/memory/new`);
            await expect(page.getByRole("heading", { level: 1, name: /New memory page/i })).toBeVisible();
            await page.getByLabel("File name").fill("long-editor.md");
            await page.getByLabel("Markdown content").fill(`# Long editor\n\n${"line\n".repeat(260)}`);
            await assertPaneScrolls(page, "Memory editor", isPhone);

            await page.goto(`${server.baseUrl}/skills`);
            await expect(page.getByRole("heading", { level: 1, name: /Skills/i })).toBeVisible();
            await assertPaneScrolls(page, "Skills list", isPhone);
            const skillLinks = page.getByRole("link", { name: /Scroll Skill/i });
            await expect(skillLinks.first()).toBeVisible();
            await wheelToBottom(page.getByTestId("workspace-pane"));
            const skillCount = await skillLinks.count();
            expect(skillCount).toBeGreaterThan(0);
            await expect(skillLinks.nth(skillCount - 1)).toBeInViewport();

            await page.goto(`${server.baseUrl}/skills/${encodeURIComponent("skills/scroll-skill-01.md")}`);
            await expect(page).toHaveURL(/\/skills\/skills%2Fscroll-skill-01\.md/);
            await assertPaneScrolls(page, "Skill detail", isPhone);

            await page.goto(`${server.baseUrl}/memory/skills`);
            await expect(page.getByRole("heading", { level: 1, name: /Skills/i })).toBeVisible();
            await assertPaneScrolls(page, "Memory skills alias", isPhone);
            await page.goto(`${server.baseUrl}/memory/skills/${encodeURIComponent("skills/scroll-skill-01.md")}`);
            await expect(page).toHaveURL(/\/memory\/skills\/skills%2Fscroll-skill-01\.md/);
            const aliasPane = page.getByTestId("workspace-pane");
            const aliasBefore = await scrollTop(aliasPane);
            const aliasMax = await aliasPane.evaluate((el) => Math.max(0, el.scrollHeight - el.clientHeight));
            await aliasPane.hover();
            await page.mouse.wheel(0, 600);
            if (aliasMax > 0) {
              await expect.poll(() => scrollTop(aliasPane), {
                timeout: 12_000,
                message: "Memory skills alias detail should scroll when overflowing",
              }).toBeGreaterThan(aliasBefore);
            } else {
              await page.waitForTimeout(80);
              expect(await scrollTop(aliasPane), "Memory skills alias detail should stay still when fitting").toBe(aliasBefore);
            }
            await assertStationaryFrame(page, "Memory skills alias detail");

            await page.goto(`${server.baseUrl}/inbox`);
            await expect(page.getByRole("heading", { level: 1, name: /Inbox/i })).toBeVisible();
            const inboxPane = page.getByTestId("workspace-pane");
            const inboxTop = await scrollTop(inboxPane);
            await inboxPane.hover();
            await page.mouse.wheel(0, 600);
            await page.waitForTimeout(80);
            expect(await scrollTop(inboxPane), "Inbox with fitting content should stay still on wheel").toBe(inboxTop);
            await assertStationaryFrame(page, "Inbox");

            await page.goto(`${server.baseUrl}/assistants`);
            await expect(page.locator(".assistants-rail-label").first()).toHaveText("Assistants");
            const rail = page.locator(".assistants-rail");
            const stream = page.locator(".assistants-stream");
            if ((await rail.count()) > 0) {
              await expect(rail).toContainText("Maya", { timeout: 12_000 });
              const streamBefore = await scrollTop(stream);
              await wheelToBottom(rail);
              await page.waitForTimeout(80);
              expect(await scrollTop(stream), "Assistants rail wheel should not move stream").toBe(streamBefore);
            }

            await page.goto(`${server.baseUrl}/agents`);
            await expect(page).toHaveURL(/\/agents$/);
            await expect(page.getByRole("main")).toContainText("Bo");
            await expect(page.getByRole("main")).toContainText("Cy");
            await expect(page.getByRole("main")).toContainText("Di");
            await expect(page.getByRole("main")).toContainText(/paused/i);
            const agentsPane = page.getByTestId("workspace-pane");
            const agentsTop = await scrollTop(agentsPane);
            const agentsMax = await agentsPane.evaluate((el) => Math.max(0, el.scrollHeight - el.clientHeight));
            await agentsPane.hover();
            await page.mouse.wheel(0, 600);
            if (agentsMax > 0) {
              await expect.poll(() => scrollTop(agentsPane), {
                timeout: 12_000,
                message: "Agents should scroll when content overflows",
              }).toBeGreaterThan(agentsTop);
            } else {
              await page.waitForTimeout(80);
              expect(await scrollTop(agentsPane), "Agents with fitting content should stay still on wheel").toBe(agentsTop);
            }
            await assertStationaryFrame(page, "Agents");

            await openSection(page, isPhone, "Tasks");
            await expect(page.getByRole("heading", { level: 1, name: /tasks/i })).toBeVisible();
            await assertStationaryFrame(page, "Tasks after route transition");
          });
        }
      }
    }
  } finally {
    await server.stop();
    server.cleanup();
  }
});
