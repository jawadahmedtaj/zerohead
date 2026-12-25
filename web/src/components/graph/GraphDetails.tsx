import { useEffect, useRef, useState } from "react";
import { ArrowRight, X } from "lucide-react";
import { Link } from "react-router";
import {
  missingWords,
  neighboursOf,
  nodeHref,
  nodeKindWords,
  nodeState,
  type CompanyGraph,
  type GraphNode,
} from "../../lib/companyGraph";
import { chatPath } from "../../lib/botChats/address";
import { nodeTitle } from "./GraphCanvas";

/** Links listed for each relation before "Show all". */
const LISTED = 6;

const OPEN_WORDS: Record<GraphNode["kind"], string> = {
  company: "Open Home",
  team: "Open team",
  agent: "Open agent",
  project: "Open project",
  task: "Open task",
  memory: "Open page",
};

const DEPTH_OPTIONS: readonly { depth: 0 | 1 | 2; label: string }[] = [
  { depth: 0, label: "All" },
  { depth: 1, label: "1 hop" },
  { depth: 2, label: "2 hops" },
];

export interface GraphDetailsProps {
  graph: CompanyGraph;
  node: GraphNode;
  onSelect: (id: string) => void;
  onClose: () => void;
  /** Teams and agents folded away below it, or null when nothing can fold here. */
  fold: { folded: boolean; toggle: () => void } | null;
  /** Puts the work linked to it on the graph; null when all of it is there. */
  onShowWork: (() => void) | null;
  /** Local neighborhood isolation depth for this node. */
  localDepth: 0 | 1 | 2;
  onLocalDepth: (depth: 0 | 1 | 2) => void;
}

/** The picked node: what it is, what it is linked to and in which direction, and the way to its page. */
export function GraphDetails({
  graph,
  node,
  onSelect,
  onClose,
  fold,
  onShowWork,
  localDepth,
  onLocalDepth,
}: GraphDetailsProps) {
  const groups = neighboursOf(graph, node.id);
  const missing = missingWords(node);
  const scroller = useRef<HTMLElement | null>(null);
  const heading = useRef<HTMLHeadingElement | null>(null);
  useEffect(() => {
    if (scroller.current) scroller.current.scrollTop = 0;
    // The button that led here is gone with the last node's list: the keyboard goes on from the name.
    if (document.activeElement === document.body) heading.current?.focus({ preventScroll: true });
  }, [node.id]);

  return (
    <section
      ref={scroller}
      className="graph-details"
      aria-labelledby="graph-details-name"
      onKeyDown={(event) => {
        if (event.key !== "Escape") return;
        event.preventDefault();
        onClose();
      }}
    >
      <div className="graph-details-head">
        <div className="graph-details-title">
          <p className="graph-details-kind">{nodeKindWords(node)}</p>
          <h2 id="graph-details-name" ref={heading} tabIndex={-1}>
            {nodeTitle(node)}
          </h2>
        </div>
        <button type="button" className="graph-close" aria-label="Close details" onClick={onClose}>
          <X className="icon" aria-hidden="true" />
        </button>
      </div>
      <p className="graph-details-status" data-you={node.tone === "you" ? "true" : undefined}>
        {node.tone !== "plain" ? <span className="dot" data-tone={node.tone} aria-hidden="true" /> : null}
        {node.status}
      </p>
      {node.role && !node.status.endsWith(node.role) ? <p className="graph-fact">{node.role}</p> : null}
      {node.assignment === "none" ? <p className="graph-fact">Not assigned to an agent or a team.</p> : null}
      {node.assignment === "unknown" ? <p className="graph-fact">Teams are not loaded, so its assignee is not known.</p> : null}
      {node.notes.map((note) => (
        <p key={note} className="graph-fact">
          {note}
        </p>
      ))}
      {node.askedBy ? (
        <p className="graph-fact">
          {node.askedBy.name} asked for this.{" "}
          {node.askedBy.chat ? (
            <Link to={chatPath({ agentId: node.askedBy.id })} className="underline underline-offset-2">
              Open the chat with {node.askedBy.name}
            </Link>
          ) : null}
        </p>
      ) : null}
      {missing.map((words) => (
        <p key={words} className="graph-fact">
          {words}
        </p>
      ))}
      <div className="graph-details-acts">
        <Link className="btn" to={nodeHref(node)} state={nodeState(node)}>
          {OPEN_WORDS[node.kind]}
          <ArrowRight className="icon" aria-hidden="true" />
        </Link>
        {onShowWork ? (
          <button type="button" className="btn btn-plain" onClick={onShowWork}>
            Show its work
          </button>
        ) : null}
        {fold ? (
          <button type="button" className="btn btn-plain" aria-expanded={!fold.folded} onClick={fold.toggle}>
            {fold.folded ? "Unfold" : "Fold"}
          </button>
        ) : null}
      </div>
      {groups.length > 0 ? (
        <div className="graph-depth" role="group" aria-label="Local view">
          <span className="graph-depth-label">View</span>
          {DEPTH_OPTIONS.map(({ depth, label }) => (
            <button
              key={depth}
              type="button"
              className="filter graph-depth-btn"
              aria-pressed={localDepth === depth}
              onClick={() => onLocalDepth(depth)}
            >
              {label}
            </button>
          ))}
        </div>
      ) : null}
      {groups.map((group) => (
        <NeighbourList
          key={`${node.id}-${group.key}`}
          label={group.label}
          note={group.kind === "attached" ? "Attached means the agent can work in it. It does not mean ownership." : null}
          items={group.nodes}
          onSelect={onSelect}
        />
      ))}
      {groups.length === 0 ? <p className="graph-fact">Not linked to anything here.</p> : null}
    </section>
  );
}

function NeighbourList({
  label,
  note,
  items,
  onSelect,
}: {
  label: string;
  note: string | null;
  items: { node: GraphNode; byDefault: boolean }[];
  onSelect: (id: string) => void;
}) {
  const [all, setAll] = useState(false);
  const shown = all ? items : items.slice(0, LISTED);
  return (
    <div className="graph-neighbours">
      <h3>
        {label} <span className="filter-count">{items.length}</span>
      </h3>
      {note ? <p className="graph-note">{note}</p> : null}
      <ul aria-label={label}>
        {shown.map(({ node, byDefault }) => (
          <li key={node.id}>
            <button type="button" className="graph-neighbour" onClick={() => onSelect(node.id)}>
              <span className="graph-neighbour-name">{nodeTitle(node)}</span>
              <span className="graph-neighbour-kind">
                {node.kind === "task" ? node.status : nodeKindWords(node)}
                {byDefault ? ", default" : ""}
              </span>
            </button>
          </li>
        ))}
      </ul>
      {items.length > LISTED && !all ? (
        <button type="button" className="graph-more" onClick={() => setAll(true)}>
          Show all {items.length}
        </button>
      ) : null}
    </div>
  );
}
