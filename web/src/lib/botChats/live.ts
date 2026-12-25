import type { AdapterKind, RunLogEntry } from "../../api/types";
import { describeRun, partsText, stepText } from "../whatHappened";

export interface LiveReply {
  /** What the bot has written so far. Empty before the first word. */
  text: string;
  /** What it does now, in words, or null when it only writes. */
  step: string | null;
}

/** The reply being written, from the log of its run as it comes in. */
export function liveReply(log: readonly RunLogEntry[] | undefined, adapter: AdapterKind | undefined): LiveReply {
  const { steps, pending, before, passages } = describeRun(log, { adapter }, { live: true });
  const said = passages.findLast((passage) => passage.tone === "said");
  // The newest words stay on the screen while it does something else, until it writes again.
  const text = said ? (said.full ?? partsText(said.parts)) : "";
  const last = steps.at(-1);
  const step = pending ?? (last && !isWords(last.key, passages) && (passages.length > 0 || before.length > 0) ? last : null);
  return { text, step: step ? stepText(step).replace(/[.\s]+$/, "") : null };
}

/**
 * The words that came since the bot last did something else. The stream has everything it wrote
 * without a break, and the log, a little later, says where its newest words begin.
 */
export function newestWords(stream: string, logged: string): string {
  if (!logged) return stream;
  const at = stream.lastIndexOf(logged);
  return at < 0 ? logged : stream.slice(at);
}

const isWords = (key: string, passages: readonly { key: string }[]) => passages.some((passage) => passage.key === key);

/** What a reply did, a line for each step, without what it said. */
export function replySteps(log: readonly RunLogEntry[], adapter: AdapterKind | undefined): string[] {
  const { steps, passages } = describeRun(log, { adapter });
  return steps.filter((step) => !isWords(step.key, passages)).map(stepText);
}
