import { expect, test, type Locator, type Page } from "@playwright/test";
import { installLoopbackConnectCspSimulation } from "./connectCsp";
import {
  APPEARANCES,
  VIEWPORTS,
  assertScreenLayout,
  createAgent,
  ensureScreenshotDirs,
  openNewTaskForm,
  rpc,
  saveScreenshot,
  setAppearance,
  watchPage,
  onlyCompany,
} from "./helpers";
import { FAKE_AGENT_BIN, startZeroheadServer, type RunningServer } from "./server";

/**
 * The ticket, the app's one dialog (DESIGN.md, "Dialogs"): a confirm, an approval, a delete and a
 * long form in both designs and themes, on a computer and a phone, under the hosted app's policy.
 */

/** The stub and its buttons are in the window, under the part that scrolls. */
async function assertStubInView(page: Page, dialog: Locator, name: string) {
  const window = page.viewportSize()!;
  const stub = (await dialog.locator(".tk-stub").boundingBox())!;
  expect(stub.y, `${name}: the stub starts in the window`).toBeGreaterThan(0);
  expect(stub.y + stub.height, `${name}: the stub ends in the window`).toBeLessThanOrEqual(window.height);
  const top = (await dialog.locator(".tk-top").boundingBox())!;
  expect(top.y, `${name}: the picture starts in the window`).toBeGreaterThanOrEqual(0);
  expect(top.y + top.height, `${name}: the two halves meet`).toBeLessThanOrEqual(stub.y + 2);
  for (const button of await dialog.locator(".tk-stub").getByRole("button").all()) {
    const box = (await button.boundingBox())!;
    expect(box.x, `${name}: a button inside its stub`).toBeGreaterThanOrEqual(stub.x);
    expect(box.x + box.width, `${name}: a button inside its stub`).toBeLessThanOrEqual(stub.x + stub.width);
  }
}

