import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { FormEvent } from "react";
import type {
  AdapterKind,
  Agent,
  CompanyId,
  EffortLevel,
  ModelOption,
  Project,
  Task,
  TaskId,
  TaskKind,
  TaskPriority,
  TaskStatus,
  TasksCreateParams,
  Team,
} from "../api/types";
import { PERSONAL } from "../lib/tasks";
import { useHarnessModels, useOpenRouterModels } from "../api/hooks";
import { useApi } from "../api/provider";
import { hasPersonalTodos, hasTaskModelOverride } from "../api/serverInfo";
import {
  agentConfiguredModel,
  effectiveModelOption,
  EFFORT_LEVELS,
  fallbackHarnessCatalog,
  fallbackOpenRouterCatalog,
  modelLabel,
  reconcileModelOverrideForAssignee,
  savedEffortValue,
  validEffortLevels,
} from "../lib/models";
import {
  agentExplicitProvider,
  parseStoredModelId,
  serializeOpenRouterModelId,
} from "../lib/openrouter";
import { MediaUploads, useMediaUploads } from "./attachments/MediaUploads";
import { formatErrorMessage } from "../lib/errors";
import {
  TASK_KIND_LABELS,
  TASK_KIND_ORDER,
  TASK_PRIORITY_LABELS,
  TASK_PRIORITY_ORDER,
  TASK_STATUS_LABELS,
  TASK_STATUS_ORDER,
} from "../lib/format";
import { ChevronRight } from "lucide-react";
import { TEAM_ASSIGNEE } from "../lib/teams";
import { EffortSliderPopover } from "./model/EffortSliderPopover";
import { UnifiedModelSelector } from "./model/UnifiedModelSelector";
import { AssigneeOptions } from "./task/TaskMetadataCard";
import { Sheet } from "./Sheet";
import { Button, Field, Input, Select, Textarea } from "./ui";
import { VoiceDictateButton } from "./voice/VoiceDictateButton";

export interface TaskCreateFormProps {
  companyId: CompanyId;
  agents: Agent[];
  /** The teams a task can be given to; left out below level 21 (plan/22 milestone 3). */
  teams?: Team[] | undefined;
  projects: Project[];
  tasks: Task[];
  defaultParentTaskId?: TaskId;
  /** An agent id or `team:<id>` value from the dock's quick-assignee selector. */
  defaultAssigneeId?: string;
  /** A project explicitly chosen in the quick composer. `null` means No project. */
  defaultProjectId?: string | null;
  /** The computer is at `AGENT_PROJECTS_API_LEVEL` (API level 50): the Project field starts from
   * the assignee's default project, and "No project" means none, sent as an explicit null. */
  canAttachProjects?: boolean;
  /** A title the owner already typed (Home's write box). */
  defaultTitle?: string;
  submitting?: boolean;
  onSubmit: (params: TasksCreateParams) => Promise<Task>;
  onCreated?: (task: Task) => void;
  onCancel?: () => void;
  onBusyChange?: (busy: boolean) => void;
}

export function TaskCreateSheet({ title, onCancel, ...form }: Omit<TaskCreateFormProps, "onBusyChange" | "onCancel"> & {
  title: string;
  onCancel: () => void;
}) {
  const [busy, setBusy] = useState(false);
  return (
    <Sheet open title={title} busy={busy || form.submitting} onOpenChange={(open) => { if (!open) onCancel(); }}>
      <TaskCreateForm {...form} onCancel={onCancel} onBusyChange={setBusy} />
    </Sheet>
  );
}

