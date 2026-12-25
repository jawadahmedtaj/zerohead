import { HSTS } from "../hosted-app.js";
import { sha256Source } from "./device.js";

/** The page's only style, named by its hash in the page's policy. It has no script. */
export const RETURN_PAGE_STYLE = `
    :root { color-scheme: light dark; font-family: system-ui, -apple-system, sans-serif; }
    body { margin: 0; min-height: 100vh; display: grid; place-items: center; }
    main { max-width: 26rem; padding: 1.5rem; }
    h1 { margin: 0 0 0.5rem; font-size: 1.25rem; }
    p { margin: 0; line-height: 1.5; }
  `;

export type ReturnPage = "sent" | "away" | "gone" | "full";

const WORDS: Record<ReturnPage, [title: string, text: string]> = {
  sent: ["You can close this window", "zerohead has the answer. Go back to it to see whether the app is connected."],
  away: [
    "Your computer is not connected",
    "It gets the answer as soon as it is back. If that takes more than ten minutes, start the sign-in again.",
  ],
  gone: [
    "This page is no longer open",
    "Go back to zerohead. If the app is not connected there, start the sign-in again.",
  ],
  full: ["Your computer could not take the answer", "Go back to zerohead and start the sign-in again."],
};

export function renderReturnPage(page: ReturnPage): string {
  const [title, text] = WORDS[page];
  return `<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
  <title>${title}</title>
  <style>${RETURN_PAGE_STYLE}</style>
</head>
<body>
  <main>
    <h1>${title}</h1>
    <p>${text}</p>
  </main>
</body>
</html>`;
}

/** The address holds the app's one-time code, so nothing keeps the page or passes it on. */
export async function returnPageHeaders(origin: string): Promise<Record<string, string>> {
  return {
    "Content-Type": "text/html; charset=utf-8",
    "Content-Security-Policy": `default-src 'none'; style-src ${await sha256Source(RETURN_PAGE_STYLE)}; base-uri 'none'; form-action 'none'; frame-ancestors 'none'`,
    "Cache-Control": "no-store",
    "Referrer-Policy": "no-referrer",
    "X-Content-Type-Options": "nosniff",
    "X-Frame-Options": "DENY",
    "X-Robots-Tag": "noindex",
    ...(origin.startsWith("https:") ? { "Strict-Transport-Security": HSTS } : {}),
  };
}
