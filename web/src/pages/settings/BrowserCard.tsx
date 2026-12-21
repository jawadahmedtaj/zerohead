import {
  AlertCircle,
  CheckCircle2,
  Copy,
  Globe,
  RefreshCw,
  RotateCcw,
} from "lucide-react";
import { useState } from "react";
import {
  useBrowserPolicy,
  useBrowserStatus,
  useResetBrowserProfile,
  useSetBrowserConfig,
  useSetBrowserPolicy,
} from "../../api/hooks";
import { useApi } from "../../api/provider";
import { hasManagedBrowser } from "../../api/serverInfo";
import type {
  BrowserApprovalPolicy,
  BrowserCheckStatus,
  BrowserDiscoverySource,
  BrowserKind,
  BrowserPolicy,
  BrowserStatus,
  CompanyId,
} from "../../api/types";
import { Button, Card, Field, Input, Textarea } from "../../components/ui";
import { formatErrorMessage } from "../../lib/errors";

const CHECK_STATUS_LABEL: Record<BrowserCheckStatus, string> = {
  ok: "Ready",
  missing: "Needs setup",
  error: "Needs attention",
};

const SOURCE_LABEL: Record<BrowserDiscoverySource, string> = {
  configured: "Configured path",
  path: "System PATH",
  known_location: "Standard location",
  none: "Not found",
};

const KIND_LABEL: Record<BrowserKind, string> = {
  chrome: "Google Chrome",
  chromium: "Chromium",
  edge: "Microsoft Edge",
  brave: "Brave",
  unknown: "Chromium-based browser",
};

const APPROVAL_OPTIONS: ReadonlyArray<{
  value: BrowserApprovalPolicy;
  label: string;
  detail: string;
}> = [
  {
    value: "consequential_writes",
    label: "Consequential writes (default)",
    detail: "Asks before form submissions, downloads, uploads, script execution, or storage writes.",
  },
  {
    value: "all_writes",
    label: "All writes",
    detail: "Asks before any click, typing, form input, or mutating browser action.",
  },
  {
    value: "off",
    label: "Off",
    detail: "Agents act without write approvals. Scheme, SSRF, and domain rules still apply.",
  },
];

type PlatformKey = "macos" | "linux" | "windows";

const INSTALL_COMMANDS: Record<PlatformKey, { label: string; command: string }> = {
  macos: {
    label: "macOS",
    command: "brew install --cask google-chrome",
  },
  linux: {
    label: "Linux (Debian / Ubuntu)",
    command: "sudo apt-get update && sudo apt-get install -y chromium-browser",
  },
  windows: {
    label: "Windows / WSL",
    command: "winget install --id Google.Chrome -e",
  },
};

function detectPlatform(): PlatformKey {
  if (typeof navigator === "undefined") return "linux";
  const ua = `${navigator.platform ?? ""} ${navigator.userAgent ?? ""}`.toLowerCase();
  if (ua.includes("mac")) return "macos";
  if (ua.includes("win")) return "windows";
  return "linux";
}

function buildInstallInstructions(status: BrowserStatus): string {
  const hint = status.install_hint?.trim();
  const primary = detectPlatform();
  const order: PlatformKey[] = [
    primary,
    ...((["macos", "linux", "windows"] as const).filter((k) => k !== primary)),
  ];
  const lines = order.map((key) => `# ${INSTALL_COMMANDS[key].label}\n${INSTALL_COMMANDS[key].command}`);
  return hint ? `${hint}\n\n${lines.join("\n\n")}` : lines.join("\n\n");
}

function parseDomainList(raw: string): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const part of raw.split(/[\n,]/)) {
    const trimmed = part.trim().toLowerCase();
    if (!trimmed || seen.has(trimmed)) continue;
    seen.add(trimmed);
    out.push(trimmed);
  }
  return out;
}

function formatDomainList(domains: readonly string[]): string {
  return domains.join("\n");
}

function sameStringList(a: readonly string[], b: readonly string[]): boolean {
  return a.length === b.length && a.every((v, i) => v === b[i]);
}

