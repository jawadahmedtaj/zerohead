import { expect, type Locator, type Page } from "@playwright/test";

const scrollTop = (node: Locator) => node.evaluate((el) => el.scrollTop);

type RailMetrics = {
  linkCount: number;
  sideMax: number;
  sideBefore: number;
  sideAfterWheel: number;
  sideAtBottom: number;
  sideAfterPastBottom: number;
  sideAfterTop: number;
  paneBefore: number;
  paneAfter: number;
  windowY: number;
  linkRect: { left: number; top: number; right: number; bottom: number; width: number; height: number };
  railRect: { left: number; top: number; right: number; bottom: number; width: number; height: number };
  paneRect: { left: number; top: number; right: number; bottom: number; width: number; height: number };
  dockRect: { left: number; top: number; right: number; bottom: number; width: number; height: number } | null;
  hitTag: string | null;
  hitClasses: string | null;
  hitPath: string[];
};

export async function assertLinksRailWheelBehavior(opts: {
  page: Page;
  pane: Locator;
  side: Locator;
  centre: Locator;
  linksRegion: Locator;
  lastLinkName: string;
}): Promise<RailMetrics> {
  const { page, pane, side, centre, linksRegion, lastLinkName } = opts;

  const linksToggle = linksRegion.getByRole("button", { name: /^Links ·/ });
  await expect(linksToggle, "Links toggle must be visible").toBeVisible();
  await linksToggle.click();

  const linksList = linksRegion.locator(".task-links-list");
  await expect(linksList).toBeVisible();
  const links = linksList.getByRole("link");
  const linkCount = await links.count();
  expect(linkCount, "Expected many task links in the side rail").toBeGreaterThan(20);

  const lastSeedLink = linksList.getByRole("link", { name: lastLinkName });
  await expect(lastSeedLink).toBeAttached();
  await expect(lastSeedLink, "Last seeded link should begin outside the current viewport").not.toBeInViewport();

  const paneBefore = await scrollTop(pane);
  const sideBefore = await scrollTop(side);
  const sideMax = await side.evaluate((el) => Math.max(0, el.scrollHeight - el.clientHeight));
  expect(sideMax, "Task side should overflow after Links expansion").toBeGreaterThan(0);

  const sideAfterExpand = await side.boundingBox();
  const centreAfterExpand = await centre.boundingBox();
  expect(sideAfterExpand, "Task side bounds should remain measurable after Links expansion").not.toBeNull();
  expect(centreAfterExpand, "Task centre bounds should remain measurable after Links expansion").not.toBeNull();

  const paneBounds = await pane.boundingBox();
  expect(paneBounds, "Pane bounds must be measurable for pointer checks").not.toBeNull();
  const sideBounds = await side.boundingBox();
  expect(sideBounds, "Task side bounds must be measurable for pointer checks").not.toBeNull();

  const targetX = sideBounds!.x + Math.min(sideBounds!.width - 16, Math.max(16, sideBounds!.width / 2));
  const visibleTop = Math.max(sideBounds!.y + 16, paneBounds!.y + 16);
  const visibleBottom = Math.min(sideBounds!.y + sideBounds!.height - 16, paneBounds!.y + paneBounds!.height - 16);
  const targetY = visibleTop + Math.max(0, (visibleBottom - visibleTop) / 2);

  await page.mouse.move(targetX, targetY);
  await page.mouse.wheel(0, 700);
  await expect.poll(() => scrollTop(side), {
    timeout: 12_000,
    message: "Task side should scroll independently",
  }).toBeGreaterThan(sideBefore);
  await page.waitForTimeout(80);
  expect(await scrollTop(pane), "Task side wheel should not move pane").toBe(paneBefore);
  const sideAfterWheel = await scrollTop(side);

  const downSpan = sideMax + 1200;
  await page.mouse.move(targetX, targetY);
  await page.mouse.wheel(0, downSpan);
  await expect.poll(() => scrollTop(side), {
    timeout: 12_000,
    message: "Task side should reach its bottom edge",
  }).toBe(sideMax);
  await expect(lastSeedLink, "Last seeded link should be visible after side scrolling").toBeInViewport();

  const hitPayload = await lastSeedLink.evaluate((el) => {
    const r = el.getBoundingClientRect();
    const cx = r.left + r.width / 2;
    const cy = r.top + r.height / 2;
    const hit = document.elementFromPoint(cx, cy) as HTMLElement | null;
    const hitPath: string[] = [];
    let node: HTMLElement | null = hit;
    for (let i = 0; i < 8 && node; i += 1) {
      const id = node.id ? `#${node.id}` : "";
      const classes = node.className ? `.${String(node.className).trim().replace(/\s+/g, ".")}` : "";
      hitPath.push(`${node.tagName.toLowerCase()}${id}${classes}`);
      node = node.parentElement;
    }
    const rail = el.closest(".task-side")?.getBoundingClientRect();
    const pane = document.querySelector<HTMLElement>('[data-testid="workspace-pane"]')?.getBoundingClientRect();
    const dock = document.querySelector<HTMLElement>(".task-page .home-dock")?.getBoundingClientRect() ?? null;
    return {
      isLinkHit: Boolean(hit?.closest("a") === el),
      linkRect: {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
        width: r.width,
        height: r.height,
      },
      railRect: rail
        ? {
            left: rail.left,
            top: rail.top,
            right: rail.right,
            bottom: rail.bottom,
            width: rail.width,
            height: rail.height,
          }
        : null,
      paneRect: pane
        ? {
            left: pane.left,
            top: pane.top,
            right: pane.right,
            bottom: pane.bottom,
            width: pane.width,
            height: pane.height,
          }
        : null,
      dockRect: dock
        ? {
            left: dock.left,
            top: dock.top,
            right: dock.right,
            bottom: dock.bottom,
            width: dock.width,
            height: dock.height,
          }
        : null,
      hitTag: hit?.tagName ?? null,
      hitClasses: hit?.className ?? null,
      hitPath,
    };
  });
  expect(hitPayload.isLinkHit, "Last seeded link should be clickable at its center point").toBe(true);

  const sideAtBottom = await scrollTop(side);
  await page.mouse.move(targetX, targetY);
  await page.mouse.wheel(0, 900);
  await expect.poll(() => scrollTop(side), { timeout: 12_000 }).toBe(sideAtBottom);
  const sideAfterPastBottom = await scrollTop(side);
  await page.waitForTimeout(80);
  expect(await scrollTop(pane), "Boundary wheel should not move pane").toBe(paneBefore);

  const sideAfterScroll = await side.boundingBox();
  const centreAfterScroll = await centre.boundingBox();
  expect(sideAfterScroll, "Task side bounds should remain measurable after scrolling").not.toBeNull();
  expect(centreAfterScroll, "Task centre bounds should remain measurable after scrolling").not.toBeNull();
  expect(sideAfterScroll, "Task side frame must stay anchored while it scrolls").toEqual(sideAfterExpand);
  expect(centreAfterScroll, "Task centre frame must stay anchored while side scrolls").toEqual(centreAfterExpand);
  expect(await page.evaluate(() => window.scrollY), "Window should not scroll during rail checks").toBe(0);
  expect(await page.evaluate(() => document.documentElement.scrollTop), "Document should not scroll during rail checks").toBe(0);

  const upSpan = sideMax + 1200;
  await page.mouse.move(targetX, targetY);
  await page.mouse.wheel(0, -upSpan);
  await expect.poll(() => scrollTop(side), {
    timeout: 12_000,
    message: "Task side should return to top",
  }).toBe(0);
  await page.mouse.move(targetX, targetY);
  await page.mouse.wheel(0, -900);
  await expect.poll(() => scrollTop(side), { timeout: 12_000 }).toBe(0);
  await page.waitForTimeout(80);
  expect(await scrollTop(pane), "Task side reset should not move pane").toBe(paneBefore);

  await linksToggle.click();
  await expect(linksList).not.toBeVisible();
  const sideCollapsedMax = await side.evaluate((el) => Math.max(0, el.scrollHeight - el.clientHeight));
  expect(sideCollapsedMax, "Collapsed links rail should fit without overflow").toBe(0);

  const fitBounds = await side.boundingBox();
  expect(fitBounds, "Collapsed side bounds should remain measurable").not.toBeNull();
  const fitX = fitBounds!.x + Math.min(fitBounds!.width - 16, Math.max(16, fitBounds!.width / 2));
  const fitVisibleTop = Math.max(fitBounds!.y + 16, paneBounds!.y + 16);
  const fitVisibleBottom = Math.min(fitBounds!.y + fitBounds!.height - 16, paneBounds!.y + paneBounds!.height - 16);
  const fitY = fitVisibleTop + Math.max(0, (fitVisibleBottom - fitVisibleTop) / 2);
  const sideFitBefore = await scrollTop(side);
  await page.mouse.move(fitX, fitY);
  await page.mouse.wheel(0, 700);
  await page.waitForTimeout(80);
  expect(await scrollTop(side), "Collapsed links should keep side fixed on outward wheel").toBe(sideFitBefore);
  await page.mouse.move(fitX, fitY);
  await page.mouse.wheel(0, -700);
  await page.waitForTimeout(80);
  expect(await scrollTop(side), "Collapsed links should keep side fixed on inward wheel").toBe(sideFitBefore);
  expect(await scrollTop(pane), "Collapsed links wheel should not move pane").toBe(paneBefore);

  return {
    linkCount,
    sideMax,
    sideBefore,
    sideAfterWheel,
    sideAtBottom,
    sideAfterPastBottom,
    sideAfterTop: await scrollTop(side),
    paneBefore,
    paneAfter: await scrollTop(pane),
    windowY: await page.evaluate(() => window.scrollY),
    linkRect: hitPayload.linkRect,
    railRect: hitPayload.railRect ?? { left: 0, top: 0, right: 0, bottom: 0, width: 0, height: 0 },
    paneRect: hitPayload.paneRect ?? { left: 0, top: 0, right: 0, bottom: 0, width: 0, height: 0 },
    dockRect: hitPayload.dockRect,
    hitTag: hitPayload.hitTag,
    hitClasses: hitPayload.hitClasses,
    hitPath: hitPayload.hitPath,
  };
}
