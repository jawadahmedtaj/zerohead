import fs from "node:fs";
import path from "node:path";
import { expect, type Page } from "@playwright/test";

interface CspViolationRecord {
  url: string;
  directive: string;
  blocked: string;
  source: string;
}

/**
 * Loopback Connect CSP simulation: patches the isolated test server's `index.html` with the exact
 * hosted Connect CSP directives from `connect/src/hosted-app.ts` (with loopback `wsOrigin` and a
 * per-test nonce) and verifies zero `securitypolicyviolation` events across every document.
 */
export async function installLoopbackConnectCspSimulation(page: Page, webDir: string, baseUrl: string) {
  const nonce = "operatorc2nonce12345";
  const wsOrigin = new URL(baseUrl).origin.replace(/^http/, "ws");
  const csp = [
    "default-src 'none'",
    "script-src 'self'",
    `style-src 'self' 'nonce-${nonce}'`,
    "img-src 'self' blob:",
    "media-src 'self' blob:",
    "font-src 'self'",
    `connect-src 'self' ${wsOrigin}`,
    "manifest-src 'self'",
    "worker-src 'self'",
    "base-uri 'none'",
    "form-action 'self'",
    "object-src 'none'",
  ].join("; ");

  const indexPath = path.join(webDir, "index.html");
  const original = fs.readFileSync(indexPath, "utf8");
  const patched = original.replace(
    /<meta\s+http-equiv="Content-Security-Policy"[^>]*>/i,
    `<meta name="csp-nonce" content="${nonce}" />\n    <meta http-equiv="Content-Security-Policy" content="${csp}" />`,
  );
  if (patched === original && !original.includes(nonce)) {
    throw new Error("Could not patch CSP meta tag in test webDir/index.html");
  }
  fs.writeFileSync(indexPath, patched, "utf8");

  const accumulated: CspViolationRecord[] = [];
  await page.exposeFunction("__recordOperatorCspViolation", (entry: CspViolationRecord) => {
    accumulated.push(entry);
  });

  await page.addInitScript((expectedNonce: string) => {
    // Mirror `web/src/main.tsx` hosted build behavior so Radix scroll-lock `<style>` elements
    // carry the page's CSP nonce when testing strict hosted Connect CSP against `web/dist`.
    (window as unknown as { __webpack_nonce__?: string }).__webpack_nonce__ = expectedNonce;
    (window as unknown as { __operatorCspViolations: CspViolationRecord[] }).__operatorCspViolations =
      [];
    document.addEventListener("securitypolicyviolation", (e) => {
      const entry = {
        url: window.location.pathname,
        directive: e.violatedDirective,
        blocked: e.blockedURI,
        source: e.sourceFile,
      };
      (
        window as unknown as { __operatorCspViolations: CspViolationRecord[] }
      ).__operatorCspViolations.push(entry);
      const record = (
        window as unknown as {
          __recordOperatorCspViolation?: (v: CspViolationRecord) => void;
        }
      ).__recordOperatorCspViolation;
      if (record) record(entry);
    });
  }, nonce);

  return {
    /** For a site that later tests use too: their pages do not carry the nonce. */
    restore: () => fs.writeFileSync(indexPath, original, "utf8"),
    async assertNoCspViolations(surface: string) {
      const hasMeta = await page.evaluate(() =>
        Boolean(document.querySelector('meta[http-equiv="Content-Security-Policy"]')),
      );
      expect(hasMeta, `Missing CSP meta tag on ${surface}`).toBe(true);
      const docViolations = await page.evaluate(
        () =>
          (
            window as unknown as {
              __operatorCspViolations?: CspViolationRecord[];
            }
          ).__operatorCspViolations ?? [],
      );
      expect(
        docViolations,
        `Connect CSP violations on ${surface}: ${JSON.stringify(docViolations)}`,
      ).toEqual([]);
      expect(
        accumulated,
        `Accumulated Connect CSP violations through ${surface}: ${JSON.stringify(accumulated)}`,
      ).toEqual([]);
    },
  };
}