export function BrowserCard() {
  const { connection, activeCompanyId, hosted, isRemote } = useApi();
  const statusQuery = useBrowserStatus();
  const policyQuery = useBrowserPolicy(activeCompanyId);

  if (!hasManagedBrowser(connection.server)) return null;

  const readOnlyLocal = hosted || isRemote;
  const status = statusQuery.data;

  return (
    <Card id="browser" className="space-y-4 p-4 scroll-mt-4 text-sm" data-testid="browser-settings-card">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h2 className="flex items-center gap-2 font-semibold">
          <Globe size={17} strokeWidth={1.75} aria-hidden="true" /> Managed browser
        </h2>
        {status ? (
          <Button
            size="sm"
            variant="ghost"
            disabled={statusQuery.isFetching}
            onClick={() => void statusQuery.refetch()}
          >
            <RefreshCw size={15} strokeWidth={1.75} aria-hidden="true" />
            {statusQuery.isFetching ? "Checking…" : "Re-check"}
          </Button>
        ) : null}
      </div>

      {statusQuery.error ? (
        <p role="alert">
          {formatErrorMessage(statusQuery.error, "Could not check managed browser status.")}
        </p>
      ) : !status ? (
        <p>Checking Chromium setup…</p>
      ) : (
        <>
          <BrowserReadinessSection
            status={status}
            onRecheck={() => void statusQuery.refetch()}
            rechecking={statusQuery.isFetching}
          />

          <BrowserRuntimeConfigForm
            key={`${status.config.updated_at}:${status.config.binary_path ?? ""}:${status.config.max_concurrent_pages}:${status.config.idle_shutdown_secs}`}
            status={status}
            readOnly={readOnlyLocal}
          />

          {activeCompanyId ? (
            <>
              <BrowserProfileSection
                companyId={activeCompanyId}
                status={status}
                readOnly={readOnlyLocal}
              />

              {policyQuery.error ? (
                <p role="alert">
                  {formatErrorMessage(policyQuery.error, "Could not load company browser policy.")}
                </p>
              ) : policyQuery.data ? (
                <BrowserPolicyForm
                  key={`${activeCompanyId}:${policyQuery.data.updated_at}`}
                  companyId={activeCompanyId}
                  policy={policyQuery.data}
                />
              ) : (
                <p className="text-[var(--text-secondary)]">Loading company browser policy…</p>
              )}
            </>
          ) : (
            <p className="border-t border-[var(--line)] pt-3 text-[var(--text-secondary)]">
              Create or select a company to configure isolated browser profiles, domain rules, and
              approval policies.
            </p>
          )}
        </>
      )}
    </Card>
  );
}

function BrowserReadinessSection({
  status,
  onRecheck,
  rechecking,
}: {
  status: BrowserStatus;
  onRecheck: () => void;
  rechecking: boolean;
}) {
  const [copied, setCopied] = useState(false);
  const [copyError, setCopyError] = useState("");
  const instructions = !status.ready ? buildInstallInstructions(status) : null;

  async function copyInstructions(text: string) {
    setCopyError("");
    try {
      await navigator.clipboard.writeText(text);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 2000);
    } catch {
      setCopyError("Could not copy instructions to clipboard.");
    }
  }

  return (
    <div className="space-y-3">
      <p className="text-[var(--text-secondary)]">
        Agents browse with a local Chromium installation inside an isolated profile per company.
        Zerohead never attaches to your personal browser profile.
      </p>

      <ul className="voice-checks" aria-label="Managed browser readiness">
        <li className="voice-check-row">
          <span className="voice-check-icon" data-status={status.status} aria-hidden="true">
            {status.status === "ok" ? (
              <CheckCircle2 size={17} strokeWidth={1.75} />
            ) : (
              <AlertCircle size={17} strokeWidth={1.75} />
            )}
          </span>
          <div className="voice-check-body">
            <div className="voice-check-head">
              <span className="voice-check-label">
                {status.binary ? KIND_LABEL[status.binary.kind] : "Chromium binary"}
              </span>
              <span className="voice-check-state" data-status={status.status}>
                {CHECK_STATUS_LABEL[status.status]}
              </span>
            </div>
            <p className="voice-check-msg">{status.message}</p>
            {status.binary ? (
              <p className="voice-check-path">
                {status.binary.path}
                {status.binary.version ? ` · ${status.binary.version}` : ""}
                {status.binary.source !== "none" ? ` · ${SOURCE_LABEL[status.binary.source]}` : ""}
              </p>
            ) : null}
          </div>
        </li>
      </ul>

      {status.warnings.length > 0 ? (
        <ul className="browser-warnings" aria-label="Browser warnings">
          {status.warnings.map((warning) => (
            <li key={warning} className="browser-warning-row">
              {warning}
            </li>
          ))}
        </ul>
      ) : null}

      {instructions ? (
        <div className="voice-setup-box" data-testid="browser-install-instructions">
          <div className="voice-instructions border-t-0 pt-0">
            <span className="text-xs text-[var(--text-secondary)]">
              Install Chrome, Chromium, Edge, or Brave on this computer, then re-check:
            </span>
            <pre className="voice-instructions-code">{instructions}</pre>
            <div className="flex flex-wrap items-center gap-2">
              <Button
                size="sm"
                variant="secondary"
                onClick={() => void copyInstructions(instructions)}
              >
                <Copy size={15} strokeWidth={1.75} aria-hidden="true" />
                {copied ? "Copied" : "Copy instructions"}
              </Button>
              <Button
                size="sm"
                variant="ghost"
                disabled={rechecking}
                onClick={onRecheck}
              >
                Re-check
              </Button>
            </div>
            {copyError ? <p role="alert" className="text-xs">{copyError}</p> : null}
          </div>
        </div>
      ) : null}
    </div>
  );
}

