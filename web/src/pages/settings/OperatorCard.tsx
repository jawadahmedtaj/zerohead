import { useEffect, useMemo, useState } from "react";
import { Link } from "react-router";
import { ChevronRight, Compass } from "lucide-react";
import {
  useHarnesses,
  useOpenRouterModels,
  useOpenRouterStatus,
  useOperatorConfig,
  useSetOperatorConfig,
} from "../../api/hooks";
import { useApi } from "../../api/provider";
import { hasOperator } from "../../api/serverInfo";
import type { AdapterKind, EffortLevel, OperatorConfig } from "../../api/types";
import { Button, Card, Field, InlineAlert, Input, Select } from "../../components/ui";
import { formatErrorMessage } from "../../lib/errors";
import { ADAPTER_LABELS } from "../../lib/format";
import { AGENT_TOOLS_PATH } from "../../lib/harness";
import { effortLabel, fallbackOpenRouterCatalog } from "../../lib/models";
import { OPENROUTER_SETTINGS_PATH } from "../../lib/openrouter";
import {
  DEFAULT_TURNS_PER_HOUR,
  isValidOperatorModel,
  MAX_TURNS_PER_HOUR,
  MIN_TURNS_PER_HOUR,
  normalizeOpenRouterModel,
  OPERATOR_EFFORT_LEVELS,
} from "../../lib/operator";

const CUSTOM_MODEL_SENTINEL = "__custom__";

function adapterLabel(adapter: AdapterKind): string {
  return ADAPTER_LABELS[adapter] ?? adapter;
}

/**
 * Settings → Tools & integrations → Operator (`#operator`, API level 65).
 * Local-only for writes; read-only remotely over Connect or a remembered-computer proxy.
 */
