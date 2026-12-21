import {
  AlertCircle,
  CheckCircle2,
  Copy,
  Download,
  Info,
  Mic,
  RefreshCw,
} from "lucide-react";
import { useState } from "react";
import {
  useCancelVoiceInstall,
  useConfigureVoice,
  useInstallVoice,
  useTestVoice,
  useVoiceStatus,
} from "../../api/hooks";
import { useApi } from "../../api/provider";
import { hasQuickCapture, hasVoiceSetup } from "../../api/serverInfo";
import type {
  VoiceCheckStatus,
  VoiceConfigureParams,
  VoiceDiscoverySource,
  VoiceInstallState,
  VoiceMode,
  VoiceReadinessCheck,
  VoiceStatus,
} from "../../api/types";
import { Button, Card, Field, Input, Select } from "../../components/ui";
import { formatErrorMessage } from "../../lib/errors";

const endpoint = "https://api.openai.com/v1/audio/transcriptions";
const modes = {
  off: "Off",
  local: "Local (whisper-cli)",
  api: "API (OpenAI-compatible HTTPS)",
} as const;

const checkStatusLabel: Record<VoiceCheckStatus, string> = {
  ok: "Ready",
  missing: "Needs setup",
  error: "Needs attention",
  optional: "Optional",
};

const sourceLabel: Record<VoiceDiscoverySource, string> = {
  configured: "Configured",
  managed: "Zerohead managed",
  path: "System PATH",
  none: "Not found",
};

function formatBytes(bytes: number): string {
  const mib = 1024 * 1024;
  if (bytes >= mib) return `${(bytes / mib).toFixed(1)} MiB`;
  if (bytes >= 1024) return `${(bytes / 1024).toFixed(1)} KiB`;
  return `${bytes} B`;
}

export function VoiceCard() {
  const { connection, hosted, isRemote } = useApi();
  const { data: status, error, isFetching, refetch } = useVoiceStatus();
  if (!hasQuickCapture(connection.server)) return null;
  const supportsSetup = hasVoiceSetup(connection.server);
  const readOnly = hosted || isRemote;

  return (
    <Card id="voice" className="space-y-3 p-4 scroll-mt-4 text-sm">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h2 className="flex items-center gap-2 font-semibold">
          <Mic size={17} strokeWidth={1.75} aria-hidden="true" /> Voice
        </h2>
        {!readOnly && supportsSetup && status && (
          <Button
            size="sm"
            variant="ghost"
            disabled={isFetching}
            onClick={() => void refetch()}
          >
            <RefreshCw size={15} strokeWidth={1.75} aria-hidden="true" />
            {isFetching ? "Checking…" : "Re-check"}
          </Button>
        )}
      </div>
      {error ? (
        <p role="alert">{formatErrorMessage(error, "Could not check voice settings.")}</p>
      ) : !status ? (
        <p>Checking voice settings…</p>
      ) : readOnly ? (
        <VoiceReadOnly status={status} />
      ) : (
        <VoiceForm
          status={status}
          supportsSetup={supportsSetup}
          onRecheck={() => void refetch()}
          rechecking={isFetching}
        />
      )}
    </Card>
  );
}

function VoiceReadOnly({ status }: { status: VoiceStatus }) {
  const checks = status.checks ?? [];
  return (
    <div className="space-y-3">
      <p>{modes[status.mode]}</p>
      {status.mode === "local" && (
        checks.length > 0 ? (
          <VoiceDiagnostics checks={checks} />
        ) : (
          <p>{status.whisper_detected ? "whisper-cli detected" : "whisper-cli not detected"}</p>
        )
      )}
      {status.mode === "api" && <p>{status.api_key_set ? "Key saved" : "No key saved"}</p>}
      {status.install?.phase === "running" && (
        <VoiceInstallProgress install={status.install} />
      )}
      <p className="text-[var(--text-secondary)]">Change voice settings on this computer.</p>
    </div>
  );
}