function BrowserRuntimeConfigForm({
  status,
  readOnly,
}: {
  status: BrowserStatus;
  readOnly: boolean;
}) {
  const setConfig = useSetBrowserConfig();
  const [binaryPath, setBinaryPath] = useState(status.config.binary_path ?? "");
  const [maxPages, setMaxPages] = useState(String(status.config.max_concurrent_pages));
  const [idleSecs, setIdleSecs] = useState(String(status.config.idle_shutdown_secs));
  const [notice, setNotice] = useState("");
  const [problem, setProblem] = useState("");

  const dirty =
    binaryPath.trim() !== (status.config.binary_path ?? "") ||
    maxPages.trim() !== String(status.config.max_concurrent_pages) ||
    idleSecs.trim() !== String(status.config.idle_shutdown_secs);

  async function save() {
    setNotice("");
    setProblem("");
    const parsedPages = Number(maxPages);
    const parsedIdle = Number(idleSecs);
    if (!Number.isInteger(parsedPages) || parsedPages < 1 || parsedPages > 32) {
      setProblem("Concurrent page cap must be a whole number between 1 and 32.");
      return;
    }
    if (!Number.isInteger(parsedIdle) || parsedIdle < 30 || parsedIdle > 86400) {
      setProblem("Idle shutdown timeout must be a whole number between 30 and 86,400 seconds.");
      return;
    }
    try {
      await setConfig.mutateAsync({
        binary_path: binaryPath.trim(),
        max_concurrent_pages: parsedPages,
        idle_shutdown_secs: parsedIdle,
      });
      setNotice("Browser runtime settings saved.");
    } catch (err) {
      setProblem(formatErrorMessage(err, "Could not save browser runtime settings."));
    }
  }

  return (
    <form
      className="space-y-3 border-t border-[var(--line)] pt-3"
      onSubmit={(e) => {
        e.preventDefault();
        if (!readOnly && !setConfig.isPending) void save();
      }}
    >
      <div className="space-y-1">
        <h3 className="font-medium text-[var(--text)]">Runtime on this computer</h3>
        {readOnly ? (
          <p className="text-xs text-[var(--text-secondary)]" data-testid="browser-local-only-note">
            Binary path, page cap, idle shutdown, and profile resets can only be changed on the
            computer running zerohead.
          </p>
        ) : null}
      </div>

      <fieldset disabled={readOnly || setConfig.isPending} className="space-y-3">
        <Field
          label="Chromium binary path"
          htmlFor="browser-binary-path"
          hint="Leave empty to auto-discover Chrome, Chromium, Edge, or Brave on this computer."
        >
          <Input
            id="browser-binary-path"
            placeholder="Auto-discover"
            value={binaryPath}
            onChange={(e) => {
              setBinaryPath(e.target.value);
              setNotice("");
              setProblem("");
            }}
          />
        </Field>

        <div className="browser-limits-grid">
          <Field
            label="Concurrent page cap"
            htmlFor="browser-max-pages"
            hint="Maximum open tabs across managed sessions (1–32)."
          >
            <Input
              id="browser-max-pages"
              type="number"
              min={1}
              max={32}
              step={1}
              value={maxPages}
              onChange={(e) => {
                setMaxPages(e.target.value);
                setNotice("");
                setProblem("");
              }}
            />
          </Field>

          <Field
            label="Idle shutdown (seconds)"
            htmlFor="browser-idle-secs"
            hint="Close Chromium after inactivity (30–86,400 seconds)."
          >
            <Input
              id="browser-idle-secs"
              type="number"
              min={30}
              max={86400}
              step={1}
              value={idleSecs}
              onChange={(e) => {
                setIdleSecs(e.target.value);
                setNotice("");
                setProblem("");
              }}
            />
          </Field>
        </div>

        {!readOnly ? (
          <div className="flex flex-wrap items-center gap-2">
            <Button type="submit" size="sm" variant="secondary" disabled={!dirty || setConfig.isPending}>
              {setConfig.isPending ? "Saving…" : "Save runtime settings"}
            </Button>
          </div>
        ) : null}
      </fieldset>

      {notice ? <p role="status">{notice}</p> : null}
      {problem ? <p role="alert">{problem}</p> : null}
    </form>
  );
}

