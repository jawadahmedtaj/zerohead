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

async function touchScrollPane(page: Page, pane: Locator, swipePixels: number) {
  const box = await pane.boundingBox();
  if (!box) throw new Error("Workspace pane is not visible for touch-scroll checks");
  const session = await page.context().newCDPSession(page);
  const x = box.x + box.width / 2;
  const startY = box.y + Math.min(box.height - 24, Math.max(24, box.height * 0.75));
  const endY = startY - swipePixels;
  await session.send("Input.dispatchTouchEvent", {
    type: "touchStart",
    touchPoints: [{ x, y: startY, radiusX: 2, radiusY: 2, force: 1, id: 1 }],
  });
  for (let i = 1; i <= 7; i += 1) {
    const y = startY + ((endY - startY) * i) / 7;
    await session.send("Input.dispatchTouchEvent", {
      type: "touchMove",
      touchPoints: [{ x, y, radiusX: 2, radiusY: 2, force: 1, id: 1 }],
    });
  }
  await session.send("Input.dispatchTouchEvent", {
    type: "touchEnd",
    touchPoints: [],
  });
  await session.detach();
}

function uniqueLinks(count: number, tag: string) {
  return Array.from({ length: count }, (_unused, i) => {
    const n = String(i + 1).padStart(2, "0");
    return `https://example.test/task-links/${tag}/${n}?route=${i + 1}`;
  });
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
    for (let i = 0; i < 18; i += 1) {
      await rpc(page, "assistants.create_thread", {
        company_id: company.id,
        agent_id: assistant.id,
        message: `Seed assistant thread ${String(i + 2).padStart(2, "0")}`,
      });
    }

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

    const { agent: linker } = await rpc<{ agent: { id: string } }>(page, "agents.create", {
      company_id: company.id,
      name: "Lia",
      title: "Link reporter",
      adapter: "claude_code",
      adapter_config: {
        command: FAKE_AGENT_BIN,
        env: {
          ZEROHEAD_FAKE_SCENARIO: "text_only",
          ZEROHEAD_FAKE_ECHO_PROMPT: "1",
        },
      },
    });
    const linkSeed = uniqueLinks(120, "side-rail");
    const { task: linkTask } = await rpc<{ task: { id: string } }>(page, "tasks.create", {
      company_id: company.id,
      assignee_agent_id: linker.id,
      title: "Task link rail route",
      description: `Link report (deterministic fixture)\n\n${linkSeed.join("\n")}`,
    });
    await expect.poll(async () => {
      const { task: seeded } = await rpc<{ task: { status: string } }>(page, "tasks.get", {
        company_id: company.id,
        task_id: linkTask.id,
      });
      return seeded.status;
    }, { timeout: 120_000 }).toBe("done");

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
        content:
          i === 0
            ? `# Scroll Skill ${i + 1}\n\n${"- long detail line for alias route checks\n".repeat(1200)}`
            : `# Scroll Skill ${i + 1}\n\n${"- step\n".repeat(6)}`,
      });
    }

    let runId = "";
    await expect.poll(async () => {
      const { runs } = await rpc<{ runs: Array<{ id: string; agent_id?: string | null }> }>(page, "runs.list", {
        company_id: company.id,
      });
      const busyRun = runs.find((run) => run.agent_id === agent.id);
      runId = busyRun?.id ?? "";
      return runId;
    }, {
      timeout: 120_000,
      message: "Busy-log agent should produce a run id",
    }).not.toBe("");

    for (const design of ["classic", "alpine"] as const) {
      for (const theme of ["light", "dark"] as const) {
        await page.evaluate(({ design, theme }) => {
          localStorage.setItem("zerohead.design", design);
          localStorage.setItem("zerohead.theme", theme);
        }, { design, theme });

        for (const { width, height, isPhone } of VIEWPORTS) {
          await test.step(`${design}/${theme} ${width}x${height}`, async () => {
            await page.setViewportSize({ width, height });
            if (!isPhone) await page.setViewportSize({ width, height: 520 });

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
              const main = page.locator(".main");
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
              expect(contentMax, "Desktop settings content must overflow at 1280x520").toBeGreaterThan(0);
              await settingsContent.hover();
              await page.waitForTimeout(80);
              const beforePane = await scrollTop(pane);
              const beforeContent = await scrollTop(settingsContent);
              const beforeNav = await scrollTop(settingsNav);
              const navBeforeY = (await settingsNav.boundingBox())?.y ?? 0;
              const navBeforeX = (await settingsNav.boundingBox())?.x ?? 0;
              const mainBefore = await main.boundingBox();
              const shellBefore = await settingsShell.boundingBox();
              await page.mouse.wheel(0, 600);
              await expect.poll(() => scrollTop(settingsContent), {
                timeout: 12_000,
                message: "Settings content column should scroll on desktop",
              }).toBeGreaterThan(beforeContent);
              expect(
                await scrollTop(pane),
                "Desktop settings should scroll inside .settings-content, not the outer pane",
              ).toBe(beforePane);
              expect(await scrollTop(settingsNav), "Settings nav scrollTop must stay fixed on content wheel").toBe(beforeNav);
              const navAfterY = (await settingsNav.boundingBox())?.y ?? 0;
              const navAfterX = (await settingsNav.boundingBox())?.x ?? 0;
              expect(Math.round(navAfterY), "Settings nav should stay anchored while content scrolls").toBe(
                Math.round(navBeforeY),
              );
              expect(Math.round(navAfterX), "Settings nav x should stay anchored while content scrolls").toBe(
                Math.round(navBeforeX),
              );
              expect(await settingsShell.boundingBox(), "Settings shell frame must stay anchored").toEqual(shellBefore);
              expect(await main.boundingBox(), "Main frame must stay anchored").toEqual(mainBefore);
              await assertStationaryFrame(page, "Settings");

              await page.setViewportSize({ width, height: 300 });
              await page.goto(`${server.baseUrl}/settings/tools`);
              const shortNav = page.locator(".settings-nav");
              const shortContent = page.locator(".settings-content");
              const shortPane = page.getByTestId("workspace-pane");
              await expect(shortNav).toBeVisible();
              await expect(shortContent).toBeVisible();
              const shortNavMax = await shortNav.evaluate((el) => Math.max(0, el.scrollHeight - el.clientHeight));
              expect(shortNavMax, "Settings nav must overflow at 1280x300").toBeGreaterThan(0);
              const shortNavBefore = await scrollTop(shortNav);
              const shortContentBefore = await scrollTop(shortContent);
              const shortPaneBefore = await scrollTop(shortPane);
              await shortNav.hover();
              await page.mouse.wheel(0, 700);
              await expect.poll(() => scrollTop(shortNav), {
                timeout: 12_000,
                message: "Settings nav should scroll when it overflows",
              }).toBeGreaterThan(shortNavBefore);
              expect(await scrollTop(shortContent), "Settings nav wheel should not move content while nav scrolls").toBe(
                shortContentBefore,
              );
              expect(await scrollTop(shortPane), "Settings nav wheel should not move pane while nav scrolls").toBe(shortPaneBefore);
              await assertStationaryFrame(page, "Settings short nav overflow");

              await page.goto(`${server.baseUrl}/settings/tools#agent-tools`);
              const hashTarget = page.locator("#agent-tools");
              await expect(hashTarget).toBeVisible();
              await expect(hashTarget).toBeInViewport();
            }

            if (!isPhone) {
              const pane = page.getByTestId("workspace-pane");
              const nav = page.locator(".settings-nav");
              const settingsContent = page.locator(".settings-content");
              const navMax = await nav.evaluate((el) => Math.max(0, el.scrollHeight - el.clientHeight));
              await nav.evaluate((el) => {
                el.scrollTop = 0;
              });
              const paneBefore = await scrollTop(pane);
              const contentBefore = await scrollTop(settingsContent);
              const navBefore = await scrollTop(nav);
              const navBeforeY = (await nav.boundingBox())?.y ?? 0;
              await nav.hover();
              await page.mouse.wheel(0, 600);
              await page.waitForTimeout(80);
              expect(await scrollTop(pane), "Settings nav wheel should not move outer pane").toBe(paneBefore);
              if (navMax > 0) {
                await expect.poll(() => scrollTop(nav), {
                  timeout: 12_000,
                  message: "Overflowing settings nav should scroll on wheel",
                }).toBeGreaterThan(navBefore);
                expect(await scrollTop(settingsContent), "Overflowing settings nav should keep content fixed").toBe(
                  contentBefore,
                );
              } else {
                expect(await scrollTop(nav), "Fitting settings nav should keep nav scrollTop fixed").toBe(navBefore);
              }
              expect(Math.round((await nav.boundingBox())?.y ?? 0), "Settings nav stays anchored on wheel").toBe(
                Math.round(navBeforeY),
              );
              await assertStationaryFrame(page, "Settings nav");

              await page.setViewportSize({ width, height: Math.max(height, 2200) });
              await page.goto(`${server.baseUrl}/settings/general`);
              await expect(page.locator(".settings-content")).toBeVisible();
              const fitNav = page.locator(".settings-nav");
              const fitContent = page.locator(".settings-content");
              const fitPane = page.getByTestId("workspace-pane");
              const fitMax = await fitContent.evaluate((el) => Math.max(0, el.scrollHeight - el.clientHeight));
              expect(fitMax, "Desktop fit check expects settings content to fit at taller viewport").toBe(0);
              const fitPaneBefore = await scrollTop(fitPane);
              const fitContentBefore = await scrollTop(fitContent);
              const fitNavBefore = await scrollTop(fitNav);
              await fitNav.hover();
              await page.mouse.wheel(0, 600);
              await page.waitForTimeout(80);
              expect(await scrollTop(fitPane), "Fit-case nav wheel should not move outer pane").toBe(fitPaneBefore);
              expect(await scrollTop(fitContent), "Fit-case nav wheel should not move settings content").toBe(fitContentBefore);
              expect(await scrollTop(fitNav), "Fit-case nav wheel should not move nav").toBe(fitNavBefore);
              await assertStationaryFrame(page, "Settings fit-case nav");

              await page.setViewportSize({ width, height: 520 });
              for (const toolsPath of ["/settings/agent-tools", "/settings/agent-tools/"]) {
                await page.goto(`${server.baseUrl}${toolsPath}`);
                await expect(page.getByTestId("agent-tools")).toBeVisible();
                const shortPane = page.getByTestId("workspace-pane");
                const summaries = page.locator(".tool-details > summary");
                await expect.poll(() => summaries.count(), {
                  timeout: 12_000,
                  message: "Tool details summaries should load on the agent tools route",
                }).toBeGreaterThan(0);
                const summaryCount = await summaries.count();
                expect(summaryCount, "Expected tool details summaries for agent tools route").toBeGreaterThan(0);
                const lastSummary = summaries.nth(summaryCount - 1);
                const beforeSummary = await lastSummary.boundingBox();
                expect(beforeSummary, "Last tool summary must be measurable before scroll").not.toBeNull();
                expect(beforeSummary!.y, "Last summary should begin below viewport on short desktop").toBeGreaterThan(520);
                const shortMax = await shortPane.evaluate((el) => Math.max(0, el.scrollHeight - el.clientHeight));
                expect(shortMax, "Agent tools pane should overflow on short desktop").toBeGreaterThan(0);
                const shortBefore = await scrollTop(shortPane);
                await shortPane.hover();
                await page.mouse.wheel(0, 700);
                await expect.poll(async () => {
                  const now = await scrollTop(shortPane);
                  if (now <= shortBefore) {
                    await shortPane.hover();
                    await page.mouse.wheel(0, 700);
                  }
                  return scrollTop(shortPane);
                }, {
                  timeout: 12_000,
                  message: "Agent tools route should scroll in shared pane",
                }).toBeGreaterThan(shortBefore);
                await expect(lastSummary).toBeInViewport();
                await assertStationaryFrame(page, "Agent tools short desktop");
              }
            }

            if (!isPhone) await page.setViewportSize({ width, height });

            await openSection(page, isPhone, "Tasks");
            await expect(page.getByRole("heading", { level: 1, name: /tasks/i })).toBeVisible();
            await assertPaneScrolls(page, "Tasks list", isPhone);
            await assertLastListRowVisible(page.locator(".task-list"), "Tasks list");

            const routeResetBefore = await scrollTop(page.getByTestId("workspace-pane"));
            expect(routeResetBefore, "Tasks list should have positive scroll before SPA link reset check").toBeGreaterThan(0);
            await openSection(page, isPhone, "Runs");
            await expect(page.getByRole("navigation", { name: "Show runs" })).toBeVisible();
            await expect.poll(() => scrollTop(page.getByTestId("workspace-pane")), {
              timeout: 12_000,
              message: "SPA route link should reset pane scroll on route change",
            }).toBe(0);
            await assertStationaryFrame(page, "Runs after route-link reset");
            await openSection(page, isPhone, "Tasks");
            await expect(page.getByRole("heading", { level: 1, name: /tasks/i })).toBeVisible();

            await page.getByRole("button", { name: "Board" }).click();
            const board = page.locator(".tasks-board");
            await expect(board).toBeVisible();
            if (!isPhone) {
              const firstBoardColumn = page.locator(".board-column", { has: page.locator(".board-card") }).first();
              await expect(firstBoardColumn).toBeInViewport();
              const columnCards = firstBoardColumn.locator(".board-card");
              const columnCardCount = await columnCards.count();
              expect(columnCardCount, "Board needs cards in the first populated column").toBeGreaterThan(0);
              await wheelToBottom(firstBoardColumn);
              await expect(columnCards.nth(columnCardCount - 1)).toBeInViewport();
              await wheelToTop(firstBoardColumn);
              await expect.poll(() => scrollTop(firstBoardColumn), { timeout: 12_000 }).toBe(0);
            }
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

            if (!isPhone) {
              const boardMax = await board.evaluate((el) => Math.max(0, el.scrollHeight - el.clientHeight));
              expect(boardMax, "Task board should overflow vertically for wheel isolation checks").toBeGreaterThan(0);
              const boardTopBefore = await scrollTop(board);
              await board.hover();
              await page.mouse.wheel(0, 700);
              await expect.poll(() => scrollTop(board), {
                timeout: 12_000,
                message: "Task board should scroll vertically on wheel",
              }).toBeGreaterThan(boardTopBefore);
              expect(
                await scrollTop(page.getByTestId("workspace-pane")),
                "Board vertical wheel should not move outer pane",
              ).toBe(paneBeforeBoard);
              await wheelToBottom(board);
              const firstBoardColumn = page.locator(".board-column", { has: page.locator(".board-card") }).first();
              for (let i = 0; i < 10; i += 1) {
                await board.hover();
                await page.mouse.wheel(-900, 0);
                if ((await scrollLeft(board)) === 0) break;
              }
              await expect.poll(() => scrollLeft(board), { timeout: 12_000 }).toBeLessThanOrEqual(2);
              await expect(firstBoardColumn).toBeInViewport();
            }
            await assertStationaryFrame(page, "Tasks board");

            await page.goto(`${server.baseUrl}/tasks/${linkTask.id}`);
            await expect(page.getByRole("heading", { level: 1, name: "Task link rail route" })).toBeVisible();
            await assertPaneScrolls(page, "Task detail", isPhone);
            if (!isPhone) {
              const side = page.locator(".task-side");
              const taskCentre = page.locator(".task-centre");
              await expect(side).toBeVisible();
              const pane = page.getByTestId("workspace-pane");
              const sideBoundsBefore = await side.boundingBox();
              const paneBounds = await pane.boundingBox();
              expect(sideBoundsBefore, "Task side bounds must be measurable").not.toBeNull();
              expect(paneBounds, "Workspace pane bounds must be measurable").not.toBeNull();
              expect(sideBoundsBefore!.y, "Task side should start inside pane").toBeGreaterThanOrEqual(paneBounds!.y - 1);
              expect(sideBoundsBefore!.height, "Task side should fit the available pane height").toBeLessThanOrEqual(
                paneBounds!.height + 1,
              );
              const linksRegion = page.getByRole("complementary", { name: "Links" });
              await expect(linksRegion, "Links region must be visible for side-rail overflow checks").toBeVisible();
              const linksToggle = linksRegion.getByRole("button", { name: /^Links ·/ });
              await expect(linksToggle, "Links toggle must be visible").toBeVisible();
              await linksToggle.click();
              const linksList = linksRegion.locator(".task-links-list");
              await expect(linksList).toBeVisible();
              await side.evaluate((el) => {
                el.scrollTop = 0;
              });
              const links = linksList.getByRole("link");
              const linkCount = await links.count();
              expect(linkCount, "Expected many task links in the side rail").toBeGreaterThan(20);
              const lastSeedLink = linksList.getByRole("link", { name: "example.test/task-links/side-rail/120" });
              await expect(lastSeedLink).toBeAttached();
              await expect(lastSeedLink, "Last seeded link should begin outside the current viewport").not.toBeInViewport();
              const paneBeforeLinks = await scrollTop(pane);
              const sideAfterExpand = await side.boundingBox();
              const centreAfterExpand = await taskCentre.boundingBox();
              const sideBefore = await scrollTop(side);
              const sideMax = await side.evaluate((el) => Math.max(0, el.scrollHeight - el.clientHeight));
              expect(sideMax, "Task side should overflow after Links expansion").toBeGreaterThan(0);
              const sideBox = await side.boundingBox();
              const paneBox = await pane.boundingBox();
              expect(sideBox, "Task side bounds must be measurable for pointer checks").not.toBeNull();
              expect(paneBox, "Pane bounds must be measurable for pointer checks").not.toBeNull();
              const targetX = sideBox!.x + Math.min(sideBox!.width - 16, Math.max(16, sideBox!.width / 2));
              const visibleTop = Math.max(sideBox!.y + 16, paneBox!.y + 16);
              const visibleBottom = Math.min(sideBox!.y + sideBox!.height - 16, paneBox!.y + paneBox!.height - 16);
              const targetY = visibleTop + Math.max(0, (visibleBottom - visibleTop) / 2);
              await page.mouse.move(targetX, targetY);
              await page.mouse.wheel(0, 700);
              await expect.poll(() => scrollTop(side), {
                timeout: 12_000,
                message: "Task side should scroll independently",
              }).toBeGreaterThan(sideBefore);
              expect(await scrollTop(pane), "Task side wheel should not move pane").toBe(paneBeforeLinks);
              await wheelToBottom(side);
              await expect(lastSeedLink, "Last seeded link should be visible after side scrolling").toBeInViewport();
              const sideAtBottom = await scrollTop(side);
              await page.mouse.move(targetX, targetY);
              await page.mouse.wheel(0, 900);
              expect(await scrollTop(side), "Task side should stay at boundary after extra wheel").toBe(sideAtBottom);
              expect(await scrollTop(pane), "Boundary wheel should not move pane").toBe(paneBeforeLinks);
              expect(sideAfterExpand, "Task side bounds should remain measurable after Links expansion").not.toBeNull();
              expect(centreAfterExpand, "Task centre bounds should remain measurable after Links expansion").not.toBeNull();
              const sideAfterScroll = await side.boundingBox();
              const centreAfterScroll = await taskCentre.boundingBox();
              expect(sideAfterScroll, "Task side bounds should remain measurable after scrolling").not.toBeNull();
              expect(centreAfterScroll, "Task centre bounds should remain measurable after scrolling").not.toBeNull();
              expect(sideAfterScroll, "Task side frame must stay anchored while it scrolls").toEqual(sideAfterExpand);
              expect(centreAfterScroll, "Task centre frame must stay anchored while side scrolls").toEqual(centreAfterExpand);
              await assertStationaryFrame(page, "Task side links rail");
              await wheelToTop(side);
              await expect.poll(() => scrollTop(side), { timeout: 12_000 }).toBe(0);
              expect(await scrollTop(pane), "Task side reset should not move pane").toBe(paneBeforeLinks);
              await linksToggle.click();
              await expect(linksList).not.toBeVisible();
              const sideFitBefore = await scrollTop(side);
              await page.mouse.move(targetX, targetY);
              await page.mouse.wheel(0, 700);
              expect(await scrollTop(side), "Collapsed links should keep side fixed").toBe(sideFitBefore);
            }

            await page.goto(`${server.baseUrl}/runs`);
            await expect(page.getByRole("navigation", { name: "Show runs" })).toBeVisible();
            await assertPaneScrolls(page, "Runs list", isPhone);

            await page.goto(`${server.baseUrl}/runs/${runId}?view=raw`);
            await expect(page.getByRole("link", { name: "Raw log", exact: true })).toHaveAttribute("aria-current", "true");
            const rawLog = page.locator('[role="log"]');
            await expect(rawLog).toBeVisible();
            await expect.poll(() => rawLog.locator(".ev").count(), {
              timeout: 12_000,
              message: "Run raw log should load entries before scroll measurements",
            }).toBe(300);
            const runPane = page.getByTestId("workspace-pane");
            const runMax = await runPane.evaluate((el) => Math.max(0, el.scrollHeight - el.clientHeight));
            expect(runMax, "Run detail should overflow for raw-log scroll checks").toBeGreaterThan(0);
            const runTop = await scrollTop(runPane);
            await runPane.hover();
            await page.mouse.wheel(0, 600);
            await expect.poll(() => scrollTop(runPane), {
              timeout: 12_000,
              message: "Run detail should scroll when raw log is long",
            }).toBeGreaterThan(runTop);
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
            await expect(page.getByRole("heading", { level: 1, name: /Scroll Skill 1/i })).toBeVisible();
            await assertPaneScrolls(page, "Skill detail", isPhone);

            await page.goto(`${server.baseUrl}/memory/skills`);
            await expect(page.getByRole("heading", { level: 1, name: /Skills/i })).toBeVisible();
            await assertPaneScrolls(page, "Memory skills alias", isPhone);
            if (!isPhone) await page.setViewportSize({ width, height: 520 });
            await page.goto(`${server.baseUrl}/memory/skills/${encodeURIComponent("skills/scroll-skill-01.md")}`);
            await expect(page).toHaveURL(/\/memory\/skills\/skills%2Fscroll-skill-01\.md/);
            const aliasPane = page.getByTestId("workspace-pane");
            const aliasBefore = await scrollTop(aliasPane);
            await expect(page.getByText("long detail line for alias route checks").first()).toBeAttached();
            await expect.poll(() => aliasPane.evaluate((el) => Math.max(0, el.scrollHeight - el.clientHeight)), {
              timeout: 12_000,
              message: "Memory skills alias detail should overflow in the long fixture",
            }).toBeGreaterThan(0);
            await aliasPane.hover();
            await page.mouse.wheel(0, 600);
            await expect.poll(() => scrollTop(aliasPane), {
              timeout: 12_000,
              message: "Memory skills alias detail should scroll when overflowing",
            }).toBeGreaterThan(aliasBefore);
            await assertStationaryFrame(page, "Memory skills alias detail");
            if (!isPhone) await page.setViewportSize({ width, height });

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
              const railMax = await rail.evaluate((el) => Math.max(0, el.scrollHeight - el.clientHeight));
              expect(railMax, "Assistants rail should overflow with seeded threads").toBeGreaterThan(0);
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

test.describe("Phone touch scrolling", () => {
  test.use({ hasTouch: true, isMobile: true, viewport: { width: 360, height: 740 } });

  test("Phone workspace pane scrolls from touch drag", async ({ page }) => {
    test.setTimeout(180_000);
    const server = await startZeroheadServer({ fakeScenario: "text_only" });
    try {
      await page.goto(`${server.baseUrl}/pair#code=${server.pairingCode}`);
      await expect(page.getByText("Create your first company")).toBeVisible();
      const { company } = await rpc<{ company: { id: string } }>(page, "companies.create", {
        name: "Touch Co",
      });
      const { agent } = await rpc<{ agent: { id: string } }>(page, "agents.create", {
        company_id: company.id,
        name: "Tia",
        title: "Scroller",
        adapter: "claude_code",
        adapter_config: { command: FAKE_AGENT_BIN },
      });
      for (let i = 0; i < 32; i += 1) {
        await rpc(page, "tasks.create", {
          company_id: company.id,
          assignee_agent_id: agent.id,
          title: `Touch task ${String(i + 1).padStart(2, "0")}`,
        });
      }

      await openSection(page, true, "Tasks");
      await expect(page.getByRole("heading", { level: 1, name: /tasks/i })).toBeVisible();
      const pane = page.getByTestId("workspace-pane");
      await expect(pane).toBeVisible();
      await pane.evaluate((el) => {
        el.scrollTop = 0;
      });
      const before = await scrollTop(pane);
      await touchScrollPane(page, pane, 260);
      await expect.poll(() => scrollTop(pane), {
        timeout: 12_000,
        message: "Phone pane should scroll from touch drag",
      }).toBeGreaterThan(before);
      await assertStationaryFrame(page, "Phone touch drag");
    } finally {
      await server.stop();
      server.cleanup();
    }
  });
});
