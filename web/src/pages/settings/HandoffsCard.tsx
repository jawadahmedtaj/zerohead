import { Handshake } from "lucide-react";
import { useEffect, useId, useRef, useState } from "react";
import { ConfirmSheet } from "../../components/ConfirmSheet";
import { Button, Card, InlineAlert } from "../../components/ui";
import { useConfigureHandoffs, useHandoffSettings, useRevokeHandoffPair } from "../../api/handoffs";
import { useKnownAgents } from "../../api/hooks";
import { useApi } from "../../api/provider";
import { hasHandoffs } from "../../api/serverInfo";
import { isApiError, type HandoffMode, type HandoffPair, type HandoffSettings } from "../../api/types";
import { formatErrorMessage } from "../../lib/errors";
import { agentDisplayName } from "../../lib/team";
import "./handoffs-card.css";

export type { HandoffMode, HandoffPair, HandoffSettings };

export interface HandoffsCardProps {
  settings: Omit<HandoffSettings, "held"> | "loading" | "failed";
  onRetry?: () => void;
  /** An agent's name, also of an archived one ("Bo, archived"). */
  nameOf: (agentId: string) => string;
  /** Results that came back while it is paused and wait for the owner to resume. */
  held?: number;
  /** Each sends one change and resolves when it is saved. A rejection is said on the card. */
  onMode: (mode: HandoffMode) => Promise<unknown>;
  onPaused: (paused: boolean) => Promise<unknown>;
  onRemove: (pair: HandoffPair) => Promise<unknown>;
}

const MODES: { mode: HandoffMode; label: string; detail: string }[] = [
  { mode: "off", label: "Off", detail: "Agents do not ask each other for work." },
  {
    mode: "team",
    label: "Its team",
    detail:
      "An agent may ask the agents below it and in its own team. Before it asks any other agent, you are asked.",
  },
  { mode: "company", label: "Anyone in the company", detail: "An agent may ask any other agent, and you are not asked." },
];

/**
 * Settings: whether agents ask each other for work, which pairs may always, and the one switch that
 * stops all of it (plan 51 §5, "Who may ask whom"). Chats calls them bots, Settings agents.
 */
