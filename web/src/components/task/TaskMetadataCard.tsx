import { Play } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import type {
  AdapterKind,
  Agent,
  EffortLevel,
  ModelOption,
  Project,
  Task,
  TaskPriority,
  TaskStatus,
  TasksUpdateParams,
  Team,
} from "../../api/types";
import {
  TASK_PRIORITY_LABELS,
  TASK_PRIORITY_ORDER,
  TASK_STATUS_LABELS,
  TASK_STATUS_ORDER,
} from "../../lib/format";
import {
  agentConfiguredModel,
  effectiveModelOption,
  effortLabel,
  fallbackHarnessCatalog,
  fallbackOpenRouterCatalog,
  modelLabel,
  reconcileModelOverrideForAssignee,
  savedEffortValue,
  validEffortLevels,
} from "../../lib/models";
import {
  agentExplicitProvider,
  parseStoredModelId,
  serializeOpenRouterModelId,
} from "../../lib/openrouter";
import { assigneeFields, assigneeValue, TEAM_ASSIGNEE, teamPath, teamsInOrder } from "../../lib/teams";
import { EffortSliderPopover } from "../model/EffortSliderPopover";
import { UnifiedModelSelector } from "../model/UnifiedModelSelector";
import { Button, Card, Field, Select } from "../ui";

export type TaskPatchFields = Omit<TasksUpdateParams, "company_id" | "task_id">;

type TaskQueueSnapshot = {
  assignee_agent_id: string | null;
  assignee_team_id: string | null;
  model_override: string | null;
  effort_override: string | null;
};

type TaskQueue = {
  inFlight: boolean;
  dirty: boolean;
  committed: TaskQueueSnapshot;
  desired: TaskQueueSnapshot;
  seq: number;
};

function snapshotFromTask(task: Task): TaskQueueSnapshot {
  return {
    assignee_agent_id: task.assignee_agent_id ?? null,
    assignee_team_id: task.assignee_team_id ?? null,
    model_override: task.model_override ?? null,
    effort_override: task.effort_override ?? null,
  };
}

function catalogForAgent(
  agent: Agent,
  primaryAdapter: AdapterKind | null,
  primaryCatalog: readonly ModelOption[] | undefined,
  catalogsByAdapter?: Partial<Record<AdapterKind, readonly ModelOption[]>>,
): readonly ModelOption[] {
  const byAdapter = catalogsByAdapter?.[agent.adapter];
  if (byAdapter && byAdapter.length > 0) {
    return byAdapter;
  }
  if (primaryCatalog && primaryCatalog.length > 0 && primaryAdapter === agent.adapter) {
    return primaryCatalog;
  }
  return fallbackHarnessCatalog(agent.adapter).models;
}

function resolveOverridePool(
  agent: Agent,
  rawModel: string,
  nativeOptions: readonly ModelOption[],
  orOptions: readonly ModelOption[],
): { lookupId: string; pool: readonly ModelOption[]; isOpenRouter: boolean } {
  const inherited = agentConfiguredModel(agent);
  const trimmed = rawModel.trim();
  const supportsOr = agent.adapter === "pi" || agent.adapter === "opencode";
  if (!trimmed) {
    return {
      lookupId: inherited.modelId,
      pool: inherited.openrouter && supportsOr ? orOptions : nativeOptions,
      isOpenRouter: inherited.openrouter && supportsOr,
    };
  }
  const explicitProvider = agentExplicitProvider(agent.adapter, agent.adapter_config);
  const parsed = parseStoredModelId({
    adapter: agent.adapter,
    stored: trimmed,
    explicitProvider,
  });
  if (parsed.openrouter && supportsOr) {
    return {
      lookupId: parsed.slug,
      pool: orOptions,
      isOpenRouter: true,
    };
  }
  return {
    lookupId: parsed.slug,
    pool: nativeOptions,
    isOpenRouter: false,
  };
}

