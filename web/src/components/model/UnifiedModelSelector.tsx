import {
  ArrowLeft,
  Check,
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  Pin,
  Plus,
  RefreshCw,
  Search,
  X,
} from "lucide-react";
import {
  useCallback,
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent,
  type PointerEvent,
} from "react";
import { createPortal } from "react-dom";
import { Link } from "react-router";
import type { AdapterKind, EffortLevel, ModelOption } from "../../api/types";
import { ADAPTER_LABELS } from "../../lib/format";
import { useModelFavorites, type ModelFavorite } from "../../lib/modelFavorites";
import {
  defaultEffortLabel,
  effectiveModelOption,
  effortLabel,
  formatContextWindow,
  HARNESS_SHORT_NAMES,
  modelDescription,
  modelLabel,
  resolveModelOption,
  shortModelLabel,
  validEffortLevels,
} from "../../lib/models";
import { ToolIcon } from "../agent/toolIcons";
import { EffortConsole, EffortMicroMeter } from "./EffortConsole";
import { MobileSheetDialog } from "./MobileSheetDialog";
import { useAnchoredPopover, useIsMobile } from "./useAnchoredPopover";

export interface AdapterCatalogEntry {
  harness: AdapterKind;
  label?: string;
  /** Native models for this harness (distinct from `openrouterModels`). */
  models: readonly ModelOption[];
  /** Optional OpenRouter models routed through this harness (Pi / OpenCode). */
  openrouterModels?: readonly ModelOption[];
  caption?: string;
  /** Name and description of this tool's Default row, where they differ between the tools. */
  defaultLabel?: string;
  defaultDescription?: string;
  onRefresh?: () => void;
  refreshing?: boolean;
  disconnected?: boolean;
}

export interface ModelSelectionPayload {
  harness: AdapterKind;
  /** Selected model ID, or `""` for Default. */
  modelId: string;
  /** True when the selected model is routed through OpenRouter. */
  openrouter?: boolean;
  /** Present when the user clicked an effort segment in the docked Effort Console. */
  effort?: EffortLevel | null;
  /** True when the user picked `Custom ID…` / `Other model…`. */
  other?: boolean;
}

export type SheetDensity = "full" | "compact";

export interface UnifiedModelSelectorProps {
  /** Active harness (single-adapter mode uses this directly; multi-adapter uses it as active tab). */
  harness: AdapterKind;
  /** Models for single-adapter mode (ignored when `adapters` is provided). */
  models?: readonly ModelOption[];
  /** Multi-adapter mode catalogs (e.g. Standalone Chat). */
  adapters?: readonly AdapterCatalogEntry[];
  /** Currently selected model ID (`""` or `null` means Default). */
  value: string | null;
  /** True when the current `value` is routed via OpenRouter (disambiguates identical slugs). */
  valueOpenRouter?: boolean;
  /**
   * Optional catalog for the currently saved `value` when `valueOpenRouter` differs from the
   * picker's primary `openrouter` pool (e.g. a cross-provider task override on OpenCode or Pi).
   */
  valueModels?: readonly ModelOption[];
  /** Currently selected effort level (`""` or `null` means Default). */
  effort?: EffortLevel | string | null;
  /** Whether the selector is currently showing the custom "Other model…" entry. */
  isOther?: boolean;
  /** Whether to show the docked Calibrated Effort Console inside the sheet. */
  showEffortPane?: boolean;
  /** Offer a `Default` option at the top (true for harness pickers, false for OpenRouter). */
  allowDefault?: boolean;
  /** Optional custom label for the Default row (e.g. `"Default (Follow Ada)"`). */
  defaultLabel?: string;
  /** Optional quiet resolution caption for the Default row (e.g. `"Follows Ada · Claude Sonnet"`). */
  defaultDescription?: string;
  /** Optional model option representing what Default resolves to (e.g. assignee's configured model). */
  defaultOption?: ModelOption | null;
  /** Offer a `Custom ID…` (`Other model…`) option. */
  allowOther?: boolean;
  /** Mark this single-adapter picker as OpenRouter (for pins and labels). */
  openrouter?: boolean;
  /** Optional catalog caption shown in the utility footer (single-adapter mode). */
  caption?: string;
  onRefresh?: () => void;
  refreshing?: boolean;
  /** Enable `⌘1`–`⌘4` / `Ctrl+1`–`4` shortcuts strictly while the sheet is open. */
  enableFavoriteShortcuts?: boolean;
  /**
   * Optional inherited effort from a parent entity (e.g. a task assignee's configured effort,
   * including legacy Pi `thinking`). Evaluated per previewed model: highlights the matching stop
   * when supported and surfaces an explicit notice when incompatible with a previewed model.
   */
  inheritedEffort?: EffortLevel | string | null;
  /** Optional label for the right segment of the Split-Cap Trigger when effort is unset. */
  effortDefaultLabel?: string;
  /** What the button says in place of the choice, as the model a Default choice leads to. */
  triggerLabel?: string;
  /** Called when the user commits an effort change from Compact Tuning Mode (Split-Cap Trigger). */
  onEffortChange?: (next: EffortLevel | null) => void;
  /** Visual trigger variant: `"split"` (Unified Split-Cap Trigger), `"pill"` (alias for split), or `"field"`. */
  variant?: "split" | "pill" | "field";
  /** Popover horizontal alignment on desktop. */
  align?: "start" | "end";
  /** Accessible label for the listbox/field. */
  label?: string;
  /** HTML id for `<label htmlFor>` association in field variant. */
  id?: string;
  ariaInvalid?: boolean;
  ariaDescribedBy?: string;
  /** True when active harness is disconnected. */
  disconnected?: boolean;
  disabled?: boolean;
  /** Optional controlled open state. */
  open?: boolean;
  onOpenChange?: (open: boolean) => void;
  /** Optional controlled density (`"full"` model sheet or `"compact"` effort tuning). */
  density?: SheetDensity;
  onDensityChange?: (next: SheetDensity) => void;
  onSelect: (selection: ModelSelectionPayload) => void;
}

interface ListEntry {
  key: string;
  kind: "default" | "model" | "custom_saved" | "other";
  harness: AdapterKind;
  modelId: string;
  label: string;
  description: string | null;
  option: ModelOption | null;
  openrouter: boolean;
  pinnedOrder?: number;
}

const HOVER_DWELL_MS = 180;
const POINTER_HISTORY_WINDOW_MS = 300;

function isMacPlatform(): boolean {
  if (typeof navigator === "undefined") return false;
  return /mac|iphone|ipad|ipod/i.test(navigator.platform || navigator.userAgent || "");
}

function resolveInCatalog(
  cat: AdapterCatalogEntry,
  modelId: string,
  openrouter: boolean,
): ModelOption | null {
  const pool = openrouter ? (cat.openrouterModels ?? []) : cat.models;
  return resolveModelOption(modelId, pool)?.option ?? null;
}

function modelMatchesQuery(m: ModelOption, harness: AdapterKind, q: string): boolean {
  if (m.label.toLowerCase().includes(q)) return true;
  if (m.id.toLowerCase().includes(q)) return true;
  if (m.resolved_id && m.resolved_id.toLowerCase().includes(q)) return true;
  const desc = modelDescription(m, harness);
  if (desc && desc.toLowerCase().includes(q)) return true;
  if (HARNESS_SHORT_NAMES[harness].toLowerCase().includes(q)) return true;
  if ((ADAPTER_LABELS[harness] ?? "").toLowerCase().includes(q)) return true;
  return false;
}

/**
 * Editorial Instrument Sheet — Zerohead's unified model & reasoning selector.
 * One architectural instrument supporting two densities (`"full"` Editorial Model Sheet and
 * `"compact"` Effort Tuning Mode), flat stone surfaces, 1px hairlines, and zero shadows.
 */
