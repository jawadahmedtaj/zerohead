export interface InsertDictatedTextOptions {
  /** Current value of the controlled input or textarea. */
  current: string;
  /** Newly transcribed text to insert. */
  transcript: string;
  /** Selection start index, or null/undefined to append at the end. */
  selectionStart?: number | null;
  /** Selection end index, or null/undefined to append at the end. */
  selectionEnd?: number | null;
}

export interface InsertDictatedTextResult {
  value: string;
  caret: number;
}

const CLOSING_PUNCTUATION = /^[.,!?;:)\]}]/;
const OPENING_DELIMITER = /[([{]$/;

/**
 * Inserts dictated text into a controlled input or textarea value at the active selection
 * (or appends when no selection is provided), applying calm smart spacing without clobbering
 * existing text, duplicating spaces, or breaking newlines.
 */
export function insertDictatedText({
  current,
  transcript,
  selectionStart,
  selectionEnd,
}: InsertDictatedTextOptions): InsertDictatedTextResult {
  const clean = transcript.trim();
  const hasRange =
    typeof selectionStart === "number" &&
    Number.isFinite(selectionStart) &&
    typeof selectionEnd === "number" &&
    Number.isFinite(selectionEnd);

  const rawStart = hasRange ? Math.max(0, Math.min(current.length, Math.trunc(selectionStart))) : current.length;
  const rawEnd = hasRange ? Math.max(0, Math.min(current.length, Math.trunc(selectionEnd))) : current.length;
  const start = Math.min(rawStart, rawEnd);
  const end = Math.max(rawStart, rawEnd);

  if (!clean) {
    return { value: current, caret: end };
  }

  const before = current.slice(0, start);
  const after = current.slice(end);

  const needsLeadingSpace =
    before.length > 0 &&
    !/\s$/.test(before) &&
    !OPENING_DELIMITER.test(before) &&
    !CLOSING_PUNCTUATION.test(clean);

  const needsTrailingSpace =
    after.length > 0 &&
    !/^\s/.test(after) &&
    !CLOSING_PUNCTUATION.test(after) &&
    !OPENING_DELIMITER.test(clean);

  const prefix = needsLeadingSpace ? " " : "";
  const suffix = needsTrailingSpace ? " " : "";
  const value = `${before}${prefix}${clean}${suffix}${after}`;
  const caret = before.length + prefix.length + clean.length;

  return { value, caret };
}