/** Reconciles model & effort overrides for a target agent (used on reassignment and failure recovery). */
function reconcileOverridesForAgent(
  sourceAgent: Agent | null,
  nextAgent: Agent | null,
  modelOverride: string | null,
  effortOverride: string | null,
  primaryAdapter: AdapterKind | null,
  primaryCatalog: readonly ModelOption[] | undefined,
  catalogsByAdapter: Partial<Record<AdapterKind, readonly ModelOption[]>> | undefined,
  orOptions: readonly ModelOption[],
): { model_override: string | null; effort_override: string | null } {
  if (
    !nextAgent ||
    nextAgent.adapter === "http" ||
    nextAgent.adapter === "process"
  ) {
    return { model_override: null, effort_override: null };
  }

  const nativeOptions = catalogForAgent(
    nextAgent,
    primaryAdapter,
    primaryCatalog,
    catalogsByAdapter,
  );
  const nextModel = reconcileModelOverrideForAssignee({
    sourceAgent,
    nextAgent,
    modelOverride,
    nextNativeCatalog: nativeOptions,
    openRouterCatalog: orOptions,
  });
  let nextEffort = effortOverride;

  if (nextEffort) {
    const resolved = resolveOverridePool(nextAgent, nextModel ?? "", nativeOptions, orOptions);
    const levels = validEffortLevels(resolved.lookupId, resolved.pool);
    if (levels.length === 0 || !levels.includes(nextEffort as EffortLevel)) {
      nextEffort = null;
    }
  }

  return { model_override: nextModel, effort_override: nextEffort };
}

/**
 * Per-task model and effort overrides (`plan/49`, API level 49). Shown only when the computer has
 * them (`canOverrideModel`) and the task is not a chat thread, which always runs on its agent's
 * model and effort. The model and effort lists follow the assignee's catalog, the same way the
 * agent page's own model and effort lines do (`validEffortLevels`).
 */
