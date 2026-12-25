import type { BotConversation, SummaryProblem } from "../../api/types";
import type { ThreadStart } from "../../components/bots/chatTypes";

/* What a thread starts from (`plan/51` §4.2), as the card at its top. */

/** Why there is no summary, as the end of a sentence. */
export const SUMMARY_PROBLEMS: Record<SummaryProblem, string> = {
  tool_unsupported: "this bot’s tool can’t promise to use no tools while it does that",
  hour_limit: "the bot has used up its limit for this hour",
  too_long: "the messages are too long for this bot’s tool",
  empty: "the tool wrote nothing",
  timed_out: "it took longer than ten minutes",
  stopped: "it was stopped",
  failed: "the tool failed",
};

/** One point on each line, without the marks of a list. */
export function startPoints(text: string): string[] {
  return text
    .split(/\r?\n/)
    .map((line) => line.replace(/^\s*(?:[-*•]|\d+[.)])\s+/, "").trim())
    .filter(Boolean);
}

export interface StartFacts {
  /** Something was written in the thread, or is on its way. */
  written: boolean;
  /** The owner changed the text and has not written since. */
  changed: boolean;
}

export function threadStart(chat: BotConversation, { written, changed }: StartFacts): ThreadStart | undefined {
  const { start } = chat;
  if (!start || chat.is_main) return undefined;
  const text = start.text?.trim() ?? "";
  if (start.source === "brief") {
    const number = chat.work?.task?.number;
    return { from: "bot", brief: text, ...(number !== undefined ? { task_number: number } : {}) };
  }
  // A bot's chat is always named as the source, so a start without one comes from an old chat.
  const old = start.source !== "none" && start.source_task_id === undefined;
  const base = { from: old ? "old_chat" : "main", up_to: start.up_to ?? null } as const;
  if (start.source === "none") return start.can_return ? { ...base, state: "without" } : undefined;
  if (text) return { ...base, state: "ready", points: startPoints(text), changed };
  const { summary } = start;
  if (summary?.state === "failed" || summary?.state === "stopped" || summary?.state === "late") {
    const problem = summary.problem ?? (summary.state === "stopped" ? "stopped" : "failed");
    return { ...base, state: "failed", error: `${SUMMARY_PROBLEMS[problem]}.` };
  }
  return { ...base, state: written || summary ? "writing" : "unsent" };
}
