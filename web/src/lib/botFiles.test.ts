import { describe, expect, it } from "vitest";
import type { BotFileInfo, BotFilesView } from "../api/types";
import {
  charCount,
  fileLineWords,
  fileQuestions,
  fileStateWords,
  longWords,
  lookalikeWords,
  questionWords,
  textDiff,
  untilDecided,
  unusableWords,
} from "./botFiles";

const file = (over: Partial<BotFileInfo> = {}): BotFileInfo => ({
  path: "soul.md",
  approved: "Be brief.",
  state: "saved",
  ...over,
});
const view = (...files: BotFileInfo[]): BotFilesView => ({
  agent_id: "a1",
  revision: 3,
  company_read: false,
  files,
});
const ADA = { name: "Ada", archived: false };

describe("what the owner is asked about an agent's files", () => {
  it("is a changed file with an open question, and a suggestion, each by itself", () => {
    const proposal = { review_id: "r2", text: "x", message: "why", created_at: 1 };
    expect(fileQuestions(undefined)).toEqual([]);
    expect(fileQuestions(view(file()))).toEqual([]);
    expect(
      fileQuestions(view(file({ state: "changed", review_id: "r1", proposal }), file({ path: "memory.md", proposal }))),
    ).toEqual([
      { path: "soul.md", kind: "changed" },
      { path: "soul.md", kind: "suggested" },
      { path: "memory.md", kind: "suggested" },
    ]);
  });

  it("is nothing for an archived agent, whose changed file has no question", () => {
    expect(fileQuestions(view(file({ state: "changed" })))).toEqual([]);
  });

  it("is said in one sentence, whatever is asked", () => {
    const q = (kind: "changed" | "deleted" | "unusable" | "suggested", path = "soul.md") => ({ kind, path });
    expect(`Ada${questionWords([q("changed")])}`).toBe("Ada's soul.md was changed outside zerohead.");
    expect(`Ada${questionWords([q("deleted")])}`).toBe("Ada's soul.md was deleted outside zerohead.");
    expect(`Ada${questionWords([q("unusable")])}`).toBe("Ada's soul.md cannot be read.");
    expect(`Ada${questionWords([q("suggested", "memory.md")])}`).toBe("Ada suggests a change to its memory.md.");
    expect(`Ada${questionWords([q("changed"), q("suggested", "memory.md")])}`).toBe(
      "Ada's soul.md and memory.md wait for you.",
    );
    expect(`Ada${questionWords([q("changed"), q("suggested")])}`).toBe("Ada's soul.md waits for you.");
    expect(fileLineWords([q("changed"), q("suggested")])).toBe("soul.md waits for you");
    expect(fileLineWords([q("changed"), q("changed", "memory.md")])).toBe("Its files wait for you");
    expect(untilDecided("Ada", [q("suggested")])).toBe("Nothing changes until you say so.");
    expect(untilDecided("Ada", [q("suggested"), q("changed")])).toMatch(/^Ada keeps using the text saved/);
  });
});

describe("a file's state in words", () => {
  it("says every state, with what is used meanwhile", () => {
    const words = (over: Partial<BotFileInfo>) => fileStateWords(file(over), ADA);
    expect(words({})).toBe("Saved on the computer.");
    expect(words({ state: "waiting" })).toMatch(/Not in the file yet/);
    expect(words({ state: "changed" })).toBe(
      "The file was changed outside zerohead. Ada keeps using this text until you decide.",
    );
    expect(words({ state: "deleted" })).toMatch(/was deleted outside/);
    expect(
      words({
        state: "unusable",
        problem: "soul.md is a link to another file. The approved text is used until you decide.",
      }),
    ).toBe("soul.md is a link to another file. Ada keeps using this text until you decide.");
    expect(words({ state: "too_large" })).toMatch(/Over 256 KiB/);
    expect(words({ state: "unavailable" })).toMatch(/cannot be opened/);
    expect(unusableWords(file({ state: "unusable" }))).toBe("soul.md cannot be read.");
  });

  it("offers an archived agent no decision", () => {
    expect(fileStateWords(file({ state: "changed" }), { name: "Ada", archived: true })).toBe(
      "The file was changed outside zerohead. Restore Ada to decide about it.",
    );
    expect(fileStateWords(file({ state: "waiting" }), { name: "Ada", archived: true })).not.toMatch(/tries again/);
  });

  it("names the files that only look the same", () => {
    expect(lookalikeWords(file())).toBeNull();
    expect(lookalikeWords(file({ lookalikes: ["SOUL.md", "Soul.md"] }))).toBe(
      "There is also SOUL.md and Soul.md in the folder. Only soul.md is used.",
    );
  });

  it("warns above 8,000 characters, counted as the computer counts them", () => {
    expect(charCount("é🙂")).toBe(2);
    expect(longWords("soul.md", "x".repeat(8_000))).toBeNull();
    expect(longWords("soul.md", "🙂".repeat(8_001))).toMatch(/^This has 8,001 characters.*All of it is in every run/);
    expect(longWords("memory.md", "x".repeat(9_000))).toMatch(/Only the first 4,000 are in every run/);
  });
});

describe("the difference between two texts", () => {
  it("shows what is taken out and added, near what stays", () => {
    expect(textDiff("a\nb\nc\n", "a\nB\nc\n")).toBe("@@\n a\n-b\n+B\n c");
    expect(textDiff("", "one\ntwo")).toBe("@@\n+one\n+two");
    expect(textDiff("one", "")).toBe("@@\n-one");
    expect(textDiff("same", "same")).toBe("");
    // Lines that only moved apart are not said twice.
    expect(textDiff("a\nb\nc", "a\nx\nb\ny\nc")).toBe("@@\n a\n+x\n b\n+y\n c");
  });

  it("leaves out what is far from any change", () => {
    const before = Array.from({ length: 20 }, (_, i) => `line ${i}`);
    const after = [...before];
    after[1] = "new 1";
    after[18] = "new 18";
    const diff = textDiff(before.join("\n"), after.join("\n")).split("\n");
    expect(diff.filter((line) => line === "@@")).toHaveLength(2);
    expect(diff).not.toContain(" line 10");
  });

  it("does not take long for two long texts", () => {
    const long = (word: string) => Array.from({ length: 5_000 }, (_, i) => `${word} ${i}`).join("\n");
    const diff = textDiff(long("a"), long("b")).split("\n");
    expect(diff).toHaveLength(10_001);
  });
});