function OverrideControls({
  taskId,
  agent,
  savedModel,
  savedEffort,
  nativeOptions,
  orOptions,
  isQueueIdle,
  onEnqueue,
}: {
  taskId: string;
  agent: Agent;
  savedModel: string;
  savedEffort: string;
  nativeOptions: readonly ModelOption[];
  orOptions: readonly ModelOption[];
  isQueueIdle: boolean;
  onEnqueue: (changes: Partial<TaskQueueSnapshot>) => void;
}) {
  const [modelDraft, setModelDraft] = useState(savedModel);
  const [otherOpen, setOtherOpen] = useState(false);
  const [modelOpen, setModelOpen] = useState(false);
  const [effortOpen, setEffortOpen] = useState(false);

  const name = agent.name;
  const harness = agent.adapter;

  // Reset local editor & close popovers when navigating to a different task.
  useEffect(() => {
    setModelDraft(savedModel);
    setOtherOpen(false);
    setModelOpen(false);
    setEffortOpen(false);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [taskId]);

  // Keep draft aligned with saved value while the task queue is idle.
  useEffect(() => {
    if (isQueueIdle) {
      setModelDraft(savedModel);
      setOtherOpen(false);
    }
  }, [taskId, savedModel, isQueueIdle]);

  const inherited = useMemo(() => agentConfiguredModel(agent), [agent]);
  const supportsOr = harness === "pi" || harness === "opencode";
  const inheritedPool = inherited.openrouter && supportsOr ? orOptions : nativeOptions;
  const inheritedModelOption = useMemo(
    () => effectiveModelOption(inherited.modelId, inheritedPool),
    [inherited.modelId, inheritedPool],
  );

  const rawActiveModel = otherOpen ? modelDraft : savedModel;
  const activeResolved = useMemo(
    () => resolveOverridePool(agent, rawActiveModel, nativeOptions, orOptions),
    [agent, rawActiveModel, nativeOptions, orOptions],
  );
  const levels = useMemo(
    () => validEffortLevels(activeResolved.lookupId, activeResolved.pool),
    [activeResolved.lookupId, activeResolved.pool],
  );
  const effectiveModel = useMemo(
    () => effectiveModelOption(activeResolved.lookupId, activeResolved.pool),
    [activeResolved.lookupId, activeResolved.pool],
  );

  // Inherited effort honors the agent's own configured effort (including legacy Pi `thinking`),
  // evaluated against the active/previewed model; incompatible inherited values are surfaced explicitly.
  const rawAgentConfiguredEffort = useMemo<string>(() => {
    const cfg = agent.adapter_config;
    if (typeof cfg !== "object" || cfg === null || Array.isArray(cfg)) return "";
    return savedEffortValue(agent.adapter, cfg as Record<string, unknown>);
  }, [agent.adapter, agent.adapter_config]);
  const agentEffortCompatible =
    rawAgentConfiguredEffort !== "" && levels.includes(rawAgentConfiguredEffort as EffortLevel);
  const incompatibleInheritedEffort =
    rawAgentConfiguredEffort !== "" && !agentEffortCompatible ? rawAgentConfiguredEffort : null;
  const inheritedDefaultEffort: EffortLevel | null = agentEffortCompatible
    ? (rawAgentConfiguredEffort as EffortLevel)
    : (effectiveModel?.default_effort ?? null);

  const explicitProvider = agentExplicitProvider(agent.adapter, agent.adapter_config);
  const hasExplicitOrProvider = explicitProvider === "openrouter";
  const selectorModels = inherited.openrouter && supportsOr ? orOptions : nativeOptions;
  const parsedSaved = parseStoredModelId({
    adapter: harness,
    stored: savedModel,
    explicitProvider,
  });
  const savedUsesOpenRouter = Boolean(savedModel.trim() && supportsOr && parsedSaved.openrouter);
  const selectorValue = parsedSaved.slug;
  const selectorValueOpenRouter = savedModel.trim()
    ? savedUsesOpenRouter
    : inherited.openrouter && supportsOr;
  const selectorValueModels = savedUsesOpenRouter ? orOptions : nativeOptions;

  function commitModel(next: string | null, nextEffort?: EffortLevel | null) {
    const patch: Partial<TaskQueueSnapshot> = { model_override: next };
    if (nextEffort !== undefined) {
      patch.effort_override = nextEffort;
    } else if (savedEffort) {
      const targetResolved = resolveOverridePool(agent, next ?? "", nativeOptions, orOptions);
      const nextLevels = validEffortLevels(targetResolved.lookupId, targetResolved.pool);
      if (nextLevels.length === 0 || !nextLevels.includes(savedEffort as EffortLevel)) {
        patch.effort_override = null;
      }
    }
    setModelDraft(next ?? "");
    setOtherOpen(false);
    onEnqueue(patch);
  }

  function commitOtherDraft(): void {
    const trimmed = modelDraft.trim();
    if (trimmed === savedModel) {
      setOtherOpen(false);
      return;
    }
    commitModel(trimmed === "" ? null : trimmed);
  }

  const followLabel = `Default (Follow ${name})`;
  const activeModelLabel = savedModel
    ? modelLabel(activeResolved.lookupId, activeResolved.pool)
    : inheritedModelOption
      ? `${name}'s model (${inheritedModelOption.label})`
      : `${name}'s model`;

  return (
    <>
      <Field
        label="Model override"
        htmlFor="task-field-model"
        hint={`The model this task runs on instead of ${name}'s own.`}
      >
        <UnifiedModelSelector
          id="task-field-model"
          label="Model override"
          harness={harness}
          openrouter={inherited.openrouter && supportsOr}
          models={selectorModels}
          value={selectorValue}
          valueOpenRouter={selectorValueOpenRouter}
          valueModels={selectorValueModels}
          isOther={otherOpen}
          effort={savedEffort || null}
          inheritedEffort={rawAgentConfiguredEffort || null}
          showEffortPane
          allowDefault
          defaultLabel={followLabel}
          defaultDescription={
            inheritedModelOption
              ? `Follows ${name} · ${inheritedModelOption.label}`
              : `Follows ${name}'s configured model`
          }
          defaultOption={inheritedModelOption}
          allowOther
          variant="field"
          align="end"
          open={modelOpen}
          onOpenChange={setModelOpen}
          onSelect={(selection) => {
            if (selection.other) {
              setOtherOpen(true);
              setModelDraft(savedModel);
              return;
            }
            const serialized = serializeOpenRouterModelId({
              adapter: harness,
              slug: selection.modelId,
              openrouter: Boolean(selection.openrouter),
              hasExplicitProvider: hasExplicitOrProvider,
            });
            commitModel(serialized || null, selection.effort);
          }}
        />
        {otherOpen ? (
          <input
            aria-label="Other model"
            className="mt-2 w-full rounded-lg border border-[var(--border)] bg-[var(--surface)] px-3 py-2 font-mono text-sm"
            value={modelDraft}
            placeholder="Type the model slug"
            autoFocus
            onChange={(e) => setModelDraft(e.target.value)}
            onBlur={commitOtherDraft}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                e.preventDefault();
                commitOtherDraft();
              } else if (e.key === "Escape") {
                e.preventDefault();
                setModelDraft(savedModel);
                setOtherOpen(false);
              }
            }}
          />
        ) : null}
      </Field>

      {levels.length > 0 || savedEffort !== "" || incompatibleInheritedEffort !== null ? (
        <Field
          label="Effort override"
          htmlFor="task-field-effort"
          hint="How much the agent reasons on this task, instead of its own effort."
        >
          <EffortSliderPopover
            id="task-field-effort"
            variant="field"
            align="end"
            open={effortOpen}
            onOpenChange={setEffortOpen}
            value={savedEffort || null}
            levels={levels}
            defaultEffort={inheritedDefaultEffort}
            defaultLabel={`Follow ${name}`}
            incompatibleInheritedEffort={incompatibleInheritedEffort}
            modelName={activeModelLabel}
            onChange={(next) => onEnqueue({ effort_override: next })}
            onSelectModelClick={() => setModelOpen(true)}
          />
        </Field>
      ) : null}

      {savedModel || savedEffort ? (
        <div className="flex items-center justify-between gap-2 text-xs text-[var(--text-muted)]">
          <p>
            {savedModel ? `This task runs on ${modelLabel(activeResolved.lookupId, activeResolved.pool)}. ` : ""}
            {savedEffort ? `Effort: ${effortLabel(savedEffort)}.` : ""}
          </p>
          <button
            type="button"
            className="inline-flex min-h-11 min-w-11 shrink-0 items-center justify-center px-2 underline underline-offset-2 hover:text-[var(--text)] sm:min-h-0 sm:min-w-0 sm:px-0"
            onClick={() => onEnqueue({ model_override: null, effort_override: null })}
          >
            Clear override
          </button>
        </div>
      ) : null}
    </>
  );
}

