import { useEffect, useState } from "react";
import { Download, PackageOpen, ShieldAlert } from "lucide-react";
import { useCompanies, useExportCompany } from "../api/hooks";
import { useApi } from "../api/provider";
import { hasTemplates } from "../api/serverInfo";
import type { CompaniesExportResult } from "../api/types";
import { base64ToBytes } from "../lib/bundleArchive";
import { formatErrorMessage } from "../lib/errors";
import { Sheet, SheetStub } from "./Sheet";
import { Check, Facts } from "./ticket";
import { Button, Card, LoadingState } from "./ui";

export function ExportCompanyCard() {
  const { activeCompanyId, connection } = useApi();
  const companiesQuery = useCompanies();
  const exportCompany = useExportCompany();

  const [open, setOpen] = useState(false);
  const [includeHandoffs, setIncludeHandoffs] = useState(false);
  const [includeTaskTemplates, setIncludeTaskTemplates] = useState(false);
  const [strict, setStrict] = useState(false);
  const [preview, setPreview] = useState<CompaniesExportResult | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [downloadedName, setDownloadedName] = useState<string | null>(null);

  const enabled = Boolean(activeCompanyId) && hasTemplates(connection.server);
  const strictBlocked = Boolean(strict && preview && preview.warnings.length > 0);
  const activeCompany =
    (companiesQuery.data ?? []).find((c) => c.id === activeCompanyId) ?? null;

  useEffect(() => {
    if (!open || !activeCompanyId || !hasTemplates(connection.server)) return;
    let cancelled = false;
    setError(null);
    void exportCompany
      .mutateAsync({
        company_id: activeCompanyId,
        include_handoffs: includeHandoffs,
        include_task_templates: includeTaskTemplates,
        strict,
        dry_run: true,
      })
      .then((res) => {
        if (!cancelled) setPreview(res);
      })
      .catch((err: unknown) => {
        if (!cancelled) {
          setPreview(null);
          setError(formatErrorMessage(err, "Could not prepare export preview."));
        }
      });
    return () => {
      cancelled = true;
    };
  }, [open, activeCompanyId, includeHandoffs, includeTaskTemplates, strict, connection.server]);

  if (!enabled) return null;

  async function handleDownload() {
    if (!activeCompanyId) return;
    setError(null);
    try {
      const res = await exportCompany.mutateAsync({
        company_id: activeCompanyId,
        include_handoffs: includeHandoffs,
        include_task_templates: includeTaskTemplates,
        strict,
        dry_run: false,
      });
      if (res.archive_base64) {
        const bytes = base64ToBytes(res.archive_base64);
        const blob = new Blob([bytes.buffer as ArrayBuffer], { type: "application/gzip" });
        const url = URL.createObjectURL(blob);
        const link = document.createElement("a");
        link.href = url;
        link.download = res.filename;
        document.body.appendChild(link);
        link.click();
        link.remove();
        URL.revokeObjectURL(url);
      }
      setDownloadedName(res.filename);
      setOpen(false);
    } catch (err) {
      setError(formatErrorMessage(err, "Could not export company bundle."));
    }
  }

  return (
    <Card id="company-bundle" className="space-y-3 p-4" data-testid="export-company-card">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h2 className="flex items-center gap-2 text-sm font-semibold text-[var(--text)]">
          <PackageOpen className="h-4 w-4 text-[var(--text-muted)]" aria-hidden="true" />
          Company bundle
        </h2>
        <Button
          size="sm"
          variant="secondary"
          onClick={() => {
            setDownloadedName(null);
            setOpen(true);
          }}
        >
          <Download className="h-3.5 w-3.5" aria-hidden="true" />
          Export company…
        </Button>
      </div>
      <p className="text-xs text-[var(--text-secondary)]">
        Download {activeCompany ? activeCompany.name : "this company"} as a portable{" "}
        <code className="rounded bg-[var(--surface-hover)] px-1 font-mono text-[0.95em]">
          .zerohead.tar.gz
        </code>{" "}
        template bundle (teams, agents, instructions, routines, budgets, skills, and memory). All
        secrets, connectors, local paths, and run history are stripped.
      </p>
      {downloadedName ? (
        <p className="text-xs text-[var(--text-muted)]" data-testid="export-downloaded-note">
          Downloaded {downloadedName}.
        </p>
      ) : null}

      <Sheet
        open={open}
        onOpenChange={setOpen}
        title="Export company bundle"
        description="Secrets, API keys, connectors, project paths, and run history stay out."
      >
        {exportCompany.isPending && !preview ? (
          <LoadingState label="Scanning bundle…" />
        ) : preview ? (
          <>
            <p className="tk-say font-semibold">
              {preview.preview.company_name} ({preview.filename})
            </p>
            <Facts
              facts={[
                {
                  label: "Includes",
                  long: true,
                  value: (
                    <span className="tabular-nums">
                      {preview.preview.agents.length} agents · {preview.preview.teams.length} teams ·{" "}
                      {preview.preview.routines.length} routines · {preview.preview.budgets.length}{" "}
                      budgets · {preview.preview.memory_page_count} memory pages
                    </span>
                  ),
                },
                {
                  label: "Stripped",
                  long: true,
                  value: (
                    <span className="tabular-nums">
                      {preview.stripped_counts.secrets_stripped} secret keys ·{" "}
                      {preview.stripped_counts.connectors_stripped} connectors ·{" "}
                      {preview.stripped_counts.archived_agents_stripped} archived agents ·{" "}
                      {preview.stripped_counts.runtime_rows_stripped} runtime rows
                    </span>
                  ),
                },
              ]}
            />
            {preview.warnings.length > 0 ? (
              <div className="tk-part" data-testid="export-secret-warnings">
                <p className="flex items-center gap-1.5 font-medium">
                  <ShieldAlert className="h-4 w-4 shrink-0" aria-hidden="true" />
                  {preview.warnings.length} potential secret pattern(s) detected
                </p>
                <ul className="mt-1 text-[13px] text-[var(--text-muted)]">
                  {preview.warnings.slice(0, 6).map((w, idx) => (
                    <li key={idx}>
                      {w.path}:{w.line} ({w.kind})
                    </li>
                  ))}
                </ul>
              </div>
            ) : null}
          </>
        ) : null}

        <Check
          label="Include starter task templates"
          checked={includeTaskTemplates}
          onChange={(e) => setIncludeTaskTemplates(e.target.checked)}
        />
        <Check
          label="Include handoff memory pages"
          checked={includeHandoffs}
          onChange={(e) => setIncludeHandoffs(e.target.checked)}
        />
        <Check
          label="Block export if anything looks like a secret"
          checked={strict}
          onChange={(e) => setStrict(e.target.checked)}
        />

        {strictBlocked ? (
          <p className="tk-note" data-testid="export-strict-blocked-note">
            Strict mode blocks download until the secret warnings above are resolved or strict mode
            is turned off.
          </p>
        ) : null}

        <SheetStub
          error={error}
          out={
            <Button variant="ghost" onClick={() => setOpen(false)}>
              Cancel
            </Button>
          }
        >
          <Button
            variant="primary"
            disabled={exportCompany.isPending || strictBlocked}
            onClick={() => void handleDownload()}
          >
            <Download className="h-3.5 w-3.5" aria-hidden="true" />
            {exportCompany.isPending ? "Preparing…" : "Download .zerohead.tar.gz"}
          </Button>
        </SheetStub>
      </Sheet>
    </Card>
  );
}