for (const vp of VIEWPORTS) {
  test(`a confirm, an approval, a delete and a long form are tickets, at ${vp.name}`, async ({ browser }) => {
    test.setTimeout(300_000);
    ensureScreenshotDirs();
    let server: RunningServer | null = null;
    const context = await browser.newContext({
      viewport: { width: vp.width, height: vp.height },
      reducedMotion: "reduce",
    });
    const page = await context.newPage();
    const watch = watchPage(page);
    try {
      server = await startZeroheadServer({ fakeScenario: "hire" });
      const { baseUrl } = server;
      watch.setAllowedHost(new URL(baseUrl).host);
      const csp = await installLoopbackConnectCspSimulation(page, server.webDir, baseUrl);
      await page.goto(`${baseUrl}/pair#code=${server.pairingCode}`);
      await onlyCompany(page);
      await page.getByLabel("Company name").fill("Acme Robotics");
      await page.getByRole("button", { name: "Create company" }).click();
      await expect(page.getByRole("heading", { level: 1, name: "All quiet." })).toBeVisible();
      const company_id = await page.evaluate(() => localStorage.getItem("zerohead.active_company_id"));
      const ada = await createAgent(page, { name: "Ada", title: "Engineer", command: FAKE_AGENT_BIN });
      await rpc(page, "tasks.create", { company_id, title: "Grow the team", assignee_agent_id: ada });
      const { routine } = await rpc<{ routine: { id: string } }>(page, "routines.create", {
        company_id,
        title: "Morning inbox check",
        instructions: "Read new support email.",
        agent_id: ada,
        schedule: { kind: "daily", at: "09:00" },
        time_zone: "UTC",
      });
      await rpc(page, "budgets.set", {
        company_id,
        scope: "company",
        limit_e7: 400_000_000,
        warn_percent: 80,
        hard_stop: true,
        reservation_e7: 5_000_000,
      });
      await expect(page.getByRole("heading", { level: 1 })).toHaveText("One thing needs you.", {
        timeout: 30_000,
      });

      for (const look of APPEARANCES) {
        await setAppearance(page, look);
        const check = async (dialog: Locator, name: string, focused: Locator) => {
          const full = `${name}-${look.design}-${look.theme}-${vp.name}`;
          await expect(dialog).toBeVisible();
          await expect(focused, `${full}: where the focus starts`).toBeFocused();
          await assertScreenLayout(page, full, vp);
          await assertStubInView(page, dialog, full);
          await csp.assertNoCspViolations(full);
          await saveScreenshot(page, `dialog-${full}.png`);
        };

        // A question that starts something.
        await page.goto(`${baseUrl}/routines/${routine.id}`);
        await page.getByRole("button", { name: "Run now" }).click();
        const confirm = page.getByRole("dialog", { name: "Give Ada this task now?" });
        await check(confirm, "confirm", confirm.getByRole("button", { name: "Go back" }));
        // Enter goes back, and the focus returns to what opened it.
        await page.keyboard.press("Enter");
        await expect(confirm).toBeHidden();
        await expect(page.getByRole("button", { name: "Run now" })).toBeFocused();

        // A question that removes something: the calm picture and no filled button.
        await page.getByRole("button", { name: "Delete", exact: true }).click();
        const remove = page.getByRole("dialog", { name: 'Delete "Morning inbox check"?' });
        await check(remove, "delete", remove.getByRole("button", { name: "Go back" }));
        await expect(remove).toHaveAttribute("data-tone", "calm");
        await expect(remove.locator(".btn-main")).toHaveCount(0);
        await page.keyboard.press("Escape");
        await expect(remove).toBeHidden();

        // An approval, with its facts.
        await page.goto(baseUrl);
        await page.getByRole("region", { name: "What needs you" }).getByRole("button", { name: "Approve" }).click();
        const approve = page.getByRole("dialog", { name: "Hire Bo" });
        await expect(approve.getByTestId("hire-request")).toContainText("Tester");
        await expect(approve).toHaveAccessibleDescription("Approve this request? Ada asks to hire an agent");
        await check(approve, "approve", approve.getByRole("button", { name: "Not now" }));
        await approve.getByRole("button", { name: "Not now" }).click();
        await expect(approve).toBeHidden();

        // What removing a budget does is in view above the button that does it.
        await page.goto(`${baseUrl}/budgets`);
        await page.getByRole("main").getByRole("button", { name: "Change budget" }).first().click();
        const budget = page.getByRole("dialog", { name: "Change budget: company" });
        await budget.getByRole("button", { name: "Remove budget" }).click();
        const does = budget.getByText("This removes the monthly limit");
        await expect(budget.getByRole("button", { name: "Keep budget" })).toBeFocused();
        await expect(does).toBeInViewport({ ratio: 1 });
        const said = (await does.boundingBox())!;
        const scroller = (await budget.locator(".tk-body").boundingBox())!;
        expect(said.y + said.height).toBeLessThanOrEqual(scroller.y + scroller.height - 20);
        await assertStubInView(page, budget, "removing a budget");
        await page.keyboard.press("Escape");
        await expect(budget).toBeHidden();

        // A long form: its fields scroll and its buttons do not.
        await page.goto(`${baseUrl}/tasks`);
        await openNewTaskForm(page);
        const form = page.getByRole("dialog");
        await check(form, "form", form.getByLabel("Title", { exact: true }));
        await form.getByText("More options").click();
        await form.locator(".tk-body").evaluate((el) => el.scrollTo(0, el.scrollHeight));
        await expect(form.getByLabel("Priority")).toBeVisible();
        await assertStubInView(page, form, "the form, scrolled to its end");
        await assertScreenLayout(page, "the form, scrolled to its end", vp);

        // The whole line of a choice opens it, and the keyboard picks from it.
        const priority = form.getByLabel("Priority");
        const listOpen = () => priority.evaluate((select) => select.matches(":open"));
        await form.getByText("Priority", { exact: true }).click();
        await expect.poll(listOpen).toBe(true);
        // Esc closes the list and not the form.
        await page.keyboard.press("Escape");
        await expect.poll(listOpen).toBe(false);
        await expect(form).toBeVisible();
        await form.getByText("Priority", { exact: true }).click();
        await expect.poll(listOpen).toBe(true);
        await page.keyboard.press("ArrowUp");
        await page.keyboard.press("Enter");
        await expect(priority).toHaveValue("high");
        await form.getByRole("button", { name: "Cancel" }).click();
        await expect(form).toBeHidden();
      }

      // A short window, as with a keyboard open: the picture gives way and the stub stays.
      await page.setViewportSize({ width: vp.width, height: 400 });
      await page.goto(`${baseUrl}/tasks`);
      await openNewTaskForm(page);
      const short = page.getByRole("dialog");
      await expect(short.locator(".tk-sky")).toBeHidden();
      await assertStubInView(page, short, "a short window");
      await short.getByLabel("Title", { exact: true }).fill("Sent with Enter");
      await csp.assertNoCspViolations("a short window");
      await page.keyboard.press("Enter");
      await expect(short).toBeHidden();
      await expect(page.getByRole("main")).toContainText("Sent with Enter");
      watch.assertClean();
    } finally {
      await context.close();
      await server?.stop();
      server?.cleanup();
    }
  });
}
