import { useState } from "react";
import { Check, Pencil, X } from "lucide-react";
import { useUpdateConnector } from "../../api/hooks";
import type { CompanyId, Connector } from "../../api/types";
import { formatErrorMessage } from "../../lib/errors";

/** A connector's name as its page's title, with the pencil that changes it. */
export function ConnectorNameHeading({
  companyId,
  connector,
  onError,
  className = "text-lg font-semibold break-words text-[var(--text)]",
}: {
  companyId: CompanyId;
  connector: Connector;
  onError: (message: string | null) => void;
  className?: string;
}) {
  const update = useUpdateConnector();
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState(connector.name);

  function start() {
    onError(null);
    setDraft(connector.name);
    setEditing(true);
  }

  function cancel() {
    setEditing(false);
    setDraft(connector.name);
    onError(null);
  }

  async function save(e: React.FormEvent) {
    e.preventDefault();
    const trimmed = draft.trim();
    if (!trimmed) {
      onError("Name cannot be empty.");
      return;
    }
    if (trimmed === connector.name) {
      cancel();
      return;
    }
    onError(null);
    try {
      await update.mutateAsync({
        company_id: companyId,
        connector_id: connector.id,
        name: trimmed,
      });
      setEditing(false);
    } catch (err) {
      onError(formatErrorMessage(err, "Could not rename the connector."));
    }
  }

  if (editing) {
    return (
      <form className="flex min-w-0 items-center gap-1.5" onSubmit={(e) => void save(e)}>
        <input
          aria-label="Connector name"
          value={draft}
          onChange={(e) => setDraft(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Escape") {
              e.preventDefault();
              cancel();
            }
          }}
          autoFocus
          maxLength={120}
          disabled={update.isPending}
          className="h-8 min-w-[12rem] rounded-md border border-[var(--border)] bg-[var(--page)] px-2.5 text-base font-semibold text-[var(--text)] focus:outline-none focus:ring-1 focus:ring-[var(--accent)]"
        />
        <button
          type="submit"
          aria-label="Save name"
          disabled={update.isPending}
          className="flex h-8 w-8 shrink-0 items-center justify-center rounded-md text-[var(--success)] hover:bg-[var(--surface-hover)] cursor-pointer"
        >
          <Check className="h-4 w-4" aria-hidden="true" />
        </button>
        <button
          type="button"
          aria-label="Cancel rename"
          disabled={update.isPending}
          onClick={cancel}
          className="flex h-8 w-8 shrink-0 items-center justify-center rounded-md text-[var(--text-muted)] hover:bg-[var(--surface-hover)] cursor-pointer"
        >
          <X className="h-4 w-4" aria-hidden="true" />
        </button>
      </form>
    );
  }

  return (
    <div className="flex min-w-0 items-center gap-1.5">
      <h1 className={className}>{connector.name}</h1>
      <button
        type="button"
        aria-label="Rename connector"
        title="Rename connector"
        onClick={start}
        className="flex h-11 w-11 sm:h-7 sm:w-7 shrink-0 items-center justify-center rounded-md text-[var(--text-muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--text)] cursor-pointer"
      >
        <Pencil className="h-3.5 w-3.5" aria-hidden="true" />
      </button>
    </div>
  );
}