function BrowserProfileSection({
  companyId,
  status,
  readOnly,
}: {
  companyId: CompanyId;
  status: BrowserStatus;
  readOnly: boolean;
}) {
  const resetProfile = useResetBrowserProfile();
  const [confirming, setConfirming] = useState(false);
  const [notice, setNotice] = useState("");
  const [problem, setProblem] = useState("");

  const profile = status.profiles.find((p) => p.company_id === companyId) ?? null;
  const activeProcess =
    status.active_sessions.find((s) => s.company_id === companyId && s.running) ?? null;

  async function handleReset() {
    setNotice("");
    setProblem("");
    try {
      const result = await resetProfile.mutateAsync({ company_id: companyId });
      setConfirming(false);
      setNotice(
        result.removed
          ? "Company browser profile reset. Cookies and site data were cleared."
          : "No saved browser profile existed for this company.",
      );
    } catch (err) {
      setProblem(formatErrorMessage(err, "Could not reset browser profile."));
    }
  }

  return (
    <div className="space-y-2 border-t border-[var(--line)] pt-3" data-testid="browser-profile-section">
      <div className="flex flex-wrap items-baseline justify-between gap-2">
        <h3 className="font-medium text-[var(--text)]">Isolated company profile</h3>
        <span className="text-xs text-[var(--text-muted)]">
          {profile ? (activeProcess ? "Active" : "Created") : "Not created yet"}
        </span>
      </div>

      {profile ? (
        <p className="voice-check-path">{profile.profile_dir}</p>
      ) : (
        <p className="text-xs text-[var(--text-secondary)]">
          Created automatically under this company&apos;s data folder the first time an agent opens a page.
        </p>
      )}

      {readOnly ? (
        <p className="text-xs text-[var(--text-muted)]">
          Resetting a browser profile is only available on the computer running zerohead.
        </p>
      ) : confirming ? (
        <div className="browser-confirm-box" role="region" aria-label="Confirm profile reset">
          <p className="text-xs text-[var(--text-secondary)]">
            Reset this company&apos;s browser profile? Cookies, logins, and local site storage for this
            company will be removed, and any active browser session will stop.
          </p>
          <div className="flex flex-wrap items-center gap-2">
            <Button
              size="sm"
              variant="secondary"
              disabled={resetProfile.isPending}
              onClick={() => void handleReset()}
            >
              {resetProfile.isPending ? "Resetting…" : "Confirm reset profile"}
            </Button>
            <Button
              size="sm"
              variant="ghost"
              disabled={resetProfile.isPending}
              onClick={() => setConfirming(false)}
            >
              Cancel
            </Button>
          </div>
        </div>
      ) : (
        <div>
          <Button
            size="sm"
            variant="secondary"
            disabled={!profile || resetProfile.isPending}
            onClick={() => {
              setNotice("");
              setProblem("");
              setConfirming(true);
            }}
          >
            <RotateCcw size={15} strokeWidth={1.75} aria-hidden="true" />
            Reset profile
          </Button>
        </div>
      )}

      {notice ? <p role="status">{notice}</p> : null}
      {problem ? <p role="alert">{problem}</p> : null}
    </div>
  );
}

