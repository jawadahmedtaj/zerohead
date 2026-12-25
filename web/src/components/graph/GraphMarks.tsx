import type { LinkKind } from "../../lib/companyGraph";

/**
 * Subtle directional arrowhead rendered at the target perimeter of a link (shown on
 * spotlighted links and in the Filters key). Distinct link kinds also carry subtle dash
 * patterns in CSS so they remain distinguishable without relying on colour alone.
 */
export function LinkArrow({ x, y, angle }: { x: number; y: number; angle: number }) {
  return (
    <path
      className="graph-end"
      d="M-6.5 -3.2L0 0L-6.5 3.2"
      transform={`translate(${x} ${y}) rotate(${angle})`}
    />
  );
}

/** A link as the Filters key shows it: source on the left, target on the right. */
export function LinkSample({ kind }: { kind: LinkKind }) {
  return (
    <svg className="graph-sample" width="44" height="14" viewBox="0 0 44 14" aria-hidden="true">
      <g className="graph-link" data-kind={kind} data-state="near">
        <path className="graph-line" d="M2 7H40" />
        <LinkArrow x={40} y={7} angle={0} />
      </g>
    </svg>
  );
}
