import {
  AlertTriangle,
  CheckCircle2,
  Copy,
  KeyRound,
  Link2,
  Plus,
  RefreshCw,
  SlidersHorizontal,
  Trash2,
} from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import {
  useAgents,
  useCreateTracker,
  useDeleteTracker,
  useDiscoverTracker,
  useProjects,
  useSyncTrackerNow,
  useTaskTeams,
  useTestTracker,
  useTrackers,
  useUpdateTracker,
} from "../../api/hooks";
import { useApi } from "../../api/provider";
import { hasTrackers } from "../../api/serverInfo";
import type {
  Agent,
  CompanyId,
  Project,
  TaskPriority,
  TaskStatus,
  Team,
  TrackerAuthKind,
  TrackerContainer,
  TrackerKind,
  TrackerMapping,
  TrackerMappingInput,
  TrackerStatusMapping,
  TrackerSyncMode,
  TrackerSyncReport,
  TrackerTargetState,
  TrackerView,
  TrackerWorkspaceInfo,
} from "../../api/types";
import { AssigneeOptions } from "../../components/task/TaskMetadataCard";
import { Button, Card, Field, InlineAlert, Input, Select } from "../../components/ui";
import { formatErrorMessage } from "../../lib/errors";
import {
  formatRelativeTime,
  formatTimestamp,
  TASK_PRIORITY_LABELS,
  TASK_PRIORITY_ORDER,
  TASK_STATUS_LABELS,
} from "../../lib/format";
import { assigneeFields, TEAM_ASSIGNEE } from "../../lib/teams";
import {
  formatContainerPath,
  formatPollInterval,
  TRACKER_AUTH_LABELS,
  TRACKER_PROVIDERS,
  TRACKER_STATUS_ROWS,
  TRACKER_SYNC_MODE_LABELS,
  TRACKER_SYNC_STATUS_LABELS,
  trackerProviderLabel,
} from "../../lib/trackers";

const REMOTE_NOTICE =
  "Connect, edit, or sync project trackers on this computer itself. Remote sessions can view status and mappings, run saved-connection tests, and decide approvals.";

const SYNC_MODE_OPTIONS: ReadonlyArray<{
  value: TrackerSyncMode;
  label: string;
  detail: string;
}> = [
  {
    value: "approval_required",
    label: "Review before write (Approval queue) — recommended",
    detail:
      "Status changes and task comments (from you and agents) wait in Approvals before writing to Linear or ClickUp.",
  },
  {
    value: "auto_sync",
    label: "Auto-sync",
    detail:
      "Push status transitions and all non-system task comments (owner and agent comments) automatically with a full Activity audit trail.",
  },
];

function isOneTimeWebhookPath(path: string | null | undefined): path is string {
  return Boolean(path && path.startsWith("/api/webhooks/trackers/") && !path.includes("…"));
}

function formatSyncReport(report: TrackerSyncReport): string {
  const parts: string[] = [];
  if (report.pulled_created > 0) parts.push(`${report.pulled_created} new`);
  if (report.pulled_updated > 0) parts.push(`${report.pulled_updated} updated`);
  if (report.pushed_count > 0) parts.push(`${report.pushed_count} pushed`);
  if (report.queued_approvals > 0) parts.push(`${report.queued_approvals} queued for approval`);
  if (report.skipped_echoes > 0) parts.push(`${report.skipped_echoes} echoes skipped`);
  if (parts.length === 0) return "No changes on last pass.";
  return parts.join(" · ");
}

function mappingAssigneeValue(m: TrackerMappingInput): string {
  if (m.assignee_team_id) return `${TEAM_ASSIGNEE}${m.assignee_team_id}`;
  return m.assignee_agent_id ?? "";
}

function toMappingInput(m: TrackerMapping): TrackerMappingInput {
  return {
    external_container_id: m.external_container_id,
    external_container_name: m.external_container_name,
    external_container_kind: m.external_container_kind,
    ...(m.project_id ? { project_id: m.project_id } : {}),
    ...(m.assignee_agent_id ? { assignee_agent_id: m.assignee_agent_id } : {}),
    ...(m.assignee_team_id ? { assignee_team_id: m.assignee_team_id } : {}),
    default_priority: m.default_priority,
    ...(m.status_map_override && m.status_map_override.length > 0
      ? { status_map_override: m.status_map_override.map((s) => ({ ...s })) }
      : {}),
  };
}

function canonicalStatusMap(rows: readonly TrackerStatusMapping[] | undefined): string {
  if (!rows || rows.length === 0) return "[]";
  const sorted = [...rows]
    .map((s) => ({
      task_status: s.task_status,
      external_state_id: s.external_state_id,
      external_state_name: s.external_state_name,
      external_state_type: s.external_state_type ?? null,
    }))
    .sort((a, b) =>
      `${a.task_status}:${a.external_state_id}`.localeCompare(
        `${b.task_status}:${b.external_state_id}`,
      ),
    );
  return JSON.stringify(sorted);
}

function canonicalMappings(rows: readonly TrackerMappingInput[]): string {
  const normalized = rows.map((m) => ({
    external_container_id: m.external_container_id,
    external_container_name: m.external_container_name,
    external_container_kind: m.external_container_kind,
    project_id: m.project_id ?? null,
    assignee_agent_id: m.assignee_agent_id ?? null,
    assignee_team_id: m.assignee_team_id ?? null,
    default_priority: m.default_priority ?? "medium",
    status_map_override: canonicalStatusMap(m.status_map_override),
  }));
  return JSON.stringify(normalized);
}

interface DisambiguatedState {
  id: string;
  name: string;
  state_type: string | null;
  label: string;
}

function buildIntegrationStateOptions(
  discovered: readonly TrackerContainer[],
  mappedContainerIds: ReadonlySet<string>,
  currentStatusMap: readonly TrackerStatusMapping[],
): DisambiguatedState[] {
  // Prioritize containers that are actually mapped; fall back to all discovered containers if none mapped yet.
  const mappedContainers = discovered.filter((c) => mappedContainerIds.has(c.id));
  const pool = mappedContainers.length > 0 ? mappedContainers : discovered;
  const multiContainer = pool.length > 1;
  const byId = new Map<string, DisambiguatedState>();

  for (const container of pool) {
    const scopeName = formatContainerPath(container);
    for (const state of container.states) {
      if (!byId.has(state.id)) {
        byId.set(state.id, {
          id: state.id,
          name: state.name,
          state_type: state.state_type ?? null,
          label: multiContainer ? `${state.name} — ${scopeName}` : state.name,
        });
      }
    }
  }
  for (const row of currentStatusMap) {
    if (!byId.has(row.external_state_id)) {
      byId.set(row.external_state_id, {
        id: row.external_state_id,
        name: row.external_state_name,
        state_type: row.external_state_type ?? null,
        label: row.external_state_name,
      });
    }
  }
  return Array.from(byId.values());
}