export function OperatorCard() {
  const { connection, hosted, isRemote } = useApi();
  const supported = hasOperator(connection.server);
  const configQuery = useOperatorConfig(supported);
  const harnessesQuery = useHarnesses();
  const openRouterStatusQuery = useOpenRouterStatus();
  const openRouterModelsQuery = useOpenRouterModels(supported);
  const setConfig = useSetOperatorConfig();

  const [enabled, setEnabled] = useState(false);
  const [adapter, setAdapter] = useState<AdapterKind | "">("");
  const [model, setModel] = useState("");
  const [effort, setEffort] = useState<EffortLevel | "">("");
  const [maxTurns, setMaxTurns] = useState(String(DEFAULT_TURNS_PER_HOUR));
  const [dirty, setDirty] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  const view = configQuery.data;
  const serverConfig = view?.config;

  useEffect(() => {
    if (!serverConfig || dirty) return;
    setEnabled(serverConfig.enabled);
    setAdapter(serverConfig.adapter ?? "");
    setModel(serverConfig.model ?? "");
    setEffort(serverConfig.effort ?? "");
    setMaxTurns(String(serverConfig.max_turns_per_hour));
  }, [serverConfig, dirty]);

  const eligibleAdapters = useMemo(
    () => (view?.adapters ?? []).filter((item) => item.eligible),
    [view?.adapters],
  );
  const excludedAdapters = useMemo(
    () => (view?.adapters ?? []).filter((item) => !item.eligible),
    [view?.adapters],
  );

  const modelSuggestions = useMemo(() => {
    const raw = openRouterModelsQuery.data?.models;
    const list = raw && raw.length > 0 ? raw : fallbackOpenRouterCatalog().models;
    const seen = new Set<string>();
    const options: Array<{ id: string; label: string }> = [];
    for (const item of list) {
      const id = normalizeOpenRouterModel(item.id);
      if (!id || seen.has(id) || !isValidOperatorModel(id)) continue;
      seen.add(id);
      options.push({ id, label: item.label || id });
    }
    return options;
  }, [openRouterModelsQuery.data]);

  if (!supported) return null;

  const isLocal = !hosted && !isRemote;
  const configReady = configQuery.isSuccess && Boolean(view) && !configQuery.isError;
  const piHarness = (harnessesQuery.data ?? []).find((h) => h.harness === "pi");
  const piConnected = piHarness?.state === "connected";
  const piVersion = piHarness?.version?.trim() || null;
  const piVersionOk = piVersion === "1.7.0";
  const openRouterReady = openRouterStatusQuery.data?.key.set ?? false;
  const singleEligibleAdapter = eligibleAdapters[0]?.adapter ?? null;
  const hasSavedConfig = Boolean(serverConfig?.enabled || serverConfig?.adapter);

  const trimmedModel = model.trim();
  const trimmedTurns = maxTurns.trim();
  const isStrictInteger = /^\d+$/.test(trimmedTurns);
  const parsedTurns = isStrictInteger ? Number(trimmedTurns) : Number.NaN;
  const turnsValid =
    isStrictInteger &&
    Number.isSafeInteger(parsedTurns) &&
    parsedTurns >= MIN_TURNS_PER_HOUR &&
    parsedTurns <= MAX_TURNS_PER_HOUR;

  const selectedModelPreset = modelSuggestions.some((m) => m.id === trimmedModel)
    ? trimmedModel
    : trimmedModel
      ? CUSTOM_MODEL_SENTINEL
      : "";

  function handleEnabledChange(nextEnabled: boolean) {
    setDirty(true);
    setProblem(null);
    setNotice(null);
    setEnabled(nextEnabled);
    if (nextEnabled && !adapter && singleEligibleAdapter) {
      setAdapter(singleEligibleAdapter);
    }
  }

  async function handleClearAndDisable() {
    if (!isLocal || !configReady || setConfig.isPending) return;
    setProblem(null);
    setNotice(null);
    const safeLimit = turnsValid
      ? parsedTurns
      : (serverConfig?.max_turns_per_hour ?? DEFAULT_TURNS_PER_HOUR);
    try {
      const saved = await setConfig.mutateAsync({
        enabled: false,
        adapter: null,
        model: null,
        effort: null,
        max_turns_per_hour: safeLimit,
      });
      setEnabled(saved.config.enabled);
      setAdapter(saved.config.adapter ?? "");
      setModel(saved.config.model ?? "");
      setEffort(saved.config.effort ?? "");
      setMaxTurns(String(saved.config.max_turns_per_hour));
      setDirty(false);
      setNotice("Operator turned off and configuration cleared.");
    } catch (err) {
      setProblem(formatErrorMessage(err, "Could not clear operator settings."));
    }
  }

  async function handleSave(event: React.FormEvent) {
    event.preventDefault();
    if (!isLocal || !configReady || setConfig.isPending) return;
    setProblem(null);
    setNotice(null);

    if (!turnsValid) {
      setProblem(
        `Hourly turn limit must be a whole number between ${MIN_TURNS_PER_HOUR} and ${MAX_TURNS_PER_HOUR}.`,
      );
      return;
    }

    let nextConfig: OperatorConfig;
    if (!enabled && (!adapter || !trimmedModel)) {
      nextConfig = {
        enabled: false,
        adapter: null,
        model: null,
        effort: null,
        max_turns_per_hour: parsedTurns,
      };
    } else {
      const chosenAdapter = adapter || singleEligibleAdapter;
      if (!chosenAdapter || !eligibleAdapters.some((a) => a.adapter === chosenAdapter)) {
        setProblem("No eligible adapter is available on this computer.");
        return;
      }
      if (!isValidOperatorModel(trimmedModel)) {
        setProblem("Enter an OpenRouter model formatted as openrouter/vendor/model.");
        return;
      }
      nextConfig = {
        enabled,
        adapter: chosenAdapter,
        model: trimmedModel,
        effort: effort || null,
        max_turns_per_hour: parsedTurns,
      };
    }

    try {
      const saved = await setConfig.mutateAsync(nextConfig);
      setEnabled(saved.config.enabled);
      setAdapter(saved.config.adapter ?? "");
      setModel(saved.config.model ?? "");
      setEffort(saved.config.effort ?? "");
      setMaxTurns(String(saved.config.max_turns_per_hour));
      setDirty(false);
      setNotice(saved.config.enabled ? "Operator settings saved." : "Operator turned off.");
    } catch (err) {
      setProblem(formatErrorMessage(err, "Could not save operator settings."));
    }
  }

  const stateLabel = configQuery.isLoading
    ? "Checking…"
    : serverConfig?.enabled
      ? "Enabled"
      : "Off";

  return (
    <Card className="space-y-3 p-4 scroll-mt-4" data-testid="operator-card" id="operator">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h2 className="flex items-center gap-2 text-sm font-semibold text-[var(--text)]">
          <Compass className="h-4 w-4 text-[var(--text-muted)]" aria-hidden="true" />
          Operator
        </h2>
        <span data-testid="operator-state" className="text-xs text-[var(--text-secondary)]">
          {stateLabel}
        </span>
      </div>

      <p className="text-xs leading-relaxed text-[var(--text-secondary)]">
        Inspect your active company and draft reviewable multi-step plans from the command bar
        (Ctrl/Cmd+K). The operator runs in an isolated read-only inspector with no shell, file, or
        write tools; changes only happen when you apply a proposal.
      </p>

      {view ? (
        <p
          className="text-xs text-[var(--text-muted)] tabular-nums"
          data-testid="operator-hourly-usage"
        >
          Used {view.turns_last_hour} of {view.config.max_turns_per_hour} turns in the last hour.
        </p>
      ) : null}

      {configQuery.isError ? (
        <InlineAlert tone="warning" role="alert">
          {formatErrorMessage(configQuery.error, "Could not load operator settings.")}
        </InlineAlert>
      ) : null}

      {problem ? (
        <InlineAlert tone="warning" role="alert">
          {problem}
        </InlineAlert>
      ) : null}

      {notice ? (
        <p className="text-xs text-[var(--text-secondary)]" role="status">
          {notice}
        </p>
      ) : null}

      {!isLocal ? (
        <div className="space-y-2" data-testid="operator-remote-readonly">
          <p className="text-xs text-[var(--text-secondary)]">
            To change these settings, open zerohead on the computer running it.
          </p>
          {serverConfig ? (
            <dl className="operator-readonly-list">
              <div className="operator-readonly-row">
                <dt>Status</dt>
                <dd>{serverConfig.enabled ? "Enabled" : "Off"}</dd>
              </div>
              <div className="operator-readonly-row">
                <dt>Adapter</dt>
                <dd>{serverConfig.adapter ? adapterLabel(serverConfig.adapter) : "Not set"}</dd>
              </div>
              <div className="operator-readonly-row">
                <dt>Model</dt>
                <dd className="font-mono">{serverConfig.model ?? "Not set"}</dd>
              </div>
              <div className="operator-readonly-row">
                <dt>Effort</dt>
                <dd>{serverConfig.effort ? effortLabel(serverConfig.effort) : "Default"}</dd>
              </div>
              <div className="operator-readonly-row">
                <dt>Hourly limit</dt>
                <dd className="tabular-nums">{serverConfig.max_turns_per_hour} turns/hour</dd>
              </div>
            </dl>
          ) : null}
        </div>
      ) : (
        <form onSubmit={(e) => void handleSave(e)} className="space-y-3">
          <label className="operator-toggle-row">
            <span className="text-sm font-medium text-[var(--text)]">Enable operator</span>
            <input
              type="checkbox"
              aria-label="Enable operator"
              checked={enabled}
              disabled={!configReady || setConfig.isPending || eligibleAdapters.length === 0}
              onChange={(e) => handleEnabledChange(e.target.checked)}
            />
          </label>

          {configReady && eligibleAdapters.length === 0 ? (
            <p className="text-xs text-[var(--text-secondary)]" data-testid="operator-no-eligible">
              No eligible adapters are reported by this computer.
            </p>
          ) : eligibleAdapters.length > 0 ? (
            <Field
              label="Eligible adapter"
              htmlFor="operator-adapter"
              hint={eligibleAdapters[0]?.reason}
            >
              <Select
                id="operator-adapter"
                value={adapter}
                disabled={!configReady || setConfig.isPending}
                onChange={(e) => {
                  setDirty(true);
                  setProblem(null);
                  setNotice(null);
                  const next = e.target.value as AdapterKind | "";
                  setAdapter(next);
                  if (!next) {
                    setEnabled(false);
                    setModel("");
                    setEffort("");
                  }
                }}
              >
                <option value="">Not configured</option>
                {eligibleAdapters.map((item) => (
                  <option key={item.adapter} value={item.adapter}>
                    {adapterLabel(item.adapter)}
                  </option>
                ))}
              </Select>
            </Field>
          ) : null}

          <Field
            label="Model"
            htmlFor="operator-model"
            hint="Must use `openrouter/vendor/model` through OpenRouter."
          >
            <div className="space-y-2">
              <Select
                aria-label="Suggested OpenRouter models"
                value={selectedModelPreset}
                disabled={!configReady || setConfig.isPending || eligibleAdapters.length === 0}
                onChange={(e) => {
                  const chosen = e.target.value;
                  if (chosen === CUSTOM_MODEL_SENTINEL) return;
                  setDirty(true);
                  setProblem(null);
                  setNotice(null);
                  setModel(chosen);
                  if (chosen && !adapter && singleEligibleAdapter) {
                    setAdapter(singleEligibleAdapter);
                  }
                }}
              >
                <option value="">Choose a model or enter one below</option>
                {modelSuggestions.map((opt) => (
                  <option key={opt.id} value={opt.id}>
                    {opt.label} ({opt.id})
                  </option>
                ))}
                {selectedModelPreset === CUSTOM_MODEL_SENTINEL ? (
                  <option value={CUSTOM_MODEL_SENTINEL}>Custom model</option>
                ) : null}
              </Select>
              <Input
                id="operator-model"
                type="text"
                autoComplete="off"
                spellCheck={false}
                placeholder="openrouter/vendor/model"
                value={model}
                disabled={!configReady || setConfig.isPending || eligibleAdapters.length === 0}
                onChange={(e) => {
                  setDirty(true);
                  setProblem(null);
                  setNotice(null);
                  setModel(e.target.value);
                  if (e.target.value.trim() && !adapter && singleEligibleAdapter) {
                    setAdapter(singleEligibleAdapter);
                  }
                }}
              />
            </div>
          </Field>

          <div className="operator-grid-two">
            <Field label="Effort" htmlFor="operator-effort">
              <Select
                id="operator-effort"
                value={effort}
                disabled={!configReady || setConfig.isPending || eligibleAdapters.length === 0}
                onChange={(e) => {
                  setDirty(true);
                  setProblem(null);
                  setNotice(null);
                  setEffort(e.target.value as EffortLevel | "");
                }}
              >
                <option value="">Default</option>
                {OPERATOR_EFFORT_LEVELS.map((level) => (
                  <option key={level} value={level}>
                    {effortLabel(level)}
                  </option>
                ))}
              </Select>
            </Field>

            <Field
              label="Max turns per hour"
              htmlFor="operator-max-turns"
              hint={`${MIN_TURNS_PER_HOUR}–${MAX_TURNS_PER_HOUR} rolling turns/hour.`}
            >
              <Input
                id="operator-max-turns"
                type="text"
                inputMode="numeric"
                value={maxTurns}
                disabled={!configReady || setConfig.isPending}
                onChange={(e) => {
                  setDirty(true);
                  setProblem(null);
                  setNotice(null);
                  setMaxTurns(e.target.value);
                }}
              />
            </Field>
          </div>

          {(harnessesQuery.data && (!piConnected || !piVersionOk)) ||
          (openRouterStatusQuery.data && !openRouterReady) ? (
            <div className="operator-prereqs" data-testid="operator-prereqs">
              {harnessesQuery.data && (!piConnected || !piVersionOk) ? (
                <p className="text-xs text-[var(--text-secondary)]">
                  {!piConnected
                    ? "Pi 1.7.0 is not connected yet."
                    : `Connected Pi is ${piVersion ?? "an unsupported version"}; Operator requires 1.7.0.`}{" "}
                  <Link to={AGENT_TOOLS_PATH} className="underline underline-offset-2">
                    Open Agent tools
                  </Link>
                </p>
              ) : null}
              {openRouterStatusQuery.data && !openRouterReady ? (
                <p className="text-xs text-[var(--text-secondary)]">
                  An install OpenRouter key is required for operator turns.{" "}
                  <Link to={OPENROUTER_SETTINGS_PATH} className="underline underline-offset-2">
                    Set OpenRouter key
                  </Link>
                </p>
              ) : null}
            </div>
          ) : null}

          <div className="flex flex-wrap gap-2">
            <Button
              type="submit"
              size="sm"
              variant="primary"
              disabled={!configReady || setConfig.isPending}
            >
              {setConfig.isPending ? "Saving…" : "Save operator settings"}
            </Button>
            {hasSavedConfig ? (
              <Button
                type="button"
                size="sm"
                variant="secondary"
                disabled={!configReady || setConfig.isPending}
                onClick={() => void handleClearAndDisable()}
              >
                Turn off and clear configuration
              </Button>
            ) : null}
          </div>
          {hasSavedConfig ? (
            <p className="text-xs text-[var(--text-muted)]">
              Turning off and clearing removes the saved adapter, model, and effort so you can
              disable the operator even if Pi or your OpenRouter key is unavailable.
            </p>
          ) : null}
        </form>
      )}

      {excludedAdapters.length > 0 ? (
        <details className="operator-exclusions" data-testid="operator-exclusions">
          <summary>
            <ChevronRight className="h-3.5 w-3.5" aria-hidden="true" />
            <span>Why other adapters are excluded ({excludedAdapters.length})</span>
          </summary>
          <ul className="operator-exclusion-list">
            {excludedAdapters.map((item) => (
              <li key={item.adapter} className="operator-exclusion-row">
                <span className="operator-exclusion-name">{adapterLabel(item.adapter)}</span>
                <span className="operator-exclusion-reason">{item.reason}</span>
              </li>
            ))}
          </ul>
        </details>
      ) : null}
    </Card>
  );
}
