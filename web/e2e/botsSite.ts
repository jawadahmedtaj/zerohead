import fs from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { expect, type Page } from "@playwright/test";
import { build } from "vite";

const TYPES: Record<string, string> = {
  ".html": "text/html",
  ".js": "text/javascript",
  ".css": "text/css",
  ".svg": "image/svg+xml",
  ".webp": "image/webp",
  ".woff2": "font/woff2",
};

export interface BotsSite {
  /** The folder with the page's `index.html`, for the policy (`connectCsp.ts`). */
  pageDir: string;
  baseUrl: string;
  open: (page: Page, query: string) => Promise<void>;
  close: () => void;
}

/** Builds the test page of the parts of Chats and serves it. It needs no zerohead server. */
export async function serveBotsSite(): Promise<BotsSite> {
  const site = fs.mkdtempSync(path.join(os.tmpdir(), "zerohead-bots-page-"));
  await build({
    configFile: fileURLToPath(new URL("bots/vite.config.ts", import.meta.url)),
    build: { outDir: site, emptyOutDir: true },
    logLevel: "error",
  });
  const server = http.createServer((request, response) => {
    const name = decodeURIComponent(new URL(request.url!, "http://localhost").pathname);
    const file = path.join(site, name.endsWith("/") ? `${name}index.html` : name);
    if (!file.startsWith(site) || !fs.existsSync(file)) {
      response.writeHead(404).end();
      return;
    }
    response.writeHead(200, { "content-type": TYPES[path.extname(file)] ?? "application/octet-stream" });
    fs.createReadStream(file).pipe(response);
  });
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
  const baseUrl = `http://127.0.0.1:${(server.address() as { port: number }).port}`;
  return {
    pageDir: path.join(site, "e2e/bots"),
    baseUrl,
    async open(page, query) {
      // A font that still loads would count as a failed request once the page is left.
      await page.evaluate(() => document.fonts.ready.then(() => undefined));
      await page.goto(`${baseUrl}/e2e/bots/?${query}`);
      // Not by its role: an open sheet hides the page behind it from the accessibility tree.
      await expect(page.locator(".page")).toBeVisible();
      await page.evaluate(() => document.fonts.ready);
    },
    close() {
      server.close();
      fs.rmSync(site, { recursive: true, force: true });
    },
  };
}

/** As a browser that enlarges only text: every size is read before any is changed. */
export async function doubleText(page: Page): Promise<void> {
  await page.evaluate(() => {
    const all = [...document.querySelectorAll<HTMLElement>("body *")].map((el) => [el, parseFloat(getComputedStyle(el).fontSize)] as const);
    for (const [el, size] of all) if (!(el instanceof SVGElement)) el.style.fontSize = `${size * 2}px`;
  });
}