export function UnifiedModelSelector({
  harness,
  models = [],
  adapters,
  value,
  valueOpenRouter,
  valueModels,
  effort = null,
  isOther = false,
  showEffortPane = false,
  allowDefault = true,
  defaultLabel,
  defaultDescription,
  defaultOption,
  allowOther = false,
  openrouter = false,
  caption,
  onRefresh,
  refreshing = false,
  enableFavoriteShortcuts = false,
  inheritedEffort = null,
  effortDefaultLabel,
  triggerLabel,
  onEffortChange,
  variant = "field",
  align = "start",
  label = "Model",
  id,
  ariaInvalid,
  ariaDescribedBy,
  disconnected = false,
  disabled = false,
  open: controlledOpen,
  onOpenChange,
  density: controlledDensity,
  onDensityChange,
  onSelect,
}: UnifiedModelSelectorProps) {
  const isMultiAdapter = Boolean(adapters && adapters.length > 0);
  const effectiveValueOpenRouter = Boolean(valueOpenRouter ?? openrouter);
  const activeCatalogs = useMemo<readonly AdapterCatalogEntry[]>(() => {
    if (adapters && adapters.length > 0) return adapters;
    return [
      {
        harness,
        label: ADAPTER_LABELS[harness] ?? harness,
        models: openrouter ? [] : models,
        openrouterModels: openrouter ? models : undefined,
        caption,
        onRefresh,
        refreshing,
        disconnected,
      },
    ];
  }, [adapters, harness, models, openrouter, caption, onRefresh, refreshing, disconnected]);

  const [uncontrolledOpen, setUncontrolledOpen] = useState(false);
  const open = controlledOpen ?? uncontrolledOpen;
  const setOpen = useCallback(
    (next: boolean) => {
      if (controlledOpen === undefined) setUncontrolledOpen(next);
      onOpenChange?.(next);
    },
    [controlledOpen, onOpenChange],
  );

  const [uncontrolledDensity, setUncontrolledDensity] = useState<SheetDensity>("full");
  const density = controlledDensity ?? uncontrolledDensity;
  const setDensity = useCallback(
    (next: SheetDensity) => {
      if (controlledDensity === undefined) setUncontrolledDensity(next);
      onDensityChange?.(next);
    },
    [controlledDensity, onDensityChange],
  );

  const [activeTab, setActiveTab] = useState<"pinned" | AdapterKind>(harness);
  const [query, setQuery] = useState("");
  const [viewOlder, setViewOlder] = useState(false);
  const [pinnedOnly, setPinnedOnly] = useState(false);
  const [highlightedKey, setHighlightedKey] = useState<string | null>(null);
  const [hoveredKey, setHoveredKey] = useState<string | null>(null);

  const triggerWrapRef = useRef<HTMLDivElement>(null);
  const primaryTriggerRef = useRef<HTMLButtonElement>(null);
  const effortTriggerRef = useRef<HTMLButtonElement>(null);
  const activeTriggerRef = useRef<HTMLElement | null>(null);
  const skipCloseFocusRestoreRef = useRef(false);
  const popoverRef = useRef<HTMLDivElement>(null);
  const searchRef = useRef<HTMLInputElement>(null);
  const tabListRef = useRef<HTMLDivElement>(null);
  const tabRefs = useRef<Record<string, HTMLButtonElement | null>>({});
  const highlightFromKeyboardRef = useRef(false);
  const suppressOptionFocusPreviewRef = useRef(false);

  // Multi-sample downward-traversal dwell state so continuous downward motion (even slow movement
  // spanning multiple dwell intervals) across rows toward the docked Effort Console never hijacks
  // the intended previewed model until the pointer genuinely pauses.
  const pointerHistoryRef = useRef<Array<{ y: number; t: number }>>([]);
  const previewRowEntryYRef = useRef<number | null>(null);
  const hoverDwellTimerRef = useRef<number | null>(null);
  const pendingHoverEntryRef = useRef<{ entry: ListEntry; clientY: number } | null>(null);

  const [tabsOverflow, setTabsOverflow] = useState<{ left: boolean; right: boolean }>({
    left: false,
    right: false,
  });

  const listboxId = useId();
  const isMobile = useIsMobile();
  const { favorites, isFavorite, toggleFavorite } = useModelFavorites();
  const isMac = useMemo(() => isMacPlatform(), []);

  const normalizedValue = value?.trim() ?? "";
  const normalizedEffort = effort && effort.trim() !== "" ? effort : null;

  const cancelHoverDwell = useCallback(() => {
    if (hoverDwellTimerRef.current !== null) {
      window.clearTimeout(hoverDwellTimerRef.current);
      hoverDwellTimerRef.current = null;
    }
    pendingHoverEntryRef.current = null;
  }, []);

  useEffect(() => () => cancelHoverDwell(), [cancelHoverDwell]);

  // Auto-close immediately when disabled becomes true (e.g. chat run begins).
  useEffect(() => {
    if (disabled && open) {
      setOpen(false);
    }
  }, [disabled, open, setOpen]);

  // Reset transient state when opening.
  useEffect(() => {
    if (open) {
      setActiveTab(harness);
      setQuery("");
      setViewOlder(false);
      setPinnedOnly(false);
      setHighlightedKey(null);
      setHoveredKey(null);
      pointerHistoryRef.current = [];
      previewRowEntryYRef.current = null;
      cancelHoverDwell();
    }
  }, [open, harness, cancelHoverDwell]);

  const tabOrder = useMemo<Array<"pinned" | AdapterKind>>(
    () => (isMultiAdapter ? ["pinned", ...activeCatalogs.map((c) => c.harness)] : []),
    [isMultiAdapter, activeCatalogs],
  );

  const syncTabsOverflow = useCallback(() => {
    const el = tabListRef.current;
    if (!el) return;
    const left = el.scrollLeft > 2;
    const right = el.scrollLeft + el.clientWidth < el.scrollWidth - 2;
    setTabsOverflow((prev) => (prev.left === left && prev.right === right ? prev : { left, right }));
  }, []);

  // Auto-reveal active tool tab on open or tab change and keep overflow indicators fresh.
  useEffect(() => {
    if (!open || !isMultiAdapter || density !== "full") return;
    const reveal = () => {
      const activeEl = tabRefs.current[activeTab];
      if (activeEl && typeof activeEl.scrollIntoView === "function") {
        activeEl.scrollIntoView({ block: "nearest", inline: "nearest" });
      }
      syncTabsOverflow();
    };
    reveal();
    const raf = typeof requestAnimationFrame === "function" ? requestAnimationFrame(reveal) : 0;
    window.addEventListener("resize", syncTabsOverflow);
    return () => {
      if (raf && typeof cancelAnimationFrame === "function") cancelAnimationFrame(raf);
      window.removeEventListener("resize", syncTabsOverflow);
    };
  }, [open, isMultiAdapter, density, activeTab, activeCatalogs.length, syncTabsOverflow]);

  function handleTabKeyDown(e: KeyboardEvent<HTMLButtonElement>, currentId: "pinned" | AdapterKind) {
    if (tabOrder.length === 0) return;
    const curIdx = tabOrder.indexOf(currentId);
    let nextIdx: number | null = null;
    if (e.key === "ArrowRight") {
      nextIdx = (curIdx + 1) % tabOrder.length;
    } else if (e.key === "ArrowLeft") {
      nextIdx = (curIdx - 1 + tabOrder.length) % tabOrder.length;
    } else if (e.key === "Home") {
      nextIdx = 0;
    } else if (e.key === "End") {
      nextIdx = tabOrder.length - 1;
    }
    if (nextIdx === null) return;
    e.preventDefault();
    e.stopPropagation();
    const nextTab = tabOrder[nextIdx]!;
    setActiveTab(nextTab);
    setViewOlder(false);
    setHighlightedKey(null);
    const nextEl = tabRefs.current[nextTab];
    nextEl?.focus();
    if (nextEl && typeof nextEl.scrollIntoView === "function") {
      nextEl.scrollIntoView({ block: "nearest", inline: "nearest" });
    }
    syncTabsOverflow();
  }

  function scrollTabsBy(delta: number) {
    const el = tabListRef.current;
    if (!el) return;
    if (typeof el.scrollBy === "function") {
      el.scrollBy({ left: delta, behavior: "smooth" });
    } else {
      el.scrollLeft += delta;
    }
    syncTabsOverflow();
  }

  const close = useCallback(() => {
    cancelHoverDwell();
    setOpen(false);
  }, [cancelHoverDwell, setOpen]);

  const openWithDensity = useCallback(
    (nextDensity: SheetDensity, triggerEl: HTMLElement | null) => {
      if (disabled) return;
      activeTriggerRef.current = triggerEl;
      if (open && density === nextDensity) {
        close();
        return;
      }
      setDensity(nextDensity);
      if (!open) setOpen(true);
    },
    [disabled, open, density, close, setDensity, setOpen],
  );

  // Determine the currently active model's catalog, option, and effort capabilities for the trigger.
  const activeHarnessCatalog = useMemo(
    () => activeCatalogs.find((c) => c.harness === harness) ?? activeCatalogs[0],
    [activeCatalogs, harness],
  );
  const activeHarnessPool = useMemo<readonly ModelOption[]>(() => {
    if (!isMultiAdapter && valueModels !== undefined && effectiveValueOpenRouter !== openrouter) {
      return valueModels;
    }
    return effectiveValueOpenRouter
      ? (activeHarnessCatalog?.openrouterModels ?? [])
      : (activeHarnessCatalog?.models ?? []);
  }, [isMultiAdapter, valueModels, effectiveValueOpenRouter, openrouter, activeHarnessCatalog]);
  const activeModelOpt = useMemo<ModelOption | null>(() => {
    if (normalizedValue === "") {
      return defaultOption ?? effectiveModelOption("", activeHarnessPool);
    }
    return effectiveModelOption(normalizedValue, activeHarnessPool);
  }, [normalizedValue, defaultOption, activeHarnessPool]);

  const activeEffortLevels = useMemo<readonly EffortLevel[]>(() => {
    if (activeModelOpt) return activeModelOpt.effort_levels ?? [];
    return validEffortLevels(normalizedValue, activeHarnessPool);
  }, [activeModelOpt, normalizedValue, activeHarnessPool]);

  const activeCatalog = useMemo<AdapterCatalogEntry>(() => {
    if (activeTab === "pinned") {
      return activeCatalogs.find((c) => c.harness === harness) ?? activeCatalogs[0]!;
    }
    return (
      activeCatalogs.find((c) => c.harness === activeTab) ??
      activeCatalogs.find((c) => c.harness === harness) ??
      activeCatalogs[0]!
    );
  }, [activeCatalogs, activeTab, harness]);

  const pinnedForScope = useMemo<ModelFavorite[]>(() => {
    const allowedHarnesses = new Set(activeCatalogs.map((c) => c.harness));
    return favorites.filter((fav) => {
      if (!allowedHarnesses.has(fav.harness)) return false;
      if (!isMultiAdapter && Boolean(fav.openrouter) !== openrouter) return false;
      return true;
    });
  }, [favorites, activeCatalogs, isMultiAdapter, openrouter]);

  const singleAdapterPinnedCount = useMemo(() => {
    if (isMultiAdapter) return 0;
    return pinnedForScope.filter((f) => f.harness === harness).length;
  }, [isMultiAdapter, pinnedForScope, harness]);

  // Clear Pinned filter if the user unpins the last remaining pinned model.
  useEffect(() => {
    if (pinnedOnly && singleAdapterPinnedCount === 0) {
      setPinnedOnly(false);
    }
  }, [pinnedOnly, singleAdapterPinnedCount]);

  // Resolve top 4 pinned models for Cmd/Ctrl+1..4 while open.
  const shortcutTargets = useMemo<
    Array<{ fav: ModelFavorite; option: ModelOption | null; slot: number }>
  >(() => {
    if (!enableFavoriteShortcuts) return [];
    const list: Array<{ fav: ModelFavorite; option: ModelOption | null; slot: number }> = [];
    for (const fav of pinnedForScope) {
      if (list.length >= 4) break;
      const cat = activeCatalogs.find((c) => c.harness === fav.harness);
      if (!cat) continue;
      const opt = resolveInCatalog(cat, fav.modelId, Boolean(fav.openrouter));
      list.push({ fav, option: opt, slot: list.length + 1 });
    }
    return list;
  }, [enableFavoriteShortcuts, pinnedForScope, activeCatalogs]);

  const shortcutSlotFor = useCallback(
    (h: AdapterKind, modelId: string, isOr: boolean): number | null => {
      const hit = shortcutTargets.find(
        (t) =>
          t.fav.harness === h &&
          t.fav.modelId === modelId &&
          Boolean(t.fav.openrouter) === isOr,
      );
      return hit ? hit.slot : null;
    },
    [shortcutTargets],
  );

  // Cmd/Ctrl+1..4 strictly while sheet is open & enabled.
  useEffect(() => {
    if (!open || disabled || !enableFavoriteShortcuts || shortcutTargets.length === 0) return;
    function onKeyDown(e: globalThis.KeyboardEvent) {
      if (!(e.metaKey || e.ctrlKey) || e.altKey || e.shiftKey) return;
      const idx = Number(e.key);
      if (idx < 1 || idx > 4) return;
      const target = shortcutTargets[idx - 1];
      if (!target) return;
      e.preventDefault();
      e.stopPropagation();
      onSelect({
        harness: target.fav.harness,
        modelId: target.fav.modelId,
        ...(target.fav.openrouter ? { openrouter: true } : {}),
      });
      close();
    }
    document.addEventListener("keydown", onKeyDown, true);
    return () => document.removeEventListener("keydown", onKeyDown, true);
  }, [open, disabled, enableFavoriteShortcuts, shortcutTargets, onSelect, close]);

  const trimmedQuery = query.trim().toLowerCase();
  const isCrossToolSearch = isMultiAdapter && trimmedQuery.length > 0;

  // Build list sections & entries.
  const {
    primaryEntries,
    olderEntries,
    openrouterEntries,
    groupedSearchSections,
    otherEntry,
  } = useMemo(() => {
    const empty = {
      primaryEntries: [] as ListEntry[],
      olderEntries: [] as ListEntry[],
      openrouterEntries: [] as ListEntry[],
      groupedSearchSections: [] as Array<{ harness: AdapterKind; label: string; entries: ListEntry[] }>,
      otherEntry: null as ListEntry | null,
    };

    // 1) Multi-harness grouped cross-tool search.
    if (isCrossToolSearch) {
      const sections: Array<{ harness: AdapterKind; label: string; entries: ListEntry[] }> = [];
      for (const cat of activeCatalogs) {
        const hits: ListEntry[] = [];
        for (const m of cat.models) {
          if (!modelMatchesQuery(m, cat.harness, trimmedQuery)) continue;
          hits.push({
            key: `model:${cat.harness}:native:${m.id}`,
            kind: "model",
            harness: cat.harness,
            modelId: m.id,
            label: m.label,
            description: modelDescription(m, cat.harness),
            option: m,
            openrouter: false,
          });
        }
        for (const m of cat.openrouterModels ?? []) {
          if (!modelMatchesQuery(m, cat.harness, trimmedQuery)) continue;
          hits.push({
            key: `model:${cat.harness}:or:${m.id}`,
            kind: "model",
            harness: cat.harness,
            modelId: m.id,
            label: m.label,
            description: modelDescription(m, cat.harness),
            option: m,
            openrouter: true,
          });
        }
        if (hits.length > 0) {
          sections.push({
            harness: cat.harness,
            label: HARNESS_SHORT_NAMES[cat.harness] ?? cat.label ?? cat.harness,
            entries: hits,
          });
        }
      }
      const other: ListEntry | null = allowOther
        ? {
            key: "other",
            kind: "other",
            harness: activeCatalog.harness,
            modelId: "",
            label: "Other model…",
            description: "Enter a custom model ID",
            option: null,
            openrouter,
          }
        : null;
      return { ...empty, groupedSearchSections: sections, otherEntry: other };
    }

    // 2) Multi-harness Pinned tab (all pinned entries in user-pinned order, bypassing Older collapse).
    if (isMultiAdapter && activeTab === "pinned") {
      const items: ListEntry[] = [];
      pinnedForScope.forEach((fav, idx) => {
        const cat = activeCatalogs.find((c) => c.harness === fav.harness);
        if (!cat) return;
        const opt = resolveInCatalog(cat, fav.modelId, Boolean(fav.openrouter));
        const optLabel = opt?.label ?? fav.modelId;
        const optDesc = opt ? modelDescription(opt, fav.harness) : null;
        items.push({
          key: `pin:${fav.harness}:${fav.openrouter ? "or" : "native"}:${fav.modelId}`,
          kind: "model",
          harness: fav.harness,
          modelId: fav.modelId,
          label: optLabel,
          description: optDesc,
          option: opt,
          openrouter: Boolean(fav.openrouter),
          pinnedOrder: idx,
        });
      });
      return { ...empty, primaryEntries: items };
    }

    // 3) Single-adapter Pinned filter mode (all pinned models for this harness in user order).
    if (!isMultiAdapter && pinnedOnly) {
      const items: ListEntry[] = [];
      pinnedForScope
        .filter((f) => f.harness === activeCatalog.harness)
        .forEach((fav, idx) => {
          const opt = resolveInCatalog(activeCatalog, fav.modelId, Boolean(fav.openrouter));
          if (!opt) return;
          if (trimmedQuery && !modelMatchesQuery(opt, activeCatalog.harness, trimmedQuery)) return;
          items.push({
            key: `model:${activeCatalog.harness}:${fav.openrouter ? "or" : "native"}:${opt.id}`,
            kind: "model",
            harness: activeCatalog.harness,
            modelId: opt.id,
            label: opt.label,
            description: modelDescription(opt, activeCatalog.harness),
            option: opt,
            openrouter: Boolean(fav.openrouter),
            pinnedOrder: idx,
          });
        });
      const other: ListEntry | null = allowOther
        ? {
            key: "other",
            kind: "other",
            harness: activeCatalog.harness,
            modelId: "",
            label: "Other model…",
            description: "Enter a custom model ID",
            option: null,
            openrouter,
          }
        : null;
      return { ...empty, primaryEntries: items, otherEntry: other };
    }

    // 4) Normal harness tab view (single-adapter or selected harness tab in multi-adapter).
    const nativeList = activeCatalog.models;
    const orList = activeCatalog.openrouterModels ?? [];
    const primaryPool = !isMultiAdapter && openrouter ? orList : nativeList;
    const secondaryOrPool = isMultiAdapter ? orList : [];

    const primary: ListEntry[] = [];
    const older: ListEntry[] = [];
    const openrouterItems: ListEntry[] = [];

    if (allowDefault && !trimmedQuery && !viewOlder) {
      const defOpt =
        defaultOption !== undefined && activeCatalog.harness === harness
          ? defaultOption
          : effectiveModelOption("", primaryPool);
      const computedDefaultLabel = activeCatalog.defaultLabel ?? defaultLabel ?? "Default";
      const computedDefaultDesc =
        activeCatalog.defaultDescription ??
        defaultDescription ??
        (defOpt ? `Follows ${defOpt.label}` : "Use the default model");
      primary.push({
        key: `default:${activeCatalog.harness}`,
        kind: "default",
        harness: activeCatalog.harness,
        modelId: "",
        label: computedDefaultLabel,
        description: computedDefaultDesc,
        option: defOpt,
        openrouter: false,
      });
    }

    for (const m of primaryPool) {
      if (trimmedQuery && !modelMatchesQuery(m, activeCatalog.harness, trimmedQuery)) continue;
      const entry: ListEntry = {
        key: `model:${activeCatalog.harness}:${!isMultiAdapter && openrouter ? "or" : "native"}:${m.id}`,
        kind: "model",
        harness: activeCatalog.harness,
        modelId: m.id,
        label: m.label,
        description: modelDescription(m, activeCatalog.harness),
        option: m,
        openrouter: !isMultiAdapter && openrouter,
      };
      if (m.secondary && !trimmedQuery) {
        older.push(entry);
      } else {
        primary.push(entry);
      }
    }

    // Saved out-of-catalog or cross-provider model row if applicable.
    const isCrossProviderValue = !isMultiAdapter && effectiveValueOpenRouter !== openrouter;
    const activePoolForSaved = isCrossProviderValue
      ? activeHarnessPool
      : effectiveValueOpenRouter
        ? orList
        : nativeList;
    const savedMatchesCatalog =
      normalizedValue === "" ||
      (!isCrossProviderValue && resolveModelOption(normalizedValue, activePoolForSaved) !== null);
    if (
      normalizedValue !== "" &&
      !isOther &&
      activeCatalog.harness === harness &&
      !savedMatchesCatalog &&
      !viewOlder &&
      (!trimmedQuery ||
        normalizedValue.toLowerCase().includes(trimmedQuery) ||
        (activeModelOpt?.label.toLowerCase().includes(trimmedQuery) ?? false))
    ) {
      primary.push({
        key: `saved:${harness}:${effectiveValueOpenRouter ? "or" : "native"}:${normalizedValue}`,
        kind: "custom_saved",
        harness,
        modelId: normalizedValue,
        label: activeModelOpt?.label ?? modelLabel(normalizedValue, activePoolForSaved),
        description: isCrossProviderValue
          ? effectiveValueOpenRouter
            ? "Saved OpenRouter override"
            : "Saved native override"
          : effectiveValueOpenRouter
            ? "Currently saved OpenRouter model (not in current list)"
            : "Currently saved model (not in current list)",
        option: isCrossProviderValue ? activeModelOpt : null,
        openrouter: effectiveValueOpenRouter,
      });
    }

    if (!viewOlder) {
      for (const m of secondaryOrPool) {
        if (trimmedQuery && !modelMatchesQuery(m, activeCatalog.harness, trimmedQuery)) continue;
        openrouterItems.push({
          key: `model:${activeCatalog.harness}:or:${m.id}`,
          kind: "model",
          harness: activeCatalog.harness,
          modelId: m.id,
          label: m.label,
          description: modelDescription(m, activeCatalog.harness),
          option: m,
          openrouter: true,
        });
      }
    }

    const other: ListEntry | null = allowOther
      ? {
          key: "other",
          kind: "other",
          harness: activeCatalog.harness,
          modelId: "",
          label: "Other model…",
          description: "Enter a custom model ID",
          option: null,
          openrouter,
        }
      : null;

    return {
      primaryEntries: primary,
      olderEntries: older,
      openrouterEntries: openrouterItems,
      groupedSearchSections: [],
      otherEntry: other,
    };
  }, [
    isCrossToolSearch,
    isMultiAdapter,
    activeTab,
    pinnedOnly,
    activeCatalogs,
    activeCatalog,
    pinnedForScope,
    trimmedQuery,
    viewOlder,
    allowDefault,
    defaultLabel,
    defaultDescription,
    defaultOption,
    harness,
    normalizedValue,
    isOther,
    openrouter,
    effectiveValueOpenRouter,
    allowOther,
  ]);

  // Flat visible entries matching visual render order for keyboard navigation & DOM option IDs.
  const orderedEntries = useMemo<ListEntry[]>(() => {
    if (isCrossToolSearch) {
      const flat = groupedSearchSections.flatMap((s) => s.entries);
      return otherEntry ? [...flat, otherEntry] : flat;
    }
    if (viewOlder) {
      return olderEntries;
    }
    return [
      ...primaryEntries,
      ...openrouterEntries,
      ...(otherEntry ? [otherEntry] : []),
    ];
  }, [
    isCrossToolSearch,
    groupedSearchSections,
    viewOlder,
    olderEntries,
    primaryEntries,
    openrouterEntries,
    otherEntry,
  ]);

  const optionIdByKey = useMemo(() => {
    const map = new Map<string, string>();
    orderedEntries.forEach((entry, idx) => {
      map.set(entry.key, `${listboxId}-opt-${idx}`);
    });
    return map;
  }, [orderedEntries, listboxId]);

  const isEntrySelected = useCallback(
    (entry: ListEntry): boolean => {
      if (entry.kind === "other") return isOther;
      if (isOther) return false;
      if (entry.harness !== harness) return false;
      if (entry.kind === "default") return normalizedValue === "";
      if (entry.openrouter !== effectiveValueOpenRouter) return false;
      if (entry.kind === "custom_saved") return normalizedValue === entry.modelId;
      if (normalizedValue === entry.modelId) return true;
      if (entry.option) {
        if (entry.option.resolved_id && entry.option.resolved_id === normalizedValue) return true;
        if (
          entry.option.effort_model_ids &&
          Object.values(entry.option.effort_model_ids).includes(normalizedValue)
        ) {
          return true;
        }
      }
      return false;
    },
    [harness, normalizedValue, isOther, effectiveValueOpenRouter],
  );

  // Independent representation of the currently saved model (even when hidden under Older models
  // or stored as a versioned `resolved_id` / `effort_model_ids` variant), so opening the sheet and
  // adjusting effort never falls back to the first visible row or replaces a saved secondary/versioned ID.
  const currentSavedEntry = useMemo<ListEntry>(() => {
    if (normalizedValue === "") {
      const defOpt = defaultOption !== undefined ? defaultOption : activeModelOpt;
      return {
        key: `saved-current:${harness}:default`,
        kind: "default",
        harness,
        modelId: "",
        label: defaultLabel ?? (defOpt ? defOpt.label : "Default"),
        description: null,
        option: defOpt,
        openrouter: false,
      };
    }
    return {
      key: `saved-current:${harness}:${effectiveValueOpenRouter ? "or" : "native"}:${normalizedValue}`,
      kind: "model",
      harness,
      modelId: normalizedValue,
      label: activeModelOpt?.label ?? modelLabel(normalizedValue, activeHarnessPool),
      description: null,
      option: activeModelOpt,
      openrouter: effectiveValueOpenRouter,
    };
  }, [
    harness,
    normalizedValue,
    effectiveValueOpenRouter,
    defaultOption,
    activeModelOpt,
    defaultLabel,
    activeHarnessPool,
  ]);

  // Entry currently previewed in the docked Effort Console.
  const previewEntry = useMemo<ListEntry | null>(() => {
    const pick = (k: string | null) =>
      k ? (orderedEntries.find((e) => e.key === k) ?? null) : null;
    const hovered = pick(hoveredKey);
    if (hovered && hovered.kind !== "other") return hovered;
    const highlighted = pick(highlightedKey);
    if (highlighted && highlighted.kind !== "other") return highlighted;
    if (!isMultiAdapter || activeTab === harness) {
      return currentSavedEntry;
    }
    const selected = orderedEntries.find((e) => isEntrySelected(e) && e.kind !== "other");
    if (selected) return selected;
    return orderedEntries.find((e) => e.kind !== "other") ?? null;
  }, [
    hoveredKey,
    highlightedKey,
    orderedEntries,
    isMultiAdapter,
    activeTab,
    harness,
    currentSavedEntry,
    isEntrySelected,
  ]);

  const isPreviewingSavedModel =
    previewEntry !== null &&
    (previewEntry.key === currentSavedEntry.key || isEntrySelected(previewEntry));

  const previewEffortLevels = useMemo<readonly EffortLevel[]>(() => {
    if (!previewEntry) return [];
    if (previewEntry.option) return previewEntry.option.effort_levels ?? [];
    if (previewEntry.key === currentSavedEntry.key) {
      return validEffortLevels(previewEntry.modelId, activeHarnessPool);
    }
    const cat = activeCatalogs.find((c) => c.harness === previewEntry.harness);
    const pool = previewEntry.openrouter
      ? (cat?.openrouterModels ?? [])
      : (cat?.models ?? []);
    return validEffortLevels(previewEntry.modelId, pool);
  }, [previewEntry, currentSavedEntry.key, activeHarnessPool, activeCatalogs]);

  const normalizedInheritedEffort =
    inheritedEffort && inheritedEffort.trim() !== "" ? inheritedEffort.trim() : null;

  const previewInheritedCompatible =
    normalizedInheritedEffort !== null &&
    previewEffortLevels.includes(normalizedInheritedEffort as EffortLevel);

  const previewIncompatibleInheritedEffort =
    normalizedInheritedEffort !== null && !previewInheritedCompatible
      ? normalizedInheritedEffort
      : null;

  const previewDefaultEffort: EffortLevel | null = previewInheritedCompatible
    ? (normalizedInheritedEffort as EffortLevel)
    : (previewEntry?.option?.default_effort ?? null);

  const showDockedConsole =
    showEffortPane &&
    previewEntry !== null &&
    (previewEffortLevels.length > 0 ||
      (isPreviewingSavedModel && normalizedEffort !== null) ||
      previewIncompatibleInheritedEffort !== null);

  const preferredPopoverWidth = density === "compact" ? 360 : 412;

  const { portalContainer, placement, resolvedAlign, inContainingBlock } = useAnchoredPopover({
    open,
    onClose: close,
    triggerRef: variant === "field" ? primaryTriggerRef : triggerWrapRef,
    focusReturnRef: activeTriggerRef,
    popoverRef,
    preferredWidth: preferredPopoverWidth,
    preferredMaxHeight: density === "compact" ? 340 : 520,
    align,
    disabled: isMobile,
    sizeKey: `${density}:${viewOlder ? "older" : "main"}`,
  });

  const desktopPopoverMounted = open && !isMobile && Boolean(portalContainer);

  // Focus search box when full desktop sheet mounts or switches from compact -> full.
  useEffect(() => {
    if (desktopPopoverMounted && density === "full") {
      searchRef.current?.focus();
    }
  }, [desktopPopoverMounted, density]);

  const highlightedOptionId = highlightedKey ? optionIdByKey.get(highlightedKey) : undefined;

  useEffect(() => {
    if (!highlightFromKeyboardRef.current || !highlightedOptionId) return;
    highlightFromKeyboardRef.current = false;
    const el = document.getElementById(highlightedOptionId);
    if (el && typeof el.scrollIntoView === "function") {
      el.scrollIntoView({ block: "nearest" });
    }
  }, [highlightedOptionId]);

  function handlePickEntry(entry: ListEntry, chosenEffort?: EffortLevel | null) {
    if (disabled) return;
    cancelHoverDwell();
    if (entry.kind === "other") {
      // Closing the mobile sheet to mount the caller's "Other model" input: do not steal focus
      // back to the trigger button after the caller auto-focuses the input.
      skipCloseFocusRestoreRef.current = true;
      onSelect({ harness: entry.harness, modelId: normalizedValue, other: true });
      close();
      return;
    }
    onSelect({
      harness: entry.harness,
      modelId: entry.modelId,
      ...(entry.openrouter ? { openrouter: true } : {}),
      ...(chosenEffort !== undefined ? { effort: chosenEffort } : {}),
    });
    close();
  }

  function scheduleHoverDwell(entry: ListEntry, currentY: number) {
    if (hoverDwellTimerRef.current !== null) {
      window.clearTimeout(hoverDwellTimerRef.current);
    }
    pendingHoverEntryRef.current = { entry, clientY: currentY };
    hoverDwellTimerRef.current = window.setTimeout(() => {
      hoverDwellTimerRef.current = null;
      const pending = pendingHoverEntryRef.current;
      pendingHoverEntryRef.current = null;
      if (!pending) return;
      previewRowEntryYRef.current = pending.clientY;
      setHoveredKey(pending.entry.key);
    }, HOVER_DWELL_MS);
  }

  function handleRowPointerEnter(entry: ListEntry, e: PointerEvent<HTMLDivElement>) {
    if (isMobile || entry.kind === "other") return;
    const currentY = e.clientY;
    const now = Date.now();
    const history = pointerHistoryRef.current.filter((p) => now - p.t <= POINTER_HISTORY_WINDOW_MS);
    const earliestY = history.length > 0 ? history[0]!.y : null;
    const refY =
      previewRowEntryYRef.current !== null && earliestY !== null
        ? Math.min(previewRowEntryYRef.current, earliestY)
        : (previewRowEntryYRef.current ?? earliestY);

    history.push({ y: currentY, t: now });
    pointerHistoryRef.current = history.slice(-24);

    // Detect downward traversal across multi-sample pointer history / row entry anchor so
    // continuous downward motion (even slow movement spanning multiple intervals) toward the
    // docked Effort Console never hijacks the preview until the pointer genuinely pauses.
    const movingDownward =
      refY !== null && currentY > refY + 2 && hoveredKey !== null && hoveredKey !== entry.key;
    if (movingDownward && showDockedConsole) {
      scheduleHoverDwell(entry, currentY);
      return;
    }

    cancelHoverDwell();
    previewRowEntryYRef.current = currentY;
    setHoveredKey(entry.key);
  }

  function handleListPointerMove(e: PointerEvent<HTMLDivElement>) {
    const now = Date.now();
    const prevSample = pointerHistoryRef.current[pointerHistoryRef.current.length - 1];
    const history = pointerHistoryRef.current.filter((p) => now - p.t <= POINTER_HISTORY_WINDOW_MS);
    history.push({ y: e.clientY, t: now });
    pointerHistoryRef.current = history.slice(-24);

    // Restart the dwell timer during continued downward movement so a slow traversal across an
    // intervening row only activates that row after a genuine pause.
    const pending = pendingHoverEntryRef.current;
    if (pending && showDockedConsole && prevSample && e.clientY > prevSample.y) {
      scheduleHoverDwell(pending.entry, e.clientY);
    }
  }

  function handleListPointerLeave() {
    cancelHoverDwell();
  }

  function moveHighlight(delta: number, moveDomFocus = false) {
    if (orderedEntries.length === 0) return;
    const curIdx = highlightedKey
      ? orderedEntries.findIndex((e) => e.key === highlightedKey)
      : -1;
    let nextIdx: number;
    if (curIdx < 0) {
      const selIdx = orderedEntries.findIndex((e) => isEntrySelected(e));
      nextIdx =
        selIdx >= 0
          ? (selIdx + delta + orderedEntries.length) % orderedEntries.length
          : delta > 0
            ? 0
            : orderedEntries.length - 1;
    } else {
      nextIdx = (curIdx + delta + orderedEntries.length) % orderedEntries.length;
    }
    const nextEntry = orderedEntries[nextIdx];
    if (nextEntry) {
      cancelHoverDwell();
      highlightFromKeyboardRef.current = true;
      setHighlightedKey(nextEntry.key);
      setHoveredKey(null);
      if (moveDomFocus) {
        const nextId = optionIdByKey.get(nextEntry.key);
        if (nextId) document.getElementById(nextId)?.focus();
      }
    }
  }

  // Scoped strictly to search combobox input and model option buttons (never Effort Console, pins, Refresh, or + Tools).
  function handleSearchOrOptionKeyDown(e: KeyboardEvent<HTMLElement>) {
    const isSearch = e.currentTarget === searchRef.current;
    if (e.key === "ArrowDown") {
      e.preventDefault();
      e.stopPropagation();
      moveHighlight(1, !isSearch);
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      e.stopPropagation();
      moveHighlight(-1, !isSearch);
    } else if (e.key === "Home" && (!query || !isSearch)) {
      e.preventDefault();
      e.stopPropagation();
      if (orderedEntries[0]) {
        cancelHoverDwell();
        highlightFromKeyboardRef.current = true;
        setHighlightedKey(orderedEntries[0].key);
        setHoveredKey(null);
        if (!isSearch) {
          const firstId = optionIdByKey.get(orderedEntries[0].key);
          if (firstId) document.getElementById(firstId)?.focus();
        }
      }
    } else if (e.key === "End" && (!query || !isSearch)) {
      e.preventDefault();
      e.stopPropagation();
      const last = orderedEntries[orderedEntries.length - 1];
      if (last) {
        cancelHoverDwell();
        highlightFromKeyboardRef.current = true;
        setHighlightedKey(last.key);
        setHoveredKey(null);
        if (!isSearch) {
          const lastId = optionIdByKey.get(last.key);
          if (lastId) document.getElementById(lastId)?.focus();
        }
      }
    } else if (e.key === "Enter") {
      const active =
        (highlightedKey ? orderedEntries.find((item) => item.key === highlightedKey) : null) ??
        (isSearch && orderedEntries.length === 1 ? orderedEntries[0] : null);
      if (isSearch || active) {
        e.preventDefault();
        e.stopPropagation();
        if (active) handlePickEntry(active);
      }
    }
  }

  // Trigger display labels.
  const triggerModelLabel = useMemo(() => {
    if (isOther) return "Other model…";
    if (triggerLabel) return triggerLabel;
    if (normalizedValue === "") {
      if (defaultLabel) return defaultLabel;
      if (variant === "split" || variant === "pill") {
        const defOpt = activeModelOpt;
        return defOpt ? `Default · ${defOpt.label}` : "Default";
      }
      return modelLabel("", activeHarnessPool);
    }
    const resolved = activeModelOpt?.label ?? modelLabel(normalizedValue, activeHarnessPool);
    if (effectiveValueOpenRouter && (isMultiAdapter || !openrouter)) {
      return `${resolved} (OpenRouter)`;
    }
    if (!effectiveValueOpenRouter && !isMultiAdapter && openrouter) {
      return `${resolved} (Native)`;
    }
    return resolved;
  }, [
    isOther,
    triggerLabel,
    normalizedValue,
    defaultLabel,
    variant,
    activeModelOpt,
    activeHarnessPool,
    effectiveValueOpenRouter,
    isMultiAdapter,
    openrouter,
  ]);

  const showSplitEffortSegment =
    (variant === "split" || variant === "pill") &&
    showEffortPane &&
    activeEffortLevels.length > 0;

  const splitEffortText = normalizedEffort
    ? effortLabel(normalizedEffort)
    : (effortDefaultLabel ?? defaultEffortLabel(activeModelOpt));

  function renderRow(entry: ListEntry) {
    const selected = isEntrySelected(entry);
    const highlighted = highlightedKey === entry.key;
    const previewed = previewEntry?.key === entry.key && hoveredKey === entry.key;
    const optId = optionIdByKey.get(entry.key);
    const canPin = entry.kind === "model";
    const pinned = canPin
      ? isFavorite({
          harness: entry.harness,
          modelId: entry.modelId,
          openrouter: entry.openrouter,
        })
      : false;
    const slot =
      canPin && activeTab === "pinned" && enableFavoriteShortcuts
        ? shortcutSlotFor(entry.harness, entry.modelId, entry.openrouter)
        : null;
    const ctxTag =
      entry.kind === "model" && entry.option
        ? formatContextWindow(entry.option.context_window)
        : null;
    const pinAriaName = entry.openrouter ? `${entry.label} (OpenRouter)` : entry.label;

    return (
      <div
        key={entry.key}
        className="ems-row"
        data-selected={selected ? "true" : undefined}
        data-highlighted={highlighted ? "true" : undefined}
        data-previewed={previewed ? "true" : undefined}
        onPointerEnter={(e) => handleRowPointerEnter(entry, e)}
      >
        <button
          id={optId}
          type="button"
          role="option"
          aria-selected={selected}
          className="ems-option"
          onPointerDown={() => {
            // Avoid collapsing/shifting the docked Effort Console mid-tap on pointerdown->focus
            // when tapping a model without effort levels (e.g. Haiku on bottom-anchored mobile sheet).
            suppressOptionFocusPreviewRef.current = true;
          }}
          onFocus={() => {
            if (suppressOptionFocusPreviewRef.current) {
              suppressOptionFocusPreviewRef.current = false;
              return;
            }
            cancelHoverDwell();
            setHighlightedKey(entry.key);
            setHoveredKey(null);
          }}
          onClick={() => {
            suppressOptionFocusPreviewRef.current = false;
            handlePickEntry(entry);
          }}
          onKeyDown={handleSearchOrOptionKeyDown}
        >
          <span className="ems-option-body">
            <span className="ems-option-line1">
              {activeTab === "pinned" && isMultiAdapter ? (
                <span className="ems-option-tool" aria-hidden="true">
                  <ToolIcon harness={entry.harness} className="ems-icon-xs" />
                </span>
              ) : null}
              <span className="ems-option-label">{entry.label}</span>
              {ctxTag ? <span className="ems-meta-tag">{ctxTag}</span> : null}
              {entry.openrouter && isMultiAdapter ? (
                <span className="ems-meta-tag">OpenRouter</span>
              ) : null}
              {selected ? (
                <Check className="ems-check" strokeWidth={2} aria-hidden="true" />
              ) : null}
            </span>
            {entry.description ? (
              <span className="ems-option-desc">{entry.description}</span>
            ) : null}
          </span>
        </button>

        {slot !== null ? (
          <kbd className="ems-kbd" aria-hidden="true">
            {isMac ? `⌘${slot}` : `Ctrl+${slot}`}
          </kbd>
        ) : null}

        {canPin ? (
          <button
            type="button"
            className="ems-pin"
            data-pinned={pinned ? "true" : undefined}
            aria-label={
              pinned
                ? `Unpin ${pinAriaName}`
                : `Pin ${pinAriaName}`
            }
            aria-pressed={pinned}
            onClick={(e) => {
              e.stopPropagation();
              toggleFavorite({
                harness: entry.harness,
                modelId: entry.modelId,
                openrouter: entry.openrouter,
              });
            }}
          >
            <Pin className="ems-icon-sm" strokeWidth={1.75} aria-hidden="true" />
          </button>
        ) : null}
      </div>
    );
  }

  const olderCount = olderEntries.length;

  // Compact Tuning Mode view (right segment of Split-Cap Trigger): quiet header + Switch model › + docked EffortConsole.
  const compactSheetContent = (
    <div className="ems-compact-shell">
      <div className="ems-compact-head">
        <span className="ems-compact-model" title={triggerModelLabel}>
          <ToolIcon harness={harness} className="ems-icon-sm" />
          <span>{shortModelLabel(triggerModelLabel)}</span>
        </span>
        <button
          type="button"
          className="ems-compact-switch"
          aria-label={`Switch model (${triggerModelLabel})`}
          onClick={() => setDensity("full")}
        >
          <span>Switch model</span>
          <ChevronRight className="ems-icon-sm" strokeWidth={1.75} aria-hidden="true" />
        </button>
      </div>

      <EffortConsole
        value={normalizedEffort}
        levels={activeEffortLevels}
        defaultEffort={activeModelOpt?.default_effort ?? null}
        defaultLabel={effortDefaultLabel ?? defaultEffortLabel(activeModelOpt)}
        autoFocusSlider={desktopPopoverMounted && density === "compact"}
        disabled={disabled}
        onChange={(next) => {
          if (disabled) return;
          if (onEffortChange) {
            onEffortChange(next);
          } else {
            onSelect({
              harness,
              modelId: normalizedValue,
              ...(effectiveValueOpenRouter ? { openrouter: true } : {}),
              effort: next,
            });
          }
        }}
      />
    </div>
  );

  // Full Editorial Model Sheet view.
  const fullSheetContent = (
    <div className="ems-shell">
      {/* Top strip: horizontal tool tabs (multi-harness) or clean hairline header (single-harness) */}
      {isMultiAdapter ? (
        <div
          className="ems-topstrip"
          data-overflow-left={tabsOverflow.left ? "true" : undefined}
          data-overflow-right={tabsOverflow.right ? "true" : undefined}
        >
          {tabsOverflow.left ? (
            <button
              type="button"
              className="ems-tabs-scroll"
              data-dir="left"
              tabIndex={-1}
              aria-label="Scroll tools left"
              onClick={() => scrollTabsBy(-120)}
            >
              <ChevronLeft className="ems-icon-xs" strokeWidth={1.75} aria-hidden="true" />
            </button>
          ) : null}
          <div
            ref={tabListRef}
            className="ems-tabs"
            role="tablist"
            aria-label="Agent tools"
            onScroll={syncTabsOverflow}
          >
            <button
              ref={(el) => {
                tabRefs.current.pinned = el;
              }}
              type="button"
              role="tab"
              tabIndex={activeTab === "pinned" ? 0 : -1}
              aria-selected={activeTab === "pinned"}
              className="ems-tab"
              data-active={activeTab === "pinned" ? "true" : undefined}
              onKeyDown={(e) => handleTabKeyDown(e, "pinned")}
              onClick={() => {
                setActiveTab("pinned");
                setViewOlder(false);
                setHighlightedKey(null);
              }}
            >
              <Pin className="ems-icon-xs" strokeWidth={1.75} aria-hidden="true" />
              <span>Pinned</span>
            </button>
            {activeCatalogs.map((cat) => (
              <button
                key={cat.harness}
                ref={(el) => {
                  tabRefs.current[cat.harness] = el;
                }}
                type="button"
                role="tab"
                tabIndex={activeTab === cat.harness ? 0 : -1}
                aria-selected={activeTab === cat.harness}
                className="ems-tab"
                data-active={activeTab === cat.harness ? "true" : undefined}
                onKeyDown={(e) => handleTabKeyDown(e, cat.harness)}
                onClick={() => {
                  setActiveTab(cat.harness);
                  setViewOlder(false);
                  setHighlightedKey(null);
                }}
              >
                <ToolIcon harness={cat.harness} className="ems-icon-xs" />
                <span>{HARNESS_SHORT_NAMES[cat.harness] ?? cat.label ?? cat.harness}</span>
              </button>
            ))}
          </div>
          {tabsOverflow.right ? (
            <button
              type="button"
              className="ems-tabs-scroll"
              data-dir="right"
              tabIndex={-1}
              aria-label="Scroll tools right"
              onClick={() => scrollTabsBy(120)}
            >
              <ChevronRight className="ems-icon-xs" strokeWidth={1.75} aria-hidden="true" />
            </button>
          ) : null}
          <Link
            to="/settings/tools"
            className="ems-tools-link"
            aria-label="Connect more agent tools"
            onClick={close}
          >
            <Plus className="ems-icon-xs" strokeWidth={1.75} aria-hidden="true" />
            <span>Tools</span>
          </Link>
        </div>
      ) : (
        <div className="ems-single-head">
          <span className="ems-single-title">Select model</span>
          <div className="ems-single-actions">
            {singleAdapterPinnedCount > 0 ? (
              <button
                type="button"
                className="ems-head-toggle"
                aria-pressed={pinnedOnly}
                onClick={() => {
                  setPinnedOnly((v) => !v);
                  setViewOlder(false);
                  setHighlightedKey(null);
                }}
              >
                <Pin className="ems-icon-xs" strokeWidth={1.75} aria-hidden="true" />
                <span>Pinned</span>
              </button>
            ) : null}
            {activeCatalog.onRefresh ? (
              <button
                type="button"
                className="ems-inline-link"
                disabled={activeCatalog.refreshing}
                onClick={() => activeCatalog.onRefresh?.()}
              >
                <RefreshCw
                  className={activeCatalog.refreshing ? "ems-icon-xs ems-spin" : "ems-icon-xs"}
                  strokeWidth={1.75}
                  aria-hidden="true"
                />
                <span>{activeCatalog.refreshing ? "Refreshing…" : "Refresh"}</span>
              </button>
            ) : null}
          </div>
        </div>
      )}

      {/* Borderless hairline filter row */}
      <div className="ems-filter-row">
        <Search className="ems-filter-icon" strokeWidth={1.75} aria-hidden="true" />
        <input
          ref={searchRef}
          type="text"
          role="combobox"
          className="ems-filter-input"
          aria-label="Filter models"
          aria-autocomplete="list"
          aria-expanded={open}
          aria-controls={listboxId}
          aria-activedescendant={highlightedOptionId}
          placeholder={isMultiAdapter ? "Filter across all tools…" : "Filter models…"}
          autoComplete="off"
          spellCheck={false}
          value={query}
          onChange={(e) => {
            setQuery(e.target.value);
            setViewOlder(false);
            setHighlightedKey(null);
          }}
          onKeyDown={handleSearchOrOptionKeyDown}
        />
        {query.length > 0 ? (
          <button
            type="button"
            className="ems-filter-clear"
            aria-label="Clear filter"
            onClick={() => {
              setQuery("");
              setViewOlder(false);
              setHighlightedKey(null);
              searchRef.current?.focus();
            }}
          >
            <X className="ems-icon-xs" strokeWidth={1.75} aria-hidden="true" />
          </button>
        ) : null}
        {!isMobile ? (
          <span className="ems-filter-hint" aria-hidden="true">
            ↑↓ ↵
          </span>
        ) : null}
      </div>

      {/* Inline Older models subview header */}
      {viewOlder && !isCrossToolSearch ? (
        <div className="ems-subview-bar">
          <button
            type="button"
            className="ems-back-btn"
            onClick={() => {
              setViewOlder(false);
              setHighlightedKey(null);
            }}
          >
            <ArrowLeft className="ems-icon-xs" strokeWidth={1.75} aria-hidden="true" />
            <span>Current models</span>
          </button>
          <span className="ems-subview-title">Older models ({olderCount})</span>
        </div>
      ) : null}

      {/* Editorial model rows listbox */}
      <div
        id={listboxId}
        role="listbox"
        aria-label={label}
        aria-activedescendant={highlightedOptionId}
        className="ems-list"
        onPointerMove={handleListPointerMove}
        onPointerLeave={handleListPointerLeave}
      >
        {isCrossToolSearch ? (
          groupedSearchSections.length > 0 ? (
            groupedSearchSections.map((section) => (
              <div key={section.harness} className="ems-group">
                <div className="ems-group-head">
                  <ToolIcon harness={section.harness} className="ems-icon-xs" />
                  <span>{section.label}</span>
                </div>
                {section.entries.map(renderRow)}
              </div>
            ))
          ) : (
            <p className="ems-empty">No models match “{query.trim()}”.</p>
          )
        ) : viewOlder ? (
          olderEntries.map(renderRow)
        ) : (
          <>
            {primaryEntries.map(renderRow)}

            {openrouterEntries.length > 0 ? (
              <div className="ems-group">
                <div className="ems-group-head">
                  <span>OpenRouter</span>
                </div>
                {openrouterEntries.map(renderRow)}
              </div>
            ) : null}

            {primaryEntries.length === 0 && openrouterEntries.length === 0 ? (
              <p className="ems-empty">
                {activeTab === "pinned"
                  ? "No pinned models yet. Click the pin on any model to keep it here."
                  : trimmedQuery
                    ? `No models match “${query.trim()}”.`
                    : "No models available for this tool."}
              </p>
            ) : null}
          </>
        )}

        {/* Quiet utility row: inline Older models drill-down + Custom ID… */}
        {!viewOlder && (olderCount > 0 || otherEntry) ? (
          <div className="ems-utility-row">
            {olderCount > 0 && !trimmedQuery && !pinnedOnly && activeTab !== "pinned" ? (
              <button
                type="button"
                className="ems-utility-btn"
                onClick={() => {
                  setViewOlder(true);
                  setHighlightedKey(null);
                }}
              >
                <span>Older models ({olderCount})</span>
                <ChevronRight className="ems-icon-xs" strokeWidth={1.75} aria-hidden="true" />
              </button>
            ) : null}
            {otherEntry ? (
              <button
                id={optionIdByKey.get(otherEntry.key)}
                type="button"
                role="option"
                aria-selected={isEntrySelected(otherEntry)}
                className="ems-utility-btn"
                data-highlighted={highlightedKey === otherEntry.key ? "true" : undefined}
                onFocus={() => {
                  cancelHoverDwell();
                  setHighlightedKey(otherEntry.key);
                  setHoveredKey(null);
                }}
                onClick={() => handlePickEntry(otherEntry)}
                onKeyDown={handleSearchOrOptionKeyDown}
              >
                <span>Other model…</span>
              </button>
            ) : null}
          </div>
        ) : null}
      </div>

      {/* Quiet catalog caption / refresh strip (multi-adapter mode) */}
      {isMultiAdapter && activeTab !== "pinned" && (activeCatalog.caption || activeCatalog.onRefresh) ? (
        <div className="ems-caption-row">
          {activeCatalog.caption ? (
            <span className="ems-caption-text">{activeCatalog.caption}</span>
          ) : (
            <span />
          )}
          {activeCatalog.onRefresh ? (
            <button
              type="button"
              className="ems-inline-link"
              disabled={activeCatalog.refreshing}
              onClick={() => activeCatalog.onRefresh?.()}
            >
              <RefreshCw
                className={activeCatalog.refreshing ? "ems-icon-xs ems-spin" : "ems-icon-xs"}
                strokeWidth={1.75}
                aria-hidden="true"
              />
              <span>{activeCatalog.refreshing ? "Refreshing…" : "Refresh"}</span>
            </button>
          ) : null}
        </div>
      ) : null}

      {/* Docked Calibrated Effort Console (stepped --side surface, zero shadow) */}
      {showDockedConsole && previewEntry ? (
        <EffortConsole
          value={isPreviewingSavedModel ? normalizedEffort : null}
          levels={previewEffortLevels}
          defaultEffort={previewDefaultEffort}
          defaultLabel={
            previewInheritedCompatible && normalizedInheritedEffort
              ? `Default (${effortLabel(normalizedInheritedEffort)})`
              : defaultEffortLabel(previewEntry.option)
          }
          incompatibleInheritedEffort={previewIncompatibleInheritedEffort}
          modelName={previewEntry.option?.label ?? previewEntry.label}
          disabled={disabled}
          onConsolePointerEnter={cancelHoverDwell}
          onChange={(nextEffort) => {
            if (disabled) return;
            // Effort-only change on the already-saved model: preserve the exact stored model ID
            // (including secondary models and versioned `resolved_id` aliases).
            if (isPreviewingSavedModel) {
              cancelHoverDwell();
              if (onEffortChange) {
                onEffortChange(nextEffort);
              } else {
                onSelect({
                  harness,
                  modelId: normalizedValue,
                  ...(effectiveValueOpenRouter ? { openrouter: true } : {}),
                  effort: nextEffort,
                });
              }
              close();
              return;
            }
            handlePickEntry(previewEntry, nextEffort);
          }}
        />
      ) : null}
    </div>
  );

  const sheetBody = density === "compact" ? compactSheetContent : fullSheetContent;

  return (
    <>
      {variant === "split" || variant === "pill" ? (
        <div
          ref={triggerWrapRef}
          className="ems-split-trigger"
          data-ems-anchor={open && !isMobile ? "active" : undefined}
          data-open={open ? "true" : undefined}
          data-disconnected={disconnected ? "true" : undefined}
          data-disabled={disabled ? "true" : undefined}
        >
          <button
            ref={primaryTriggerRef}
            id={id}
            type="button"
            className="ems-split-left"
            aria-label={`${label}: ${triggerModelLabel}${disconnected ? " (disconnected)" : ""}`}
            aria-haspopup="dialog"
            aria-expanded={open && density === "full"}
            disabled={disabled}
            onClick={() => openWithDensity("full", primaryTriggerRef.current)}
          >
            <ToolIcon harness={harness} className="ems-icon-sm" />
            <span className="ems-split-model-text">{triggerModelLabel}</span>
            {disconnected ? <span className="ems-disconnected-tag">Disconnected</span> : null}
            <ChevronDown className="ems-icon-xs ems-split-chevron" strokeWidth={1.75} aria-hidden="true" />
          </button>

          {showSplitEffortSegment ? (
            <>
              <span className="ems-split-divider" aria-hidden="true" />
              <button
                ref={effortTriggerRef}
                type="button"
                className="ems-split-right"
                aria-label={`Reasoning effort: ${splitEffortText}`}
                aria-haspopup="dialog"
                aria-expanded={open && density === "compact"}
                disabled={disabled}
                onClick={() => openWithDensity("compact", effortTriggerRef.current)}
              >
                <EffortMicroMeter
                  levels={activeEffortLevels}
                  value={normalizedEffort}
                  defaultEffort={activeModelOpt?.default_effort ?? null}
                />
                <span className="ems-split-effort-text">{splitEffortText}</span>
              </button>
            </>
          ) : null}
        </div>
      ) : (
        <button
          ref={primaryTriggerRef}
          id={id}
          type="button"
          className="ems-field-trigger"
          data-ems-anchor={open && !isMobile ? "active" : undefined}
          aria-haspopup="dialog"
          aria-expanded={open}
          aria-invalid={ariaInvalid || undefined}
          aria-describedby={ariaDescribedBy}
          disabled={disabled}
          onClick={() => openWithDensity("full", primaryTriggerRef.current)}
        >
          <span
            className={
              normalizedValue === "" && !isOther
                ? "ems-field-trigger-text ems-field-trigger-quiet"
                : "ems-field-trigger-text"
            }
          >
            {triggerModelLabel}
          </span>
          <ChevronDown className="ems-field-trigger-chevron" strokeWidth={1.75} aria-hidden="true" />
        </button>
      )}

      {/* Mobile bottom sheet (<640px): Radix Dialog + native <dialog>.showModal() with static CSS
          backdrop and scroll lock (zero runtime <style> tags, zero inline [style] mutations). */}
      {isMobile ? (
        <MobileSheetDialog
          open={open}
          onClose={close}
          title={density === "compact" ? "Reasoning effort" : "Select model"}
          description={
            density === "compact"
              ? `Adjust reasoning effort for ${triggerModelLabel}`
              : "Choose a model and reasoning effort"
          }
          anchorRef={variant === "field" ? primaryTriggerRef : triggerWrapRef}
          onOpenFocus={(dialogEl) => {
            if (density === "compact") {
              dialogEl.querySelector<HTMLElement>('[role="slider"]')?.focus();
            } else {
              searchRef.current?.focus();
            }
          }}
          onAfterClose={() => {
            if (skipCloseFocusRestoreRef.current) {
              skipCloseFocusRestoreRef.current = false;
              const otherEl =
                (id ? document.getElementById(`${id}-other`) : null) ??
                document.querySelector<HTMLInputElement>('input[aria-label="Other model"]');
              if (otherEl instanceof HTMLElement) {
                otherEl.focus();
              }
              return;
            }
            const target =
              activeTriggerRef.current && activeTriggerRef.current.isConnected
                ? activeTriggerRef.current
                : primaryTriggerRef.current;
            target?.focus();
          }}
        >
          {sheetBody}
        </MobileSheetDialog>
      ) : null}

      {/* Desktop anchored popover (100% static CSS Anchor Positioning, zero inline styles) */}
      {desktopPopoverMounted && portalContainer
        ? createPortal(
            <div
              ref={popoverRef}
              role="dialog"
              aria-label={density === "compact" ? "Reasoning effort" : label}
              data-ums-popover="true"
              data-ems-density={density}
              data-ems-placement={placement}
              data-ems-align={resolvedAlign}
              data-ems-contained={inContainingBlock ? "true" : undefined}
              className="ems-popover"
            >
              {sheetBody}
            </div>,
            portalContainer,
          )
        : null}
    </>
  );
}
