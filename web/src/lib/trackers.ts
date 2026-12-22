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

export function approvalKindLabel(kind: string): string {
  return kind === TRACKER_WRITE_KIND ? "Tracker update" : kind;
}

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
