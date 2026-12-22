import { AlertTriangle, ExternalLink, RefreshCw } from "lucide-react";
import { useState } from "react";
import { Link } from "react-router";
import { useSyncTrackerNow } from "../../api/hooks";
import { useApi } from "../../api/provider";
import type { Approval, CompanyId, TaskId, TaskTrackerLinkSummary } from "../../api/types";
import { formatErrorMessage } from "../../lib/errors";
import { formatRelativeTime, formatTimestamp } from "../../lib/format";
import {
  safeExternalTrackerUrl,
  TRACKER_LINK_STATE_LABELS,
  trackerLinkBadgeAriaLabel,
  trackerProviderLabel,
  trackerWriteFromApproval,
} from "../../lib/trackers";
import { Button, InlineAlert } from "../ui";

export function TrackerLinkBadges({
  links,
  className = "",
}: {
  links: readonly TaskTrackerLinkSummary[];
  className?: string;
}) {
  if (links.length === 0) return null;
  return (
    <div className={`tracker-badges ${className}`.trim()} data-testid="tracker-link-badges">
      {links.map((link) => {
        const provider = trackerProviderLabel(link.kind);
        const safeUrl = safeExternalTrackerUrl(link.external_url);
        const ariaLabel = trackerLinkBadgeAriaLabel(link);
        const title =
          link.sync_state === "error" && link.last_error
            ? `${provider} · ${link.external_key} — ${link.last_error}`
            : `${provider} · ${link.external_key} (${TRACKER_LINK_STATE_LABELS[link.sync_state]})`;
        const content = (
          <>
            {link.sync_state === "pending_approval" ? (
              <span
                className="tracker-badge-dot"
                data-state="pending_approval"
                aria-hidden="true"
              />
            ) : link.sync_state === "error" ? (
              <AlertTriangle
                size={12}
                strokeWidth={1.75}
                className="tracker-badge-error-icon"
                aria-hidden="true"
              />
            ) : null}
            <span className="tracker-badge-text">
              {provider} · {link.external_key}
            </span>
            {safeUrl ? (
              <ExternalLink
                size={11}
                strokeWidth={1.75}
                className="tracker-badge-ext"
                aria-hidden="true"
              />
            ) : null}
          </>
        );

        const key = `${link.integration_id}:${link.external_id}`;
        if (safeUrl) {
          return (
            <a
              key={key}
              href={safeUrl}
              target="_blank"
              rel="noopener noreferrer"
              draggable={false}
              className="tracker-badge"
              data-tracker-link="true"
              data-state={link.sync_state}
              title={title}
              aria-label={ariaLabel}
              onClick={(event) => event.stopPropagation()}
            >
              {content}
            </a>
          );
        }
        return (
          <span
            key={key}
            className="tracker-badge"
            data-tracker-link="true"
            data-state={link.sync_state}
            title={title}
            aria-label={ariaLabel}
          >
            {content}
          </span>
        );
      })}
    </div>
  );
}

