import type {
  Actor,
  Agent,
  AgentId,
  Approval,
  TaskStatus,
  TaskTrackerLinkSummary,
  TrackerAuthKind,
  TrackerContainer,
  TrackerKind,
  TrackerLinkSyncState,
  TrackerSyncMode,
  TrackerSyncStatus,
  TrackerWriteRequest,
} from "../api/types";
import { formatActor, TASK_STATUS_LABELS } from "./format";

export const TRACKER_WRITE_KIND = "tracker_write";

/** The kinds zerohead itself makes. An agent can name any other one, and that is shown as it is. */
const KIND_LABELS: Readonly<Record<string, string>> = {
  approval: "Approval",
  ask_bot: "Asks another agent",
  automation_change: "Automatic work",
  delete_agent: "Delete an agent",
  external_action: "Outside action",
  hire_agent: "New agent",
  [TRACKER_WRITE_KIND]: "Tracker update",
};

export const approvalKindLabel = (kind: string): string => (Object.hasOwn(KIND_LABELS, kind) ? KIND_LABELS[kind]! : kind);

export const TRACKER_STATUS_ROWS: readonly TaskStatus[] = [
  "backlog",
  "todo",
  "in_progress",
  "in_review",
  "blocked",
  "done",
];

export interface TrackerProviderMeta {
  kind: TrackerKind;
  label: string;
  containerLabel: string;
  tokenHint: string;
  webhookHeader: string;
}

export const TRACKER_PROVIDERS: readonly TrackerProviderMeta[] = [
  {
    kind: "linear",
    label: "Linear",
    containerLabel: "Team or project",
    tokenHint: "Personal API key (lin_api_…) or OAuth access token.",
    webhookHeader: "Linear-Signature",
  },
  {
    kind: "clickup",
    label: "ClickUp",
    containerLabel: "List",
    tokenHint: "Personal API token (pk_…) or OAuth access token.",
    webhookHeader: "X-Signature",
  },
];

export const TRACKER_PROVIDER_LABEL: Record<TrackerKind, string> = {
  linear: "Linear",
  clickup: "ClickUp",
};

export const TRACKER_AUTH_LABELS: Record<TrackerAuthKind, string> = {
  api_token: "API token",
  oauth_token: "OAuth token",
};

export const TRACKER_SYNC_MODE_LABELS: Record<TrackerSyncMode, string> = {
  approval_required: "Review before write (Approval queue)",
  auto_sync: "Auto-sync",
};

export const TRACKER_SYNC_STATUS_LABELS: Record<TrackerSyncStatus, string> = {
  idle: "Idle",
  ok: "Synced",
  error: "Error",
};

export const TRACKER_LINK_STATE_LABELS: Record<TrackerLinkSyncState, string> = {
  synced: "Synced",
  pending_approval: "Waiting for approval",
  error: "Sync error",
};

export function trackerProviderLabel(kind: TrackerKind): string {
  return TRACKER_PROVIDER_LABEL[kind] ?? kind;
}

/**
 * Validates an untrusted external ticket URL before rendering it as an anchor.
 * Allows HTTPS URLs without embedded credentials, matching the Rust tracker parser.
 */
export function safeExternalTrackerUrl(raw: string | null | undefined): string | null {
  if (!raw) return null;
  const trimmed = raw.trim();
  if (!trimmed) return null;
  try {
    const parsed = new URL(trimmed);
    if (parsed.protocol !== "https:" || parsed.username || parsed.password) {
      return null;
    }
    return parsed.href;
  } catch {
    return null;
  }
}

export function formatContainerPath(container: TrackerContainer): string {
  const chain = [...container.parents.map((p) => p.name), container.name].filter(Boolean);
  return chain.join(" / ");
}

export function formatPollInterval(seconds: number): string {
  if (seconds % 60 === 0 && seconds >= 60) {
    const mins = seconds / 60;
    return mins === 1 ? "Every 1 min" : `Every ${mins} min`;
  }
  return `Every ${seconds}s`;
}

const VALID_KINDS = new Set<string>(["linear", "clickup"]);
const VALID_STATUSES = new Set<string>([
  "backlog",
  "todo",
  "in_progress",
  "in_review",
  "blocked",
  "done",
  "cancelled",
]);

const TRACKER_SERIALIZED_PRIMARY_KEY =
  /"(?:integration_id|external_key|external_id|external_url|external_state_id|external_state_name)"\s*:/;
const TRACKER_SERIALIZED_SECONDARY_KEYS = [
  /"integration_name"\s*:/,
  /"task_id"\s*:/,
  /"task_number"\s*:/,
  /"action"\s*:/,
  /"comment_id"\s*:/,
  /"from_status"\s*:/,
  /"to_status"\s*:/,
  /"actor"\s*:/,
  /"kind"\s*:/,
] as const;

