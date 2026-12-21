import { describe, expect, it } from "vitest";
import { insertDictatedText } from "./insertDictatedText";

describe("insertDictatedText", () => {
  it("inserts into an empty string and places the caret at the end", () => {
    expect(
      insertDictatedText({ current: "", transcript: "  Hello world  " }),
    ).toEqual({ value: "Hello world", caret: 11 });
  });

  it("appends with a single space when unfocused (no selection provided)", () => {
    expect(
      insertDictatedText({
        current: "Already written",
        transcript: "more context",
        selectionStart: null,
        selectionEnd: null,
      }),
    ).toEqual({ value: "Already written more context", caret: 28 });
  });

  it("does not duplicate whitespace when appending after trailing space or newline", () => {
    expect(
      insertDictatedText({
        current: "Already written ",
        transcript: "more context",
      }),
    ).toEqual({ value: "Already written more context", caret: 28 });

    expect(
      insertDictatedText({
        current: "Line one\n",
        transcript: "Line two",
      }),
    ).toEqual({ value: "Line one\nLine two", caret: 17 });

    expect(
      insertDictatedText({
        current: "Paragraph one\n\n",
        transcript: "Paragraph two",
      }),
    ).toEqual({ value: "Paragraph one\n\nParagraph two", caret: 28 });
  });

  it("inserts mid-text at an active caret with smart spacing on both sides", () => {
    // Caret between adjacent non-whitespace characters
    expect(
      insertDictatedText({
        current: "HelloWorld",
        transcript: "brave",
        selectionStart: 5,
        selectionEnd: 5,
      }),
    ).toEqual({ value: "Hello brave World", caret: 11 });

    // Caret after an existing space before the next word
    expect(
      insertDictatedText({
        current: "Hello world",
        transcript: "brave",
        selectionStart: 6,
        selectionEnd: 6,
      }),
    ).toEqual({ value: "Hello brave world", caret: 11 });

    // Caret at index 0 before existing text
    expect(
      insertDictatedText({
        current: "world",
        transcript: "Hello",
        selectionStart: 0,
        selectionEnd: 0,
      }),
    ).toEqual({ value: "Hello world", caret: 5 });
  });

  it("replaces an active text selection cleanly without clobbering surrounding text", () => {
    expect(
      insertDictatedText({
        current: "Say foo now",
        transcript: "bar baz",
        selectionStart: 4,
        selectionEnd: 7,
      }),
    ).toEqual({ value: "Say bar baz now", caret: 11 });

    // Reversed selection indices are normalized
    expect(
      insertDictatedText({
        current: "Say foo now",
        transcript: "bar",
        selectionStart: 7,
        selectionEnd: 4,
      }),
    ).toEqual({ value: "Say bar now", caret: 7 });
  });

  it("avoids spaces before closing punctuation and after opening delimiters", () => {
    // Trailing closing punctuation
    expect(
      insertDictatedText({
        current: "Hello.",
        transcript: "world",
        selectionStart: 5,
        selectionEnd: 5,
      }),
    ).toEqual({ value: "Hello world.", caret: 11 });

    // Transcript starting with closing punctuation
    expect(
      insertDictatedText({
        current: "Hello",
        transcript: ", world!",
        selectionStart: 5,
        selectionEnd: 5,
      }),
    ).toEqual({ value: "Hello, world!", caret: 13 });

    // Inside parentheses or brackets
    expect(
      insertDictatedText({
        current: "()",
        transcript: "note",
        selectionStart: 1,
        selectionEnd: 1,
      }),
    ).toEqual({ value: "(note)", caret: 5 });

    expect(
      insertDictatedText({
        current: "[]",
        transcript: "item",
        selectionStart: 1,
        selectionEnd: 1,
      }),
    ).toEqual({ value: "[item]", caret: 5 });
  });

  it("preserves newlines around mid-text insertions", () => {
    expect(
      insertDictatedText({
        current: "First line\nSecond line",
        transcript: "inserted",
        selectionStart: 11,
        selectionEnd: 11,
      }),
    ).toEqual({ value: "First line\ninserted Second line", caret: 19 });
  });

  it("leaves value unchanged when transcript is empty or whitespace-only", () => {
    expect(
      insertDictatedText({
        current: "Keep me",
        transcript: "   \n  ",
        selectionStart: 2,
        selectionEnd: 4,
      }),
    ).toEqual({ value: "Keep me", caret: 4 });
  });
});
