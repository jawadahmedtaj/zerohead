import { ChevronRight, RefreshCw } from "lucide-react";
import { Fragment, useRef, useState, type ReactNode } from "react";
import { Link, useNavigate, useSearchParams } from "react-router";
import { useSignInApps } from "../../../api/appSignIn";
import { useCompanySettings, useConnectors, useDeleteConnector, useUpdateConnector } from "../../../api/hooks";
import type { CompanyId, Connector } from "../../../api/types";
import { dailyCalls, whatBotsMay } from "../../../lib/appSignIn";
import { capOutsideText } from "../../../lib/connectors";
import { formatErrorMessage } from "../../../lib/errors";
import { CONNECTORS_SETTINGS_PATH } from "../../../lib/settings";
import { ConfirmSheet } from "../../ConfirmSheet";
import { InlineAlert } from "../../ui";
import { ConnectorCalls } from "../ConnectorCalls";
import { ConnectorNameHeading } from "../ConnectorNameHeading";
import { AppMark } from "./AppRow";
import { SignInAgain } from "./SignInAgain";
import { SignInSheet, useWhoMayUse } from "./SignInSheet";
import "./signIn.css";

/**
 * The page of an app the owner signed in to (`plan/52` §3): whose account it is, how it is, who
 * may use it and what they may do, in words. Its address and short name are under Advanced.
 */
