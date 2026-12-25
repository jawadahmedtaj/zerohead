import { execFileSync, spawn } from "node:child_process";
import path from "node:path";
import { expect, test, type Page } from "@playwright/test";
import { APPEARANCES, assertScreenLayout, ensureScreenshotDirs, onlyCompany, saveScreenshot, setAppearance, VIEWPORTS, watchPage } from "./helpers";
import { REPO_ROOT, startZeroheadServer, type RunningServer } from "./server";

/**
 * Signing in to an app with a real zerohead server (built with `--features test-app-sign-in`) and
 * the stand-in for the app (`app_standin`), both on loopback. How every screen looks is in
 * `app-sign-in.spec.ts`, which answers the socket itself. Here both sides have to mean the same.
 */

const STANDIN = path.join(REPO_ROOT, "target", "debug", "examples", `app_standin${process.platform === "win32" ? ".exe" : ""}`);

async function startApp() {
  const env = { ...process.env, CARGO_BUILD_JOBS: "4", TMPDIR: "/tmp" };
  for (const args of [
    ["-p", "zerohead-connectors", "--features", "test-support", "--example", "app_standin"],
    ["-p", "zerohead", "--features", "test-app-sign-in", "-p", "zerohead-fake-agent"],
  ]) {
    execFileSync("cargo", ["build", ...args], { cwd: REPO_ROOT, stdio: "inherit", env });
  }
  const child = spawn(STANDIN, { stdio: ["ignore", "pipe", "inherit"] });
  const said = await new Promise<string>((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error("app_standin did not start")), 20_000);
    let text = "";
    child.stdout.on("data", (chunk: Buffer) => {
      text += chunk.toString("utf8");
      if (!/^CONTROL .*\n/m.test(text)) return;
      clearTimeout(timer);
      resolve(text);
    });
    child.once("exit", () => reject(new Error("app_standin exited early")));
  });
  const at = (name: string) => new RegExp(`^${name} (.*)$`, "m").exec(said)![1]!.trim();
  return {
    url: at("LISTENING"),
    async tell(what: string): Promise<string> {
      const answer = await fetch(`${at("CONTROL")}/${what}`, { method: "POST" });
      expect(answer.ok, what).toBe(true);
      return await answer.text();
    },
    stop: () => void child.kill("SIGKILL"),
  };
}

const sheet = (page: Page) => page.getByRole("dialog");

/** Follows the link of the dialog. The app agrees at once and sends the window back to zerohead. */
async function agree(page: Page) {
  const [there] = await Promise.all([
    page.context().waitForEvent("page"),
    sheet(page).getByRole("link", { name: "Sign in to Linear" }).click(),
  ]);
  await expect(there.getByRole("heading", { name: "You can close this window" })).toBeVisible();
  await there.close();
  await expect(sheet(page).getByRole("heading", { name: "Linear is connected" })).toBeVisible();
}