function buildContainerStateOptions(
  container: TrackerContainer | undefined,
  currentOverride: readonly TrackerStatusMapping[] | undefined,
): TrackerTargetState[] {
  const byId = new Map<string, TrackerTargetState>();
  for (const state of container?.states ?? []) {
    if (!byId.has(state.id)) byId.set(state.id, state);
  }
  for (const row of currentOverride ?? []) {
    if (!byId.has(row.external_state_id)) {
      byId.set(row.external_state_id, {
        id: row.external_state_id,
        name: row.external_state_name,
        state_type: row.external_state_type ?? null,
      });
    }
  }
  return Array.from(byId.values());
}

export function TrackersCard() {
  const { connection, activeCompanyId, hosted, isRemote } = useApi();
  const trackersQuery = useTrackers(activeCompanyId);
  const projectsQuery = useProjects(activeCompanyId);
  const agentsQuery = useAgents(activeCompanyId);
  const teams = useTaskTeams(activeCompanyId);

  const [adding, setAdding] = useState(false);
  const [expandedId, setExpandedId] = useState<string | null>(null);
  const [oneTimeWebhookPaths, setOneTimeWebhookPaths] = useState<Record<string, string>>({});

  // Never carry transient webhook paths or expanded rows across companies.
  useEffect(() => {
    setAdding(false);
    setExpandedId(null);
    setOneTimeWebhookPaths({});
  }, [activeCompanyId]);

  if (!hasTrackers(connection.server)) return null;

  const readOnlyLocal = hosted || isRemote;
  const integrations = trackersQuery.data ?? [];
  const projects = projectsQuery.data ?? [];
  const agents = agentsQuery.data ?? [];

  function rememberWebhookPath(view: TrackerView) {
    if (isOneTimeWebhookPath(view.webhook_path)) {
      setOneTimeWebhookPaths((prev) => ({ ...prev, [view.integration.id]: view.webhook_path! }));
    }
  }

  function dismissWebhookPath(id: string) {
    setOneTimeWebhookPaths((prev) => {
      const next = { ...prev };
      delete next[id];
      return next;
    });
  }

  return (
    <Card
      id="trackers"
      className="space-y-4 p-4 scroll-mt-4 text-sm"
      data-testid="trackers-settings-card"
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h2 className="flex items-center gap-2 font-semibold">
          <Link2 size={17} strokeWidth={1.75} aria-hidden="true" /> Project trackers
        </h2>
        {activeCompanyId && !readOnlyLocal ? (
          <Button
            size="sm"
            variant="secondary"
            onClick={() => setAdding((open) => !open)}
          >
            <Plus size={15} strokeWidth={1.75} aria-hidden="true" />
            {adding ? "Close form" : "Connect tracker"}
          </Button>
        ) : null}
      </div>

      <p className="text-[var(--text-secondary)]">
        Sync company work tasks directly with Linear or ClickUp. Personal todos never sync to
        trackers. Outbound writes wait in Approvals unless you switch an integration to Auto-sync.
      </p>

      {readOnlyLocal ? (
        <p className="tracker-local-notice" data-testid="trackers-remote-notice">
          {REMOTE_NOTICE}
        </p>
      ) : null}

      {!activeCompanyId ? (
        <p className="border-t border-[var(--line)] pt-3 text-[var(--text-secondary)]">
          Create or select a company to connect Linear or ClickUp project trackers.
        </p>
      ) : (
        <>
          {adding && !readOnlyLocal ? (
            <ConnectTrackerForm
              companyId={activeCompanyId}
              onCreated={(view) => {
                rememberWebhookPath(view);
                setAdding(false);
                setExpandedId(view.integration.id);
              }}
              onCancel={() => setAdding(false)}
            />
          ) : null}

          {trackersQuery.error ? (
            <InlineAlert>
              {formatErrorMessage(trackersQuery.error, "Could not load project trackers.")}
            </InlineAlert>
          ) : trackersQuery.isLoading ? (
            <p className="text-[var(--text-secondary)]">Loading project trackers…</p>
          ) : integrations.length === 0 ? (
            <p className="border-t border-[var(--line)] pt-3 text-[var(--text-muted)]">
              No project trackers connected for this company yet.
            </p>
          ) : (
            <ul className="tracker-list" aria-label="Connected project trackers">
              {integrations.map((view) => (
                <TrackerIntegrationRow
                  key={view.integration.id}
                  companyId={activeCompanyId}
                  view={view}
                  projects={projects}
                  agents={agents}
                  teams={teams}
                  readOnlyLocal={readOnlyLocal}
                  expanded={expandedId === view.integration.id}
                  oneTimeWebhookPath={oneTimeWebhookPaths[view.integration.id] ?? null}
                  onToggleExpand={() =>
                    setExpandedId((prev) =>
                      prev === view.integration.id ? null : view.integration.id,
                    )
                  }
                  onSaved={rememberWebhookPath}
                  onDismissWebhookPath={() => dismissWebhookPath(view.integration.id)}
                  onDeleted={() => {
                    dismissWebhookPath(view.integration.id);
                    setExpandedId((prev) => (prev === view.integration.id ? null : prev));
                  }}
                />
              ))}
            </ul>
          )}
        </>
      )}
    </Card>
  );
}