export function SignedInApp({
  companyId,
  connector,
  back,
  access,
  tools,
}: {
  companyId: CompanyId;
  connector: Connector;
  back: ReactNode;
  /** Who may use it, for a company that sets that for each bot. */
  access: ReactNode;
  tools: (appName: string) => ReactNode;
}) {
  const signIn = connector.sign_in!;
  const app = useSignInApps(companyId).data?.apps.find((a) => a.id === signIn.app_id);
  const appName = app?.name ?? connector.name;
  const settings = useCompanySettings(companyId).data;
  const who = useWhoMayUse(companyId)(connector);
  const update = useUpdateConnector();
  const remove = useDeleteConnector();
  const navigate = useNavigate();
  const others = (useConnectors(companyId).data ?? []).filter((c) => c.sign_in?.app_id === signIn.app_id && c.id !== connector.id);
  // In the address, as in the list of apps, so a reload goes on with it.
  const [params, setParams] = useSearchParams();
  const adding = params.has("add");
  const [signingIn, setSigningIn] = useState(false);
  const [finishing, setFinishing] = useState(false);
  const [removing, setRemoving] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const sending = useRef(false);
  const calls = dailyCalls(connector, appName);

  async function turn() {
    if (sending.current) return;
    sending.current = true;
    setProblem(null);
    try {
      await update.mutateAsync({ company_id: companyId, connector_id: connector.id, enabled: !connector.enabled });
    } catch (error) {
      setProblem(formatErrorMessage(error, `Could not turn ${appName} ${connector.enabled ? "off" : "on"}.`));
    } finally {
      sending.current = false;
    }
  }

  return (
    <div>
      {back}
      <header className="app-head">
        <AppMark name={appName} size="lg" />
        <div className="app-head-text">
          <ConnectorNameHeading companyId={companyId} connector={connector} onError={setProblem} className="say" />
          <p className="app-state" data-testid="app-state">
            {signIn.account && !signIn.needs_sign_in ? (
              <>
                Signed in as <b>{capOutsideText(signIn.account, 80)}</b>.{" "}
              </>
            ) : null}
            {signIn.needs_sign_in ? (
              <span className="app-you">
                Signed out{signIn.account ? ` of ${capOutsideText(signIn.account, 80)}` : ""}.
              </span>
            ) : connector.enabled ? (
              signIn.account ? null : "Connected."
            ) : (
              "Off: no bot can use it."
            )}
          </p>
        </div>
      </header>
      {problem ? <InlineAlert className="mt-3">{problem}</InlineAlert> : null}

      {signIn.needs_sign_in || finishing ? (
        <div className="app-slip">
          <p>{signIn.needs_sign_in ? `Your bots cannot use ${appName} until you sign in to it again.` : `${appName} is connected again.`}</p>
          <SignInAgain companyId={companyId} connectorId={connector.id} onOpenChange={setFinishing} />
        </div>
      ) : null}

      <div className="app-acts">
        {signIn.needs_sign_in || finishing ? null : (
          <button type="button" className="btn" onClick={() => setSigningIn(true)}>
            <RefreshCw className="mr-1.5 h-3.5 w-3.5" aria-hidden="true" />
            Sign in again
          </button>
        )}
        <button type="button" className="btn" disabled={update.isPending} onClick={() => void turn()}>
          {connector.enabled ? "Turn off" : "Turn on"}
        </button>
        {app ? (
          <button type="button" className="btn" onClick={() => setParams({ add: "account" })}>
            Add another account
          </button>
        ) : null}
        <button type="button" className="btn btn-plain" onClick={() => setRemoving(true)}>
          Remove
        </button>
      </div>

      {others.length > 0 ? (
        <p className="apps-note">
          Your other {others.length === 1 ? "account" : "accounts"}:{" "}
          {others.map((c, at) => (
            <Fragment key={c.id}>
              {at > 0 ? ", " : null}
              <Link to={`/connectors/${c.id}`}>{c.name}</Link>
              {c.sign_in?.account ? ` (${capOutsideText(c.sign_in.account, 60)})` : null}
            </Fragment>
          ))}
        </p>
      ) : null}

      {settings?.granular_connector_access ? (
        <div className="app-section">{access}</div>
      ) : (
        <section className="app-section" aria-labelledby="app-who">
          <h2 id="app-who">Who may use it</h2>
          <p className="mt-1.5">
            {who ? `${who}. ` : null}
            <Link to={CONNECTORS_SETTINGS_PATH} className="underline underline-offset-2">
              Choose for each bot
            </Link>
          </p>
        </section>
      )}

      <section className="app-section" aria-labelledby="app-may">
        <h2 id="app-may">What your bots may do</h2>
        <dl className="app-facts">
          {whatBotsMay(connector, appName, settings).map((fact) => (
            <div key={fact.label}>
              <dt>{fact.label}</dt>
              <dd>{fact.value}</dd>
            </div>
          ))}
          {calls ? (
            <div>
              <dt>How much of it is used</dt>
              <dd>{calls.line}</dd>
            </div>
          ) : null}
        </dl>
      </section>

      <div className="app-section">{tools(appName)}</div>

      <section className="app-section" aria-labelledby="calls-heading">
        <h2 id="calls-heading" className="mb-2.5">
          What your bots did with it
        </h2>
        <ConnectorCalls filter={{ connector_id: connector.id }} />
      </section>

      <details className="apps-advanced">
        <summary>
          <ChevronRight aria-hidden="true" />
          Advanced
        </summary>
        <dl className="app-facts">
          <div>
            <dt>Address</dt>
            <dd>
              <code>{connector.url}</code>
            </dd>
          </div>
          <div>
            <dt>Its tools are named</dt>
            <dd>
              <code>x_{connector.slug}_…</code>
            </dd>
          </div>
        </dl>
      </details>

      {signingIn ? (
        <SignInSheet
          companyId={companyId}
          appId={signIn.app_id}
          appName={appName}
          connectorId={connector.id}
          onClose={() => setSigningIn(false)}
        />
      ) : null}
      {adding && app ? (
        <SignInSheet companyId={companyId} appId={app.id} appName={appName} onClose={() => setParams({}, { replace: true })} />
      ) : null}
      <ConfirmSheet
        open={removing}
        calm
        title={`Remove ${connector.name}?`}
        body={`Your bots can no longer use ${appName}, and requests that wait for you stop working. zerohead forgets the sign-in. Nothing in ${appName} is deleted, and what your bots did with it stays in the history.`}
        action={`Remove ${connector.name}`}
        onClose={() => setRemoving(false)}
        onConfirm={async () => {
          await remove.mutateAsync({ company_id: companyId, connector_id: connector.id });
          void navigate("/connectors");
        }}
      />
    </div>
  );
}
