import type { BotFileInfo, BotFilesView, InboxItem } from "../api/types";

/**
 * An agent's own `soul.md` (its instructions) and `memory.md` (its notes), in words (`plan/51` §6).
 * The computer keeps the text that is used. A file that holds anything else is a question for the
 * owner, and so is a change the agent suggests.
 */

export const SOUL_FILE = "soul.md";
export const NOTES_FILE = "memory.md";

/** From here the owner is warned. Nothing is ever cut. */
export const LONG_TEXT_CHARS = 8_000;
/** How much of the notes is in every run. */
export const NOTES_READ_CHARS = 4_000;

/** Said once on each screen that shows what only one agent reads. */
export const PRIVATE_FILES_WARNING =
  "This keeps things apart, but it is not a lock. Agents on one computer run as the same user, so one that can run commands could open another's folder. Undo brings a page back. It cannot take back what another agent has already read.";

export function isBotFile(path: string): boolean {
  return path === SOUL_FILE || path === NOTES_FILE;
}

/** The agent's page, optionally opening a file's decision sheet straight away. */
export function agentFileHref(agentId: string, path?: string | null): string {
  const base = `/agents/${encodeURIComponent(agentId)}`;
  return path && isBotFile(path) ? `${base}?file=${encodeURIComponent(path)}` : base;
}

/** Characters as the computer counts them, so an emoji is one. */
export function charCount(text: string): number {
  let count = 0;
  for (const _ of text) count += 1;
  return count;
}

const thousands = (n: number) => n.toLocaleString("en-US");

export function fileOf(view: BotFilesView | null | undefined, path: string): BotFileInfo | undefined {
  return view?.files.find((file) => file.path === path);
}

// ---- Questions --------------------------------------------------------------

export type FileQuestionKind = "changed" | "deleted" | "unusable" | "suggested";

export interface FileQuestion {
  path: string;
  kind: FileQuestionKind;
}

/** What the owner is asked about these files. An archived agent's files ask nothing. */
export function fileQuestions(view: BotFilesView | null | undefined): FileQuestion[] {
  const out: FileQuestion[] = [];
  for (const { path, state, review_id, proposal } of view?.files ?? []) {
    if (review_id && (state === "changed" || state === "deleted" || state === "unusable")) {
      out.push({ path, kind: state });
    }
    if (proposal) out.push({ path, kind: "suggested" });
  }
  return out;
}

export const sameQuestion = (a: FileQuestion, b: FileQuestion) => a.path === b.path && a.kind === b.kind;

/** Turns an open `bot_file` Inbox item into the file question Home, Team and the sidebar read. */
export function fileQuestionFromInbox(item: InboxItem): FileQuestion | null {
  if (item.kind !== "bot_file" || item.done_at != null || !item.bot_file_path || !isBotFile(item.bot_file_path)) {
    return null;
  }
  const title = item.title.toLowerCase();
  const kind: FileQuestionKind = title.endsWith("were deleted outside zerohead")
    ? "deleted"
    : title.endsWith("file cannot be read")
      ? "unusable"
      : title.includes(" suggested a change to its ")
        ? "suggested"
        : "changed";
  return { path: item.bot_file_path, kind };
}

/** The end of a sentence that starts with the agent's name. */
export function questionWords(questions: readonly FileQuestion[]): string {
  const only = questions.length === 1 ? questions[0]! : null;
  if (!only) {
    const paths = [...new Set(questions.map((q) => q.path))];
    return `'s ${paths.join(" and ")} ${paths.length === 1 ? "waits" : "wait"} for you.`;
  }
  switch (only.kind) {
    case "changed":
      return `'s ${only.path} was changed outside zerohead.`;
    case "deleted":
      return `'s ${only.path} was deleted outside zerohead.`;
    case "unusable":
      return `'s ${only.path} cannot be read.`;
    case "suggested":
      return ` suggests a change to its ${only.path}.`;
  }
}

/** What holds until the owner decides. */
export function untilDecided(name: string, questions: readonly FileQuestion[]): string {
  return questions.every((q) => q.kind === "suggested")
    ? "Nothing changes until you say so."
    : `${name} keeps using the text saved in zerohead until you decide.`;
}

/** The agent's line in the sidebar and on Team. */
export function fileLineWords(questions: readonly FileQuestion[]): string {
  const paths = new Set(questions.map((q) => q.path));
  return paths.size === 1 ? `${[...paths][0]} waits for you` : "Its files wait for you";
}

// ---- One file's state --------------------------------------------------------

