import { expect, test, type Locator, type Page } from "@playwright/test";
import { encodeWav16kMono } from "../src/lib/wavEncode";
import { installLoopbackConnectCspSimulation } from "./connectCsp";
import { assertNothingCut, assertTouch, box, pane } from "./chatChecks";
import { createAgent, openNewTaskForm, VIEWPORTS, onlyCompany } from "./helpers";
import { FAKE_AGENT_BIN, startZeroheadServer } from "./server";

// Generate actual decodable media without touching the system clipboard, camera or microphone.
async function fixtures(page: Page) {
  const { png, webm } = await page.evaluate(async () => {
    const canvas = document.createElement("canvas");
    canvas.width = canvas.height = 32;
    const context = canvas.getContext("2d")!;
    const stream = canvas.captureStream(10);
    const recorder = new MediaRecorder(stream, { mimeType: "video/webm;codecs=vp8" });
    const video = new Promise<Blob>((resolve) => { recorder.ondataavailable = (e) => resolve(e.data); });
    recorder.start();
    for (let i = 0; i < 4; i++) {
      context.fillRect(i * 8, 0, 8, 32);
      await new Promise((resolve) => setTimeout(resolve, 110));
    }
    recorder.stop();
    const clip = await video;
    stream.getTracks().forEach((track) => track.stop());
    const image = await new Promise<Blob>((resolve) => canvas.toBlob((blob) => resolve(blob!)));
    return {
      png: Array.from(new Uint8Array(await image.arrayBuffer())),
      webm: Array.from(new Uint8Array(await clip.arrayBuffer())),
    };
  });
  return {
    image: { name: "image.png", type: "image/png", bytes: png },
    video: { name: "clip.webm", type: "video/webm", bytes: webm },
    audio: { name: "memo.wav", type: "audio/wav",
      bytes: Array.from(new Uint8Array(encodeWav16kMono([new Float32Array(4000)], 16000))) },
  };
}

type MediaFile = { name: string; type: string; bytes: number[] };

async function transfer(target: Locator, action: "paste" | "drop", ...files: MediaFile[]) {
  await target.focus();
  expect(await target.evaluate((element, { action, files }) => {
    const data = new DataTransfer();
    for (const file of files) data.items.add(new File([new Uint8Array(file.bytes)], file.name, { type: file.type }));
    const init = { bubbles: true, cancelable: true };
    const event = action === "paste"
      ? new ClipboardEvent("paste", { ...init, clipboardData: data })
      : new DragEvent("drop", { ...init, dataTransfer: data });
    return element.dispatchEvent(event);
  }, { action, files })).toBe(false);
}

async function play(player: Locator) {
  await player.scrollIntoViewIfNeeded();
  await expect(player).toHaveAttribute("src", /^blob:/);
  await player.evaluate(async (el: HTMLAudioElement) => {
    el.muted = true;
    await el.play();
  });
  await expect.poll(() => player.evaluate((el: HTMLAudioElement) => el.currentTime)).toBeGreaterThan(0);
}

async function checkLayout(page: Page) {
  expect(await page.evaluate(() => {
    const targets = document.querySelectorAll(".media-uploads button, .media-tile button, .media-filters button, .attachment-gallery button");
    return {
      overflow: document.documentElement.scrollWidth > innerWidth,
      small: Array.from(targets).filter((t) => {
        const { width, height } = t.getBoundingClientRect();
        return width && height && (width < 44 || height < 44);
      }).map((t) => t.getAttribute("aria-label") || t.textContent),
    };
  })).toEqual({ overflow: false, small: [] });
}