export interface TaskMetadataCardProps {
  task: Task;
  agents: Agent[];
  /** The teams a task can be given to; left out below level 21 (plan/22 milestone 3). */
  teams?: Team[] | undefined;
  projects: Project[];
  parentCandidates: Task[];
  assignee: Agent | null;
  runningNow: boolean;
  onPatch: (changes: TaskPatchFields) => Promise<boolean>;
  onRunAssignee: (agent: Agent) => Promise<void>;
  /**
   * The assignee's model catalog, for the model override's list (plan/49). Without it the
   * controls still show, with the curated fallback catalog for the assignee's tool.
   */
  modelCatalog?: readonly ModelOption[] | undefined;
  /** Optional map of all discovered harness catalogs keyed by adapter, for cross-adapter reassignment. */
  modelCatalogs?: Partial<Record<AdapterKind, readonly ModelOption[]>> | undefined;
  /** OpenRouter catalog when the assignee runs on Pi or OpenCode with OpenRouter. */
  openRouterCatalog?: readonly ModelOption[] | undefined;
  /** True while the initial enabled `harness.models` query has not yet settled. */
  harnessCatalogsLoading?: boolean;
  /** True while the initial enabled `openrouter.models` query has not yet settled. */
  openRouterCatalogLoading?: boolean;
  /** False on an older computer or a chat task; the override controls are left out then. */
  canOverrideModel?: boolean;
}