/** Why a file cannot be read. The computer's words also say what is used, which is said elsewhere. */
export function unusableWords(file: BotFileInfo): string {
  return file.problem?.split(" The approved text")[0] || `${file.path} cannot be read.`;
}

/** How the file on the computer compares with the text that is used. */
export function fileStateWords(file: BotFileInfo, agent: { name: string; archived: boolean }): string {
  const decide = agent.archived
    ? `Restore ${agent.name} to decide about it.`
    : `${agent.name} keeps using this text until you decide.`;
  switch (file.state) {
    case "saved":
      return "Saved on the computer.";
    case "waiting":
      if (agent.archived) return "Kept as it was when the agent was archived.";
      return "Not in the file yet. zerohead tries again before the next run, and this text is used already.";
    case "changed":
      return `The file was changed outside zerohead. ${decide}`;
    case "deleted":
      return `The file was deleted outside zerohead. ${decide}`;
    case "unusable":
      return `${unusableWords(file)} ${decide}`;
    case "too_large":
      return "Over 256 KiB, so no file is written. The text is used as it is.";
    case "unavailable":
      return "Its folder on the computer cannot be opened. This text is used all the same.";
  }
}

/** Files beside it whose names only look the same. */
export function lookalikeWords(file: BotFileInfo): string | null {
  const names = file.lookalikes ?? [];
  if (names.length === 0) return null;
  return `There is also ${names.join(" and ")} in the folder. Only ${file.path} is used.`;
}

/** The warning for a long text, or null. */
export function longWords(path: string, text: string): string | null {
  const count = charCount(text);
  if (count <= LONG_TEXT_CHARS) return null;
  const start = `This has ${thousands(count)} characters, which is long.`;
  return path === SOUL_FILE
    ? `${start} All of it is in every run, so each run costs more. Nothing is cut.`
    : `${start} Only the first ${thousands(NOTES_READ_CHARS)} are in every run. Nothing is cut.`;
}

// ---- The difference between two texts ----------------------------------------

const CONTEXT = 3;
/** Two texts with more lines between them than this are shown as one replaced by the other. */
const MAX_CELLS = 1_000_000;

const linesOf = (text: string) => (text === "" ? [] : text.replace(/\n$/, "").split("\n"));

/** From `before` to `after`, line by line, as a unified diff. */
export function textDiff(before: string, after: string): string {
  const a = linesOf(before);
  const b = linesOf(after);
  let start = 0;
  while (start < a.length && start < b.length && a[start] === b[start]) start += 1;
  let end = 0;
  while (end < a.length - start && end < b.length - start && a[a.length - 1 - end] === b[b.length - 1 - end]) {
    end += 1;
  }
  const from = a.slice(start, a.length - end);
  const to = b.slice(start, b.length - end);
  const lines = [
    ...a.slice(0, start).map((line) => ` ${line}`),
    ...middle(from, to),
    ...a.slice(a.length - end).map((line) => ` ${line}`),
  ];
  const near = (i: number) =>
    lines.slice(Math.max(0, i - CONTEXT), i + CONTEXT + 1).some((line) => !line.startsWith(" "));
  const out: string[] = [];
  let skipped = true;
  lines.forEach((line, i) => {
    if (!near(i)) {
      skipped = true;
      return;
    }
    if (skipped) out.push("@@");
    skipped = false;
    out.push(line);
  });
  return out.join("\n");
}

function middle(a: string[], b: string[]): string[] {
  if (a.length * b.length > MAX_CELLS) return [...a.map((line) => `-${line}`), ...b.map((line) => `+${line}`)];
  // The longest run of lines both have, counted from the end.
  const width = b.length + 1;
  const common = new Uint32Array((a.length + 1) * width);
  for (let i = a.length - 1; i >= 0; i -= 1) {
    for (let j = b.length - 1; j >= 0; j -= 1) {
      common[i * width + j] =
        a[i] === b[j]
          ? common[(i + 1) * width + j + 1]! + 1
          : Math.max(common[(i + 1) * width + j]!, common[i * width + j + 1]!);
    }
  }
  const out: string[] = [];
  let i = 0;
  let j = 0;
  while (i < a.length || j < b.length) {
    if (i < a.length && j < b.length && a[i] === b[j]) {
      out.push(` ${a[i]}`);
      i += 1;
      j += 1;
    } else if (j >= b.length || (i < a.length && common[(i + 1) * width + j]! >= common[i * width + j + 1]!)) {
      out.push(`-${a[i]}`);
      i += 1;
    } else {
      out.push(`+${b[j]}`);
      j += 1;
    }
  }
  return out;
}
