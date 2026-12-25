import { readFileSync } from "node:fs";
import path from "node:path";
import { expect, it } from "vitest";
import { FakeAppSignIn, SAID } from "./appSignIn";

/** The strings of a Rust file, with a line that goes on after a backslash put together again. */
const rust = (file: string) => readFileSync(path.resolve(process.cwd(), "..", file), "utf8").replace(/\\\n\s*/g, "");

it("says the words the server says", () => {
  const apps = rust("crates/connectors/src/apps.rs");
  for (const app of new FakeAppSignIn().apps) {
    for (const text of [app.id, app.name, app.summary, ...app.can, ...(app.note ? [app.note] : [])]) {
      expect(apps).toContain(`"${text}"`);
    }
  }
  // Every line of the server's list is in the fake, too.
  const known = JSON.stringify(new FakeAppSignIn().apps);
  for (const [, text] of apps.slice(0, apps.indexOf("pub fn apps()")).matchAll(/^\s+"([^"]+)",$/gm)) expect(known).toContain(text);

  const server = rust("crates/server/src/app_sign_in.rs") + rust("crates/connectors/src/sign_in.rs");
  for (const said of Object.values(SAID)) {
    // Rust leaves a hole where the app's name goes: `{}` or `{app}`.
    const parts = typeof said === "string" ? [said] : said("|").split("|");
    for (const part of parts) expect(server).toContain(part);
  }
});
