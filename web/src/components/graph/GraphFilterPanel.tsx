import { X } from "lucide-react";
import {
  AGENT_FACETS,
  LINK_KINDS,
  LINK_WORDS,
  MEMORY_FOLDER_SCOPES,
  TASK_SCOPES,
  type AgentFacet,
  type GraphFilters,
  type LinkKind,
  type MemoryFolderScope,
  type TaskScope,
} from "../../lib/companyGraph";
import { LinkSample } from "./GraphMarks";

export interface GraphFilterPanelProps {
  filters: GraphFilters;
  /** How many links of each kind are loaded. */
  counts: ReadonlyMap<LinkKind, number>;
  onChange: (change: Partial<GraphFilters>) => void;
  onFoldAll: (() => void) | null;
  onUnfoldAll: (() => void) | null;
  onClose: () => void;
}

/** The status filters, memory folder scope, and the key to the lines, where each line can be turned off. */
export function GraphFilterPanel({ filters, counts, onChange, onFoldAll, onUnfoldAll, onClose }: GraphFilterPanelProps) {
  return (
    <section id="graph-filters" className="graph-filter-panel" aria-labelledby="graph-filters-name">
      <div className="graph-details-head">
        <h2 id="graph-filters-name">Filters and key</h2>
        <button type="button" className="graph-close" aria-label="Close filters" onClick={onClose}>
          <X className="icon" aria-hidden="true" />
        </button>
      </div>
      <div className="graph-selects">
        <label>
          Agent status
          <select value={filters.agents} onChange={(e) => onChange({ agents: e.target.value as AgentFacet | "any" })}>
            {AGENT_FACETS.map(({ key, label }) => (
              <option key={key} value={key}>
                {label}
              </option>
            ))}
          </select>
        </label>
        <label>
          Task status
          <select
            value={filters.tasks}
            onChange={(e) =>
              onChange({ tasks: e.target.value as TaskScope, kinds: { ...filters.kinds, task: true } })
            }
          >
            {TASK_SCOPES.map(({ key, label }) => (
              <option key={key} value={key}>
                {label}
              </option>
            ))}
          </select>
        </label>
        <label className="graph-select-wide">
          Memory folder
          <select
            value={filters.memoryFolder}
            onChange={(e) =>
              onChange({
                memoryFolder: e.target.value as MemoryFolderScope,
                kinds: { ...filters.kinds, memory: true },
              })
            }
          >
            {MEMORY_FOLDER_SCOPES.map(({ key, label }) => (
              <option key={key} value={key}>
                {label}
              </option>
            ))}
          </select>
        </label>
      </div>
      {onFoldAll || onUnfoldAll ? (
        <div className="graph-details-acts">
          {onFoldAll ? (
            <button type="button" className="btn" onClick={onFoldAll}>
              Fold all branches
            </button>
          ) : null}
          {onUnfoldAll ? (
            <button type="button" className="btn" onClick={onUnfoldAll}>
              Unfold all
            </button>
          ) : null}
        </div>
      ) : null}
      <fieldset className="graph-key">
        <legend>Lines</legend>
        <p className="graph-note">
          Hover or pick any node to light up its direct links and fade the rest into the background.
        </p>
        {LINK_KINDS.filter((kind) => (counts.get(kind) ?? 0) > 0).map((kind) => (
          <label key={kind}>
            <input
              type="checkbox"
              checked={filters.links[kind]}
              onChange={(e) => onChange({ links: { ...filters.links, [kind]: e.target.checked } })}
            />
            <LinkSample kind={kind} />
            <span>{LINK_WORDS[kind].key}</span>
            <span className="filter-count">{counts.get(kind)}</span>
          </label>
        ))}
      </fieldset>
    </section>
  );
}