function VoiceDiagnostics({ checks }: { checks: VoiceReadinessCheck[] }) {
  return (
    <ul className="voice-checks" aria-label="Voice readiness checks">
      {checks.map((check) => (
        <li key={check.id} className="voice-check-row">
          <span className="voice-check-icon" data-status={check.status} aria-hidden="true">
            {check.status === "ok" ? (
              <CheckCircle2 size={17} strokeWidth={1.75} />
            ) : check.status === "optional" ? (
              <Info size={17} strokeWidth={1.75} />
            ) : (
              <AlertCircle size={17} strokeWidth={1.75} />
            )}
          </span>
          <div className="voice-check-body">
            <div className="voice-check-head">
              <span className="voice-check-label">{check.label}</span>
              <span className="voice-check-state" data-status={check.status}>
                {checkStatusLabel[check.status]}
              </span>
            </div>
            <p className="voice-check-msg">{check.message}</p>
            {check.path && (
              <p className="voice-check-path">
                {check.path}
                {check.source && check.source !== "none" ? ` · ${sourceLabel[check.source]}` : ""}
              </p>
            )}
          </div>
        </li>
      ))}
    </ul>
  );
}

function VoiceInstallProgress({
  install,
  onCancel,
  cancelling,
}: {
  install: VoiceInstallState;
  onCancel?: () => void;
  cancelling?: boolean;
}) {
  const bytesText =
    install.downloaded_bytes !== undefined && install.total_bytes
      ? `${formatBytes(install.downloaded_bytes)} / ${formatBytes(install.total_bytes)}`
      : install.downloaded_bytes !== undefined
        ? formatBytes(install.downloaded_bytes)
        : null;
  const pctText = install.percent !== undefined ? `${install.percent}%` : null;
  const meta = [bytesText, pctText].filter(Boolean).join(" · ");

  return (
    <div className="voice-progress" role="status" aria-live="polite">
      <div className="voice-progress-head">
        <span>{install.step ?? "Installing…"}</span>
        {meta && <span className="voice-progress-meta">{meta}</span>}
      </div>
      <progress
        className="voice-progress-bar"
        aria-label="Voice install progress"
        max={100}
        value={install.percent}
      />
      {onCancel && (
        <div>
          <Button size="sm" variant="secondary" disabled={cancelling} onClick={onCancel}>
            {cancelling ? "Cancelling…" : "Cancel"}
          </Button>
        </div>
      )}
    </div>
  );
}