function BrowserPolicyForm({
  companyId,
  policy,
}: {
  companyId: CompanyId;
  policy: BrowserPolicy;
}) {
  const setPolicy = useSetBrowserPolicy();
  const [approval, setApproval] = useState<BrowserApprovalPolicy>(policy.approval_policy);
  const [allowLocalhost, setAllowLocalhost] = useState(policy.allow_localhost);
  const [allowedText, setAllowedText] = useState(() => formatDomainList(policy.allowed_domains));
  const [blockedText, setBlockedText] = useState(() => formatDomainList(policy.blocked_domains));
  const [notice, setNotice] = useState("");
  const [problem, setProblem] = useState("");

  const parsedAllowed = parseDomainList(allowedText);
  const parsedBlocked = parseDomainList(blockedText);
  const dirty =
    approval !== policy.approval_policy ||
    allowLocalhost !== policy.allow_localhost ||
    !sameStringList(parsedAllowed, policy.allowed_domains) ||
    !sameStringList(parsedBlocked, policy.blocked_domains);

  async function save() {
    setNotice("");
    setProblem("");
    try {
      await setPolicy.mutateAsync({
        company_id: companyId,
        approval_policy: approval,
        allow_localhost: allowLocalhost,
        allowed_domains: parsedAllowed,
        blocked_domains: parsedBlocked,
      });
      setNotice("Company browser policy saved.");
    } catch (err) {
      setProblem(formatErrorMessage(err, "Could not save company browser policy."));
    }
  }

  return (
    <form
      className="space-y-3 border-t border-[var(--line)] pt-3"
      data-testid="browser-policy-form"
      onSubmit={(e) => {
        e.preventDefault();
        if (!setPolicy.isPending) void save();
      }}
    >
      <div className="space-y-1">
        <h3 className="font-medium text-[var(--text)]">Company security and approval policy</h3>
        <p className="text-xs text-[var(--text-secondary)]">
          Applies to every agent in this company with managed browser access enabled. Enable access
          per agent on each agent&apos;s page.
        </p>
      </div>

      <fieldset disabled={setPolicy.isPending} className="space-y-3">
        <div className="space-y-2">
          <span className="block text-sm font-medium text-[var(--text)]">
            Write approval policy
          </span>
          <div className="browser-radio-list">
            {APPROVAL_OPTIONS.map((opt) => (
              <label key={opt.value} className="browser-radio-row">
                <input
                  type="radio"
                  name="browser-approval-policy"
                  checked={approval === opt.value}
                  onChange={() => {
                    setApproval(opt.value);
                    setNotice("");
                    setProblem("");
                  }}
                />
                <span>
                  <span className="block font-medium text-[var(--text)]">{opt.label}</span>
                  <span className="block text-xs text-[var(--text-secondary)]">{opt.detail}</span>
                </span>
              </label>
            ))}
          </div>
        </div>

        <div className="browser-limits-grid">
          <Field
            label="Domain allowlist"
            htmlFor="browser-allowed-domains"
            hint="One domain per line (for example, example.com or *.docs.example.com). Leave empty to permit any public domain."
          >
            <Textarea
              id="browser-allowed-domains"
              rows={3}
              placeholder={"example.com\n*.docs.example.com"}
              value={allowedText}
              onChange={(e) => {
                setAllowedText(e.target.value);
                setNotice("");
                setProblem("");
              }}
            />
          </Field>

          <Field
            label="Domain blocklist"
            htmlFor="browser-blocked-domains"
            hint="One domain per line. Blocklist always takes precedence over the allowlist."
          >
            <Textarea
              id="browser-blocked-domains"
              rows={3}
              placeholder={"billing.example.com\n*.internal.example.com"}
              value={blockedText}
              onChange={(e) => {
                setBlockedText(e.target.value);
                setNotice("");
                setProblem("");
              }}
            />
          </Field>
        </div>

        <div className="space-y-1.5 border-y border-[var(--line)] py-2.5">
          <label className="flex min-h-11 items-start gap-2.5 cursor-pointer">
            <input
              id="browser-allow-localhost"
              type="checkbox"
              className="mt-1"
              checked={allowLocalhost}
              onChange={(e) => {
                setAllowLocalhost(e.target.checked);
                setNotice("");
                setProblem("");
              }}
            />
            <span>
              <span className="block font-medium text-[var(--text)]">
                Allow localhost dev previews
              </span>
              <span className="block text-xs text-[var(--text-secondary)]">
                Permits loopback addresses (<code className="font-mono text-[0.95em]">localhost</code>,{" "}
                <code className="font-mono text-[0.95em]">*.localhost</code>,{" "}
                <code className="font-mono text-[0.95em]">127.0.0.1</code>,{" "}
                <code className="font-mono text-[0.95em]">::1</code>) for local web development.
                Private LAN and cloud metadata IPs remain blocked.
              </span>
            </span>
          </label>
          {allowLocalhost ? (
            <p className="browser-localhost-warning" data-testid="browser-localhost-warning">
              Loopback access is enabled for this company: browser-enabled agents can reach local
              dev servers bound to localhost on this computer. Private LAN and cloud metadata
              addresses remain blocked.
            </p>
          ) : null}
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <Button type="submit" size="sm" variant="primary" disabled={!dirty || setPolicy.isPending}>
            {setPolicy.isPending ? "Saving…" : "Save policy"}
          </Button>
        </div>
      </fieldset>

      {notice ? <p role="status">{notice}</p> : null}
      {problem ? <p role="alert">{problem}</p> : null}
    </form>
  );
}
