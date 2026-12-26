import { useState } from "react";
import { Link } from "react-router";
import { ExternalLink } from "lucide-react";
import { useAgents, useCompanySettings, useConnectorGrants, useConnectors } from "../../../api/hooks";
import type { CompanyId, Connector, ConnectorId } from "../../../api/types";
import { startingRule, whoMayUse } from "../../../lib/appSignIn";
import { capOutsideText } from "../../../lib/connectors";
import { Sheet, SheetStub } from "../../Sheet";
import { Facts } from "../../ticket";
import { Button } from "../../ui";
import { useKeepFocus } from "./useKeepFocus";
import { useSignInFlow, type SignInPhase } from "./useSignInFlow";
import "./signIn.css";

/** A page of another company, as a button. It always opens in a window of its own. */
export function PageLink({
  url,
  main = false,
  onOpen,
  children,
}: {
  url: string;
  main?: boolean;
  onOpen?: () => void;
  children: React.ReactNode;
}) {
  return (
    <a
      href={url}
      target="_blank"
      rel="noopener noreferrer"
      className={main ? "btn btn-main" : "btn btn-plain"}
      onClick={onOpen}
      // The middle button opens it as well, and is no click.
      onAuxClick={(event) => {
        if (event.button === 1) onOpen?.();
      }}
    >
      <ExternalLink aria-hidden="true" />
      {children}
    </a>
  );
}

const clock = (at: number) => new Date(at).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });

/** What a screen reader hears when it changes. The rest of the dialog is read by moving in it. */
function heard(phase: SignInPhase, name: string): string {
  switch (phase.at) {
    case "waiting":
      return `Waiting for you to sign in to ${name} in the other window.`;
    case "connected":
      return `${name} is connected.`;
    case "over":
      return phase.how === "failed" ? "" : overWords(phase, name);
    default:
      return "";
  }
}

function overWords(phase: Extract<SignInPhase, { at: "over" }>, name: string): string {
  if (phase.why) return phase.why;
  switch (phase.how) {
    case "refused":
      return `You said no on ${name}'s page. Nothing changed.`;
    case "ended":
      return "The sign-in was not finished in time.";
    case "failed":
      return "The sign-in did not work. Try again.";
  }
}

export interface SignInSheetProps {
  companyId: CompanyId;
  /** As in the list of apps: `linear`. */
  appId: string;
  /** Said until the list of apps is there. */
  appName: string;
  /** Sign in to this one again, instead of making a new connection. */
  connectorId?: ConnectorId;
  onClose: () => void;
}

/**
 * The dialog of an app zerohead signs in to by itself: what the bots will be able to do and one
 * button. Mount it to open it. Every state after the press comes from the computer, so it also
 * goes on after a reload, in a second window, and when another device finishes it.
 */
export function SignInSheet({ companyId, appId, appName, connectorId, onClose }: SignInSheetProps) {
  const { app, connector, phase, lost, cancelling, press, tryAgain, giveUp } = useSignInFlow({
    companyId,
    appId,
    ...(connectorId ? { connectorId } : {}),
  });
  useKeepFocus(phase.at);
  const [problem, setProblem] = useState<string | null>(null);
  const name = app?.name ?? appName;
  const again = connectorId !== undefined;
  const signedOut = connector?.sign_in?.needs_sign_in !== false;
  const signIn = `Sign in to ${name}`;

  async function stop() {
    setProblem(null);
    try {
      // Finished in the other window just before: then there is something to show.
      if ((await giveUp())?.state !== "connected") onClose();
    } catch {
      setProblem("That did not reach your computer. The sign-in ends by itself in a few minutes.");
    }
  }

  const title =
    phase.at === "connected"
      ? `${name} is connected`
      : phase.at === "over"
        ? again
          ? signedOut
            ? `${name} is still signed out`
            : "Nothing has changed"
          : `${name} is not connected`
        : again
          ? `${signIn} again`
          : signIn;

  return (
    <Sheet open onOpenChange={(next) => !next && onClose()} title={title}>
      <p role="status" className="sr-only">
        {heard(phase, name)}
      </p>
      {phase.at === "connected" ? (
        <Connected companyId={companyId} connectorId={phase.connectorId} again={again} onClose={onClose} />
      ) : (
        <>
          {phase.at === "over" ? (
            phase.how === "failed" ? null : (
              <p className="tk-say">{overWords(phase, name)}</p>
            )
          ) : phase.at === "waiting" ? (
            <>
              <p className="tk-say">Go on in the window that opened, and say yes there. This changes by itself.</p>
              <p className="tk-note">
                zerohead waits until {clock(phase.until)}. You can close this in the meantime.
              </p>
            </>
          ) : again ? (
            <p className="tk-say">
              {signedOut
                ? `Your bots cannot use ${name} until you sign in.`
                : `Do this when ${name} stopped working for your bots, or to give them more or less of it.`}{" "}
              Everything you set for it here stays as it is.
            </p>
          ) : app ? (
            <>
              <div className="tk-part">
                <h3 className="tk-part-title">What your bots will be able to do</h3>
                <ul className="app-can">
                  {app.can.map((line) => (
                    <li key={line}>{line}</li>
                  ))}
                </ul>
              </div>
              {app.note ? <p className="tk-note">{app.note}</p> : null}
              {app.connector_ids.length > 0 ? (
                <p className="tk-note">{name} is connected already. This adds another account.</p>
              ) : null}
            </>
          ) : null}
          {phase.at === "unavailable" ? <p className="tk-say app-why">{phase.why}</p> : null}
          {phase.at === "ready" && phase.elsewhere ? (
            <p className="tk-say app-why">
              This has to be done in a browser on the computer that runs zerohead. Open zerohead there, go to
              Connectors and press {name}
              {!again && (app?.connector_ids.length ?? 0) > 0 ? ", then Add another account" : ""}.
            </p>
          ) : phase.at === "ready" && phase.resumed ? (
            <p className="tk-note">This was started before. You can go on with it here.</p>
          ) : null}
          {lost ? (
            <p className="tk-note" role="status">
              The connection to your computer is lost. This goes on by itself when it is back.
            </p>
          ) : null}
          <Buttons
            phase={phase}
            signIn={signIn}
            cancelling={cancelling}
            problem={problem ?? (phase.at === "over" && phase.how === "failed" ? overWords(phase, name) : null)}
            onPress={press}
            onAgain={() => void tryAgain()}
            onStop={() => void stop()}
            onClose={onClose}
          />
        </>
      )}
    </Sheet>
  );
}