export function TaskMetadataCard({
  task,
  agents,
  teams,
  projects,
  parentCandidates,
  assignee,
  runningNow,
  onPatch,
  onRunAssignee,
  modelCatalog,
  modelCatalogs,
  openRouterCatalog,
  harnessCatalogsLoading = false,
  openRouterCatalogLoading = false,
  canOverrideModel = false,
}: TaskMetadataCardProps) {
  const [optimisticByTask, setOptimisticByTask] = useState<Record<string, TaskQueueSnapshot>>({});
  const queuesRef = useRef<Map<string, TaskQueue>>(new Map());
  const agentsRef = useRef(agents);
  agentsRef.current = agents;
  const catalogRef = useRef(modelCatalog);
  catalogRef.current = modelCatalog;
  const catalogsByAdapterRef = useRef(modelCatalogs);
  catalogsByAdapterRef.current = modelCatalogs;
  const assigneeAdapterRef = useRef<AdapterKind | null>(assignee?.adapter ?? null);
  assigneeAdapterRef.current = assignee?.adapter ?? null;
  const harnessCatalogsLoadingRef = useRef(harnessCatalogsLoading);
  harnessCatalogsLoadingRef.current = harnessCatalogsLoading;
  const openRouterCatalogLoadingRef = useRef(openRouterCatalogLoading);
  openRouterCatalogLoadingRef.current = openRouterCatalogLoading;

  const orOptions = useMemo<readonly ModelOption[]>(
    () =>
      openRouterCatalog && openRouterCatalog.length > 0
        ? openRouterCatalog
        : fallbackOpenRouterCatalog().models,
    [openRouterCatalog],
  );
  const orOptionsRef = useRef(orOptions);
  orOptionsRef.current = orOptions;

  const activeOptimistic = optimisticByTask[task.id] ?? null;
  const currentSnapshot: TaskQueueSnapshot = activeOptimistic ?? snapshotFromTask(task);
  const effectiveAgent =
    currentSnapshot.assignee_agent_id !== null
      ? (agents.find((a) => a.id === currentSnapshot.assignee_agent_id) ??
        (assignee?.id === currentSnapshot.assignee_agent_id ? assignee : null))
      : null;

  const activeQueue = queuesRef.current.get(task.id);
  const isQueueIdle =
    activeOptimistic === null && (!activeQueue || (!activeQueue.inFlight && !activeQueue.dirty));

  const includeTeams = teams !== undefined;

  function enqueueTaskChanges(changes: Partial<TaskQueueSnapshot>) {
    const targetTaskId = task.id;
    let queue = queuesRef.current.get(targetTaskId);
    const baseline = snapshotFromTask(task);
    const baseDesired = queue?.desired ?? baseline;
    const nextDesired: TaskQueueSnapshot = {
      assignee_agent_id:
        changes.assignee_agent_id !== undefined
          ? changes.assignee_agent_id
          : baseDesired.assignee_agent_id,
      assignee_team_id:
        changes.assignee_team_id !== undefined
          ? changes.assignee_team_id
          : baseDesired.assignee_team_id,
      model_override:
        changes.model_override !== undefined
          ? changes.model_override
          : baseDesired.model_override,
      effort_override:
        changes.effort_override !== undefined
          ? changes.effort_override
          : baseDesired.effort_override,
    };

    if (!queue) {
      queue = {
        inFlight: false,
        dirty: true,
        committed: baseline,
        desired: nextDesired,
        seq: 0,
      };
      queuesRef.current.set(targetTaskId, queue);
    } else {
      queue.desired = nextDesired;
      queue.dirty = true;
    }
    queue.seq += 1;
    setOptimisticByTask((prev) => ({ ...prev, [targetTaskId]: nextDesired }));
    if (queue.inFlight) return;

    const patchFn = onPatch;
    const withTeams = includeTeams;
    queue.inFlight = true;

    void (async () => {
      try {
        while (queue.dirty) {
          const runSeq = queue.seq;
          queue.dirty = false;

          // Derive each outgoing patch strictly from the complete desired snapshot vs committed.
          const target = queue.desired;
          const committed = queue.committed;
          const patch: TaskPatchFields = {};
          let hasChange = false;

          const assigneeChanged =
            target.assignee_agent_id !== committed.assignee_agent_id ||
            target.assignee_team_id !== committed.assignee_team_id;
          if (assigneeChanged) {
            if (target.assignee_team_id) {
              patch.assignee_team_id = target.assignee_team_id;
            } else if (target.assignee_agent_id) {
              patch.assignee_agent_id = target.assignee_agent_id;
            } else {
              patch.assignee_agent_id = null;
              if (withTeams) {
                patch.assignee_team_id = null;
              }
            }
            hasChange = true;
          }
          if (target.model_override !== committed.model_override) {
            patch.model_override = target.model_override;
            hasChange = true;
          }
          if (target.effort_override !== committed.effort_override) {
            patch.effort_override = target.effort_override;
            hasChange = true;
          }
          if (!hasChange) continue;

          let ok = false;
          try {
            ok = await patchFn(patch);
          } catch {
            ok = false;
          }

          if (ok) {
            queue.committed = {
              assignee_agent_id:
                patch.assignee_agent_id !== undefined
                  ? patch.assignee_agent_id
                  : committed.assignee_agent_id,
              assignee_team_id:
                patch.assignee_team_id !== undefined
                  ? patch.assignee_team_id
                  : committed.assignee_team_id,
              model_override:
                patch.model_override !== undefined
                  ? patch.model_override
                  : committed.model_override,
              effort_override:
                patch.effort_override !== undefined
                  ? patch.effort_override
                  : committed.effort_override,
            };
          } else if (queue.seq === runSeq) {
            // No newer choice arrived -> discard failed work and revert to committed snapshot.
            queue.dirty = false;
            queue.desired = { ...queue.committed };
            break;
          } else {
            // A newer change arrived while this patch failed. Revalidate dependent effort against
            // the complete desired model/assignee once relevant catalogs have settled so effort is
            // neither applied to a mismatched model nor prematurely cleared against static fallbacks.
            const desiredAgent = queue.desired.assignee_agent_id
              ? (agentsRef.current.find((a) => a.id === queue.desired.assignee_agent_id) ?? null)
              : null;
            const desiredNeedsOr =
              desiredAgent?.adapter === "pi" || desiredAgent?.adapter === "opencode";
            const canRevalidateDesired =
              !desiredAgent ||
              desiredAgent.adapter === "http" ||
              desiredAgent.adapter === "process" ||
              (!harnessCatalogsLoadingRef.current &&
                (!desiredNeedsOr || !openRouterCatalogLoadingRef.current));
            if (canRevalidateDesired) {
              // `queue.desired.model_override` is already serialized for `desiredAgent`, so pass
              // `desiredAgent` as both source and target to revalidate effort without double-encoding.
              const reconciled = reconcileOverridesForAgent(
                desiredAgent,
                desiredAgent,
                queue.desired.model_override,
                queue.desired.effort_override,
                assigneeAdapterRef.current,
                catalogRef.current,
                catalogsByAdapterRef.current,
                orOptionsRef.current,
              );
              queue.desired = {
                ...queue.desired,
                model_override: reconciled.model_override,
                effort_override: reconciled.effort_override,
              };
              setOptimisticByTask((prev) => ({ ...prev, [targetTaskId]: queue!.desired }));
            }
          }
        }
      } finally {
        queue.inFlight = false;
        if (!queue.dirty) {
          queuesRef.current.delete(targetTaskId);
          setOptimisticByTask((prev) => {
            if (!(targetTaskId in prev)) return prev;
            const copy = { ...prev };
            delete copy[targetTaskId];
            return copy;
          });
        }
      }
    })();
  }

  const hasPendingOverrides = Boolean(
    currentSnapshot.model_override?.trim() || currentSnapshot.effort_override?.trim(),
  );
  const openRouterRelevant =
    assignee?.adapter === "pi" ||
    assignee?.adapter === "opencode" ||
    agents.some((a) => a.adapter === "pi" || a.adapter === "opencode");
  const reassignmentWaitingOnCatalogs =
    canOverrideModel &&
    task.kind !== "chat" &&
    task.kind !== "personal" &&
    hasPendingOverrides &&
    (harnessCatalogsLoading || (openRouterCatalogLoading && openRouterRelevant));

  function handleAssigneeChange(rawValue: string) {
    if (reassignmentWaitingOnCatalogs) return;

    const fields = assigneeFields(rawValue, includeTeams);
    const nextAgentId = fields.assignee_agent_id ?? null;
    const nextTeamId = includeTeams ? (fields.assignee_team_id ?? null) : null;
    const nextAgent = nextAgentId ? (agents.find((a) => a.id === nextAgentId) ?? null) : null;

    const current = queuesRef.current.get(task.id)?.desired ?? snapshotFromTask(task);
    const prevAgent = current.assignee_agent_id
      ? (agents.find((a) => a.id === current.assignee_agent_id) ??
        (assignee?.id === current.assignee_agent_id ? assignee : null))
      : null;

    const reconciled =
      canOverrideModel && task.kind !== "chat"
        ? reconcileOverridesForAgent(
            prevAgent,
            nextAgent,
            current.model_override,
            current.effort_override,
            assignee?.adapter ?? null,
            modelCatalog,
            modelCatalogs,
            orOptions,
          )
        : {
            model_override: current.model_override,
            effort_override: current.effort_override,
          };

    enqueueTaskChanges({
      assignee_agent_id: nextAgentId,
      assignee_team_id: nextTeamId,
      model_override: reconciled.model_override,
      effort_override: reconciled.effort_override,
    });
  }

  const showOverride =
    canOverrideModel &&
    task.kind !== "personal" &&
    task.kind !== "chat" &&
    effectiveAgent !== null &&
    effectiveAgent.adapter !== "http" &&
    effectiveAgent.adapter !== "process";
  const nativeCatalog = showOverride
    ? catalogForAgent(effectiveAgent, assignee?.adapter ?? null, modelCatalog, modelCatalogs)
    : [];

  const assigneeSelectValue = assigneeValue({
    assignee_agent_id: currentSnapshot.assignee_agent_id,
    assignee_team_id: currentSnapshot.assignee_team_id ?? undefined,
  });
  const overrideFields = showOverride ? (
    <OverrideControls
      taskId={task.id}
      agent={effectiveAgent}
      savedModel={currentSnapshot.model_override ?? ""}
      savedEffort={currentSnapshot.effort_override ?? ""}
      nativeOptions={nativeCatalog}
      orOptions={orOptions}
      isQueueIdle={isQueueIdle}
      onEnqueue={enqueueTaskChanges}
    />
  ) : null;

  return (
    <Card className="space-y-3.5 p-4">
      <h2 className="text-sm font-semibold text-[var(--text)]">Details</h2>

      <Field label="Status" htmlFor="task-field-status">
        <Select
          id="task-field-status"
          value={task.status}
          onChange={(e) => void onPatch({ status: e.target.value as TaskStatus })}
        >
          {TASK_STATUS_ORDER.map((s) => (
            <option key={s} value={s}>
              {TASK_STATUS_LABELS[s]}
            </option>
          ))}
        </Select>
      </Field>

      <Field label="Priority" htmlFor="task-field-priority">
        <Select
          id="task-field-priority"
          value={task.priority}
          onChange={(e) => void onPatch({ priority: e.target.value as TaskPriority })}
        >
          {TASK_PRIORITY_ORDER.map((p) => (
            <option key={p} value={p}>
              {TASK_PRIORITY_LABELS[p]}
            </option>
          ))}
        </Select>
      </Field>

      {task.kind !== "personal" && <Field
        label="Assignee"
        htmlFor="task-field-assignee"
        hint={reassignmentWaitingOnCatalogs ? "Loading model catalogs…" : undefined}
      >
        <Select
          id="task-field-assignee"
          value={assigneeSelectValue}
          disabled={reassignmentWaitingOnCatalogs}
          onChange={(e) => handleAssigneeChange(e.target.value)}
        >
          <option value="">Unassigned</option>
          <AssigneeOptions agents={agents} teams={teams} />
        </Select>
      </Field>}

      <Field label="Project" htmlFor="task-field-project">
        <Select
          id="task-field-project"
          value={task.project_id ?? ""}
          onChange={(e) =>
            void onPatch({
              project_id: e.target.value || null,
            })
          }
        >
          <option value="">No project</option>
          {projects.map((project) => (
            <option key={project.id} value={project.id}>
              {project.name}
            </option>
          ))}
        </Select>
      </Field>

      <Field label="Parent task" htmlFor="task-field-parent">
        <Select
          id="task-field-parent"
          value={task.parent_task_id ?? ""}
          onChange={(e) =>
            void onPatch({
              parent_task_id: e.target.value || null,
            })
          }
        >
          <option value="">None</option>
          {parentCandidates.map((candidate) => (
            <option key={candidate.id} value={candidate.id}>
              #{candidate.number} {candidate.title}
            </option>
          ))}
        </Select>
      </Field>

      {overrideFields}

      {task.kind !== "personal" && effectiveAgent ? (
        <div className="pt-1">
          <Button
            variant="secondary"
            size="sm"
            className="w-full"
            disabled={effectiveAgent.status === "paused" || runningNow || !isQueueIdle}
            onClick={() => {
              if (!isQueueIdle) return;
              void onRunAssignee(effectiveAgent);
            }}
          >
            <Play className="h-3.5 w-3.5" aria-hidden="true" />
            {!isQueueIdle
              ? "Saving changes…"
              : effectiveAgent.status === "paused"
                ? `${effectiveAgent.name} is paused`
                : runningNow
                  ? "Waking agent…"
                  : `Run ${effectiveAgent.name} on this task`}
          </Button>
        </div>
      ) : null}
    </Card>
  );
}

