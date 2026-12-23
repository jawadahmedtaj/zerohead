import { ListTodo, FolderGit2 } from "lucide-react";
import type { GraphNode, LinkKind } from "../../lib/companyGraph";
import type { EndDirection } from "../../lib/companyGraphLayout";
import { agentInitial } from "../AgentFace";

/** The end of a link, at the node it points to. Its shape tells the kinds apart without colour. */
const END_SHAPES: Record<LinkKind, { d: string; filled: boolean }> = {
  top: { d: "M7 -3.5V3.5", filled: false },
  reports: { d: "M0 0 8 -4.5V4.5Z", filled: true },
  member: { d: "M0 -3.5H7V3.5H0Z", filled: true },
  team_under: { d: "M0 0 8 -4.5V4.5Z", filled: false },
  team_inside: { d: "M0 -3.5H7V3.5H0Z", filled: false },
  assigned: { d: "M5 -4.5 0 0 5 4.5M10 -4.5 5 0 10 4.5", filled: false },
  in_project: { d: "M0 0 5 -4 10 0 5 4Z", filled: true },
  attached: { d: "M0 0 5 -4 10 0 5 4Z", filled: false },
  subtask: { d: "M6 -4.5 0 0 6 4.5", filled: false },
  blocks: { d: "M3 -5.5V5.5M7 -5.5V5.5", filled: false },
};

const TURN: Record<EndDirection, number> = { left: 0, right: 180, up: 90 };

export function LinkEnd({ kind, x, y, facing }: { kind: LinkKind; x: number; y: number; facing: EndDirection }) {
  const shape = END_SHAPES[kind];
  return (
    <path
      className="graph-end"
      data-filled={shape.filled ? "true" : undefined}
      d={shape.d}
      transform={`translate(${x} ${y}) rotate(${TURN[facing]})`}
    />
  );
}

/** A link as the key shows it: the record that names it on the left, what it names on the right. */
export function LinkSample({ kind }: { kind: LinkKind }) {
  return (
    <svg className="graph-sample" width="44" height="14" viewBox="0 0 44 14" aria-hidden="true">
      <g className="graph-link" data-kind={kind}>
        <path className="graph-line" d="M2 7H42" />
        <LinkEnd kind={kind} x={42} y={7} facing="right" />
      </g>
    </svg>
  );
}

/** What sits at the left of a node. Agents are the only round ones. */
export function NodeMark({ node }: { node: GraphNode }) {
  switch (node.kind) {
    case "agent":
      return (
        <g className="graph-face" data-tone={node.tone}>
          {node.tone !== "plain" ? <circle className="graph-ring" r="15.5" /> : null}
          <circle className="graph-face-disc" r="12.5" />
          <text className="graph-initial" y="4.3" textAnchor="middle">
            {agentInitial(node.name)}
          </text>
        </g>
      );
    case "team":
      return (
        <g>
          <rect className="graph-team-mark" x="-13" y="-13" width="26" height="26" rx="6" />
          <text className="graph-initial" y="4.3" textAnchor="middle">
            {agentInitial(node.name)}
          </text>
        </g>
      );
    case "project":
      return <FolderGit2 className="graph-icon" x={-9} y={-9} width={18} height={18} strokeWidth={1.75} aria-hidden="true" />;
    case "task":
      return <ListTodo className="graph-icon" x={-9} y={-9} width={18} height={18} strokeWidth={1.75} aria-hidden="true" />;
    case "company":
      return (
        <g className="graph-peaks" transform="translate(-11 -12)">
          <path d="M1 18 7.5 6.5l3.5 6L14.5 5 21 18" />
        </g>
      );
  }
}
