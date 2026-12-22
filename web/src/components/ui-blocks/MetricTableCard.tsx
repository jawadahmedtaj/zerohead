import type {
  StandaloneChatUiBlockRecord,
  UiBlockPayload,
  UiBlockRecord,
} from "../../api/types";

type MetricTablePayload = Extract<UiBlockPayload, { kind: "metric_table" }>;

export interface MetricTableCardProps {
  block: UiBlockRecord | StandaloneChatUiBlockRecord;
  payload: MetricTablePayload;
}

export function MetricTableCard({ block, payload }: MetricTableCardProps) {
  return (
    <article
      className="ui-block-card"
      data-kind="metric_table"
      data-status={block.status}
      data-testid={`ui-block-${block.id}`}
    >
      <div className="ui-block-head">
        <h3 className="ui-block-title">{payload.title}</h3>
      </div>

      <div className="ui-block-table-wrap" data-testid={`ui-block-table-wrap-${block.id}`}>
        <table className="ui-block-table">
          <thead>
            <tr>
              {payload.columns.map((col, idx) => (
                <th key={idx} scope="col">
                  {col}
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            {payload.rows.map((row, rowIdx) => (
              <tr key={rowIdx}>
                {payload.columns.map((_, colIdx) => (
                  <td key={colIdx}>{row[colIdx] ?? ""}</td>
                ))}
              </tr>
            ))}
          </tbody>
        </table>
      </div>

      {payload.footnote ? <p className="ui-block-footnote">{payload.footnote}</p> : null}
    </article>
  );
}