function VoiceForm({
  status,
  supportsSetup,
  onRecheck,
  rechecking,
}: {
  status: VoiceStatus;
  supportsSetup: boolean;
  onRecheck: () => void;
  rechecking: boolean;
}) {
  const configure = useConfigureVoice();
  const test = useTestVoice();
  const install = useInstallVoice();
  const cancelInstall = useCancelVoiceInstall();
  const [draft, setDraft] = useState<VoiceConfigureParams>({});
  const [key, setKey] = useState("");
  const [replace, setReplace] = useState(false);
  const [preset, setPreset] = useState("base");
  const [copied, setCopied] = useState(false);
  const [notice, setNotice] = useState("");
  const [problem, setProblem] = useState("");

  const installing = status.install?.phase === "running" || install.isPending;
  const busy = configure.isPending || test.isPending;
  const mode = draft.mode ?? status.mode;
  const path = draft.whisper_path ?? status.whisper_path ?? "";
  const modelPath = draft.whisper_model_path ?? status.whisper_model_path ?? "";
  const url = draft.api_url ?? status.api_url ?? "";
  const dirty =
    mode !== status.mode ||
    path.trim() !== (status.whisper_path ?? "") ||
    (supportsSetup && modelPath.trim() !== (status.whisper_model_path ?? "")) ||
    url.trim() !== (status.api_url ?? "") ||
    !!key.trim();

  const checks = status.checks ?? [];
  const binaryCheck = checks.find((c) => c.id === "binary");
  const modelPresets = status.model_presets ?? [];
  const selectedPreset = modelPresets.some((p) => p.id === preset)
    ? preset
    : (modelPresets[0]?.id ?? "base");
  const binarySupport = status.binary_install;
  const manualInstructions =
    status.install?.phase === "failed" && status.install.instructions
      ? status.install.instructions
      : binarySupport && !binarySupport.automated && binaryCheck?.status !== "ok"
        ? binarySupport.instructions
        : null;

  function resetFeedback() {
    setNotice("");
    setProblem("");
  }

  async function save(clear = false) {
    resetFeedback();
    try {
      await configure.mutateAsync(
        clear
          ? { clear_api_key: true }
          : {
              mode,
              ...(mode === "local" && {
                whisper_path: path.trim() || null,
                ...(supportsSetup && { whisper_model_path: modelPath.trim() || null }),
              }),
              ...(mode === "api" && {
                provider: "openai_compatible",
                api_url: url.trim() || null,
                ...(key.trim() && { api_key: key.trim() }),
              }),
            },
      );
      if (!clear) setDraft({});
      setKey("");
      setReplace(false);
      setNotice(clear ? "Key cleared." : "Voice settings saved.");
    } catch (err) {
      setProblem(formatErrorMessage(err, "Could not save voice settings."));
    } finally {
      configure.reset();
    }
  }

  async function runTest() {
    resetFeedback();
    try {
      const result = await test.mutateAsync();
      if (result.ok) setNotice(result.message);
      else setProblem(result.message);
    } catch (err) {
      setProblem(formatErrorMessage(err, "Could not test voice settings."));
    }
  }

  async function startInstall(target: "binary" | "model") {
    resetFeedback();
    try {
      await install.mutateAsync(
        target === "model"
          ? { target: "model", model_preset: selectedPreset }
          : { target: "binary" },
      );
    } catch (err) {
      setProblem(formatErrorMessage(err, "Could not start voice install."));
    }
  }

  async function stopInstall() {
    resetFeedback();
    try {
      await cancelInstall.mutateAsync();
    } catch (err) {
      setProblem(formatErrorMessage(err, "Could not cancel voice install."));
    }
  }

  async function copyInstructions(text: string) {
    try {
      await navigator.clipboard.writeText(text);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 2000);
    } catch {
      setProblem("Could not copy instructions to clipboard.");
    }
  }

  return (
    <form
      className="space-y-3"
      onChange={resetFeedback}
      onSubmit={(event) => {
        event.preventDefault();
        if (!busy) void save();
      }}
    >
      <fieldset disabled={busy} className="space-y-3">
        <legend className="text-[var(--text-secondary)]">
          Transcription for voice dictation, Quick Capture and chat voice notes
        </legend>
        <div className="flex flex-wrap gap-x-4 border-y border-[var(--line)]">
          {(Object.keys(modes) as VoiceMode[]).map((value) => (
            <label key={value} className="flex min-h-11 items-center gap-2 cursor-pointer">
              <input
                type="radio"
                name="voice-mode"
                checked={mode === value}
                onChange={() => {
                  setDraft({ mode: value });
                  setKey("");
                  setReplace(false);
                }}
              />
              {modes[value]}
            </label>
          ))}
        </div>
        {mode === "local" && (
          <>
            {checks.length > 0 ? (
              <VoiceDiagnostics checks={checks} />
            ) : (
              <span className="inline-block rounded-full border border-[var(--line)] px-2 py-1 text-xs">
                {path.trim() !== (status.whisper_path ?? "")
                  ? "Save to check this path"
                  : status.whisper_detected
                    ? "whisper-cli detected"
                    : "whisper-cli not detected"}
              </span>
            )}

            {supportsSetup && (
              <div className="voice-setup-box">
                <div className="voice-setup-row">
                  {binarySupport?.automated && (
                    <Button
                      size="sm"
                      variant="secondary"
                      disabled={installing}
                      onClick={() => void startInstall("binary")}
                    >
                      <Download size={15} strokeWidth={1.75} aria-hidden="true" />
                      Install whisper-cli
                    </Button>
                  )}
                  <div className="voice-preset-field">
                    <Field label="Managed model" htmlFor="voice-model-preset">
                      <Select
                        id="voice-model-preset"
                        disabled={installing}
                        value={selectedPreset}
                        onChange={(e) => setPreset(e.target.value)}
                      >
                        {(modelPresets.length > 0
                          ? modelPresets
                          : [
                              {
                                id: "base",
                                file_name: "ggml-base.bin",
                                label: "Base (multilingual)",
                                size_bytes: 147_951_465,
                                installed: false,
                              },
                            ]
                        ).map((item) => (
                          <option key={item.id} value={item.id}>
                            {item.label} — {item.file_name} ({formatBytes(item.size_bytes)})
                            {item.installed ? " · installed" : ""}
                          </option>
                        ))}
                      </Select>
                    </Field>
                  </div>
                  <Button
                    size="sm"
                    variant="secondary"
                    disabled={installing}
                    onClick={() => void startInstall("model")}
                  >
                    <Download size={15} strokeWidth={1.75} aria-hidden="true" />
                    Download model
                  </Button>
                </div>

                {status.install?.phase === "running" && (
                  <VoiceInstallProgress
                    install={status.install}
                    onCancel={() => void stopInstall()}
                    cancelling={cancelInstall.isPending}
                  />
                )}

                {status.install?.phase === "succeeded" && status.install.message && (
                  <p role="status" className="text-xs text-[var(--text-secondary)]">
                    {status.install.message}
                  </p>
                )}

                {status.install?.phase === "cancelled" && status.install.message && (
                  <p role="status" className="text-xs text-[var(--text-secondary)]">
                    {status.install.message}
                  </p>
                )}

                {status.install?.phase === "failed" && status.install.message && (
                  <p role="alert" className="text-xs text-[var(--light)]">
                    {status.install.message}
                  </p>
                )}

                {manualInstructions && (
                  <div className="voice-instructions">
                    <span className="text-xs text-[var(--text-secondary)]">
                      Manual whisper-cli installation
                    </span>
                    <pre className="voice-instructions-code">{manualInstructions}</pre>
                    <div className="flex flex-wrap items-center gap-2">
                      <Button
                        size="sm"
                        variant="secondary"
                        onClick={() => void copyInstructions(manualInstructions)}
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
                  </div>
                )}
              </div>
            )}

            <Field
              label="Binary path"
              htmlFor="voice-path"
              hint="Leave empty to auto-detect Zerohead's managed whisper-cli or system PATH."
            >
              <Input
                id="voice-path"
                placeholder="whisper-cli"
                value={path}
                onChange={(e) => setDraft({ ...draft, whisper_path: e.target.value })}
              />
            </Field>

            {supportsSetup && (
              <Field
                label="Model path"
                htmlFor="voice-model-path"
                hint="Leave empty to auto-detect a downloaded GGML `.bin` model from Zerohead's voice folder."
              >
                <Input
                  id="voice-model-path"
                  placeholder="ggml-base.bin"
                  value={modelPath}
                  onChange={(e) => setDraft({ ...draft, whisper_model_path: e.target.value })}
                />
              </Field>
            )}

            <p className="text-[var(--text-secondary)]">
              Audio stays on this computer and is deleted right after transcription.
            </p>
          </>
        )}
        {mode === "api" && (
          <>
            <Field label="Endpoint URL" htmlFor="voice-url">
              <Input
                id="voice-url"
                type="url"
                pattern="https://.+"
                placeholder={endpoint}
                value={url}
                onChange={(e) => setDraft({ ...draft, api_url: e.target.value })}
              />
            </Field>
            {status.api_key_set && (
              <div className="flex flex-wrap items-center gap-2">
                Key saved
                <Button
                  size="sm"
                  onClick={() => {
                    setReplace(!replace);
                    setKey("");
                  }}
                >
                  {replace ? "Cancel replacement" : "Replace key"}
                </Button>
                <Button size="sm" variant="ghost" onClick={() => void save(true)}>
                  Clear key
                </Button>
              </div>
            )}
            {(!status.api_key_set || replace) && (
              <Field label="API key" htmlFor="voice-key">
                <Input
                  id="voice-key"
                  type="password"
                  autoComplete="new-password"
                  value={key}
                  onChange={(e) => setKey(e.target.value)}
                />
              </Field>
            )}
            <p className="text-[var(--text-secondary)]">
              Audio is sent to your configured HTTPS endpoint for transcription, then deleted locally.
            </p>
          </>
        )}
        <div className="flex flex-wrap items-center gap-2">
          <Button type="submit" variant="primary" size="sm">
            Save
          </Button>
          <Button size="sm" disabled={dirty || installing} onClick={() => void runTest()}>
            {test.isPending ? "Testing…" : "Test setup"}
          </Button>
          {dirty && <span className="text-xs text-[var(--text-muted)]">Save changes before testing.</span>}
        </div>
      </fieldset>
      {notice && <p role="status">{notice}</p>}
      {problem && <p role="alert">{problem}</p>}
    </form>
  );
}
