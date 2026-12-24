import { expect, type Locator, type Page } from "@playwright/test";

/* What every browser test of a conversation asks and does: places on the screen, a real wheel and real touches. */

export const pane = (page: Page) => page.getByRole("region", { name: /^Messages with/ });
/** The message box. In the app its field also has the menu of `/`, which gives it another role. */
export const box = (page: Page) => {
  const name = { name: /^(Message|Write in this thread)/ };
  return page.getByRole("textbox", name).or(page.getByRole("combobox", name));
};
export const jump = (page: Page) => page.locator(".chat-jump");
export const entry = (page: Page, seq: number) => page.locator(`[data-seq="${seq}"]`);
export const fromEnd = (page: Page) => pane(page).evaluate((el) => el.scrollHeight - el.clientHeight - el.scrollTop);
export const top = async (el: Locator) => (await el.boundingBox())!.y;

/** Two frames: the layout, its observers, and what they changed. */
export const settle = (page: Page) =>
  page.evaluate(() => new Promise<void>((done) => requestAnimationFrame(() => requestAnimationFrame(() => done()))));

/** The first entry that begins in view, by number and place: the line being read. */
export const reading = (page: Page) =>
  pane(page).evaluate((el) => {
    const area = el.getBoundingClientRect();
    const seen = [...el.querySelectorAll<HTMLElement>("[data-seq]")].find((e) => e.getBoundingClientRect().top >= area.top)!;
    return { seq: Number(seen.dataset.seq), y: seen.getBoundingClientRect().top };
  });

/** Turns the wheel up until `done`, as fast as a person does. */
export async function wheelBack(page: Page, done: () => Promise<boolean>, step = -400, turns = 200): Promise<void> {
  await pane(page).hover();
  for (let i = 0; i < turns && !(await done()); i++) {
    await page.mouse.wheel(0, step);
    await page.waitForTimeout(30);
  }
  expect(await done()).toBe(true);
  // The wheel may still be moving the page.
  await expect.poll(async () => {
    const before = await pane(page).evaluate((el) => el.scrollTop);
    await page.waitForTimeout(120);
    return (await pane(page).evaluate((el) => el.scrollTop)) - before;
  }).toBe(0);
}

/** A finger dragged over the messages: down (positive) reads back. It rests before it lifts. */
export async function drag(page: Page, distance: number): Promise<void> {
  const area = (await pane(page).boundingBox())!;
  const x = Math.round(area.x + area.width / 2);
  const start = Math.round(distance > 0 ? area.y + 16 : area.y + area.height - 16);
  const steps = Math.ceil(Math.abs(distance) / 12);
  const cdp = await page.context().newCDPSession(page);
  await cdp.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: [{ x, y: start }] });
  for (let i = 1; i <= steps; i++) {
    await cdp.send("Input.dispatchTouchEvent", { type: "touchMove", touchPoints: [{ x, y: start + (distance * i) / steps }] });
    await page.waitForTimeout(16);
  }
  await page.waitForTimeout(120);
  await cdp.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
  await cdp.detach();
}

/** Nothing wider than its place, no text over its box, and every button in reach. */
export async function assertNothingCut(page: Page, name: string) {
  const wrong = await page.evaluate(() => {
    const found: string[] = [];
    if (document.documentElement.scrollWidth > innerWidth) found.push("the page scrolls sideways");
    if (document.documentElement.scrollHeight > innerHeight) found.push("the page itself scrolls, and not only the messages");
    for (const pane of document.querySelectorAll(".chat-transcript, .bot-list, .page-results, .bot-panel, .chats-over")) {
      if (pane.scrollWidth > pane.clientWidth) found.push(`${pane.className} scrolls sideways`);
    }
    const parts = document.querySelectorAll<HTMLElement>(
      ".chat-top, .chat-box, .chat-line, .chat-card, .chat-fleet li, .chat-start, .chat-status, .chat-composer-row, .chat-note, .chat-ended, .chat-result",
    );
    for (const part of parts) {
      if (part.getClientRects().length === 0) continue;
      const edge = part.getBoundingClientRect();
      if (edge.right > innerWidth + 0.5 || edge.left < -0.5) found.push(`${part.className} is off the page`);
      for (const inner of part.querySelectorAll<HTMLElement>("button, a, p, small, b, time, span")) {
        // A table, code and one-line text cut or scroll in their own box.
        if (inner.closest("pre, table, .bots-cut, .sr-only") || inner.getClientRects().length === 0) continue;
        const at = inner.getBoundingClientRect();
        if (at.right > edge.right + 1 || at.left < edge.left - 10) found.push(`“${inner.textContent?.slice(0, 30)}” leaves ${part.className}`);
      }
    }
    return found;
  });
  expect(wrong, name).toEqual([]);
}

/** On a phone every target is at least 44 px high, and wide where it is only a picture. */
export async function assertTouch(page: Page, name: string) {
  const small = await page.locator(":is(.page-chat, .chats-main) :is(button, a, summary, textarea), .menu-item, [role=dialog] button").evaluateAll((els) =>
    els
      .filter((el) => el.getClientRects().length > 0 && !el.closest(".chat-prose"))
      .map((el) => {
        const { width, height } = el.getBoundingClientRect();
        return { text: el.getAttribute("aria-label") ?? el.textContent, width, height };
      })
      .filter(({ width, height }) => height < 43.5 || width < 43.5),
  );
  expect(small, `${name}: targets under 44 px`).toEqual([]);
}
