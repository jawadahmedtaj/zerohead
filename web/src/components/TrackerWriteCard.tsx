import { ArrowRight, ExternalLink, Link2 } from "lucide-react";
import { Link } from "react-router";
import type { Agent, AgentId, TrackerWriteRequest } from "../api/types";
import { TASK_STATUS_LABELS } from "../lib/format";
import {
  safeExternalTrackerUrl,
  trackerProviderLabel,
  trackerWriteActorName,
} from "../lib/trackers";

export function TrackerWriteCard({
  request,
  agentsById,
}: {
  request: TrackerWriteRequest;
  agentsById?: ReadonlyMap<AgentId, Agent>;
}) {
  const provider = trackerProviderLabel(request.kind);
  const safeUrl = safeExternalTrackerUrl(request.external_url);
  const actorName = trackerWriteActorName(request, agentsById);

  return (
    <section className="tracker-write-card" data-testid="tracker-write-card">
      <h2 className="tracker-write-heading">
        <Link2 size={17} strokeWidth={1.75} aria-hidden="true" />
        <span>This will update {provider}</span>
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
            <h3 className="tracker-write-label">Proposed status change</h3>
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
            <h3 className="tracker-write-label">Proposed comment to post</h3>
            <pre data-testid="tracker-write-comment" className="tracker-write-comment">
              {request.action.body}
            </pre>
          </div>
        )}
      </div>

      <p className="tracker-write-footnote">
        Approving sends this exact update to {provider} once. Rejecting leaves {request.external_key}{" "}
        unchanged.
      </p>
    </section>
  );
}
