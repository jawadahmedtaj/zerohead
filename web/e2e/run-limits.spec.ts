import { test, expect } from "@playwright/test";
import { DatabaseSync } from "node:sqlite";
import path from "node:path";
import { APPEARANCES, VIEWPORTS, createAgent, rpc, saveViewport, setAppearance, watchPage, onlyCompany } from "./helpers";
import { FAKE_AGENT_BIN, startZeroheadServer } from "./server";
import { installLoopbackConnectCspSimulation } from "./connectCsp";

for (const vp of VIEWPORTS) {
  for (const look of APPEARANCES) {
    const name = `${look.design}-${look.theme}-${vp.width}`;
    test(`approve a routine and continue the waiting work · ${name}`, async ({ browser }) => {
      test.setTimeout(90_000);
      const server = await startZeroheadServer({ fakeScenario: "ask_routine" });
      const context = await browser.newContext({ viewport: { width: vp.width, height: vp.height }, reducedMotion: "reduce" });
      try {
        const page = await context.newPage();
        const watch = watchPage(page);
        watch.setAllowedHost(new URL(server.baseUrl).host);
        const csp = await installLoopbackConnectCspSimulation(page, server.webDir, server.baseUrl);
        await page.goto(`${server.baseUrl}/pair#code=${server.pairingCode}`);
        await onlyCompany(page);
        await page.getByLabel("Company name").fill("Northwind");
        await page.getByRole("button", { name: "Create company" }).click();
        await expect(page.getByRole("heading", { level: 1, name: "All quiet." })).toBeVisible();
        await setAppearance(page, look);
        const company_id = await page.evaluate(() => localStorage.getItem("zerohead.active_company_id")!);
        const agent = await createAgent(page, { name: "Ada", title: "Support lead", command: FAKE_AGENT_BIN });
        await rpc(page, "tasks.create", { company_id, title: "Review support requests", assignee_agent_id: agent });
        await page.goto(server.baseUrl);
        await page.getByRole("region", { name: "What needs you" }).getByRole("button", { name: "Approve" }).click();
        const ticket = page.getByRole("dialog", { name: "New routine for Ada" });
        await expect(ticket).toContainText("Every day at 09:00 (UTC)");
        await expect(ticket.getByRole("button", { name: "Not now" })).toBeFocused();
        await saveViewport(page, `approval-${name}.png`);
        // Activation belongs to the chat packages. Only set up the counter;
        // the decision itself must hold its input and write the Inbox item.
        const db = new DatabaseSync(path.join(server.homeDir, "companies", company_id, "company.sqlite"));
        try {
          db.exec("PRAGMA busy_timeout=10000");
          expect(db.prepare("UPDATE roots SET bounded=1, used=12 WHERE id IN (SELECT root_id FROM automation_requests)").run().changes).toBe(1);
        } finally {
          db.close();
        }
        await ticket.getByRole("button", { name: "Confirm approval" }).click();
        await expect(ticket).toBeHidden();
        await expect.poll(async () => (await rpc<{ routines: unknown[] }>(page, "routines.list", { company_id })).routines.length).toBe(1);
        await page.goto(`${server.baseUrl}/inbox`);
        const needs = page.getByTestId("inbox-needs-list");
        await expect(needs).toContainText("Work paused after 12 runs.");
        await expect(needs).toContainText("Ada");
        await expect(needs).toContainText("Review support requests");
        const resume = needs.getByRole("button", { name: "Continue", exact: true });
        await expect(resume).toBeInViewport();
        await saveViewport(page, `limit-${name}.png`);
        await resume.click();
        await expect(page.getByText("Allowed 12 more runs.")).toBeVisible();
        await expect(resume).toHaveCount(0);
        await saveViewport(page, `continued-${name}.png`);
        await csp.assertNoCspViolations(name);
        watch.assertClean();
      } finally {
        await context.close();
        await server.stop();
        server.cleanup();
      }
    });
  }
}