function ConnectTrackerForm({
  companyId,
  onCreated,
  onCancel,
}: {
  companyId: CompanyId;
  onCreated: (view: TrackerView) => void;
  onCancel: () => void;
}) {
  const testTracker = useTestTracker();
  const createTracker = useCreateTracker();

  const [kind, setKind] = useState<TrackerKind>("linear");
  const [name, setName] = useState("");
  const [authKind, setAuthKind] = useState<TrackerAuthKind>("api_token");
  const [credential, setCredential] = useState("");
  const [testInfo, setTestInfo] = useState<TrackerWorkspaceInfo | null>(null);
  const [error, setError] = useState<string | null>(null);
  const testSeqRef = useRef(0);
  const [activeTestSeq, setActiveTestSeq] = useState<number | null>(null);

  useEffect(() => {
    return () => {
      testSeqRef.current += 1;
    };
  }, []);

  const provider = TRACKER_PROVIDERS.find((p) => p.kind === kind) ?? TRACKER_PROVIDERS[0]!;
  const isTesting = activeTestSeq !== null && activeTestSeq === testSeqRef.current;

  function invalidateInFlightTest() {
    testSeqRef.current += 1;
    setActiveTestSeq(null);
    setTestInfo(null);
  }

  async function handleTest() {
    const token = credential.trim();
    if (!token) {
      setError("Paste a token before testing the connection.");
      return;
    }
    const seq = testSeqRef.current + 1;
    testSeqRef.current = seq;
    setActiveTestSeq(seq);
    setError(null);
    setTestInfo(null);
    try {
      // Pre-save tests strictly omit `integration_id`.
      const info = await testTracker.mutateAsync({
        company_id: companyId,
        kind,
        auth_kind: authKind,
        credential: token,
      });
      if (testSeqRef.current !== seq) return;
      setTestInfo(info);
    } catch (err) {
      if (testSeqRef.current !== seq) return;
      setError(formatErrorMessage(err, "Could not reach this tracker workspace."));
    } finally {
      setActiveTestSeq((cur) => (cur === seq ? null : cur));
    }
  }

  async function handleSubmit(event: React.FormEvent) {
    event.preventDefault();
    const token = credential.trim();
    if (!token) {
      setError("Paste a token to connect this tracker.");
      return;
    }
    setError(null);
    try {
      const created = await createTracker.mutateAsync({
        company_id: companyId,
        kind,
        auth_kind: authKind,
        credential: token,
        ...(name.trim() ? { name: name.trim() } : {}),
      });
      // Clear secret input immediately after save.
      setCredential("");
      setName("");
      setTestInfo(null);
      onCreated(created);
    } catch (err) {
      setError(formatErrorMessage(err, "Could not connect this tracker."));
    }
  }

  return (
    <form
      onSubmit={(e) => void handleSubmit(e)}
      className="tracker-connect-box"
      data-testid="tracker-connect-form"
    >
      <div className="tracker-connect-grid">
        <Field label="Provider" htmlFor="tracker-new-kind">
          <Select
            id="tracker-new-kind"
            value={kind}
            onChange={(e) => {
              invalidateInFlightTest();
              setKind(e.target.value as TrackerKind);
              setCredential("");
              setError(null);
            }}
          >
            {TRACKER_PROVIDERS.map((option) => (
              <option key={option.kind} value={option.kind}>
                {option.label}
              </option>
            ))}
          </Select>
        </Field>

        <Field label="Auth kind" htmlFor="tracker-new-auth">
          <Select
            id="tracker-new-auth"
            value={authKind}
            onChange={(e) => {
              invalidateInFlightTest();
              setAuthKind(e.target.value as TrackerAuthKind);
              setError(null);
            }}
          >
            {(Object.keys(TRACKER_AUTH_LABELS) as TrackerAuthKind[]).map((key) => (
              <option key={key} value={key}>
                {TRACKER_AUTH_LABELS[key]}
              </option>
            ))}
          </Select>
        </Field>
      </div>

      <Field
        label="Connection name (optional)"
        htmlFor="tracker-new-name"
        hint="Defaults to the workspace name discovered from the provider."
      >
        <Input
          id="tracker-new-name"
          value={name}
          placeholder={`e.g. ${provider.label} Engineering`}
          onChange={(e) => setName(e.target.value)}
        />
      </Field>

      <Field
        label={TRACKER_AUTH_LABELS[authKind]}
        htmlFor="tracker-new-token"
        hint={`${provider.tokenHint} Sealed locally with connector.key and never shown again.`}
      >
        <Input
          id="tracker-new-token"
          type="password"
          autoComplete="off"
          spellCheck={false}
          value={credential}
          placeholder="Paste token"
          onChange={(e) => {
            invalidateInFlightTest();
            setCredential(e.target.value);
          }}
        />
      </Field>

      {testInfo ? (
        <p className="tracker-test-ok" data-testid="tracker-test-result" role="status">
          <CheckCircle2 size={15} strokeWidth={1.75} aria-hidden="true" />
          <span>
            Connected to <strong>{testInfo.name}</strong>
            {testInfo.viewer_label ? ` (${testInfo.viewer_label})` : ""}.
          </span>
        </p>
      ) : null}

      {error ? <InlineAlert>{error}</InlineAlert> : null}

      <div className="flex flex-wrap items-center gap-2">
        <Button
          type="button"
          size="sm"
          variant="secondary"
          disabled={isTesting || createTracker.isPending || !credential.trim()}
          onClick={() => void handleTest()}
        >
          {isTesting ? "Testing…" : "Test connection"}
        </Button>
        <Button
          type="submit"
          size="sm"
          variant="primary"
          disabled={createTracker.isPending || !credential.trim()}
        >
          {createTracker.isPending ? "Connecting…" : `Connect ${provider.label}`}
        </Button>
        <Button
          type="button"
          size="sm"
          variant="ghost"
          disabled={createTracker.isPending}
          onClick={onCancel}
        >
          Cancel
        </Button>
      </div>
    </form>
  );
}

