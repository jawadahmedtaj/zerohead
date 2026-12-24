import { useId, useRef, useState, type FormEvent } from "react";
import type { AdapterKind } from "../../api/types";
import { formatErrorMessage } from "../../lib/errors";
import { ADAPTER_LABELS } from "../../lib/format";
import { UnifiedModelSelector } from "../model/UnifiedModelSelector";
import { Sheet, SheetStub } from "../Sheet";
import { ControlRow, PickRow } from "../ticket";
import { Button, Field, Input, Textarea } from "../ui";
import { GoTo } from "./GoTo";
import type { BotTool, Go, Loadable, NewBot } from "./types";

export interface NewBotSheetProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  /** The connected tools, the one to start with first. */
  tools: Loadable<BotTool>;
  onRetryTools?: () => void;
  /** Settings → Agent tools. */
  agentTools: Go;
  /** Resolves when the bot exists, and the screen opens its chat. A rejection is said in the sheet. */
  onCreate: (bot: NewBot) => Promise<void>;
}

/**
 * A new bot in one small sheet: its name, what it does, and which tool and model (plan 51 §3). What
 * was typed stays when it is closed by accident, until a bot was made of it.
 */
export function NewBotSheet({ open, onOpenChange, tools, onRetryTools, agentTools, onCreate }: NewBotSheetProps) {
  const id = useId();
  const [name, setName] = useState("");
  const [what, setWhat] = useState("");
  const [picked, setPicked] = useState<AdapterKind | null>(null);
  // Each tool has its own models, so the choice is kept with the tool it was made for.
  const [model, setModel] = useState<{ harness: AdapterKind; id: string } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  // One press makes one bot: `busy` arrives a render late.
  const sending = useRef(false);

  const list = typeof tools === "string" ? [] : tools;
  const tool = list.find((choice) => choice.harness === picked) ?? list[0];
  const modelId = tool && model?.harness === tool.harness ? model.id : "";
  const none = typeof tools !== "string" && tools.length === 0;

  async function create(event: FormEvent) {
    event.preventDefault();
    if (sending.current || !tool) return;
    if (!name.trim() || !what.trim()) {
      setError(name.trim() ? "Say what the bot should do." : "Give the bot a name.");
      return;
    }
    sending.current = true;
    setBusy(true);
    setError(null);
    try {
      await onCreate({ name: name.trim(), what: what.trim(), harness: tool.harness, model: modelId || null });
      setName("");
      setWhat("");
      setPicked(null);
      setModel(null);
      onOpenChange(false);
    } catch (err) {
      setError(formatErrorMessage(err, "The bot could not be made."));
    } finally {
      sending.current = false;
      setBusy(false);
    }
  }

  function change(next: boolean) {
    setError(null);
    onOpenChange(next);
  }

  const cancel = (
    <Button variant="ghost" onClick={() => change(false)} disabled={busy}>
      Cancel
    </Button>
  );

  return (
    <Sheet open={open} busy={busy} onOpenChange={change} title="New bot">
      {none ? (
        <>
          <p className="tk-say">
            No tool is connected on this computer yet. A bot answers with a tool such as Claude Code or
            Codex, so connect one first.
          </p>
          <SheetStub out={cancel}>
            <GoTo go={agentTools} className="btn btn-main">Open Agent tools</GoTo>
          </SheetStub>
        </>
      ) : (
        <form id={id} onSubmit={create} noValidate>
          <Field label="Name" htmlFor={`${id}-name`}>
            <Input
              id={`${id}-name`}
              autoFocus
              autoComplete="off"
              required
              value={name}
              onChange={(event) => setName(event.target.value)}
              disabled={busy}
            />
          </Field>
          <Field label="What should it do?" htmlFor={`${id}-what`}>
            <Textarea
              id={`${id}-what`}
              rows={2}
              required
              value={what}
              onChange={(event) => setWhat(event.target.value)}
              disabled={busy}
            />
          </Field>
          {tool ? (
            <>
              <PickRow
                label="Runs on"
                value={tool.harness}
                onChange={(event) => setPicked(event.target.value as AdapterKind)}
                disabled={busy}
              >
                {list.map((choice) => (
                  <option key={choice.harness} value={choice.harness}>
                    {choice.label ?? ADAPTER_LABELS[choice.harness]}
                  </option>
                ))}
              </PickRow>
              <div className="tk-choice">
                <ControlRow label="Model" htmlFor={`${id}-model`}>
                  <UnifiedModelSelector
                    id={`${id}-model`}
                    label="Model"
                    harness={tool.harness}
                    models={tool.models}
                    onRefresh={tool.onRefresh}
                    refreshing={tool.refreshing}
                    value={modelId}
                    align="end"
                    disabled={busy}
                    onSelect={(choice) => setModel({ harness: tool.harness, id: choice.modelId })}
                  />
                </ControlRow>
              </div>
            </>
          ) : tools === "failed" ? (
            <p className="tk-note" role="alert">
              Your tools could not be checked.{" "}
              {onRetryTools ? (
                <button type="button" className="tk-link" onClick={onRetryTools}>Try again</button>
              ) : null}
            </p>
          ) : (
            <p className="tk-note" role="status">Checking your tools…</p>
          )}
          <SheetStub out={cancel} error={error}>
            <Button type="submit" form={id} variant="primary" disabled={busy || !tool}>
              {busy ? "Creating…" : "Create bot"}
            </Button>
          </SheetStub>
        </form>
      )}
    </Sheet>
  );
}