/**
 * The assignee menu's choices: the agents, then the teams (plan/22 milestone 3) by their path.
 * Giving a task to a team asks the agent above it to pick one of its people.
 */
export function AssigneeOptions({ agents, teams }: { agents: readonly Agent[]; teams?: readonly Team[] | undefined }) {
  const agentOptions = agents.map((agent) => (
    <option key={agent.id} value={agent.id}>
      {agent.name} — {agent.title}
      {agent.status === "paused" ? " (paused)" : ""}
    </option>
  ));
  if (!teams || teams.length === 0) return <>{agentOptions}</>;
  return (
    <>
      <optgroup label="Agents">{agentOptions}</optgroup>
      <optgroup label="Teams">
        {teamsInOrder([...agents], [...teams]).map(({ team }) => (
          <option key={team.id} value={`${TEAM_ASSIGNEE}${team.id}`}>
            {teamPath(team, [...teams])} (team)
          </option>
        ))}
      </optgroup>
    </>
  );
}

export function DelegateTodo({ agents, teams, onPatch, pending }: Pick<TaskMetadataCardProps, "agents" | "teams" | "onPatch"> & { pending: boolean }) {
  const [target, setTarget] = useState<string | null>(null);
  return (
    <div className="todo-delegate">
      <p>A personal todo never runs an agent.</p>
      {target === null ? (
        <Button variant="ghost" onClick={() => setTarget("")}>Delegate to agent…</Button>
      ) : (
        <>
          <Field label="Delegate to" htmlFor="todo-target"
            hint="This turns your todo into company work. The assignee can read the details and comments and may start immediately.">
            <Select id="todo-target" autoFocus value={target} disabled={pending} onChange={(e) => setTarget(e.target.value)}>
              <option value="">Choose an agent or team</option>
              <AssigneeOptions agents={agents} teams={teams} />
            </Select>
          </Field>
          <Button disabled={!target || pending} onClick={() => void onPatch({ kind: "work", ...assigneeFields(target, true) })}>
            Confirm delegation
          </Button>
          <Button variant="ghost" disabled={pending} onClick={() => setTarget(null)}>Cancel</Button>
        </>
      )}
    </div>
  );
}