function TrackerIntegrationRow({
  companyId,
  view,
  projects,
  agents,
  teams,
  readOnlyLocal,
  expanded,
  oneTimeWebhookPath,
  onToggleExpand,
  onSaved,
  onDismissWebhookPath,
  onDeleted,
}: {
  companyId: CompanyId;
  view: TrackerView;
  projects: readonly Project[];
  agents: readonly Agent[];
  teams: readonly Team[] | undefined;
  readOnlyLocal: boolean;
  expanded: boolean;
  oneTimeWebhookPath: string | null;
  onToggleExpand: () => void;
  onSaved: (view: TrackerView) => void;
  onDismissWebhookPath: () => void;
  onDeleted: () => void;
}) {
  const syncNow = useSyncTrackerNow();
  const testSaved = useTestTracker();
  const [syncNotice, setSyncNotice] = useState<string | null>(null);
  const [syncError, setSyncError] = useState<string | null>(null);
  const [testNotice, setTestNotice] = useState<string | null>(null);
  const [copiedPath, setCopiedPath] = useState(false);
  const savedTestSeqRef = useRef(0);

  useEffect(() => {
    savedTestSeqRef.current += 1;
    return () => {
      savedTestSeqRef.current += 1;
    };
  }, [companyId, view.integration.id]);

  const { integration } = view;
  const providerLabel = trackerProviderLabel(integration.kind);
  const statusLabel = syncNow.isPending
    ? "Syncing"
    : !view.enabled
      ? "Disabled"
      : TRACKER_SYNC_STATUS_LABELS[integration.last_sync_status];
  const isError = !syncNow.isPending && view.enabled && integration.last_sync_status === "error";

  async function handleSyncNow() {
    if (readOnlyLocal || !view.enabled || syncNow.isPending) return;
    setSyncError(null);
    setSyncNotice(null);
    try {
      const report = await syncNow.mutateAsync({
        company_id: companyId,
        integration_id: integration.id,
      });
      if (report.error) {
        setSyncError(report.error);
      } else {
        setSyncNotice(formatSyncReport(report));
      }
    } catch (err) {
      setSyncError(formatErrorMessage(err, "Sync failed."));
    }
  }

  async function handleTestSaved() {
    const seq = savedTestSeqRef.current + 1;
    savedTestSeqRef.current = seq;
    setTestNotice(null);
    setSyncError(null);
    try {
      const info = await testSaved.mutateAsync({
        company_id: companyId,
        integration_id: integration.id,
      });
      if (savedTestSeqRef.current !== seq) return;
      setTestNotice(
        `Verified ${info.name}${info.viewer_label ? ` (${info.viewer_label})` : ""}.`,
      );
    } catch (err) {
      if (savedTestSeqRef.current !== seq) return;
      setSyncError(formatErrorMessage(err, "Connection test failed."));
    }
  }

  async function handleCopyPath(path: string) {
    try {
      await navigator.clipboard.writeText(path);
      setCopiedPath(true);
      window.setTimeout(() => setCopiedPath(false), 2000);
    } catch {
      setSyncError("Could not copy webhook path to clipboard.");
    }
  }

  return (
    <li className="tracker-row" data-testid={`tracker-row-${integration.id}`}>
      <div className="tracker-row-head">
        <div className="tracker-row-identity">
          <div className="tracker-row-title-line">
            <span className="tracker-provider-pill">{providerLabel}</span>
            <span className="tracker-row-name">{integration.name}</span>
            <span
              className="tracker-sync-state"
              data-state={
                syncNow.isPending
                  ? "syncing"
                  : isError
                    ? "error"
                    : view.enabled
                      ? integration.last_sync_status
                      : "disabled"
              }
            >
              {syncNow.isPending ? (
                <span className="dot" data-tone="alive" aria-hidden="true" />
              ) : isError ? (
                <AlertTriangle size={14} strokeWidth={1.75} aria-hidden="true" />
              ) : null}
              {statusLabel}
            </span>
          </div>

          <p className="tracker-row-meta">
            <span>Workspace: {integration.workspace_name}</span>
            <span>· {TRACKER_SYNC_MODE_LABELS[integration.sync_mode]}</span>
            <span>
              · {view.linked_task_count}{" "}
              {view.linked_task_count === 1 ? "linked task" : "linked tasks"}
            </span>
            {view.pending_task_count > 0 ? (
              <span className="tracker-meta-attention">
                · {view.pending_task_count} waiting for approval
              </span>
            ) : null}
            {view.failed_task_count > 0 ? (
              <span>· {view.failed_task_count} failed</span>
            ) : null}
            <span>
              ·{" "}
              {integration.last_synced_at != null ? (
                <time
                  dateTime={new Date(integration.last_synced_at).toISOString()}
                  title={formatTimestamp(integration.last_synced_at)}
                >
                  Synced {formatRelativeTime(integration.last_synced_at)}
                </time>
              ) : (
                "Never synced"
              )}
            </span>
          </p>
        </div>

        <div className="tracker-row-actions">
          <Button
            size="sm"
            variant="secondary"
            disabled={readOnlyLocal || !view.enabled || syncNow.isPending}
            title={
              readOnlyLocal
                ? "Sync trackers on this computer itself."
                : !view.enabled
                  ? "Enable a sync direction before syncing."
                  : undefined
            }
            onClick={() => void handleSyncNow()}
          >
            <RefreshCw size={14} strokeWidth={1.75} aria-hidden="true" />
            {syncNow.isPending ? "Syncing…" : "Sync now"}
          </Button>
          <Button
            size="sm"
            variant="ghost"
            disabled={!view.enabled || testSaved.isPending}
            onClick={() => void handleTestSaved()}
          >
            {testSaved.isPending ? "Testing…" : "Test"}
          </Button>
          <Button
            size="sm"
            variant="ghost"
            aria-expanded={expanded}
            onClick={onToggleExpand}
          >
            <SlidersHorizontal size={14} strokeWidth={1.75} aria-hidden="true" />
            {expanded ? "Hide" : readOnlyLocal ? "View mappings" : "Configure"}
          </Button>
        </div>
      </div>

      {integration.last_error ? (
        <p className="tracker-inline-error" role="status">
          <AlertTriangle size={14} strokeWidth={1.75} aria-hidden="true" />
          <span>{integration.last_error}</span>
        </p>
      ) : null}

      {syncError ? <InlineAlert>{syncError}</InlineAlert> : null}

      {syncNotice ? (
        <p className="tracker-row-report" role="status">
          {syncNotice}
        </p>
      ) : view.last_report ? (
        <p className="tracker-row-report">
          Last pass: {formatSyncReport(view.last_report)}
        </p>
      ) : null}

      {testNotice ? (
        <p className="tracker-test-ok" role="status">
          <CheckCircle2 size={14} strokeWidth={1.75} aria-hidden="true" />
          <span>{testNotice}</span>
        </p>
      ) : null}

      {oneTimeWebhookPath ? (
        <div className="tracker-webhook-once" data-testid="tracker-webhook-once" role="status">
          <div className="tracker-webhook-once-head">
            <span className="font-semibold text-[var(--text)]">One-time webhook path</span>
            <span className="text-xs text-[var(--text-muted)]">
              Save this path now — zerohead only shows it once.
            </span>
          </div>
          <div className="tracker-webhook-once-body">
            <code className="tracker-code-pill">{oneTimeWebhookPath}</code>
            <div className="flex items-center gap-2">
              <Button
                size="sm"
                variant="secondary"
                onClick={() => void handleCopyPath(oneTimeWebhookPath)}
              >
                <Copy size={14} strokeWidth={1.75} aria-hidden="true" />
                {copiedPath ? "Copied" : "Copy path"}
              </Button>
              <Button size="sm" variant="ghost" onClick={onDismissWebhookPath}>
                Done
              </Button>
            </div>
          </div>
        </div>
      ) : null}

      {expanded ? (
        <TrackerPolicyEditor
          key={integration.id}
          companyId={companyId}
          view={view}
          projects={projects}
          agents={agents}
          teams={teams}
          readOnlyLocal={readOnlyLocal}
          onSaved={onSaved}
          onDeleted={onDeleted}
        />
      ) : null}
    </li>
  );
}