for (const design of ["classic", "alpine"]) {
  for (const theme of ["light", "dark"] as const) {
    for (const viewport of VIEWPORTS) {
      test(`Clipboard media under Connect CSP · ${design} ${theme} ${viewport.name}`, async ({ page }) => {
        const server = await startZeroheadServer({ fakeScenario: "text_only" });
        try {
          const csp = await installLoopbackConnectCspSimulation(page, server.webDir, server.baseUrl);
          await page.setViewportSize({ width: viewport.width, height: viewport.height });
          await page.emulateMedia({ colorScheme: theme, reducedMotion: "reduce" });
          await page.addInitScript(({ design, theme }) => {
            localStorage.setItem("zerohead.design", design);
            localStorage.setItem("zerohead.theme", theme);
          }, { design, theme });
          await page.goto(server.baseUrl + "/pair");
          await page.getByLabel("Pairing code").fill(server.pairingCode);
          await page.getByLabel("Pairing code").press("Enter");
          await onlyCompany(page);
          await page.getByLabel("Company name").fill("Studio");
          await page.getByRole("button", { name: "Create company" }).click();
          await expect(page.getByRole("heading", { name: "All quiet." })).toBeVisible();
          await csp.assertNoCspViolations("pairing");
          const { image, video, audio } = await fixtures(page);
          await page.goto(server.baseUrl + "/tasks");
          await openNewTaskForm(page, "Check the recording");
          const sheet = page.getByRole("dialog", { name: "New task" });
          await transfer(sheet.getByLabel("Title", { exact: true }), "paste", image);
          await transfer(sheet.getByLabel("Description", { exact: true }), "paste", audio, video);
          await expect(sheet.getByRole("button", { name: /^Remove / })).toHaveCount(3);
          await checkLayout(page);
          await sheet.getByRole("button", { name: "Create task" }).click();
          await page.locator(".task-row").filter({ hasText: "Check the recording" }).click();
          const task = page.getByRole("region", { name: "Task attachments" });
          await task.scrollIntoViewIfNeeded();
          await expect(task.locator("img")).toHaveCount(1);
          // Cards load as they enter view, and on a phone the video is below the fold.
          await task.getByText("clip.webm", { exact: true }).scrollIntoViewIfNeeded();
          await expect(task.locator("video[controls]")).toHaveCount(1);
          await task.getByText("memo.wav", { exact: true }).scrollIntoViewIfNeeded();
          await play(task.locator("audio[controls]"));
          await transfer(task, "paste", { ...audio, name: "revision.wav" });
          await expect(task.getByText("revision.wav", { exact: true })).toBeVisible();
          const comment = page.getByLabel("Write a comment on this task");
          await transfer(comment, "paste", image, audio, video);
          await comment.fill("Listen for the edit");
          await page.getByRole("button", { name: "Send the comment" }).click();
          await expect(comment).toHaveValue("");
          await page.locator("summary").filter({ hasText: /^Details$/ }).click();
          const comments = page.getByRole("region", { name: "Comments" });
          await comments.scrollIntoViewIfNeeded();
          await expect(comments.locator("img, video[controls], audio[controls]")).toHaveCount(3);
          await expect(task.locator(".attachment-title")).toHaveCount(4);
          await checkLayout(page);
          await csp.assertNoCspViolations("tasks and comments");

          // The message box of a bot's chat: pasted, dropped and picked files, and no words.
          const ada = await createAgent(page, { name: "Ada", title: "Editor", command: FAKE_AGENT_BIN });
          await page.goto(`${server.baseUrl}/chats/${ada}`);
          const message = box(page);
          await expect(message).toBeEnabled();
          const checkChat = async (name: string) => {
            await checkLayout(page);
            await assertNothingCut(page, name);
            if (viewport.isPhone) await assertTouch(page, name);
          };
          await transfer(message, "paste", audio);
          await transfer(message, "drop", video);
          await page.getByLabel("Files to add").setInputFiles({
            name: "still.png", mimeType: image.type, buffer: Buffer.from(image.bytes),
          });
          const chips = page.getByRole("list", { name: "Goes with your message" });
          await expect(chips.getByRole("listitem")).toHaveText([/^memo\.wav/, /^clip\.webm/, /^still\.png/]);
          await checkChat("files in the message box");
          await page.getByRole("button", { name: "Send", exact: true }).click();
          await expect(chips).toHaveCount(0);
          const owner = page.locator(".chat-mine");
          await expect(owner.locator(".attachment-title")).toHaveCount(3);
          await expect(pane(page).getByText("Hello from the fake agent.").filter({ visible: true })).toHaveCount(1);
          // The stream scrolls to the latest reply and cards load as they enter view.
          await owner.getByText("still.png", { exact: true }).scrollIntoViewIfNeeded();
          await expect(owner.locator("img")).toHaveCount(1);
          await owner.getByText("clip.webm", { exact: true }).scrollIntoViewIfNeeded();
          await expect(owner.locator("video[controls]")).toHaveCount(1);
          await owner.getByText("memo.wav", { exact: true }).scrollIntoViewIfNeeded();
          await play(owner.locator("audio[controls]"));
          await checkChat("a message of files only");
          await csp.assertNoCspViolations("new media-only chat");

          await page.goto(server.baseUrl + "/media");
          await page.getByRole("button", { name: "Audio", exact: true }).click();
          // The task's own two, the one of its comment and the one of the chat, which is the company's too.
          await expect(page.locator(".media-tile")).toHaveCount(4);
          await expect(page.locator(".media-tile").filter({ hasText: "memo.wav" })).toHaveCount(3);
          await play(page.locator(".media-tile audio[controls]").first());
          await checkLayout(page);
          await page.getByRole("button", { name: "Open audio: revision.wav" }).click();
          await play(page.getByRole("dialog").locator("audio[controls]"));
          await csp.assertNoCspViolations("media library and preview");
        } finally {
          await server.stop();
          server.cleanup();
        }
      });
    }
  }
}
