import { ArrowRight, ExternalLink, Link2 } from "lucide-react";
import { Link } from "react-router";
import type { Agent, AgentId, ApprovalStatus, TrackerWriteRequest } from "../api/types";
import { TASK_STATUS_LABELS } from "../lib/format";
import { useInSheet } from "./sheetSlot";
import { Facts, type Fact } from "./ticket";
import {
  safeExternalTrackerUrl,
  trackerProviderLabel,
  trackerWriteActorName,
  trackerWriteSummary,
} from "../lib/trackers";

export function TrackerWriteSummary({
  request,
  agentsById,
  taskTitle,
}: {
  request: TrackerWriteRequest;
  agentsById?: ReadonlyMap<AgentId, Agent>;
  taskTitle?: string | null;
}) {
  const provider = trackerProviderLabel(request.kind);
  const safeUrl = safeExternalTrackerUrl(request.external_url);
  const actorName = trackerWriteActorName(request, agentsById);
  const taskText = taskTitle
    ? `Task #${request.task_number} ${taskTitle}`
    : `Task #${request.task_number}`;

  return (
    <div className="tracker-write-summary" data-testid="tracker-write-summary">
      <div className="tracker-write-summary-meta">
        <span className="tracker-write-summary-provider">
          {provider} · {request.integration_name}
        </span>
        <span aria-hidden="true">·</span>
        <span>by {actorName}</span>
        <span aria-hidden="true">·</span>
        {safeUrl ? (
          <a
            href={safeUrl}
            target="_blank"
            rel="noopener noreferrer"
            className="tracker-write-link tracker-write-code"
            data-testid="tracker-write-ticket-link"
          >
            <span>{request.external_key}</span>
            <ExternalLink size={12} strokeWidth={1.75} aria-hidden="true" />
          </a>
        ) : (
          <span className="tracker-write-code" data-testid="tracker-write-ticket-key">
            {request.external_key}
          </span>
        )}
        <span aria-hidden="true">·</span>
        <Link
          to={`/tasks/${request.task_id}`}
          className="tracker-write-link"
          data-testid="tracker-write-task-link"
        >
          {taskText}
        </Link>
      </div>
      <p data-testid="tracker-write-line" className="tracker-write-summary-line">
        {trackerWriteSummary(request)}
      </p>
    </div>
  );
}

/** What kind of request it is, in the app's words. */
export function trackerWriteHeading(request: TrackerWriteRequest, status: ApprovalStatus): string {
  const provider = trackerProviderLabel(request.kind);
  if (status === "approved") return `Approved update for ${provider}`;
  if (status === "rejected") return `Rejected update for ${provider}`;
  return `This will update ${provider}`;
}

