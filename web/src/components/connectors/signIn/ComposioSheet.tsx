import { useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { Link } from "react-router";
import { ExternalLink } from "lucide-react";
import { queryKeys } from "../../../api/events";
import {
  useCompanySettings,
  useComposioCliInstall,
  useComposioCliLogin,
  useComposioCliStatus,
  useComposioStatus,
  useComposioToolkits,
  useConnectComposio,
  useConnectors,
} from "../../../api/hooks";
import { useApi } from "../../../api/provider";
import type { CompanyId, Connector, ConnectorId } from "../../../api/types";
import { startingRule } from "../../../lib/appSignIn";
import { canChangeComposioKey, toolkitNeedsApiKey, type ComposioApp } from "../../../lib/composio";
import { formatErrorMessage } from "../../../lib/errors";
import { COMPOSIO_SETTINGS_PATH } from "../../../lib/settings";
import { ComposioApiKeyFields } from "../AddConnectorForm";
import { Sheet, SheetStub } from "../../Sheet";
import { Button } from "../../ui";
import { ConnectedFacts, PageLink } from "./SignInSheet";
import { useKeepFocus } from "./useKeepFocus";
import "./signIn.css";

/** Whether apps can be connected through Composio now, however it was set up. */
export function useComposioReady(): boolean | undefined {
  const status = useComposioStatus();
  const cli = useComposioCliStatus();
  if (status.data?.key.set) return true;
  if (cli.data?.phase === "signed_in" && cli.data.calls === "cli") return true;
  return status.data && (cli.data || cli.isError) ? false : undefined;
}

/**
 * The dialog of an app that goes through Composio, the second choice (`plan/52` §3). It says so
 * before anything is sent, and when Composio is not set up it does that first, in place, so the
 * owner is back at the app he pressed.
 */
export function ComposioSheet({
  companyId,
  app,
  onClose,
}: {
  companyId: CompanyId;
  app: ComposioApp;
  onClose: () => void;
}) {
  const ready = useComposioReady();
  const { connection } = useApi();
  const toolkits = useComposioToolkits(app.slug, ready === true);
  const toolkit = toolkits.data?.find((t) => t.slug === app.slug);
  const connectors = useConnectors(companyId);
  const connect = useConnectComposio();
  const queryClient = useQueryClient();
  const settings = useCompanySettings(companyId).data;
  const [made, setMade] = useState<{ id: ConnectorId; url: string | null } | null>(null);
  const [pressed, setPressed] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const sending = useRef(false);

  const name = app.name;
  const connector = connectors.data?.find((c) => c.id === made?.id);
  const status = connector?.composio?.account_status;
  const connected = connector !== undefined && status === "active";
  const failed = made !== null && !connected && (status === "failed" || status === "expired" || status === "disconnected");
  // One that was never finished is used again, instead of leaving a second one behind.
  const unfinished = connectors.data?.find(
    (c) => c.composio?.toolkit === app.slug && c.composio.account_status !== "active",
  );

  async function begin() {
    if (sending.current) return;
    sending.current = true;
    setProblem(null);
    setPressed(false);
    try {
      const reuse = made?.id ?? unfinished?.id;
      const answer = await connect.mutateAsync({
        company_id: companyId,
        toolkit: app.slug,
        name,
        ...(reuse ? { connector_id: reuse } : {}),
      });
      // Before the list is read again, so an old "not finished" is not taken for this one's.
      queryClient.setQueryData<Connector[]>(queryKeys.connectors(companyId), (list) => [
        ...(list ?? []).filter((c) => c.id !== answer.connector.id),
        answer.connector,
      ]);
      setMade({ id: answer.connector.id, url: answer.redirect_url ?? null });
    } catch (error) {
      setProblem(formatErrorMessage(error, `Could not connect ${name}.`));
    } finally {
      sending.current = false;
    }
  }

  useKeepFocus([ready, toolkits.isLoading, connected, failed, pressed, made?.url].join());
  const active = connectors.data?.filter((c) => c.composio?.toolkit === app.slug && c.composio.account_status === "active") ?? [];
  // The computer keeps one connection of its own for an app here, and signs in to that one again.
  const replaces = active.some((c) => !c.composio!.imported);

  const close = (
    <Button variant="ghost" onClick={onClose}>
      {pressed ? "Close" : "Cancel"}
    </Button>
  );
  const passes = (
    <p className="tk-say">
      {name} goes through Composio, another company. What your bots read and write in {name} passes through it.
      {replaces
        ? ` ${name} is connected already. The account you sign in to now takes the place of the one it has.`
        : active.length > 0
          ? ` ${name} is connected already. This adds another account.`
          : ""}
    </p>
  );

  let body;
  if (connected) {
    body = (
      <>
        <p className="tk-say">
          {startingRule(connector, settings)}{" "}
          <Link to={`/connectors/${connector.id}`} className="tk-link" onClick={onClose}>
            Change this
          </Link>
        </p>
        <ConnectedFacts companyId={companyId} connector={connector} />
        <SheetStub>
          <Button variant="primary" onClick={onClose}>
            Done
          </Button>
        </SheetStub>
      </>
    );
  } else if (ready === undefined || (ready && toolkits.isLoading)) {
    // What the app asks for is not known yet.
    body = (
      <>
        {passes}
        <SheetStub out={close}>
          <Button variant="primary" disabled aria-busy="true">
            Continue
          </Button>
        </SheetStub>
      </>
    );
  } else if (!ready) {
    body = (
      <>
        {passes}
        <SetUpComposio app={app} close={close} />
      </>
    );
  } else if (toolkit && toolkitNeedsApiKey(toolkit)) {
    body = (
      <>
        {passes}
        <ComposioApiKeyFields
          companyId={companyId}
          toolkit={toolkit}
          onBack={onClose}
          onCreated={(created) => setMade({ id: created.id, url: null })}
        />
      </>
    );
  } else if (made?.url && !failed) {
    body = (
      <>
        <p className="tk-say">
          {pressed
            ? "Go on in the window that opened, and say yes there. This changes by itself."
            : `${name}'s page is ready.`}
        </p>
        <SheetStub out={close}>
          <PageLink main={!pressed} url={made.url} onOpen={() => setTimeout(() => setPressed(true))}>
            {pressed ? "Open the page again" : `Sign in to ${name}`}
          </PageLink>
        </SheetStub>
      </>
    );
  } else {
    body = (
      <>
        {failed ? <p className="tk-say">The sign-in was not finished.</p> : passes}
        {connection.state !== "connected" ? (
          <p className="tk-note" role="status">
            The connection to your computer is lost. This goes on by itself when it is back.
          </p>
        ) : null}
        <SheetStub error={problem} out={close}>
          <Button variant="primary" disabled={connect.isPending} onClick={() => void begin()}>
            {failed || problem ? "Try again" : "Continue"}
          </Button>
        </SheetStub>
      </>
    );
  }

  return (
    <Sheet
      open
      onOpenChange={(next) => !next && onClose()}
      title={connected ? `${name} is connected` : `Connect ${name}`}
      description={connected || made ? undefined : app.description}
    >
      <p role="status" className="sr-only">
        {connected ? `${name} is connected.` : pressed ? `Waiting for you to sign in to ${name} in the other window.` : ""}
      </p>
      {body}
    </Sheet>
  );
}

/** Setting up Composio, one step at a time. When it is done, the dialog goes on with the app. */
function SetUpComposio({ app, close }: { app: ComposioApp; close: React.ReactNode }) {
  const { hosted, isRemote } = useApi();
  const cli = useComposioCliStatus().data;
  const install = useComposioCliInstall();
  const login = useComposioCliLogin();
  const [problem, setProblem] = useState<string | null>(null);
  const sending = useRef(false);
  const settings = useRef<HTMLAnchorElement>(null);
  const installs = cli?.phase === "missing" ? cli.install.command : undefined;
  const byHand =
    !cli?.offered || cli.phase === "unsupported" || cli.phase === "wrong_version" || (cli.phase === "missing" && !installs);
  const here = canChangeComposioKey({ hosted, isRemote });

  // The way out of this dialog is a link here, so it is what Enter opens.
  useEffect(() => {
    if (byHand && here) settings.current?.focus();
  }, [byHand, here]);

  useKeepFocus(`${cli?.phase}`);

  async function run(step: () => Promise<unknown>, words: string) {
    if (sending.current) return;
    sending.current = true;
    setProblem(null);
    try {
      await step();
    } catch (error) {
      setProblem(formatErrorMessage(error, words));
    } finally {
      sending.current = false;
    }
  }

  if (!here) {
    return (
      <>
        <p className="tk-say app-why">
          Composio has to be set up once, on the computer that runs zerohead. Press {app.name} there, then come back here.
        </p>
        <SheetStub out={close} />
      </>
    );
  }
  if (byHand) {
    return (
      <>
        <p className="tk-say app-why">Composio has to be set up once, in Settings. You come back here after it.</p>
        <SheetStub out={close}>
          <Link
            ref={settings}
            to={COMPOSIO_SETTINGS_PATH}
            state={{ back: { to: `/connectors?app=composio:${app.slug}`, name: app.name } }}
            className="btn btn-main"
          >
            Set up Composio
          </Link>
        </SheetStub>
      </>
    );
  }
  const said = problem ?? cli.error ?? (cli.phase === "missing" ? cli.install.error : undefined);
  if (cli.phase === "missing" || cli.phase === "installing") {
    const going = cli.phase === "installing" || install.isPending;
    return (
      <>
        <p className="tk-say app-why">First, a small program from Composio is installed on the computer that runs zerohead.</p>
        {installs ? (
          <details className="app-setup-command">
            <summary>What will be run</summary>
            <code>{installs}</code>
          </details>
        ) : null}
        <SheetStub error={said} out={close}>
          <Button
            variant="primary"
            disabled={going}
            onClick={() => void run(() => install.mutateAsync({ confirm: installs ?? "" }), "Could not install it.")}
          >
            {going ? "Installing…" : "Install it"}
          </Button>
        </SheetStub>
      </>
    );
  }
  return (
    <>
      <p className="tk-say app-why">
        {cli.phase === "waiting"
          ? `Sign in to Composio in its own window. ${app.name} is next, right here.`
          : `First, sign in to Composio, or make an account there. ${app.name} is next.`}
      </p>
      <SheetStub error={said} out={close}>
        {cli.phase === "waiting" && cli.login_url ? (
          <PageLink main url={cli.login_url}>
            Sign in to Composio
          </PageLink>
        ) : (
          <Button
            variant="primary"
            disabled={login.isPending || cli.phase === "waiting"}
            onClick={() => void run(() => login.mutateAsync(), "Could not start the sign-in.")}
          >
            <ExternalLink aria-hidden="true" />
            {login.isPending || cli.phase === "waiting" ? "Getting the page…" : "Continue"}
          </Button>
        )}
      </SheetStub>
    </>
  );
}