export function TaskTrackerPanel({
  companyId,
  taskId,
  links,
  pendingApprovals,
}: {
  companyId: CompanyId;
  taskId: TaskId;
  links: readonly TaskTrackerLinkSummary[];
  pendingApprovals: readonly Approval[];
}) {
  const { hosted, isRemote } = useApi();
  const syncNow = useSyncTrackerNow();
  const [syncingId, setSyncingId] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  if (links.length === 0) return null;

  const readOnlyLocal = hosted || isRemote;

  async function handleSync(link: TaskTrackerLinkSummary) {
    if (readOnlyLocal || syncNow.isPending) return;
    setSyncingId(link.integration_id);
    setError(null);
    setNotice(null);
    try {
      const report = await syncNow.mutateAsync({
        company_id: companyId,
        integration_id: link.integration_id,
      });
      if (report.error) {
        setError(report.error);
      } else {
        setNotice(`Synced ${link.integration_name}.`);
      }
    } catch (err) {
      setError(formatErrorMessage(err, "Could not sync this tracker."));
    } finally {
      setSyncingId(null);
    }
  }

  return (
    <section
      className="tracker-detail-panel"
      aria-label="Linked project tracker"
      data-testid="task-tracker-panel"
    >
      <div className="tracker-detail-head">
        <h2 className="tracker-detail-title">External tracker</h2>
        {readOnlyLocal ? (
          <span className="tracker-detail-local-note">
            Manual sync runs on this computer itself.
          </span>
        ) : null}
      </div>

      {error ? <InlineAlert className="text-xs">{error}</InlineAlert> : null}
      {notice ? (
        <p className="tracker-detail-notice" role="status">
          {notice}
        </p>
      ) : null}

      <ul className="tracker-detail-list">
        {links.map((link) => {
          const provider = trackerProviderLabel(link.kind);
          const safeUrl = safeExternalTrackerUrl(link.external_url);
          const matchingApproval = pendingApprovals.find((a) => {
            if (a.status !== "pending") return false;
            const req = trackerWriteFromApproval(a);
            return (
              req !== null &&
              req.task_id === taskId &&
              req.integration_id === link.integration_id &&
              req.external_id === link.external_id
            );
          });
          const isSyncing = syncingId === link.integration_id && syncNow.isPending;

          return (
            <li
              key={`${link.integration_id}:${link.external_id}`}
              className="tracker-detail-row"
            >
              <div className="tracker-detail-main">
                <div className="tracker-detail-line">
                  <span className="tracker-detail-provider">
                    {provider} · {link.integration_name}
                  </span>
                  {safeUrl ? (
                    <a
                      href={safeUrl}
                      target="_blank"
                      rel="noopener noreferrer"
                      className="tracker-detail-key"
                    >
                      <span>{link.external_key}</span>
                      <ExternalLink size={12} strokeWidth={1.75} aria-hidden="true" />
                    </a>
                  ) : (
                    <span className="tracker-detail-key">{link.external_key}</span>
                  )}
                </div>

                <div className="tracker-detail-meta">
                  <span>External status: {link.external_status || "Unknown"}</span>
                  <span>
                    ·{" "}
                    {link.last_synced_at != null ? (
                      <time
                        dateTime={new Date(link.last_synced_at).toISOString()}
                        title={formatTimestamp(link.last_synced_at)}
                      >
                        Synced {formatRelativeTime(link.last_synced_at)}
                      </time>
                    ) : (
                      "Not synced yet"
                    )}
                  </span>
                  <span className="tracker-detail-state" data-state={link.sync_state}>
                    {link.sync_state === "pending_approval" ? (
                      <>
                        <span className="dot" data-tone="you" aria-hidden="true" />
                        <span>Waiting for approval</span>{" "}
                        <Link
                          to={matchingApproval ? `/approvals/${matchingApproval.id}` : "/approvals"}
                          className="tracker-detail-approval-link"
                        >
                          Review in Approvals
                        </Link>
                      </>
                    ) : link.sync_state === "error" ? (
                      <>
                        <AlertTriangle size={13} strokeWidth={1.75} aria-hidden="true" />
                        <span>Sync error</span>
                      </>
                    ) : (
                      <span>Synced</span>
                    )}
                  </span>
                </div>

                {link.sync_state === "error" && link.last_error ? (
                  <p className="tracker-detail-error">{link.last_error}</p>
                ) : null}
              </div>

              <div className="tracker-detail-actions">
                <Button
                  size="sm"
                  variant="secondary"
                  disabled={readOnlyLocal || syncNow.isPending}
                  title={readOnlyLocal ? "Sync trackers on this computer itself." : undefined}
                  onClick={() => void handleSync(link)}
                >
                  <RefreshCw size={13} strokeWidth={1.75} aria-hidden="true" />
                  {isSyncing ? "Syncing…" : "Sync now"}
                </Button>
              </div>
            </li>
          );
        })}
      </ul>
    </section>
  );
}
