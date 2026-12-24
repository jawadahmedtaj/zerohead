import { isApiError } from "../api/types";
import { externalLine } from "./connectors";
import { parseTrackerWriteRequest, TRACKER_WRITE_KIND, trackerWriteSummary } from "./trackers";

/** Default path where the server writes a decision into company memory. */
export function approvalDecisionPath(approvalId: string): string {
  return `decisions/approval-${approvalId}.md`;
}

/**
 * Finds the decision page for `approvalId` in company memory, including collision-suffixed
 * paths (`decisions/approval-<id>-2.md`, `-3.md`, …) when an earlier page already existed.
 */
export function findApprovalDecisionPath(
  approvalId: string,
  paths: Iterable<string>,
): string | null {
  const prefix = `decisions/approval-${approvalId}`;
  const exact = `${prefix}.md`;
  let foundExact = false;
  let bestSuffix = 0;
  let bestSuffixedPath: string | null = null;
  for (const path of paths) {
    if (path === exact) {
      foundExact = true;
      continue;
    }
    if (!path.startsWith(`${prefix}-`) || !path.endsWith(".md")) continue;
    const raw = path.slice(prefix.length + 1, -3);
    if (!/^\d+$/.test(raw)) continue;
    const n = Number(raw);
    if (n > bestSuffix) {
      bestSuffix = n;
      bestSuffixedPath = path;
    }
  }
  return bestSuffixedPath ?? (foundExact ? exact : null);
}

/** True when `approvals.decide` persisted the approval, then outbound tracker delivery failed. */
export function isTrackerWriteDeliveryConflict(error: unknown): boolean {
  return (
    isApiError(error) &&
    error.code === "conflict" &&
    error.message.toLowerCase().includes("tracker write failed or is no longer applicable")
  );
}

/** What the owner sees when a decision is refused, in plain words. */
export function describeDecideError(
  error: unknown,
  options?: { isTrackerWrite?: boolean },
): {
  message: string;
  stale: boolean;
} {
  if (isApiError(error)) {
    if (isTrackerWriteDeliveryConflict(error)) {
      return {
        message:
          "Your approval was recorded, but sending the update to the external tracker failed or is no longer applicable. Check the sync error on this task or in Settings → Project trackers.",
        stale: true,
      };
    }
    if (error.code === "conflict") {
      return {
        message: options?.isTrackerWrite
          ? "This tracker update was already decided, maybe from another device. Check the approval or task for status."
          : "This approval was already decided, maybe from another device. The decision shown below is the one that counts. Nothing was changed.",
        stale: true,
      };
    }
    if (error.code === "not_found") {
      return {
        message: options?.isTrackerWrite
          ? "This approval no longer exists."
          : "This approval no longer exists. Nothing was changed.",
        stale: true,
      };
    }
    const detail = error.message.trim();
    return {
      message: detail
        ? `The server refused the decision: ${detail}`
        : "The server refused the decision.",
      stale: false,
    };
  }
  return {
    message:
      error instanceof Error && error.message.trim()
        ? error.message
        : "Could not save the decision. Check the connection and try again.",
    stale: false,
  };
}

/** An approval for the task's page: one sentence of why, and the exact command or arguments. */
export interface ApprovalAsk {
  /** One sentence: the agent's reason, or what an outside call does. */
  reason: string;
  /** The exact command or arguments, shown in the code font; null when there is none. */
  command: string | null;
  /** More code blocks in the details than the one shown: the card says so. */
  moreBlocks: number;
}

/** Markdown marks removed, so a heading or a list item reads as a sentence. */
function plainText(markdown: string): string {
  return markdown
    .replace(/^\s{0,3}(#{1,6}|[-*+]|\d+[.)])\s+/gm, "")
    .replace(/[*_`]+/g, "")
    .replace(/\[([^\]]+)\]\([^)]*\)/g, "$1")
    .replace(/\s+/g, " ")
    .trim();
}

function firstSentence(text: string, max = 240): string {
  const match = /^(.+?[.!?])(\s|$)/.exec(text);
  const sentence = match ? match[1]! : text;
  return sentence.length > max ? `${sentence.slice(0, max).trimEnd()}…` : sentence;
}

/**
 * What the owner is asked to approve, from the agent's own words: the first fenced code block of
 * its details is the command, and the first sentence of the rest is the reason. An outside call
 * says what it calls, with its arguments exactly as stored (already redacted by the server).
 * Nothing is invented: with no details the reason says so.
 */
export function approvalAsk(approval: {
  kind?: string | undefined;
  details: string;
  external?:
    | { connector_id?: string; connector_name: string; tool: string; arguments_summary: string }
    | undefined;
}): ApprovalAsk {
  if (approval.external) {
    return {
      reason: externalLine(approval.external).replace(/^\w/, (first) => `It ${first.toLowerCase()}`),
      command: approval.external.arguments_summary.trim() || null,
      moreBlocks: 0,
    };
  }
  if (approval.kind === TRACKER_WRITE_KIND) {
    const tracker = parseTrackerWriteRequest(approval.details);
    if (tracker) {
      return {
        reason: trackerWriteSummary(tracker),
        command: tracker.action.type === "post_comment" ? tracker.action.body : null,
        moreBlocks: 0,
      };
    }
  }
  const fence = /```[^\n]*\n([\s\S]*?)```/.exec(approval.details);
  const command = fence ? fence[1]!.trim() || null : null;
  const blocks = approval.details.match(/```[^\n]*\n[\s\S]*?```/g)?.length ?? 0;
  const rest = fence ? approval.details.replace(fence[0], " ") : approval.details;
  const reason = firstSentence(plainText(rest));
  return { reason: reason || "The agent gave no details.", command, moreBlocks: Math.max(0, blocks - 1) };
}