test("an app is signed in to, used, signed out, signed in to again and removed, with a real server", async ({ browser }) => {
  test.setTimeout(900_000);
  ensureScreenshotDirs();
  const desktop = VIEWPORTS.find((v) => !v.isPhone)!;
  const app = await startApp();
  let server: RunningServer | null = null;
  const context = await browser.newContext({ viewport: { width: desktop.width, height: desktop.height }, reducedMotion: "reduce" });
  try {
    server = await startZeroheadServer({ env: { ZEROHEAD_TEST_APP_SIGN_IN_URL: app.url } });
    const page = await context.newPage();
    page.setDefaultTimeout(20_000);
    const watch = watchPage(page);
    watch.setAllowedHost(new URL(server.baseUrl).host);
    const heard: string[] = [];
    page.on("websocket", (socket) => socket.on("framereceived", (frame) => heard.push(String(frame.payload))));
    const picture = async (name: string) => {
      for (const look of APPEARANCES) {
        await setAppearance(page, look);
        await assertScreenLayout(page, `${name}-${look.design}-${look.theme}`, desktop);
        await saveScreenshot(page, `app-sign-in-server-${name}-${look.design}-${look.theme}.png`);
      }
    };

    await page.goto(`${server.baseUrl}/pair#code=${server.pairingCode}`);
    await onlyCompany(page);
    await page.getByLabel("Company name").fill("Fieldnotes");
    await page.getByRole("button", { name: "Create company" }).click();
    await expect(page.getByRole("heading", { name: "All quiet." })).toBeVisible();

    // ---- From the list, through the app's own page, to a connected app ----
    await page.goto(`${server.baseUrl}/connectors`);
    await page.getByRole("list", { name: "Apps to connect" }).getByRole("button", { name: "Linear", exact: true }).click();
    await expect(sheet(page).getByText("Create and change issues, after asking you.")).toBeVisible();
    await agree(page);
    await expect(sheet(page).getByText("They ask you before they change anything.")).toBeVisible();
    await sheet(page).getByRole("link", { name: "Change this" }).click();
    await expect(page.getByTestId("app-state")).toHaveText("Connected.");

    // ---- Its tools: reading is free, everything else asks first ----
    await page.getByRole("button", { name: "Show the list" }).click();
    const reading = page.getByTestId("connector-tools-read");
    await expect(reading.getByTestId("connector-tool")).toHaveCount(2);
    const asks = (tool: string) => page.getByRole("switch", { name: `Needs my approval: ${tool}` });
    const on = (tool: string) => page.getByRole("switch", { name: `Enable ${tool}` });
    await expect(asks("list_issues")).not.toBeChecked();
    await expect(page.getByTestId("connector-tools-write").getByTestId("connector-tool")).toHaveCount(1);
    await expect(asks("save_issue")).toBeChecked();
    await expect(on("save_issue")).toBeChecked();
    await picture("tools");

    // ---- What the app adds later is off until the owner allows it, also when it only reads ----
    await expect(page.getByText("Off until you allow it")).toBeVisible();
    await app.tell("add-a-tool");
    await page.getByRole("button", { name: "Load the list again" }).click();
    await expect(on("read_everything")).not.toBeChecked();
    await expect(asks("read_everything")).toBeChecked();
    await expect(on("list_issues")).toBeChecked();
    await picture("new-tool");

    // ---- The app ended the sign-in ----
    await app.tell("sign-out");
    await page.getByRole("button", { name: "Load the list again" }).click();
    await expect(page.getByTestId("app-state")).toHaveText("Signed out.");
    await picture("signed-out");
    await page.goto(`${server.baseUrl}/connectors`);
    const connected = page.getByRole("list", { name: "Connected apps" });
    await expect(connected.getByText("Signed out. Your bots cannot use it.")).toBeVisible();

    // ---- Signed in to again: the same connection, and the owner's choices stay ----
    await connected.getByRole("button", { name: "Sign in to Linear again" }).click();
    await agree(page);
    await sheet(page).getByRole("button", { name: "Done" }).click();
    await expect(connected.getByRole("listitem")).toHaveCount(1);
    await connected.getByRole("link", { name: "Linear" }).click();
    await expect(page.getByTestId("app-state")).toHaveText("Connected.");
    await page.getByRole("button", { name: "Show the list" }).click();
    await expect(on("read_everything")).not.toBeChecked();

    // ---- Removed, here and at the app ----
    await page.getByRole("button", { name: "Remove", exact: true }).click();
    await sheet(page).getByRole("button", { name: "Remove Linear" }).click();
    await expect(page).toHaveURL(/\/connectors$/);
    await expect(page.getByRole("list", { name: "Connected apps" })).toHaveCount(0);
    await expect.poll(() => app.tell("renewable")).toBe("0");

    expect(heard.join("\n")).not.toMatch(/standin-(access|refresh|code)/);
    watch.assertClean();
  } finally {
    await context.close();
    await server?.stop();
    server?.cleanup();
    app.stop();
  }
});