function Buttons({
  phase,
  signIn,
  cancelling,
  problem,
  onPress,
  onAgain,
  onStop,
  onClose,
}: {
  phase: Exclude<SignInPhase, { at: "connected" }>;
  signIn: string;
  cancelling: boolean;
  problem: string | null;
  onPress: () => void;
  onAgain: () => void;
  onStop: () => void;
  onClose: () => void;
}) {
  const close = (
    <Button variant="ghost" onClick={onClose}>
      {phase.at === "loading" || phase.at === "starting" || (phase.at === "ready" && !phase.elsewhere) ? "Cancel" : "Close"}
    </Button>
  );
  switch (phase.at) {
    case "loading":
    case "starting":
      return (
        <SheetStub out={close}>
          <Button variant="primary" disabled aria-busy="true">
            <ExternalLink aria-hidden="true" />
            {signIn}
          </Button>
        </SheetStub>
      );
    case "ready":
      return phase.elsewhere ? (
        <SheetStub out={close}>
          <PageLink url={phase.url} onOpen={onPress}>
            I am on that computer
          </PageLink>
        </SheetStub>
      ) : (
        <SheetStub out={close}>
          <PageLink main url={phase.url} onOpen={onPress}>
            {signIn}
          </PageLink>
        </SheetStub>
      );
    case "waiting":
      return (
        <SheetStub
          error={problem}
          out={
            <Button variant="ghost" disabled={cancelling} onClick={onStop}>
              Cancel sign-in
            </Button>
          }
          more={phase.url ? <PageLink url={phase.url}>Open the page again</PageLink> : null}
        >
          <Button onClick={onClose}>Close</Button>
        </SheetStub>
      );
    case "unavailable":
      return <SheetStub out={close} />;
    case "over":
      return (
        <SheetStub error={problem} out={close}>
          <Button variant="primary" onClick={onAgain}>
            Try again
          </Button>
        </SheetStub>
      );
  }
}

function Connected({
  companyId,
  connectorId,
  again,
  onClose,
}: {
  companyId: CompanyId;
  connectorId: ConnectorId | null;
  again: boolean;
  onClose: () => void;
}) {
  const connectors = useConnectors(companyId);
  const connector = connectors.data?.find((c) => c.id === connectorId);
  const settings = useCompanySettings(companyId).data;
  return (
    <>
      <p className="tk-say">
        {again ? "Your bots can use it again, as before." : startingRule(connector, settings)}{" "}
        {connectorId && !again ? (
          <Link to={`/connectors/${connectorId}`} className="tk-link" onClick={onClose}>
            Change this
          </Link>
        ) : null}
      </p>
      {connector ? <ConnectedFacts companyId={companyId} connector={connector} /> : null}
      <SheetStub>
        <Button variant="primary" onClick={onClose}>
          Done
        </Button>
      </SheetStub>
    </>
  );
}

export function ConnectedFacts({ companyId, connector }: { companyId: CompanyId; connector: Connector }) {
  const who = useWhoMayUse(companyId)(connector);
  const account = connector.sign_in?.account;
  const facts = [
    ...(account ? [{ label: "Account", value: capOutsideText(account, 80) }] : []),
    ...(who ? [{ label: "Who may use it", value: who }] : []),
  ];
  return facts.length > 0 ? <Facts facts={facts} /> : null;
}

/** Who may use a connector, from what the company set. */
export function useWhoMayUse(companyId: CompanyId | null) {
  const settings = useCompanySettings(companyId).data;
  const agents = useAgents(companyId).data;
  const grants = useConnectorGrants(companyId).data;
  return (connector: Connector) => whoMayUse(connector, { settings, agents, grants });
}