export function TaskCreateForm({
  companyId,
  agents,
  teams,
  projects,
  tasks,
  defaultParentTaskId,
  defaultAssigneeId,
  defaultProjectId,
  defaultTitle,
  canAttachProjects = false,
  submitting: saving = false,
  onCreated,
  onSubmit,
  onCancel,
  onBusyChange,
}: TaskCreateFormProps) {
  const { connection } = useApi();
  const media = useMediaUploads({ companyId });
  const [pending, setPending] = useState(false);
  const sending = useRef(false);
  const titleRef = useRef<HTMLInputElement>(null);
  const descriptionRef = useRef<HTMLTextAreaElement>(null);
  const submitting = saving || pending;
  const [title, setTitle] = useState(defaultTitle ?? "");
  const [description, setDescription] = useState("");
  const [status, setStatus] = useState<TaskStatus>("todo");
  const [priority, setPriority] = useState<TaskPriority>("medium");
  const canPersonal = hasPersonalTodos(connection.server);
  const [kind, setKind] = useState<TaskKind>(canPersonal && defaultAssigneeId === PERSONAL ? "personal" : "work");
  const [assigneeId, setAssigneeId] = useState<string>(defaultAssigneeId === PERSONAL ? "" : defaultAssigneeId ?? "");
  const assignee = agents.find((agent) => agent.id === assigneeId);
  const [projectChoice, setProjectChoice] = useState(defaultProjectId);
  const inheritedProjectId = canAttachProjects && kind !== "chat" && kind !== "personal"
    ? assignee?.default_project_id ?? null
    : null;
  const projectId = projectChoice === undefined ? inheritedProjectId : projectChoice;
  const canOverrideModel = hasTaskModelOverride(connection.server) && kind !== "chat" && kind !== "personal"
    && assignee?.adapter !== "http" && assignee?.adapter !== "process";
  const [modelOverride, setModelOverride] = useState("");
  const [modelOther, setModelOther] = useState<string | null>(null);
  const [effortOverride, setEffortOverride] = useState("");
  const [modelSelectorOpen, setModelSelectorOpen] = useState(false);
  const overrideHarness = assignee?.adapter;
  const canQueryOverrideCatalogs =
    hasTaskModelOverride(connection.server) && kind !== "chat" && kind !== "personal";
  // Fetch all connected harness catalogs so cross-adapter and same-adapter assignee switches
  // validate against the destination adapter's live discovered models rather than static fallbacks.
  const harnessModelsQuery = useHarnessModels(undefined, canQueryOverrideCatalogs);
  const openRouterRelevant =
    assignee?.adapter === "pi" ||
    assignee?.adapter === "opencode" ||
    agents.some((a) => a.adapter === "pi" || a.adapter === "opencode");
  const openRouterQuery = useOpenRouterModels(
    canQueryOverrideCatalogs && openRouterRelevant,
  );
  const harnessCatalogsLoading = harnessModelsQuery.isLoading;
  const openRouterCatalogLoading = openRouterQuery.isLoading;
  const openRouterModels = useMemo(() => {
    const discovered = openRouterQuery.data?.models;
    return discovered && discovered.length > 0
      ? discovered
      : fallbackOpenRouterCatalog().models;
  }, [openRouterQuery.data]);
  const nativeCatalogFor = useCallback(
    (adapter: AdapterKind | undefined): readonly ModelOption[] => {
      if (!adapter || adapter === "http" || adapter === "process") return [];
      const discovered = harnessModelsQuery.data?.find((c) => c.harness === adapter)?.models;
      return discovered && discovered.length > 0
        ? discovered
        : fallbackHarnessCatalog(adapter).models;
    },
    [harnessModelsQuery.data],
  );
  const assigneeModels = useMemo(
    () => nativeCatalogFor(overrideHarness),
    [nativeCatalogFor, overrideHarness],
  );

  const effectiveModelOverride = modelOther !== null ? modelOther : modelOverride;
  const inherited = useMemo(() => agentConfiguredModel(assignee), [assignee]);
  const explicitProvider = useMemo(
    () => (assignee ? agentExplicitProvider(assignee.adapter, assignee.adapter_config) : null),
    [assignee],
  );
  const hasExplicitOrProvider = explicitProvider === "openrouter";
  const inheritedPool = inherited.openrouter ? openRouterModels : assigneeModels;
  const inheritedModelOption = useMemo(
    () => (inheritedPool.length > 0 ? effectiveModelOption(inherited.modelId, inheritedPool) : null),
    [inheritedPool, inherited.modelId],
  );
  const overrideRaw = effectiveModelOverride.trim();
  const parsedOverride = useMemo(
    () =>
      overrideHarness
        ? parseStoredModelId({
            adapter: overrideHarness,
            stored: overrideRaw,
            explicitProvider,
          })
        : { slug: overrideRaw, openrouter: false },
    [overrideHarness, overrideRaw, explicitProvider],
  );
  const overrideUsesOpenRouter = Boolean(
    overrideRaw &&
      (overrideHarness === "pi" || overrideHarness === "opencode") &&
      parsedOverride.openrouter,
  );
  const overrideLookupId = parsedOverride.slug;
  const activePool = overrideRaw
    ? overrideUsesOpenRouter
      ? openRouterModels
      : assigneeModels
    : inheritedPool;
  const effectiveTargetModelId = overrideRaw ? overrideLookupId : inherited.modelId;
  const availableEffortLevels = useMemo<readonly EffortLevel[]>(() => {
    if (activePool.length === 0) return assignee ? [] : EFFORT_LEVELS;
    return validEffortLevels(effectiveTargetModelId, activePool);
  }, [assignee, activePool, effectiveTargetModelId]);
  const effectiveModel = useMemo(
    () => effectiveModelOption(effectiveTargetModelId, activePool),
    [effectiveTargetModelId, activePool],
  );
  const rawAgentConfiguredEffort = useMemo<string>(() => {
    if (!assignee) return "";
    const cfg = assignee.adapter_config;
    if (typeof cfg !== "object" || cfg === null || Array.isArray(cfg)) return "";
    return savedEffortValue(assignee.adapter, cfg as Record<string, unknown>);
  }, [assignee]);
  const agentEffortCompatible =
    rawAgentConfiguredEffort !== "" &&
    availableEffortLevels.includes(rawAgentConfiguredEffort as EffortLevel);
  const incompatibleInheritedEffort =
    rawAgentConfiguredEffort !== "" && !agentEffortCompatible ? rawAgentConfiguredEffort : null;
  const inheritedDefaultEffort: EffortLevel | null = agentEffortCompatible
    ? (rawAgentConfiguredEffort as EffortLevel)
    : (effectiveModel?.default_effort ?? null);

  // Reconcile model & effort overrides synchronously when changing assignees (so no transient
  // render ever pairs the old wire model with the new assignee's provider or clears valid effort).
  const prevAssigneeRef = useRef<Agent | undefined>(assignee);
  function reconcileForAssigneeChange(prev: Agent | undefined, next: Agent | undefined) {
    const currentModel = (modelOther !== null ? modelOther : modelOverride).trim();
    const nextNativeCatalog = nativeCatalogFor(next?.adapter);
    const nextModel = reconcileModelOverrideForAssignee({
      sourceAgent: prev ?? null,
      nextAgent: next ?? null,
      modelOverride: currentModel || null,
      nextNativeCatalog,
      openRouterCatalog: openRouterModels,
    });

    const adapterChanged = prev?.adapter !== next?.adapter;
    const modelWasCleared = Boolean(currentModel) && !nextModel;

    if ((nextModel ?? "") !== currentModel) {
      setModelOverride(nextModel ?? "");
      setModelOther(null);
    }

    if (adapterChanged && modelWasCleared) {
      setEffortOverride("");
      return;
    }

    const nextExplicit = next ? agentExplicitProvider(next.adapter, next.adapter_config) : null;
    const nextInherited = agentConfiguredModel(next);
    const nextInheritedPool = nextInherited.openrouter ? openRouterModels : nextNativeCatalog;
    const parsedNext =
      nextModel && next
        ? parseStoredModelId({
            adapter: next.adapter,
            stored: nextModel,
            explicitProvider: nextExplicit,
          })
        : null;
    const poolForEffort =
      parsedNext && nextModel
        ? parsedNext.openrouter && (next?.adapter === "pi" || next?.adapter === "opencode")
          ? openRouterModels
          : nextNativeCatalog
        : nextInheritedPool;
    const targetForEffort = parsedNext && nextModel ? parsedNext.slug : nextInherited.modelId;
    const nextLevels =
      poolForEffort.length > 0
        ? validEffortLevels(targetForEffort, poolForEffort)
        : next
          ? []
          : EFFORT_LEVELS;
    if (effortOverride && !nextLevels.includes(effortOverride as EffortLevel)) {
      setEffortOverride("");
    }
  }

  const hasPendingOverrides = Boolean(effectiveModelOverride.trim() || effortOverride);
  const assigneeWaitingOnCatalogs =
    canQueryOverrideCatalogs &&
    hasPendingOverrides &&
    (harnessCatalogsLoading || (openRouterCatalogLoading && openRouterRelevant));
  const activePoolLoading =
    canQueryOverrideCatalogs &&
    (overrideRaw
      ? overrideUsesOpenRouter
        ? openRouterCatalogLoading
        : harnessCatalogsLoading
      : inherited.openrouter
        ? openRouterCatalogLoading
        : harnessCatalogsLoading);

  function handleAssigneeChange(nextId: string) {
    if (assigneeWaitingOnCatalogs) return;
    const nextAgent = agents.find((a) => a.id === nextId);
    const prevAgent = assignee;
    prevAssigneeRef.current = nextAgent;
    setAssigneeId(nextId);
    reconcileForAssigneeChange(prevAgent, nextAgent);
  }

  // Consolidated reconciliation & effort-invalidation effect:
  // If `assignee` changed externally via props (including the SAME agent ID refreshed with a
  // different explicit Pi provider), defer destructive reconciliation until relevant enabled
  // catalog queries settle, then reconcile and return immediately so we never clear a valid
  // effort against a transient pre-re-encoding or fallback catalog.
  useEffect(() => {
    const prev = prevAssigneeRef.current;
    const prevExplicit = prev ? agentExplicitProvider(prev.adapter, prev.adapter_config) : null;
    const assigneeChanged =
      prev?.id !== assignee?.id ||
      prev?.adapter !== assignee?.adapter ||
      prevExplicit !== explicitProvider;

    if (assigneeChanged) {
      const nextNeedsValidation =
        assignee != null &&
        assignee.adapter !== "http" &&
        assignee.adapter !== "process";
      const needsOr =
        nextNeedsValidation &&
        (prev?.adapter === "pi" ||
          prev?.adapter === "opencode" ||
          assignee.adapter === "pi" ||
          assignee.adapter === "opencode");
      if (
        canQueryOverrideCatalogs &&
        hasPendingOverrides &&
        nextNeedsValidation &&
        (harnessCatalogsLoading || (needsOr && openRouterCatalogLoading))
      ) {
        return;
      }
      prevAssigneeRef.current = assignee;
      reconcileForAssigneeChange(prev, assignee);
      return;
    }

    if (
      !activePoolLoading &&
      effortOverride &&
      activePool.length > 0 &&
      !availableEffortLevels.includes(effortOverride as EffortLevel)
    ) {
      setEffortOverride("");
    }
  });

  const [parentTaskId, setParentTaskId] = useState<string>(
    defaultParentTaskId ?? "",
  );
  const [blockedBy, setBlockedBy] = useState<TaskId[]>([]);
  const [error, setError] = useState<string | null>(null);

  function toggleBlocker(id: TaskId) {
    setBlockedBy((prev) =>
      prev.includes(id) ? prev.filter((item) => item !== id) : [...prev, id],
    );
  }

  async function handleSubmit(e: FormEvent) {
    e.preventDefault();
    if (submitting || sending.current) return;
    const trimmed = title.trim();
    if (!trimmed) {
      setError("Title is required.");
      return;
    }
    setError(null);
    const params: TasksCreateParams = {
      company_id: companyId,
      title: trimmed,
      status,
      priority,
      kind,
      ...(description.trim() ? { description } : {}),
      ...(kind === "personal" ? {} : assigneeId.startsWith(TEAM_ASSIGNEE)
        ? { assignee_team_id: assigneeId.slice(TEAM_ASSIGNEE.length) }
        : assigneeId
          ? { assignee_agent_id: assigneeId }
          : {}),
      // API level 50: an explicit null means no project, not "inherit the assignee's default".
      // Without an assignee there is no default to inherit, so nothing is sent.
      ...(projectId
        ? { project_id: projectId }
        : canAttachProjects && projectChoice === null && assignee
          ? { project_id: null }
          : {}),
      ...(canOverrideModel && effectiveModelOverride.trim() ? { model_override: effectiveModelOverride.trim() } : {}),
      ...(canOverrideModel && effortOverride ? { effort_override: effortOverride } : {}),
      ...(parentTaskId ? { parent_task_id: parentTaskId } : {}),
      ...(blockedBy.length > 0 ? { blocked_by: blockedBy } : {}),
    };

    sending.current = true;
    setPending(true);
    onBusyChange?.(true);
    try {
      const task = await media.submitStaged((ids) => onSubmit({
        ...params,
        ...(ids && { staged_upload_ids: ids }),
      }));
      onCreated?.(task);
    } catch (err) {
      setError(formatErrorMessage(err, "Could not create task."));
    } finally {
      sending.current = false;
      setPending(false);
      onBusyChange?.(false);
    }
  }

  return (
    <form onSubmit={handleSubmit} className="space-y-4" {...media.mediaTarget(submitting)}>
      <Field
        label="Title"
        htmlFor="task-create-title"
        className="task-dictate-form-field"
        error={error}
        action={
          <VoiceDictateButton
            variant="field"
            inputRef={titleRef}
            value={title}
            onChange={setTitle}
            companyId={companyId}
            disabled={submitting}
            label="Dictate title"
            onOpenSettings={onCancel}
          />
        }
      >
        <Input
          ref={titleRef}
          id="task-create-title"
          placeholder="Implement API health check"
          value={title}
          onChange={(e) => setTitle(e.target.value)}
          disabled={submitting}
          autoFocus
        />
      </Field>

      <Field
        label="Description"
        htmlFor="task-create-description"
        className="task-dictate-form-field"
        action={
          <VoiceDictateButton
            variant="field"
            inputRef={descriptionRef}
            value={description}
            onChange={setDescription}
            companyId={companyId}
            disabled={submitting}
            label="Dictate description"
            onOpenSettings={onCancel}
          />
        }
      >
        <Textarea
          ref={descriptionRef}
          id="task-create-description"
          rows={3}
          placeholder="Context, acceptance criteria, links…"
          value={description}
          onChange={(e) => setDescription(e.target.value)}
          disabled={submitting}
        />
      </Field>

      {canPersonal && (
        <label className="personal-choice">
          <input type="checkbox" checked={kind === "personal"} disabled={submitting}
            onChange={(e) => setKind(e.target.checked ? "personal" : "work")} />
          Personal todo (only for me — never runs an agent)
        </label>
      )}
      {kind !== "personal" && <Field
        label="Assignee"
        htmlFor="task-create-assignee"
        hint={
          assigneeWaitingOnCatalogs
            ? "Loading model catalogs…"
            : "Assigning an active agent wakes it up."
        }
      >
        <Select
          id="task-create-assignee"
          value={assigneeId}
          onChange={(e) => handleAssigneeChange(e.target.value)}
          disabled={submitting || assigneeWaitingOnCatalogs}
        >
          <option value="">Unassigned</option>
          <AssigneeOptions agents={agents} teams={teams} />
        </Select>
      </Field>}

      <MediaUploads queue={media} label={media.audio ? "Attach media" : "Attach photos or videos"} disabled={submitting} />

      {/* The rest have defaults (To do, Medium, Work, none), so they wait under one toggle. */}
      <details className="group min-w-0" open={defaultParentTaskId ? true : undefined}>
        <summary className="flex min-h-10 cursor-pointer list-none items-center gap-1.5 text-sm font-medium text-[var(--text-muted)] hover:text-[var(--text-secondary)] [&::-webkit-details-marker]:hidden">
          <ChevronRight aria-hidden="true" className="h-4 w-4 transition-transform group-open:rotate-90" />
          More options
        </summary>
        <div className="space-y-4 pt-2">
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
            <Field label="Status" htmlFor="task-create-status">
              <Select
                id="task-create-status"
                value={status}
                onChange={(e) => setStatus(e.target.value as TaskStatus)}
                disabled={submitting}
              >
                {TASK_STATUS_ORDER.map((s) => (
                  <option key={s} value={s}>
                    {TASK_STATUS_LABELS[s]}
                  </option>
                ))}
              </Select>
            </Field>

            <Field label="Priority" htmlFor="task-create-priority">
              <Select
                id="task-create-priority"
                value={priority}
                onChange={(e) => setPriority(e.target.value as TaskPriority)}
                disabled={submitting}
              >
                {TASK_PRIORITY_ORDER.map((p) => (
                  <option key={p} value={p}>
                    {TASK_PRIORITY_LABELS[p]}
                  </option>
                ))}
              </Select>
            </Field>

            {kind !== "personal" && <Field label="Kind" htmlFor="task-create-kind">
              <Select
                id="task-create-kind"
                value={kind}
                onChange={(e) => setKind(e.target.value as TaskKind)}
                disabled={submitting}
              >
                {TASK_KIND_ORDER.map((k) => (
                  <option key={k} value={k}>
                    {TASK_KIND_LABELS[k]}
                  </option>
                ))}
              </Select>
            </Field>}
          </div>

          {projects.length > 0 ? (
            <Field
              label="Project"
              htmlFor="task-create-project"
              hint={
                projectChoice === undefined && inheritedProjectId !== null
                  ? "Pre-filled from the assignee's default project."
                  : undefined
              }
            >
              <Select
                id="task-create-project"
                value={projectId ?? ""}
                onChange={(e) => setProjectChoice(e.target.value || null)}
                disabled={submitting}
              >
                <option value="">No project</option>
                {projects.map((project) => (
                  <option key={project.id} value={project.id}>
                    {project.name}
                  </option>
                ))}
              </Select>
            </Field>
          ) : null}

          {canOverrideModel ? (
            <div className="space-y-2">
              <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                <Field label="Model override" htmlFor="task-create-model">
                  <UnifiedModelSelector
                    id="task-create-model"
                    label="Model override"
                    harness={overrideHarness ?? "claude_code"}
                    openrouter={inherited.openrouter}
                    models={inherited.openrouter ? openRouterModels : assigneeModels}
                    value={overrideLookupId}
                    valueOpenRouter={overrideRaw ? overrideUsesOpenRouter : inherited.openrouter}
                    valueModels={overrideUsesOpenRouter ? openRouterModels : assigneeModels}
                    isOther={modelOther !== null}
                    effort={effortOverride || null}
                    inheritedEffort={rawAgentConfiguredEffort || null}
                    showEffortPane={(inherited.openrouter ? openRouterModels : assigneeModels).length > 0}
                    allowDefault
                    defaultLabel={assignee ? `Default (Follow ${assignee.name})` : "Default (Follow agent)"}
                    defaultDescription={
                      assignee
                        ? inheritedModelOption
                          ? `Follows ${assignee.name} · ${inheritedModelOption.label}`
                          : `Follows ${assignee.name}'s configured model`
                        : "Use the assigned agent's configured model"
                    }
                    defaultOption={inheritedModelOption}
                    allowOther
                    variant="field"
                    align="start"
                    disabled={submitting}
                    open={modelSelectorOpen}
                    onOpenChange={setModelSelectorOpen}
                    onSelect={(selection) => {
                      if (selection.other) {
                        setModelOther(effectiveModelOverride);
                        return;
                      }
                      const nextModel = overrideHarness
                        ? serializeOpenRouterModelId({
                            adapter: overrideHarness,
                            slug: selection.modelId,
                            openrouter: Boolean(selection.openrouter),
                            hasExplicitProvider: hasExplicitOrProvider,
                          })
                        : selection.modelId.trim();
                      setModelOverride(nextModel);
                      setModelOther(null);
                      if (selection.effort !== undefined) {
                        setEffortOverride(selection.effort ?? "");
                      }
                    }}
                  />
                  {modelOther !== null ? (
                    <Input
                      aria-label="Other model"
                      className="mt-2 font-mono text-sm"
                      value={modelOther}
                      placeholder="Type the model slug"
                      onChange={(e) => setModelOther(e.target.value)}
                      maxLength={256}
                      disabled={submitting}
                      autoFocus
                    />
                  ) : null}
                </Field>
                {availableEffortLevels.length > 0 ||
                effortOverride !== "" ||
                incompatibleInheritedEffort !== null ? (
                  <Field label="Effort override" htmlFor="task-create-effort">
                    <EffortSliderPopover
                      id="task-create-effort"
                      variant="field"
                      align="end"
                      value={effortOverride || null}
                      levels={availableEffortLevels}
                      defaultEffort={inheritedDefaultEffort}
                      defaultLabel={assignee ? `Follow ${assignee.name}` : "Follow the agent"}
                      incompatibleInheritedEffort={incompatibleInheritedEffort}
                      modelName={
                        effectiveModelOverride.trim()
                          ? modelLabel(overrideLookupId, activePool)
                          : assignee
                            ? inheritedModelOption
                              ? `${assignee.name}'s model (${inheritedModelOption.label})`
                              : `${assignee.name}'s model`
                            : "Agent model"
                      }
                      onChange={(next) => setEffortOverride(next ?? "")}
                      onSelectModelClick={() => setModelSelectorOpen(true)}
                      disabled={submitting}
                    />
                  </Field>
                ) : null}
              </div>
              {effectiveModelOverride.trim() || effortOverride ? (
                <div className="flex justify-end">
                  <button
                    type="button"
                    className="inline-flex min-h-11 min-w-11 items-center justify-center px-2 text-xs text-[var(--text-muted)] underline underline-offset-2 hover:text-[var(--text)] sm:min-h-0 sm:min-w-0 sm:px-0"
                    disabled={submitting}
                    onClick={() => {
                      setModelOverride("");
                      setModelOther(null);
                      setEffortOverride("");
                    }}
                  >
                    Reset override to default
                  </button>
                </div>
              ) : null}
            </div>
          ) : null}

          {tasks.length > 0 ? (
            <>
              <Field label="Parent task" htmlFor="task-create-parent">
                <Select
                  id="task-create-parent"
                  value={parentTaskId}
                  onChange={(e) => setParentTaskId(e.target.value)}
                  disabled={submitting}
                >
                  <option value="">None</option>
                  {tasks.map((t) => (
                    <option key={t.id} value={t.id}>
                      #{t.number} {t.title}
                    </option>
                  ))}
                </Select>
              </Field>

              {/* min-w-0: a fieldset is as wide as its longest title otherwise, past the dialog. */}
              <fieldset className="min-w-0 space-y-1.5">
                <legend className="text-sm font-medium text-[var(--text)]">
                  Blocked by
                </legend>
                <div className="max-h-36 space-y-1 overflow-y-auto rounded-lg border border-[var(--border)] bg-[var(--bg)] p-2">
                  {tasks.map((t) => {
                    const checked = blockedBy.includes(t.id);
                    return (
                      <label
                        key={t.id}
                        className="flex min-h-9 min-w-0 cursor-pointer items-center gap-2 rounded px-1.5 py-1 text-sm text-[var(--text)] hover:bg-[var(--surface-hover)]"
                      >
                        <input
                          type="checkbox"
                          checked={checked}
                          onChange={() => toggleBlocker(t.id)}
                          className="h-4 w-4 shrink-0 rounded accent-[var(--accent-solid)]"
                        />
                        <span className="shrink-0 font-mono text-xs text-[var(--text-muted)] tabular-nums">
                          #{t.number}
                        </span>
                        <span className="min-w-0 truncate">{t.title}</span>
                      </label>
                    );
                  })}
                </div>
              </fieldset>
            </>
          ) : null}
        </div>
      </details>

      <div className="flex justify-end gap-2 pt-2">
        {onCancel ? (
          <Button variant="ghost" onClick={onCancel} disabled={submitting}>
            Cancel
          </Button>
        ) : null}
        <Button type="submit" variant="primary" disabled={submitting}>
          {submitting ? "Creating…" : "Create task"}
        </Button>
      </div>
    </form>
  );
}
