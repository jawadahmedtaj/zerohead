/**
 * An open tab keeps the app it started with. After an update, the files of screens it has not
 * opened yet are gone from the computer, and loading the page again brings the new app.
 */

const RELOADED_KEY = "zerohead.reloaded_at";
/** A second failure this soon means that loading again did not help. */
const RELOAD_AGAIN_AFTER_MS = 60_000;

/** Whether a screen's file did not load, in the words of Chromium, Firefox, Safari and Vite. */
export function isMissingFile(error: unknown): boolean {
  return (
    error instanceof Error &&
    /dynamically imported module|importing a module script failed|unable to preload css|valid javascript mime type/i.test(
      error.message,
    )
  );
}

/** Whether the app's own address answers. The query keeps the service worker from answering. */
export async function appAnswers(): Promise<boolean> {
  try {
    const response = await fetch(`/theme-boot.js?check=${Date.now()}`, {
      cache: "no-store",
      signal: AbortSignal.timeout(5_000),
    });
    return response.ok;
  } catch {
    return false;
  }
}

/** Takes the one automatic reload. False when it was just used, or cannot be remembered. */
export function takeReload(now = Date.now()): boolean {
  try {
    const last = Number(window.sessionStorage.getItem(RELOADED_KEY) ?? 0);
    if (now - last < RELOAD_AGAIN_AFTER_MS) return false;
    window.sessionStorage.setItem(RELOADED_KEY, String(now));
    return true;
  } catch {
    return false;
  }
}

/** Whether this page runs the app the address serves now. False when that cannot be told. */
export async function pageIsNewest(): Promise<boolean> {
  const running = document.querySelector('script[type="module"][src]')?.getAttribute("src");
  if (!running) return false;
  try {
    const response = await fetch(`/?check=${Date.now()}`, {
      cache: "no-store",
      signal: AbortSignal.timeout(5_000),
    });
    return response.ok && (await response.text()).includes(`"${running}"`);
  } catch {
    return false;
  }
}
