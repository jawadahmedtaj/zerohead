import { useState } from "react";
import { Check, Circle } from "lucide-react";
import {
  useResolveStandaloneChatUiBlock,
  useToggleUiBlockCheck,
} from "../../api/hooks";
import type {
  StandaloneChatUiBlockRecord,
  UiBlockPayload,
  UiBlockRecord,
} from "../../api/types";
import { formatErrorMessage } from "../../lib/errors";
import type { UiBlockScope } from "./DecisionCard";

type ChecklistPayload = Extract<UiBlockPayload, { kind: "checklist_card" }>;

export interface ChecklistCardProps {
  block: UiBlockRecord | StandaloneChatUiBlockRecord;
  payload: ChecklistPayload;
  scope: UiBlockScope;
}

export function ChecklistCard({ block, payload, scope }: ChecklistCardProps) {
  const toggleCompany = useToggleUiBlockCheck();
  const resolveChat = useResolveStandaloneChatUiBlock();
  const [busyIndex, setBusyIndex] = useState<number | null>(null);
  const [error, setError] = useState<string | null>(null);

  const completed = payload.items.filter((item) => item.checked).length;
  const total = payload.items.length;
  const canToggle = scope.kind !== "old_chat" && payload.interactive && block.status === "active";

  async function handleToggle(index: number, nextChecked: boolean) {
    if (!canToggle || busyIndex !== null) return;
    setBusyIndex(index);
    setError(null);
    try {
      if (scope.kind === "company") {
        await toggleCompany.mutateAsync({
          company_id: scope.companyId,
          block_id: block.id,
          item_index: index,
          checked: nextChecked,
        });
      } else {
        await resolveChat.mutateAsync({
          chat_id: scope.chatId,
          block_id: block.id,
          action: "toggle_check",
          item_index: index,
          checked: nextChecked,
        });
      }
    } catch (err) {
      setError(formatErrorMessage(err, "Could not update checklist item."));
    } finally {
      setBusyIndex(null);
    }
  }

  return (
    <article
      className="ui-block-card"
      data-kind="checklist_card"
      data-status={block.status}
      data-testid={`ui-block-${block.id}`}
    >
      <div className="ui-block-check-head">
        <h3 className="ui-block-title">{payload.title}</h3>
        <span className="ui-block-meta">
          {completed} / {total}
        </span>
      </div>

      <ul className="ui-block-rows">
        {payload.items.map((item, idx) => (
          <li key={idx} className="ui-block-check-item">
            {canToggle ? (
              <label className="ui-block-check-label">
                <input
                  type="checkbox"
                  checked={item.checked}
                  disabled={busyIndex !== null}
                  onChange={(e) => void handleToggle(idx, e.target.checked)}
                />
                <span className="ui-block-check-text">
                  <span
                    className="ui-block-check-title"
                    data-checked={item.checked ? "true" : undefined}
                  >
                    {item.label}
                  </span>
                  {item.note ? <span className="ui-block-row-note">{item.note}</span> : null}
                </span>
              </label>
            ) : (
              <>
                {item.checked ? (
                  <Check className="ui-block-check-icon" aria-label="Checked" />
                ) : (
                  <Circle className="ui-block-check-icon" aria-label="Not checked" />
                )}
                <span className="ui-block-check-text">
                  <span
                    className="ui-block-check-title"
                    data-checked={item.checked ? "true" : undefined}
                  >
                    {item.label}
                  </span>
                  {item.note ? <span className="ui-block-row-note">{item.note}</span> : null}
                </span>
              </>
            )}
          </li>
        ))}
      </ul>

      {error ? (
        <p className="ui-block-error" role="alert">
          {error}
        </p>
      ) : null}
    </article>
  );
}
