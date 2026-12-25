import { useQueryClient } from "@tanstack/react-query";
import { useEffect, useId, useRef, useState, type FormEvent } from "react";
import { Link, useNavigate } from "react-router";
import { queryKeys } from "../api/events";
import { useCreateAgent, useCreateCompany, useHarnesses } from "../api/hooks";
import { useApi } from "../api/provider";
import type { CompanyId } from "../api/types";
import { chatPath } from "../lib/botChats/address";
import { newBotParams } from "../lib/botChats/newBot";
import { formatErrorMessage } from "../lib/errors";
import { changeFirstStart, computerKey, endFirstStart, setStarting, useFirstStart } from "../lib/firstStart";
import { ADAPTER_LABELS } from "../lib/format";
import { AGENT_TOOLS_PATH } from "../lib/harness";
import { SheetStub } from "./Sheet";
import { TicketPage } from "./TicketPage";
import { Button, Field, Input, Textarea } from "./ui";

/**
 * With no company yet (`plan/51` §3): the bot's name, what it should help with, and the company's
 * name. One press makes both and opens the chat. The bot does not introduce itself, so nothing runs
 * until the owner writes.
 */
export function FirstStartForm() {
  const id = useId();
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const { client, activeRemoteId, setActiveCompanyId } = useApi();
  const start = useFirstStart();
  const harnesses = useHarnesses();
  const createCompany = useCreateCompany();
  const createAgent = useCreateAgent();
  const [error, setError] = useState<string | null>(null);
  const [working, setWorking] = useState(false);
  // One press makes one company: `working` arrives a render late.
  const sending = useRef(false);
  const alive = useRef(true);
  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
    };
  }, []);

  const tool = harnesses.data?.find((one) => one.state === "connected");
  const none = harnesses.data !== undefined && !tool;
  const made = start.company_id !== undefined;

  async function makeCompany(name: string): Promise<CompanyId> {
    // Asked each time: the answer of an earlier press may have been lost after the company was made.
    const { companies } = await client.rpc("companies.list");
    const known = companies.find((one) => one.id === start.company_id) ?? (start.tried ? companies.find((one) => one.name === start.tried) : undefined);
    if (known) {
      // The app's own list may not have heard of it either.
      queryClient.setQueryData(queryKeys.companies(), companies);
      return known.id;
    }
    changeFirstStart({ tried: name, company_id: undefined });
    return (await createCompany.mutateAsync({ name })).id;
  }

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (sending.current || !tool) return;
    const name = start.name.trim();
    const what = start.what.trim();
    const company = start.company.trim();
    if (!name || !what || !company) {
      setError(!name ? "Give the bot a name." : !what ? "Say what it should help with." : "Give the company a name.");
      return;
    }
    sending.current = true;
    setWorking(true);
    setError(null);
    changeFirstStart({ owner: computerKey(activeRemoteId) });
    setStarting(true);
    try {
      const companyId = await makeCompany(company);
      changeFirstStart({ company_id: companyId });
      // The company is this start's own, so a bot in it is the one an earlier press made.
      const { agents } = await client.rpc("agents.list", { company_id: companyId });
      const bot = agents[0] ?? (await createAgent.mutateAsync(newBotParams(companyId, { name, what, harness: tool.harness, model: null })));
      setActiveCompanyId(companyId);
      if (alive.current) void navigate(chatPath({ agentId: bot.id }), { replace: true, state: { focusBox: true } });
      endFirstStart();
    } catch (err) {
      setStarting(false);
      sending.current = false;
      setWorking(false);
      setError(formatErrorMessage(err, "The bot could not be made."));
    }
  }

  return (
    <TicketPage title="Start with one bot" lead="It gets its own chat, files and memory. You can add more bots later.">
      {none ? (
        <div className="first-tool" role="status">
          <p>
            Connect a tool first. A bot answers with a tool on this computer, such as Claude Code or Codex. What you
            write here is kept.
          </p>
          <Link to={AGENT_TOOLS_PATH} className="btn btn-main">Open Agent tools</Link>
        </div>
      ) : null}
      <form id={id} onSubmit={submit} noValidate>
        <Field label="Bot’s name" htmlFor={`${id}-name`}>
          <Input
            id={`${id}-name`}
            autoFocus={!none}
            autoComplete="off"
            required
            value={start.name}
            onChange={(event) => changeFirstStart({ name: event.target.value })}
            disabled={working}
          />
        </Field>
        <Field label="What should it help with?" htmlFor={`${id}-what`}>
          <Textarea
            id={`${id}-what`}
            rows={2}
            required
            value={start.what}
            onChange={(event) => changeFirstStart({ what: event.target.value })}
            disabled={working}
          />
        </Field>
        <Field label="Company name" htmlFor={`${id}-company`} hint={made ? "It is made already. Only the bot is missing." : undefined}>
          <Input
            id={`${id}-company`}
            autoComplete="off"
            required
            value={start.company}
            onChange={(event) => changeFirstStart({ company: event.target.value })}
            disabled={working || made}
          />
        </Field>
        {tool ? (
          <p className="tk-note">It answers with {ADAPTER_LABELS[tool.harness]}. Nothing runs until you write.</p>
        ) : harnesses.isError ? (
          <p className="tk-note" role="alert">
            Your tools could not be checked.{" "}
            <button type="button" className="tk-link" onClick={() => void harnesses.refetch()}>Try again</button>
          </p>
        ) : none ? null : (
          <p className="tk-note" role="status">Checking your tools…</p>
        )}
        <SheetStub
          error={error}
          out={
            made && !working ? (
              <Button variant="ghost" onClick={endFirstStart}>Go on without a bot</Button>
            ) : undefined
          }
        >
          <Button type="submit" form={id} variant={none ? "secondary" : "primary"} disabled={working || !tool}>
            {working ? "Starting…" : "Start chatting"}
          </Button>
        </SheetStub>
      </form>
    </TicketPage>
  );
}
