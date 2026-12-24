import { PlugZap } from "lucide-react";
import { Link } from "react-router";
import type { Approval } from "../../api/types";
import {
  EXTERNAL_STATE_TEXT,
  THREAD_STATE_TEXT,
  externalState,
  isThreadWords,
} from "../../lib/connectors";
import { formatTimestamp } from "../../lib/format";
import { memoryPageHref } from "../../lib/memory";
import { useNow } from "../../lib/useNow";
import { useInSheet } from "../sheetSlot";
import { Facts, type Fact } from "../ticket";
import { Card } from "../ui";

/** What kind of request it is, in the app's words. */
export const EXTERNAL_HEADING = "This will call an outside tool";
export const THREAD_HEADING = "This text will leave its thread";

/**
 * What an approval of kind `external_action` will run, so the owner knows exactly: the
 * connector, the tool and the arguments (redacted, cut). All of it is plain text. The
 * approval is good for these arguments only, once.
 */
export function ExternalActionCard({
  approval,
  lead = [],
}: {
  approval: Approval;
  /** In the approve dialog: its first facts, on the same list. */
  lead?: readonly Fact[];
}) {
  const inSheet = useInSheet();
  const now = useNow(true, 30_000);
  const external = approval.external;
  if (!external) return null;
  const state = externalState(approval, now);
  const path = external.source_note_path;
  const sourceNote =
    path?.startsWith("notes/") &&
    path.endsWith(".md") &&
    !/[\p{Cc}\\<>:"|?*]/u.test(path) &&
    path.split("/").every((part) =>
      part && !part.startsWith(".") && !part.endsWith(" ") && !part.endsWith(".")
    );
  const words = isThreadWords(external);
  const stateText = (
    <>
      {state ? (words ? THREAD_STATE_TEXT : EXTERNAL_STATE_TEXT)[state] : null}
      {state === "ready" && external.expires_at != null
        ? ` Good until ${formatTimestamp(external.expires_at)}.`
        : null}
    </>
  );
  if (words) {
    const to = `${external.connector_name.charAt(0).toUpperCase()}${external.connector_name.slice(1)}`;
    const once = "Only this text is sent, once. What else is said in the thread stays in it.";
    if (inSheet) {
      return (
        <div data-testid="external-action">
          <Facts facts={[...lead, { label: "Goes to", value: to }]} />
          <div className="tk-part">
            <h3 className="tk-part-title">The whole text</h3>
            <pre data-testid="external-arguments" className="tk-quote">
              {external.arguments_summary}
            </pre>
          </div>
          {state ? <p className="tk-note">{stateText}</p> : null}
          <p className="tk-note">{once}</p>
        </div>
      );
    }
    return (
      <div data-testid="external-action">
        <Card className="space-y-3 p-4">
          <h2 className="text-sm font-semibold text-[var(--text)]">{THREAD_HEADING}</h2>
          <p className="text-sm break-words text-[var(--text)]">Goes to {to}</p>
          <pre
            data-testid="external-arguments"
            className="text-sm break-words whitespace-pre-wrap text-[var(--text)]"
          >
            {external.arguments_summary}
          </pre>
          <p className="text-xs text-[var(--text-secondary)]">{stateText}</p>
          <p className="text-xs text-[var(--text-muted)]">{once}</p>
        </Card>
      </div>
    );
  }
  if (inSheet) {
    const facts: Fact[] = [
      ...lead,
      { label: "Connector", value: external.connector_name },
      { label: "Tool", value: <span className="font-mono text-[13px]">{external.tool}</span> },
    ];
    if (path && sourceNote) {
      facts.push({
        label: "Source note",
        value: (
          <Link className="tk-link" to={memoryPageHref(path)}>
            {path}
          </Link>
        ),
      });
    }
    facts.push({ label: "Counts for", value: "This one call, once" });
    return (
      <div data-testid="external-action">
        <Facts facts={facts} />
        <div className="tk-part">
          <h3 className="tk-part-title">
            Arguments, as the agent gave them (secrets removed, long values cut)
          </h3>
          <pre data-testid="external-arguments" className="tk-quote">
            {external.arguments_summary || "(no arguments)"}
          </pre>
        </div>
        {state ? <p className="tk-note">{stateText}</p> : null}
        <p className="tk-note">
          Approving lets this one call run, once, with exactly these arguments. A call with any
          other arguments needs a new approval.
        </p>
      </div>
    );
  }
  return (
    <div data-testid="external-action">
    <Card className="space-y-3 border-[var(--accent)]/40 p-4">
      <h2 className="flex items-center gap-2 text-sm font-semibold text-[var(--text)]">
        <PlugZap className="h-4 w-4 text-[var(--accent)]" aria-hidden="true" />
        {EXTERNAL_HEADING}
      </h2>
      <dl className="grid grid-cols-1 gap-3 text-sm sm:grid-cols-2">
        <div>
          <dt className="text-xs text-[var(--text-muted)]">Connector</dt>
          <dd className="mt-0.5 font-medium break-words text-[var(--text)]">
            {external.connector_name}
          </dd>
        </div>
        <div>
          <dt className="text-xs text-[var(--text-muted)]">Tool</dt>
          <dd className="mt-0.5 font-mono font-medium break-all text-[var(--text)]">
            {external.tool}
          </dd>
        </div>
        {path && sourceNote && (
          <div className="border-t border-[var(--border)] pt-3 sm:col-span-2">
            <dt className="text-xs text-[var(--text-muted)]">Source note</dt>
            <dd className="mt-0.5 break-all">
              <Link
                className="inline-flex min-h-11 items-center text-[var(--text)] underline underline-offset-2 sm:min-h-0"
                to={memoryPageHref(path)}
              >
                {path}
              </Link>
            </dd>
          </div>
        )}
      </dl>
      <div>
        <h3 className="mb-1 text-xs text-[var(--text-muted)]">
          Arguments, as the agent gave them (secrets removed, long values cut)
        </h3>
        <pre
          data-testid="external-arguments"
          className="max-h-60 overflow-auto rounded-lg border border-[var(--border)] bg-[var(--surface-subtle)] p-2.5 text-xs break-words whitespace-pre-wrap text-[var(--text)]"
        >
          {external.arguments_summary || "(no arguments)"}
        </pre>
      </div>
      <p className="text-xs text-[var(--text-secondary)]">
        {stateText}
      </p>
      <p className="text-xs text-[var(--text-muted)]">
        Approving lets this one call run, once, with exactly these arguments. A call with
        any other arguments needs a new approval.
      </p>
    </Card>
    </div>
  );
}