/**
 * Presentation-only guard for Inbox approval bodies that look like serialized
 * `TrackerWriteRequest` JSON, including payloads clipped at `INBOX_BODY_CHARS` (4,000 chars + `…`),
 * sanitized of internal IDs, or malformed.
 *
 * NEVER use this to identify a tracker approval or render tracker summaries/links — always require
 * the authoritative `Approval` (`approval.kind === "tracker_write"` + `approval.details`).
 */
export function looksLikeSerializedTrackerWrite(raw: string | null | undefined): boolean {
  if (!raw) return false;
  const trimmed = raw.trim();
  if (!trimmed.startsWith("{")) return false;
  if (TRACKER_SERIALIZED_PRIMARY_KEY.test(trimmed)) return true;
  let hits = 0;
  for (const pattern of TRACKER_SERIALIZED_SECONDARY_KEYS) {
    if (pattern.test(trimmed)) {
      hits += 1;
      if (hits >= 2) return true;
    }
  }
  return false;
}

/**
 * Safely parses `TrackerWriteRequest` JSON from `approval.details` or an Inbox approval body.
 * Returns `null` when the payload is absent or malformed so UI never throws on untrusted text.
 */
export function parseTrackerWriteRequest(raw: string | null | undefined): TrackerWriteRequest | null {
  if (!raw) return null;
  const trimmed = raw.trim();
  if (!trimmed.startsWith("{")) return null;
  try {
    const parsed: unknown = JSON.parse(trimmed);
    if (!parsed || typeof parsed !== "object") return null;
    const obj = parsed as Record<string, unknown>;
    if (
      typeof obj.integration_id !== "string" ||
      typeof obj.integration_name !== "string" ||
      typeof obj.kind !== "string" ||
      !VALID_KINDS.has(obj.kind) ||
      typeof obj.task_id !== "string" ||
      typeof obj.task_number !== "number" ||
      typeof obj.external_id !== "string" ||
      typeof obj.external_key !== "string" ||
      typeof obj.external_url !== "string" ||
      typeof obj.actor !== "string" ||
      !obj.action ||
      typeof obj.action !== "object"
    ) {
      return null;
    }
    const action = obj.action as Record<string, unknown>;
    if (action.type === "update_status") {
      if (
        typeof action.from_status !== "string" ||
        !VALID_STATUSES.has(action.from_status) ||
        typeof action.to_status !== "string" ||
        !VALID_STATUSES.has(action.to_status) ||
        typeof action.external_state_id !== "string" ||
        typeof action.external_state_name !== "string"
      ) {
        return null;
      }
      return parsed as TrackerWriteRequest;
    }
    if (action.type === "post_comment") {
      if (typeof action.body !== "string" || typeof action.comment_id !== "string") {
        return null;
      }
      return parsed as TrackerWriteRequest;
    }
    return null;
  } catch {
    return null;
  }
}

export function trackerWriteFromApproval(
  approval: Pick<Approval, "kind" | "details"> | null | undefined,
): TrackerWriteRequest | null {
  if (!approval || approval.kind !== TRACKER_WRITE_KIND) return null;
  return parseTrackerWriteRequest(approval.details);
}

export function trackerWriteActorName(
  request: TrackerWriteRequest,
  agents?: ReadonlyMap<AgentId, Agent>,
): string {
  if (request.actor === "user") return "You";
  if (request.actor === "system") return "System";
  return formatActor(request.actor as Actor, agents ? new Map(agents) : new Map());
}

export function trackerWriteSummary(request: TrackerWriteRequest): string {
  const provider = trackerProviderLabel(request.kind);
  const target = `${provider} ${request.external_key}`;
  if (request.action.type === "update_status") {
    const fromLabel = TASK_STATUS_LABELS[request.action.from_status] ?? request.action.from_status;
    const toLabel = TASK_STATUS_LABELS[request.action.to_status] ?? request.action.to_status;
    return `Update ${target} status (${fromLabel} → ${toLabel}, external: ${request.action.external_state_name}).`;
  }
  const preview = request.action.body.replace(/\s+/g, " ").trim();
  const clipped = preview.length > 140 ? `${preview.slice(0, 139)}…` : preview;
  return `Post comment to ${target}: “${clipped}”`;
}

export function trackerLinkBadgeAriaLabel(link: TaskTrackerLinkSummary): string {
  const provider = trackerProviderLabel(link.kind);
  const state = TRACKER_LINK_STATE_LABELS[link.sync_state];
  const detail = link.sync_state === "error" && link.last_error ? ` (${link.last_error})` : "";
  return `${provider} ${link.external_key} — ${state}${detail}`;
}