function TrackerPolicyEditor({
  companyId,
  view,
  projects,
  agents,
  teams,
  readOnlyLocal,
  onSaved,
  onDeleted,
}: {
  companyId: CompanyId;
  view: TrackerView;
  projects: readonly Project[];
  agents: readonly Agent[];
  teams: readonly Team[] | undefined;
  readOnlyLocal: boolean;
  onSaved: (view: TrackerView) => void;
  onDeleted: () => void;
}) {
  const discover = useDiscoverTracker();
  const updateTracker = useUpdateTracker();
  const deleteTracker = useDeleteTracker();

  const { integration } = view;
  const provider =
    TRACKER_PROVIDERS.find((p) => p.kind === integration.kind) ?? TRACKER_PROVIDERS[0]!;

  const initialMappings = useMemo(() => view.mappings.map(toMappingInput), [view.mappings]);
  const initialMappingsKey = useMemo(() => canonicalMappings(initialMappings), [initialMappings]);
  const initialStatusMapKey = useMemo(
    () => canonicalStatusMap(integration.status_map),
    [integration.status_map],
  );

  const [name, setName] = useState(integration.name);
  const [syncMode, setSyncMode] = useState<TrackerSyncMode>(integration.sync_mode);
  const [pullEnabled, setPullEnabled] = useState(integration.pull_enabled);
  const [pushStatusEnabled, setPushStatusEnabled] = useState(integration.push_status_enabled);
  const [pushCommentsEnabled, setPushCommentsEnabled] = useState(integration.push_comments_enabled);

  const initialMinutes = integration.poll_interval_s % 60 === 0 && integration.poll_interval_s >= 60;
  const [pollUnit, setPollUnit] = useState<"seconds" | "minutes">(
    initialMinutes ? "minutes" : "seconds",
  );
  const [pollValue, setPollValue] = useState(
    String(initialMinutes ? integration.poll_interval_s / 60 : integration.poll_interval_s),
  );

  const [webhookEnabled, setWebhookEnabled] = useState(integration.webhook_enabled);
  const [webhookSecret, setWebhookSecret] = useState("");
  const [rotateCredential, setRotateCredential] = useState("");
  const [rotateAuthKind, setRotateAuthKind] = useState<TrackerAuthKind>(integration.auth_kind);

  const [mappings, setMappings] = useState<TrackerMappingInput[]>(() => initialMappings);
  const [statusMap, setStatusMap] = useState<TrackerStatusMapping[]>(() =>
    integration.status_map.map((s) => ({ ...s })),
  );
  const [discovered, setDiscovered] = useState<TrackerContainer[]>([]);
  const [selectedContainerId, setSelectedContainerId] = useState("");
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  const discoveredById = useMemo(
    () => new Map(discovered.map((c) => [c.id, c])),
    [discovered],
  );
  const mappedContainerIds = useMemo(
    () => new Set(mappings.map((m) => m.external_container_id)),
    [mappings],
  );
  const integrationStateOptions = useMemo(
    () => buildIntegrationStateOptions(discovered, mappedContainerIds, statusMap),
    [discovered, mappedContainerIds, statusMap],
  );
  const unmappedContainers = useMemo(
    () => discovered.filter((c) => !mappedContainerIds.has(c.id)),
    [discovered, mappedContainerIds],
  );

  const mappingsChanged = useMemo(
    () => canonicalMappings(mappings) !== initialMappingsKey,
    [mappings, initialMappingsKey],
  );
  const statusMapChanged = useMemo(
    () => canonicalStatusMap(statusMap) !== initialStatusMapKey,
    [statusMap, initialStatusMapKey],
  );
  const anyDirection = pullEnabled || pushStatusEnabled || pushCommentsEnabled;
  const pushDirectionsChanged =
    pushStatusEnabled !== integration.push_status_enabled ||
    pushCommentsEnabled !== integration.push_comments_enabled ||
    (!anyDirection && (integration.push_status_enabled || integration.push_comments_enabled));
  const credentialChanged = rotateCredential.trim().length > 0;
  const willRevokePending =
    mappingsChanged || statusMapChanged || pushDirectionsChanged || credentialChanged;

  const currentPollSeconds = computedPollSeconds();
  const isDirty =
    (name.trim() || integration.name) !== integration.name ||
    syncMode !== integration.sync_mode ||
    pullEnabled !== integration.pull_enabled ||
    pushStatusEnabled !== integration.push_status_enabled ||
    pushCommentsEnabled !== integration.push_comments_enabled ||
    currentPollSeconds !== integration.poll_interval_s ||
    webhookEnabled !== integration.webhook_enabled ||
    webhookSecret.trim().length > 0 ||
    credentialChanged ||
    rotateAuthKind !== integration.auth_kind ||
    mappingsChanged ||
    statusMapChanged;

  function applyViewToForm(nextView: TrackerView) {
    const nextInt = nextView.integration;
    const nextMinutes = nextInt.poll_interval_s % 60 === 0 && nextInt.poll_interval_s >= 60;
    setName(nextInt.name);
    setSyncMode(nextInt.sync_mode);
    setPullEnabled(nextInt.pull_enabled);
    setPushStatusEnabled(nextInt.push_status_enabled);
    setPushCommentsEnabled(nextInt.push_comments_enabled);
    setPollUnit(nextMinutes ? "minutes" : "seconds");
    setPollValue(String(nextMinutes ? nextInt.poll_interval_s / 60 : nextInt.poll_interval_s));
    setWebhookEnabled(nextInt.webhook_enabled);
    setWebhookSecret("");
    setRotateCredential("");
    setRotateAuthKind(nextInt.auth_kind);
    setMappings(nextView.mappings.map(toMappingInput));
    setStatusMap(nextInt.status_map.map((s) => ({ ...s })));
  }

  function resetEdits() {
    applyViewToForm(view);
    setError(null);
    setNotice(null);
  }

  async function handleDiscover() {
    setError(null);
    setNotice(null);
    try {
      const containers = await discover.mutateAsync({
        company_id: companyId,
        integration_id: integration.id,
      });
      setDiscovered(containers);
      const firstUnmapped = containers.find(
        (c) => !mappings.some((m) => m.external_container_id === c.id),
      );
      setSelectedContainerId(firstUnmapped?.id ?? "");
      setNotice(
        containers.length === 0
          ? "No containers returned by this workspace."
          : `Discovered ${containers.length} ${containers.length === 1 ? "container" : "containers"}.`,
      );
    } catch (err) {
      setError(formatErrorMessage(err, "Could not discover containers from this tracker."));
    }
  }

  function addDiscoveredContainer() {
    const target = discovered.find((c) => c.id === selectedContainerId);
    if (!target) return;
    if (mappings.some((m) => m.external_container_id === target.id)) return;
    const nextMappings: TrackerMappingInput[] = [
      ...mappings,
      {
        external_container_id: target.id,
        external_container_name: formatContainerPath(target),
        external_container_kind: target.kind,
        default_priority: "medium",
      },
    ];
    setMappings(nextMappings);
    const remaining = discovered.find(
      (c) => c.id !== target.id && !nextMappings.some((m) => m.external_container_id === c.id),
    );
    setSelectedContainerId(remaining?.id ?? "");
  }

  function updateMapping(index: number, patch: Partial<TrackerMappingInput>) {
    setMappings((prev) => prev.map((m, i) => (i === index ? { ...m, ...patch } : m)));
  }

  function removeMapping(index: number) {
    setMappings((prev) => prev.filter((_, i) => i !== index));
  }

  function updateStatusRow(taskStatus: TaskStatus, externalStateId: string) {
    setStatusMap((prev) => {
      const rest = prev.filter((row) => row.task_status !== taskStatus);
      if (!externalStateId) return rest;
      const target = integrationStateOptions.find((s) => s.id === externalStateId);
      if (!target) return rest;
      const deduped = rest.filter((row) => row.external_state_id !== target.id);
      return [
        ...deduped,
        {
          task_status: taskStatus,
          external_state_id: target.id,
          external_state_name: target.name,
          ...(target.state_type ? { external_state_type: target.state_type } : {}),
        },
      ];
    });
  }

  function updateContainerStatusOverride(
    mappingIndex: number,
    taskStatus: TaskStatus,
    externalStateId: string,
    options: readonly TrackerTargetState[],
  ) {
    setMappings((prev) =>
      prev.map((m, i) => {
        if (i !== mappingIndex) return m;
        const existing = m.status_map_override ?? [];
        const rest = existing.filter((row) => row.task_status !== taskStatus);
        if (!externalStateId) {
          if (rest.length === 0) {
            const next = { ...m };
            delete next.status_map_override;
            return next;
          }
          return { ...m, status_map_override: rest };
        }
        const target = options.find((s) => s.id === externalStateId);
        if (!target) return m;
        const deduped = rest.filter((row) => row.external_state_id !== target.id);
        return {
          ...m,
          status_map_override: [
            ...deduped,
            {
              task_status: taskStatus,
              external_state_id: target.id,
              external_state_name: target.name,
              ...(target.state_type ? { external_state_type: target.state_type } : {}),
            },
          ],
        };
      }),
    );
  }

  function clearContainerStatusOverride(mappingIndex: number) {
    setMappings((prev) =>
      prev.map((m, i) => {
        if (i !== mappingIndex) return m;
        const next = { ...m };
        delete next.status_map_override;
        return next;
      }),
    );
  }

  function computedPollSeconds(): number | null {
    const parsed = Number(pollValue);
    if (!Number.isFinite(parsed) || parsed <= 0) return null;
    const seconds = Math.round(pollUnit === "minutes" ? parsed * 60 : parsed);
    if (seconds < 30 || seconds > 3600) return null;
    return seconds;
  }

  async function handleSave() {
    if (readOnlyLocal) return;
    setError(null);
    setNotice(null);

    const pollSeconds = computedPollSeconds();
    if (pollSeconds === null) {
      setError("Polling interval must be between 30 seconds and 60 minutes (3,600 seconds).");
      return;
    }
    const trimmedSecret = webhookSecret.trim();
    const trimmedCred = rotateCredential.trim();
    if (webhookEnabled && !pullEnabled) {
      setError("Turn on Pull inbound tickets before enabling webhooks.");
      return;
    }
    if (webhookEnabled && !integration.has_webhook_secret && !trimmedSecret) {
      setError("Enter a webhook signing secret before enabling webhooks.");
      return;
    }

    try {
      // Omit unchanged `mappings` and `status_map` so non-mapping edits (name, poll interval,
      // sync mode, webhook) never revoke pending outbound tracker writes on the server.
      const updated = await updateTracker.mutateAsync({
        company_id: companyId,
        integration_id: integration.id,
        name: name.trim() || integration.name,
        enabled: anyDirection,
        sync_mode: syncMode,
        poll_interval_s: pollSeconds,
        ...(pullEnabled !== integration.pull_enabled ? { pull_enabled: pullEnabled } : {}),
        ...(pushStatusEnabled !== integration.push_status_enabled
          ? { push_status_enabled: pushStatusEnabled }
          : {}),
        ...(pushCommentsEnabled !== integration.push_comments_enabled
          ? { push_comments_enabled: pushCommentsEnabled }
          : {}),
        ...(statusMapChanged ? { status_map: statusMap } : {}),
        webhook_enabled: anyDirection && pullEnabled && webhookEnabled,
        ...(trimmedSecret ? { webhook_secret: trimmedSecret } : {}),
        ...(trimmedCred ? { credential: trimmedCred, auth_kind: rotateAuthKind } : {}),
        ...(mappingsChanged ? { mappings } : {}),
      });
      applyViewToForm(updated);
      onSaved(updated);
      setNotice("Tracker settings saved.");
    } catch (err) {
      setError(formatErrorMessage(err, "Could not save tracker settings."));
    }
  }

  async function handleRotateWebhookPath() {
    if (readOnlyLocal || isDirty || updateTracker.isPending) return;
    setError(null);
    setNotice(null);
    try {
      // Rotation strictly sends only `company_id`, `integration_id`, and `rotate_webhook_token`.
      const updated = await updateTracker.mutateAsync({
        company_id: companyId,
        integration_id: integration.id,
        rotate_webhook_token: true,
      });
      onSaved(updated);
      setNotice("Webhook path rotated.");
    } catch (err) {
      setError(formatErrorMessage(err, "Could not rotate the webhook path."));
    }
  }

  async function handleDelete() {
    if (readOnlyLocal) return;
    setError(null);
    try {
      await deleteTracker.mutateAsync({
        company_id: companyId,
        integration_id: integration.id,
      });
      onDeleted();
    } catch (err) {
      setError(formatErrorMessage(err, "Could not remove this tracker."));
    }
  }

  return (
    <div className="tracker-editor" data-testid={`tracker-editor-${integration.id}`}>
      {readOnlyLocal ? (
        <p className="text-xs text-[var(--text-muted)]">
          Viewing saved configuration. Edit mappings, credentials, or webhooks on this computer
          itself.
        </p>
      ) : null}

      <div className="tracker-editor-section">
        <div className="tracker-editor-section-head">
          <h3 className="tracker-editor-heading">Workspace &amp; container mappings</h3>
          <Button
            size="sm"
            variant="secondary"
            disabled={!view.enabled || discover.isPending}
            onClick={() => void handleDiscover()}
          >
            {discover.isPending ? "Discovering…" : "Discover"}
          </Button>
        </div>

        {!readOnlyLocal ? (
          <Field label="Display name" htmlFor={`tracker-name-${integration.id}`}>
            <Input
              id={`tracker-name-${integration.id}`}
              value={name}
              onChange={(e) => setName(e.target.value)}
            />
          </Field>
        ) : null}

        {!readOnlyLocal && unmappedContainers.length > 0 ? (
          <div className="tracker-add-container">
            <Select
              aria-label={`Select ${provider.containerLabel.toLowerCase()} to map`}
              value={selectedContainerId}
              onChange={(e) => setSelectedContainerId(e.target.value)}
            >
              {unmappedContainers.map((container) => (
                <option key={container.id} value={container.id}>
                  {formatContainerPath(container)} ({container.kind})
                </option>
              ))}
            </Select>
            <Button
              size="sm"
              variant="secondary"
              disabled={!selectedContainerId}
              onClick={addDiscoveredContainer}
            >
              <Plus size={14} strokeWidth={1.75} aria-hidden="true" />
              Add mapping
            </Button>
          </div>
        ) : null}

        {mappings.length === 0 ? (
          <p className="text-xs text-[var(--text-muted)]">
            No {provider.containerLabel.toLowerCase()}s mapped yet. Click Discover to load
            containers from {provider.label}.
          </p>
        ) : (
          <ul className="tracker-mapping-list" aria-label="Container mappings">
            {mappings.map((mapping, idx) => {
              const container = discoveredById.get(mapping.external_container_id);
              const overrideOptions = buildContainerStateOptions(
                container,
                mapping.status_map_override,
              );
              const overrideCount = mapping.status_map_override?.length ?? 0;

              return (
                <li key={mapping.external_container_id} className="tracker-mapping-row">
                  <div className="tracker-mapping-head">
                    <span className="font-medium text-[var(--text)]">
                      {mapping.external_container_name}
                    </span>
                    <span className="tracker-kind-tag">{mapping.external_container_kind}</span>
                    {!readOnlyLocal ? (
                      <button
                        type="button"
                        className="btn btn-plain ml-auto"
                        aria-label={`Remove ${mapping.external_container_name}`}
                        onClick={() => removeMapping(idx)}
                      >
                        Remove
                      </button>
                    ) : null}
                  </div>
                  <div className="tracker-mapping-fields">
                    <label className="tracker-mini-field">
                      <span>Project</span>
                      <Select
                        aria-label={`Project for ${mapping.external_container_name}`}
                        disabled={readOnlyLocal}
                        value={mapping.project_id ?? ""}
                        onChange={(e) =>
                          updateMapping(idx, { project_id: e.target.value || undefined })
                        }
                      >
                        <option value="">No project</option>
                        {projects.map((p) => (
                          <option key={p.id} value={p.id}>
                            {p.name}
                          </option>
                        ))}
                      </Select>
                    </label>

                    <label className="tracker-mini-field">
                      <span>Assignee</span>
                      <Select
                        aria-label={`Assignee for ${mapping.external_container_name}`}
                        disabled={readOnlyLocal}
                        value={mappingAssigneeValue(mapping)}
                        onChange={(e) => {
                          const fields = assigneeFields(e.target.value, teams !== undefined);
                          updateMapping(idx, {
                            assignee_agent_id: fields.assignee_agent_id ?? undefined,
                            assignee_team_id: fields.assignee_team_id ?? undefined,
                          });
                        }}
                      >
                        <option value="">Unassigned</option>
                        <AssigneeOptions agents={agents} teams={teams} />
                      </Select>
                    </label>

                    <label className="tracker-mini-field">
                      <span>Default priority</span>
                      <Select
                        aria-label={`Default priority for ${mapping.external_container_name}`}
                        disabled={readOnlyLocal}
                        value={mapping.default_priority ?? "medium"}
                        onChange={(e) =>
                          updateMapping(idx, {
                            default_priority: e.target.value as TaskPriority,
                          })
                        }
                      >
                        {TASK_PRIORITY_ORDER.map((priority) => (
                          <option key={priority} value={priority}>
                            {TASK_PRIORITY_LABELS[priority]}
                          </option>
                        ))}
                      </Select>
                    </label>
                  </div>

                  {overrideCount > 0 || (!readOnlyLocal && overrideOptions.length > 0) ? (
                    <details className="tracker-override-details">
                      <summary className="tracker-override-summary">
                        Status overrides{" "}
                        {overrideCount > 0
                          ? `(${overrideCount} set)`
                          : "(follows integration map)"}
                      </summary>
                      <div className="tracker-override-body">
                        <div className="tracker-status-grid">
                          {TRACKER_STATUS_ROWS.map((taskStatus) => {
                            const current = mapping.status_map_override?.find(
                              (s) => s.task_status === taskStatus,
                            );
                            return (
                              <label key={taskStatus} className="tracker-status-row">
                                <span className="tracker-status-local">
                                  {TASK_STATUS_LABELS[taskStatus]}
                                </span>
                                {overrideOptions.length > 0 && !readOnlyLocal ? (
                                  <Select
                                    aria-label={`${mapping.external_container_name} ${TASK_STATUS_LABELS[taskStatus]} override`}
                                    value={current?.external_state_id ?? ""}
                                    onChange={(e) =>
                                      updateContainerStatusOverride(
                                        idx,
                                        taskStatus,
                                        e.target.value,
                                        overrideOptions,
                                      )
                                    }
                                  >
                                    <option value="">Follow integration map</option>
                                    {overrideOptions.map((state) => (
                                      <option key={state.id} value={state.id}>
                                        {state.name}
                                      </option>
                                    ))}
                                  </Select>
                                ) : (
                                  <span className="tracker-status-readonly">
                                    {current
                                      ? current.external_state_name
                                      : "Follow integration map"}
                                  </span>
                                )}
                              </label>
                            );
                          })}
                        </div>
                        {!readOnlyLocal && overrideCount > 0 ? (
                          <Button
                            size="sm"
                            variant="ghost"
                            onClick={() => clearContainerStatusOverride(idx)}
                          >
                            Clear overrides for {mapping.external_container_name}
                          </Button>
                        ) : null}
                      </div>
                    </details>
                  ) : null}
                </li>
              );
            })}
          </ul>
        )}
      </div>

      <div className="tracker-editor-section">
        <h3 className="tracker-editor-heading">Status mapping</h3>
        <p className="text-xs text-[var(--text-muted)]">
          Default bidirectional map for {provider.label} states. Use per-container status overrides
          above when mapped teams or lists have distinct workflows.
          {integrationStateOptions.length === 0
            ? " Click Discover above to load available states."
            : ""}
        </p>
        <div className="tracker-status-grid">
          {TRACKER_STATUS_ROWS.map((taskStatus) => {
            const current = statusMap.find((s) => s.task_status === taskStatus);
            return (
              <label key={taskStatus} className="tracker-status-row">
                <span className="tracker-status-local">{TASK_STATUS_LABELS[taskStatus]}</span>
                {integrationStateOptions.length > 0 && !readOnlyLocal ? (
                  <Select
                    aria-label={`${TASK_STATUS_LABELS[taskStatus]} external state`}
                    value={current?.external_state_id ?? ""}
                    onChange={(e) => updateStatusRow(taskStatus, e.target.value)}
                  >
                    <option value="">Not mapped</option>
                    {integrationStateOptions.map((state) => (
                      <option key={state.id} value={state.id}>
                        {state.label}
                      </option>
                    ))}
                  </Select>
                ) : (
                  <span className="tracker-status-readonly">
                    {current ? current.external_state_name : "Not mapped"}
                  </span>
                )}
              </label>
            );
          })}
        </div>
      </div>

      <div className="tracker-editor-section">
        <h3 className="tracker-editor-heading">Outbound write policy</h3>
        <div className="browser-radio-list" role="radiogroup" aria-label="Outbound write policy">
          {SYNC_MODE_OPTIONS.map((option) => (
            <label key={option.value} className="browser-radio-row">
              <input
                type="radio"
                name={`tracker-sync-mode-${integration.id}`}
                value={option.value}
                checked={syncMode === option.value}
                disabled={readOnlyLocal}
                onChange={() => setSyncMode(option.value)}
              />
              <span>
                <span className="block font-medium text-[var(--text)]">{option.label}</span>
                <span className="block text-xs text-[var(--text-secondary)]">{option.detail}</span>
              </span>
            </label>
          ))}
        </div>
      </div>

      <div className="tracker-editor-section">
        <h3 className="tracker-editor-heading">Sync directions &amp; polling</h3>
        <div className="tracker-checkbox-list">
          <label className="tracker-checkbox-row">
            <input
              type="checkbox"
              checked={pullEnabled}
              disabled={readOnlyLocal}
              onChange={(e) => {
                const next = e.target.checked;
                setPullEnabled(next);
                if (!next) setWebhookEnabled(false);
              }}
            />
            <span>Pull inbound tickets</span>
          </label>
          <label className="tracker-checkbox-row">
            <input
              type="checkbox"
              checked={pushStatusEnabled}
              disabled={readOnlyLocal}
              onChange={(e) => setPushStatusEnabled(e.target.checked)}
            />
            <span>Push status transitions</span>
          </label>
          <label className="tracker-checkbox-row">
            <input
              type="checkbox"
              checked={pushCommentsEnabled}
              disabled={readOnlyLocal}
              onChange={(e) => setPushCommentsEnabled(e.target.checked)}
            />
            <span>Push task comments (all non-system comments from you and agents)</span>
          </label>
        </div>

        {!anyDirection ? (
          <p className="text-xs text-[var(--text-muted)]">
            With all sync directions off, this tracker stays paused and webhooks are off.
          </p>
        ) : null}

        <div className="tracker-poll-row">
          <Field
            label="Polling interval"
            htmlFor={`tracker-poll-${integration.id}`}
            hint={
              readOnlyLocal
                ? formatPollInterval(integration.poll_interval_s)
                : "Between 30 seconds and 60 minutes (default 2 minutes)."
            }
          >
            <div className="tracker-poll-inputs">
              <Input
                id={`tracker-poll-${integration.id}`}
                type="number"
                min={pollUnit === "minutes" ? 1 : 30}
                max={pollUnit === "minutes" ? 60 : 3600}
                disabled={readOnlyLocal}
                value={pollValue}
                onChange={(e) => setPollValue(e.target.value)}
              />
              <Select
                aria-label="Polling interval unit"
                disabled={readOnlyLocal}
                value={pollUnit}
                onChange={(e) => setPollUnit(e.target.value as "seconds" | "minutes")}
              >
                <option value="seconds">seconds</option>
                <option value="minutes">minutes</option>
              </Select>
            </div>
          </Field>
        </div>
      </div>

      <div className="tracker-editor-section">
        <h3 className="tracker-editor-heading">Optional signed webhooks</h3>
        <p className="text-xs text-[var(--text-secondary)]">
          Polling works behind NAT with no public port. Turn on webhooks only if you forward signed{" "}
          <code>{provider.webhookHeader}</code> deliveries to this computer.
        </p>

        <label className="tracker-checkbox-row">
          <input
            type="checkbox"
            checked={webhookEnabled}
            disabled={readOnlyLocal || !pullEnabled}
            onChange={(e) => setWebhookEnabled(e.target.checked)}
          />
          <span>Accept signed webhook hints to trigger an immediate pull</span>
        </label>

        {integration.webhook_path_hint ? (
          <p className="text-xs text-[var(--text-muted)]">
            Path hint (display only):{" "}
            <code className="tracker-code-inline">{integration.webhook_path_hint}</code>
          </p>
        ) : null}

        {!readOnlyLocal ? (
        <>
          <div className="tracker-webhook-controls">
            <Field
              label={
                integration.has_webhook_secret
                  ? "Replace webhook signing secret (optional)"
                  : "Webhook signing secret"
              }
              htmlFor={`tracker-webhook-secret-${integration.id}`}
              hint="Saving a new secret also generates a fresh one-time webhook path."
            >
              <Input
                id={`tracker-webhook-secret-${integration.id}`}
                type="password"
                autoComplete="off"
                spellCheck={false}
                value={webhookSecret}
                placeholder={
                  integration.has_webhook_secret ? "Signing secret saved" : "Paste signing secret"
                }
                onChange={(e) => setWebhookSecret(e.target.value)}
              />
            </Field>
            <Button
              size="sm"
              variant="secondary"
              disabled={updateTracker.isPending || isDirty}
              title={
                isDirty
                  ? "Save or discard pending edits before rotating the webhook path."
                  : undefined
              }
              onClick={() => void handleRotateWebhookPath()}
            >
              <KeyRound size={14} strokeWidth={1.75} aria-hidden="true" />
              Rotate webhook path
            </Button>
          </div>
          {isDirty ? (
            <p className="text-xs text-[var(--text-muted)]" data-testid="tracker-rotate-dirty-hint">
              Save or discard pending edits before rotating the webhook path.
            </p>
          ) : null}
        </>
        ) : null}
      </div>

      {!readOnlyLocal ? (
        <div className="tracker-editor-section">
          <h3 className="tracker-editor-heading">Rotate credential (optional)</h3>
          <div className="tracker-connect-grid">
            <Field label="Auth kind" htmlFor={`tracker-rot-auth-${integration.id}`}>
              <Select
                id={`tracker-rot-auth-${integration.id}`}
                value={rotateAuthKind}
                onChange={(e) => setRotateAuthKind(e.target.value as TrackerAuthKind)}
              >
                {(Object.keys(TRACKER_AUTH_LABELS) as TrackerAuthKind[]).map((key) => (
                  <option key={key} value={key}>
                    {TRACKER_AUTH_LABELS[key]}
                  </option>
                ))}
              </Select>
            </Field>
            <Field label="New token" htmlFor={`tracker-rot-token-${integration.id}`}>
              <Input
                id={`tracker-rot-token-${integration.id}`}
                type="password"
                autoComplete="off"
                spellCheck={false}
                value={rotateCredential}
                placeholder="Leave blank to keep current token"
                onChange={(e) => setRotateCredential(e.target.value)}
              />
            </Field>
          </div>
        </div>
      ) : null}

      {!readOnlyLocal && willRevokePending ? (
        <p className="tracker-revoke-warning" data-testid="tracker-revoke-warning" role="status">
          <AlertTriangle size={14} strokeWidth={1.75} aria-hidden="true" />
          <span>
            {view.pending_task_count > 0
              ? `Saving changes to credentials, mappings, status maps, or push directions will revoke ${view.pending_task_count} pending tracker ${view.pending_task_count === 1 ? "approval" : "approvals"}.`
              : "Saving changes to credentials, mappings, status maps, or push directions revokes any queued outbound tracker writes."}
          </span>
        </p>
      ) : null}

      {error ? <InlineAlert>{error}</InlineAlert> : null}
      {notice ? (
        <p className="tracker-test-ok" role="status">
          <CheckCircle2 size={14} strokeWidth={1.75} aria-hidden="true" />
          <span>{notice}</span>
        </p>
      ) : null}

      {!readOnlyLocal ? (
        <div className="tracker-editor-footer">
          <Button
            size="sm"
            variant="primary"
            disabled={updateTracker.isPending || deleteTracker.isPending}
            onClick={() => void handleSave()}
          >
            {updateTracker.isPending ? "Saving…" : "Save settings"}
          </Button>
          {isDirty ? (
            <Button
              size="sm"
              variant="ghost"
              disabled={updateTracker.isPending || deleteTracker.isPending}
              onClick={resetEdits}
            >
              Discard changes
            </Button>
          ) : null}

          {!confirmDelete ? (
            <Button
              size="sm"
              variant="secondary"
              disabled={updateTracker.isPending || deleteTracker.isPending}
              onClick={() => setConfirmDelete(true)}
            >
              <Trash2 size={14} strokeWidth={1.75} aria-hidden="true" />
              Remove tracker
            </Button>
          ) : (
            <div className="tracker-delete-confirm">
              <span className="text-xs text-[var(--text-secondary)]">
                Remove {integration.name}? Local zerohead tasks stay intact.
              </span>
              <div className="flex items-center gap-2">
                <Button
                  size="sm"
                  variant="secondary"
                  disabled={deleteTracker.isPending}
                  onClick={() => void handleDelete()}
                >
                  {deleteTracker.isPending ? "Removing…" : "Confirm remove"}
                </Button>
                <Button
                  size="sm"
                  variant="ghost"
                  disabled={deleteTracker.isPending}
                  onClick={() => setConfirmDelete(false)}
                >
                  Cancel
                </Button>
              </div>
            </div>
          )}
        </div>
      ) : null}
    </div>
  );
}