export function TrackerWriteCard({
  request,
  status = "pending",
  agentsById,
  lead = [],
}: {
  request: TrackerWriteRequest;
  status?: ApprovalStatus;
  agentsById?: ReadonlyMap<AgentId, Agent>;
  /** In the approve dialog: its first facts, on the same list. */
  lead?: readonly Fact[];
}) {
  const inSheet = useInSheet();
  const provider = trackerProviderLabel(request.kind);
  const safeUrl = safeExternalTrackerUrl(request.external_url);
  const actorName = trackerWriteActorName(request, agentsById);
  const isPending = status === "pending";
  const headingText = trackerWriteHeading(request, status);
  const statusHeading = isPending ? "Proposed status change" : "Status change";
  const commentHeading = isPending ? "Proposed comment to post" : "Comment";
  const footnoteText =
    status === "approved"
      ? `Approval was recorded for this ${provider} update. Check the task or Settings → Project trackers for delivery status.`
      : status === "rejected"
        ? `This ${provider} update was rejected and was not sent to ${request.external_key}.`
        : `Approving sends this exact update to ${provider} once. Rejecting leaves ${request.external_key} unchanged.`;

  if (inSheet) {
    const action = request.action;
    const facts: Fact[] = [
      ...lead,
      { label: "Tracker", value: `${provider} · ${request.integration_name}` },
      {
        label: "External ticket",
        value: safeUrl ? (
          <a href={safeUrl} target="_blank" rel="noopener noreferrer" className="tracker-write-link">
            <span>{request.external_key}</span>
            <ExternalLink size={13} strokeWidth={1.75} aria-hidden="true" />
          </a>
        ) : (
          request.external_key
        ),
      },
      {
        label: "Zerohead task",
        value: (
          <Link to={`/tasks/${request.task_id}`} className="tk-link">
            Task #{request.task_number}
          </Link>
        ),
      },
      { label: "Triggered by", value: actorName },
    ];
    if (action.type === "update_status") {
      facts.push(
        {
          label: statusHeading,
          value: (
            <span className="inline-flex flex-wrap items-center justify-end gap-1.5">
              <span>{TASK_STATUS_LABELS[action.from_status] ?? action.from_status}</span>
              <ArrowRight size={14} strokeWidth={1.75} aria-hidden="true" />
              <span>{TASK_STATUS_LABELS[action.to_status] ?? action.to_status}</span>
            </span>
          ),
        },
        { label: `External state in ${provider}`, value: action.external_state_name },
      );
    }
    return (
      <section data-testid="tracker-write-card" data-status={status}>
        <Facts facts={facts} />
        {action.type === "update_status" ? null : (
          <div className="tk-part">
            <h3 className="tk-part-title">{commentHeading}</h3>
            <pre data-testid="tracker-write-comment" className="tk-quote">
              {action.body}
            </pre>
          </div>
        )}
        <p className="tk-note">{footnoteText}</p>
      </section>
    );
  }

  return (
    <section className="tracker-write-card" data-testid="tracker-write-card" data-status={status}>
      <h2 className="tracker-write-heading">
        <Link2 size={17} strokeWidth={1.75} aria-hidden="true" />
        <span>{headingText}</span>
      </h2>

      <dl className="tracker-write-grid">
        <div>
          <dt className="tracker-write-label">Tracker</dt>
          <dd className="tracker-write-value">
            {provider} · {request.integration_name}
          </dd>
        </div>
        <div>
          <dt className="tracker-write-label">External ticket</dt>
          <dd className="tracker-write-value tracker-write-code">
            {safeUrl ? (
              <a
                href={safeUrl}
                target="_blank"
                rel="noopener noreferrer"
                className="tracker-write-link"
              >
                <span>{request.external_key}</span>
                <ExternalLink size={13} strokeWidth={1.75} aria-hidden="true" />
              </a>
            ) : (
              <span>{request.external_key}</span>
            )}
          </dd>
        </div>
        <div>
          <dt className="tracker-write-label">Zerohead task</dt>
          <dd className="tracker-write-value">
            <Link to={`/tasks/${request.task_id}`} className="tracker-write-link">
              Task #{request.task_number}
            </Link>
          </dd>
        </div>
        <div>
          <dt className="tracker-write-label">Triggered by</dt>
          <dd className="tracker-write-value">{actorName}</dd>
        </div>
      </dl>

      <div className="tracker-write-section">
        {request.action.type === "update_status" ? (
          <div className="tracker-write-status">
            <h3 className="tracker-write-label">{statusHeading}</h3>
            <p className="tracker-write-transition">
              <span>
                {TASK_STATUS_LABELS[request.action.from_status] ?? request.action.from_status}
              </span>
              <ArrowRight size={14} strokeWidth={1.75} aria-hidden="true" />
              <span>
                {TASK_STATUS_LABELS[request.action.to_status] ?? request.action.to_status}
              </span>
            </p>
            <p className="tracker-write-sub">
              External state in {provider}:{" "}
              <span className="tracker-write-strong">{request.action.external_state_name}</span>
            </p>
          </div>
        ) : (
          <div className="tracker-write-status">
            <h3 className="tracker-write-label">{commentHeading}</h3>
            <pre data-testid="tracker-write-comment" className="tracker-write-comment">
              {request.action.body}
            </pre>
          </div>
        )}
      </div>

      <p className="tracker-write-footnote">{footnoteText}</p>
    </section>
  );
}