export function HandoffsCard({ settings, onRetry, nameOf, held = 0, onMode, onPaused, onRemove }: HandoffsCardProps) {
  const id = useId();
  const [busy, setBusy] = useState<"mode" | "paused" | null>(null);
  /** What was chosen, until it is saved or was refused. */
  const [wanted, setWanted] = useState<HandoffMode | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [removing, setRemoving] = useState<HandoffPair | null>(null);
  // `busy` arrives a render late, and one press sends one change.
  const going = useRef(false);
  const heading = useRef<HTMLHeadingElement>(null);
  /** How many pairs there were before one was removed. */
  const before = useRef(0);

  async function send(what: "mode" | "paused", work: () => Promise<unknown>) {
    if (going.current) return;
    going.current = true;
    setBusy(what);
    setError(null);
    try {
      await work();
    } catch (err) {
      setError(formatErrorMessage(err, "Could not save the setting."));
    } finally {
      going.current = false;
      setBusy(null);
      setWanted(null);
    }
  }

  const ready = typeof settings === "string" ? null : settings;
  const mode = wanted ?? ready?.mode;

  // The button that opened the question goes with its line, so the focus goes to the list's name.
  const pairs = ready?.pairs.length;
  useEffect(() => {
    if (removing || pairs === undefined || pairs >= before.current) return;
    before.current = 0;
    // After the dialog has given the focus back to a button that may be gone.
    const timer = setTimeout(() => {
      if (document.activeElement === document.body) heading.current?.focus({ preventScroll: true });
    });
    return () => clearTimeout(timer);
  }, [pairs, removing]);

  const removed = removing && { from: nameOf(removing.from_id), to: nameOf(removing.to_id) };

  return (
    <Card id="handoffs" className="space-y-3 p-4" data-testid="handoffs-card">
      <h2 className="flex items-center gap-2 text-sm font-semibold text-[var(--text)]">
        <Handshake className="h-4 w-4 text-[var(--text-muted)]" aria-hidden="true" />
        Agents that ask each other
      </h2>
      {settings === "loading" ? (
        <p role="status" className="text-sm text-[var(--text-muted)]">Loading…</p>
      ) : !ready ? (
        <div role="alert" className="space-y-2 text-sm text-[var(--text)]">
          <p>This setting could not be loaded.</p>
          {onRetry ? <Button size="sm" onClick={onRetry}>Try again</Button> : null}
        </div>
      ) : (
        <>
          <p className="text-sm text-[var(--text-secondary)]">
            An agent can give another one work and get the result back. Whom may it ask without your yes?
          </p>
          {error ? <InlineAlert className="text-sm">{error}</InlineAlert> : null}
          <div className="handoffs-modes" role="radiogroup" aria-label="Whom an agent may ask">
            {MODES.map((option) => (
              <label key={option.mode} className="handoffs-mode">
                <input
                  type="radio"
                  name={`${id}-mode`}
                  aria-labelledby={`${id}-${option.mode}-name`}
                  aria-describedby={`${id}-${option.mode}`}
                  checked={mode === option.mode}
                  aria-disabled={busy !== null || undefined}
                  onChange={() => {
                    if (going.current) return;
                    setWanted(option.mode);
                    void send("mode", () => onMode(option.mode));
                  }}
                />
                <span>
                  <span id={`${id}-${option.mode}-name`} className="handoffs-name">{option.label}</span>
                  <span id={`${id}-${option.mode}`} className="handoffs-small">{option.detail}</span>
                </span>
              </label>
            ))}
          </div>
          <p className="handoffs-small">
            You are always asked before work goes to your own script or web service, when an agent with low trust
            asks, and for an agent that works on its own. Whatever you choose, an outside action through zerohead in such work waits for your
            approval.
          </p>

          <div className="handoffs-part">
            <h3 id={`${id}-pairs`} ref={heading} tabIndex={-1}>Always allowed</h3>
            {ready.pairs.length === 0 ? (
              <p className="handoffs-small">Nobody yet. An agent is added when you answer its question with Always allow.</p>
            ) : (
              <>
                {ready.mode === "off" ? (
                  <p className="handoffs-small">These do not count while this is off.</p>
                ) : null}
                <ul aria-labelledby={`${id}-pairs`}>
                  {ready.pairs.map((pair) => {
                    const [from, to] = [nameOf(pair.from_id), nameOf(pair.to_id)];
                    return (
                      <li key={`${pair.from_id} ${pair.to_id}`}>
                        <span><bdi>{from}</bdi> may ask <bdi>{to}</bdi></span>
                        <Button size="sm" variant="ghost" aria-label={`Remove: ${from} may ask ${to}`} onClick={() => setRemoving(pair)}>
                          Remove
                        </Button>
                      </li>
                    );
                  })}
                </ul>
              </>
            )}
          </div>

          <div className="handoffs-part handoffs-pause">
            <div>
              <h3>{ready.paused ? "Paused" : "Pause all"}</h3>
              <p className="handoffs-small" role="status">
                {ready.paused
                  ? `No agent asks another one now. Work that was under way goes on to its end. ${heldWords(held)}`
                  : "No agent can ask another one. Work under way goes on to its end, and its results wait until you resume."}
              </p>
            </div>
            <Button size="sm" aria-disabled={busy !== null || undefined} onClick={() => void send("paused", () => onPaused(!ready.paused))}>
              {ready.paused ? "Resume" : "Pause all"}
            </Button>
          </div>
        </>
      )}
      <ConfirmSheet
        open={removing !== null}
        title={`Ask you again before ${removed?.from ?? ""} asks ${removed?.to ?? ""}?`}
        body={`${removed?.from ?? ""} may no longer ask ${removed?.to ?? ""} by itself. Work that was started already goes on.`}
        action="Remove"
        calm
        onClose={() => {
          before.current = 0;
          setRemoving(null);
        }}
        onConfirm={async () => {
          before.current = pairs ?? 0;
          await onRemove(removing!);
          setRemoving(null);
        }}
      />
    </Card>
  );
}

const heldWords = (held: number) =>
  held === 0 ? "Its results wait until you resume." : held === 1 ? "1 result waits for you to resume." : `${held} results wait for you to resume.`;

/** Somebody changed it meanwhile. What is on the screen is new then, and nothing was sent. */
const saved = (work: Promise<unknown>) =>
  work.catch((error: unknown) => {
    if (isApiError(error) && error.code === "conflict") {
      throw new Error("This was changed on another device. You see it as it is now. Choose again if you still want to.");
    }
    throw error;
  });

/** The card with the company's own setting, from API level 78. */
export function CompanyHandoffsCard() {
  const { activeCompanyId, connection } = useApi();
  const supported = hasHandoffs(connection.server);
  const query = useHandoffSettings(activeCompanyId);
  const known = useKnownAgents(supported ? activeCompanyId : null).data;
  const configure = useConfigureHandoffs();
  const revoke = useRevokeHandoffPair();
  if (!supported || !activeCompanyId) return null;
  const { data } = query;
  const company_id = activeCompanyId;
  // Every change says which state it was chosen from.
  const from = () => ({ company_id, expected_revision: data?.revision ?? 0 });
  return (
    <HandoffsCard
      settings={data ?? (query.isError ? "failed" : "loading")}
      held={data?.held}
      onRetry={() => void query.refetch()}
      nameOf={(id) => {
        const agent = known?.find((one) => one.id === id);
        return agent ? agentDisplayName(agent) : "An agent";
      }}
      onMode={(mode) => saved(configure.mutateAsync({ ...from(), mode }))}
      onPaused={(paused) => saved(configure.mutateAsync({ ...from(), paused }))}
      onRemove={(pair) => saved(revoke.mutateAsync({ ...from(), from_id: pair.from_id, to_id: pair.to_id }))}
    />
  );
}
