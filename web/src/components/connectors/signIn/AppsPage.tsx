import { ChevronRight, Search } from "lucide-react";
import { useDeferredValue, useEffect, useMemo, useRef, useState } from "react";
import { Link, useNavigate, useSearchParams } from "react-router";
import { useSignInApps } from "../../../api/appSignIn";
import {
  useComposioAccounts,
  useComposioStatus,
  useComposioToolkits,
  useConnectorPresets,
  useConnectors,
  useImportComposio,
} from "../../../api/hooks";
import { useApi } from "../../../api/provider";
import type { Connector, SignInApp } from "../../../api/types";
import { appTargetParam, connectorsToSignIn, readAppTarget, type AppTarget } from "../../../lib/appSignIn";
import {
  ALSO_AT_COMPOSIO,
  COMPOSIO_APPS,
  describeComposioImport,
  describeMonthlyCalls,
  isSameApp,
  toolkitNeedsApiKey,
  type ComposioApp,
} from "../../../lib/composio";
import { capOutsideText } from "../../../lib/connectors";
import { formatErrorMessage } from "../../../lib/errors";
import { COMPOSIO_SETTINGS_PATH } from "../../../lib/settings";
import { Sheet, SheetStub } from "../../Sheet";
import { Button, ErrorState, InlineAlert, LoadingState, OfflineState } from "../../ui";
import { AddConnectorForm } from "../AddConnectorForm";
import { AppRow } from "./AppRow";
import { ComposioSheet, useComposioReady } from "./ComposioSheet";
import { SignInAgain } from "./SignInAgain";
import { SignInSheet, useWhoMayUse } from "./SignInSheet";
import "./signIn.css";

/** A search goes to Composio only when the typing pauses. */
function usePaused(text: string): string {
  const [paused, setPaused] = useState(text);
  useEffect(() => {
    const timer = setTimeout(() => setPaused(text), 250);
    return () => clearTimeout(timer);
  }, [text]);
  return paused;
}

const byName = (a: { name: string }, b: { name: string }) => a.name.localeCompare(b.name);

/**
 * One list of apps (`plan/52` §3): what is connected, then what can be, those zerohead signs in to
 * by itself first. Which dialog is open stands in the address, so it is there after a reload and
 * after a visit to Settings.
 */
export function AppsPage() {
  const { activeCompanyId: companyId, connection, reconnectNow } = useApi();
  const appsQuery = useSignInApps(companyId);
  const connectorsQuery = useConnectors(companyId);
  const [params, setParams] = useSearchParams();
  const [search, setSearch] = useState("");
  const words = useDeferredValue(search).trim().toLowerCase();
  const composioReady = useComposioReady();
  const asked = usePaused(search.trim());
  const toolkitsQuery = useComposioToolkits(asked, composioReady === true);

  const apps = useMemo(() => appsQuery.data?.apps ?? [], [appsQuery.data]);
  const connectors = connectorsQuery.data;
  // Also while it is tried again: the page must not fall back to loading and lose what is open.
  const appsFailed = appsQuery.data === undefined && appsQuery.errorUpdateCount > 0;
  const target = readAppTarget(params.get("app"));
  const open = (next: AppTarget) => setParams({ app: appTargetParam(next) });
  const close = () => setParams({}, { replace: true });

  const matches = (...texts: string[]) => !words || texts.some((t) => t.toLowerCase().includes(words));
  // Composio searched its whole list for `asked`; its own words may match where these do not.
  const toolkits: readonly ComposioApp[] = composioReady
    ? (toolkitsQuery.data ?? [])
    : COMPOSIO_APPS.filter((a) => matches(a.name, a.description));
  const needsKey = (a: ComposioApp) => "auth_schemes" in a && toolkitNeedsApiKey(a as Parameters<typeof toolkitNeedsApiKey>[0]);
  const direct = (a: ComposioApp) => apps.find((d) => isSameApp(a.slug, d.id));
  // An app is in one place. What is connected is above, and another account is added on its page.
  const has = (a: SignInApp) => connectors?.some((c) => c.sign_in?.app_id === a.id) ?? false;
  const hasThere = (slug: string) => connectors?.some((c) => c.composio?.toolkit === slug) ?? false;
  const shownApps = apps.filter((a) => !has(a) && matches(a.name, a.summary, ...a.can));
  const shownComposio = toolkits.filter((a) => !needsKey(a) && !direct(a) && !hasThere(a.slug));
  const shownConnected = (connectors ?? []).filter((c) => {
    const app = apps.find((a) => a.id === c.sign_in?.app_id);
    const there = COMPOSIO_APPS.find((a) => a.slug === c.composio?.toolkit);
    return matches(c.name, c.composio?.toolkit ?? "", c.sign_in?.account ?? "", app?.summary ?? "", ...(app?.can ?? []), there?.description ?? "");
  });
  // The second way to an app that zerohead signs in to itself, and apps that only take a key.
  const others: readonly ComposioApp[] = [
    ...apps
      .filter((a) => ALSO_AT_COMPOSIO.includes(a.id) && matches(a.name) && !toolkits.some((t) => isSameApp(t.slug, a.id)))
      .map((a) => ({ slug: a.id, name: a.name, description: "" })),
    ...toolkits.filter((a) => direct(a) || needsKey(a)),
  ].filter((a) => !hasThere(a.slug));
  const nothingToConnect = shownApps.length + shownComposio.length === 0;
  // What was searched for is only under Advanced.
  const onlyAdvanced = words !== "" && nothingToConnect && shownConnected.length === 0 && others.length > 0;

  const news = useNewlyConnected(apps, connectors, target !== null);
  useFocusConnected(target, connectors);
  const opened =
    target?.through === "zerohead"
      ? apps.find((a) => a.id === target.id)
      : undefined;
  const openedThere: ComposioApp | undefined =
    target?.through === "composio"
      ? ([...toolkits, ...COMPOSIO_APPS, ...others].find((a) => a.slug === target.slug) ?? {
          slug: target.slug,
          name: target.slug,
          description: "",
        })
      : undefined;

  let body;
  if (!companyId) {
    body = null;
  } else if (connectors === undefined && connection.state !== "connected") {
    body = <OfflineState resource="your apps" onReconnect={reconnectNow} />;
  } else if (connectorsQuery.isError && connectors === undefined) {
    body = (
      <div className="apps-part">
        <ErrorState
          title="Could not load your apps"
          message="Try again. What is connected keeps working meanwhile."
          onRetry={() => void connectorsQuery.refetch()}
        />
      </div>
    );
  } else if (connectors === undefined || (appsQuery.data === undefined && !appsFailed)) {
    body = <LoadingState label="Loading your apps…" />;
  } else {
    body = (
      <>
        <div className="apps-search">
          <Search aria-hidden="true" />
          <input
            type="search"
            aria-label="Search apps"
            placeholder="Search apps"
            autoComplete="off"
            value={search}
            onChange={(event) => setSearch(event.target.value)}
          />
        </div>
        <Connected connectors={shownConnected} />
        <section className="apps-part" aria-labelledby="apps-connect">
          <h2 id="apps-connect">Connect an app</h2>
          {appsFailed ? (
            <p className="apps-note" role="status">
              The apps zerohead signs in to by itself could not be loaded.{" "}
              <button type="button" onClick={() => void appsQuery.refetch()}>
                Try again
              </button>
            </p>
          ) : null}
          {!nothingToConnect ? (
            <ul className="apps-list" aria-label="Apps to connect">
              {shownApps.map((app) => (
                <AppRow key={app.id} name={app.name} onPress={() => open({ through: "zerohead", id: app.id })}>
                  <p>{app.summary}</p>
                  {app.sign_in?.state === "waiting" && target === null ? <p>Waiting for you to sign in</p> : null}
                  {connectors.some((c) => c.composio && isSameApp(c.composio.toolkit, app.id)) ? (
                    <p>You have it through Composio. This connects it without Composio.</p>
                  ) : null}
                </AppRow>
              ))}
              {shownComposio.map((app) => (
                <AppRow key={app.slug} name={app.name} onPress={() => open({ through: "composio", slug: app.slug })}>
                  {app.description ? <p>{capOutsideText(app.description, 120)}</p> : null}
                  <p>Its data passes through Composio, another company.</p>
                </AppRow>
              ))}
            </ul>
          ) : null}
          {composioReady && toolkitsQuery.isLoading ? (
            <p className="apps-note" role="status">
              Looking for more apps…
            </p>
          ) : composioReady && toolkitsQuery.isError ? (
            <p className="apps-note" role="status">
              The apps that go through Composio could not be loaded.{" "}
              <button type="button" onClick={() => void toolkitsQuery.refetch()}>
                Try again
              </button>
            </p>
          ) : nothingToConnect && words !== "" ? (
            <p className="apps-note" role="status">
              {shownConnected.length > 0
                ? `Nothing more matches “${search.trim()}”.`
                : onlyAdvanced
                  ? `What matches “${search.trim()}” is under Advanced.`
                  : `No app matches “${search.trim()}”.`}
              {!onlyAdvanced && shownConnected.length === 0 && composioReady === false ? (
                <>
                  {" Composio has many more, once it is set up. "}
                  <Link to={COMPOSIO_SETTINGS_PATH} state={{ back: { to: "/connectors", name: "Connectors" } }}>
                    Set up Composio
                  </Link>
                </>
              ) : null}
            </p>
          ) : null}
        </section>
        <Advanced companyId={companyId} apps={others} direct={direct} found={onlyAdvanced} onOpen={open} />
      </>
    );
  }

  return (
    <div className="home">
      <div className="home-body">
        <div className="col">
          <h1 className="say">Connectors</h1>
          <p className="sub">The apps your bots can use.</p>
          <p role="status" className={news ? "apps-note" : "sr-only"}>
            {news}
          </p>
          {body}
        </div>
      </div>
      {companyId && opened ? (
        <SignInSheet key={opened.id} companyId={companyId} appId={opened.id} appName={opened.name} onClose={close} />
      ) : null}
      {companyId && openedThere ? (
        <ComposioSheet key={openedThere.slug} companyId={companyId} app={openedThere} onClose={close} />
      ) : null}
    </div>
  );
}

/**
 * An app that was connected in its dialog has left the list it was pressed in. The focus goes to
 * its new line then, instead of to the top of the page.
 */
function useFocusConnected(target: AppTarget | null, connectors: readonly Connector[] | undefined): void {
  const was = useRef<AppTarget | null>(null);
  const known = useRef(connectors);
  known.current = connectors;
  const now = target ? appTargetParam(target) : null;
  useEffect(() => {
    if (now) {
      was.current = readAppTarget(now);
      return;
    }
    const app = was.current;
    was.current = null;
    if (!app) return;
    // After the dialog has given the focus back, or could not.
    const timer = setTimeout(() => {
      if (document.activeElement && document.activeElement !== document.body) return;
      const made = known.current
        ?.filter((c) => (app.through === "composio" ? c.composio?.toolkit === app.slug : c.sign_in?.app_id === app.id))
        .sort((a, b) => b.created_at - a.created_at)[0];
      if (!made) return;
      const lines = [...document.querySelectorAll<HTMLElement>("a.app-open")];
      lines.find((line) => line.getAttribute("href") === `/connectors/${made.id}`)?.focus();
    }, 0);
    return () => clearTimeout(timer);
  }, [now]);
}

/** "Linear is connected.", when that happened while no dialog was there to say it. */
function useNewlyConnected(
  apps: readonly SignInApp[],
  connectors: readonly Connector[] | undefined,
  dialogOpen: boolean,
): string {
  const known = useRef<Map<string, boolean> | null>(null);
  const [news, setNews] = useState("");
  useEffect(() => {
    if (!connectors) return;
    const signedIn = connectors.filter((c) => c.sign_in);
    const before = known.current;
    known.current = new Map(signedIn.map((c) => [c.id, !c.sign_in!.needs_sign_in]));
    const fresh = before && signedIn.find((c) => !c.sign_in!.needs_sign_in && before.get(c.id) !== true);
    if (!fresh || dialogOpen) return;
    setNews(`${apps.find((a) => a.id === fresh.sign_in!.app_id)?.name ?? fresh.name} is connected.`);
  }, [apps, connectors, dialogOpen]);
  return news;
}

function Connected({ connectors }: { connectors: readonly Connector[] }) {
  const { activeCompanyId } = useApi();
  const who = useWhoMayUse(activeCompanyId);
  const calls = useComposioAccounts(activeCompanyId).data?.calls_this_month ?? 0;
  // The dialog lives in the button, which stays until the owner has read that it worked.
  const [signingIn, setSigningIn] = useState<string | null>(null);
  if (connectors.length === 0) return null;
  const out = new Set(connectorsToSignIn(connectors).map((c) => c.id));
  const first = (c: Connector) => (out.has(c.id) || c.composio?.account_status === "expired" ? 0 : 1);
  return (
    <section className="apps-part" aria-labelledby="apps-connected">
      <h2 id="apps-connected">Connected</h2>
      <ul className="apps-list" aria-label="Connected apps">
        {[...connectors]
          .sort((a, b) => first(a) - first(b) || byName(a, b))
          .map((c) => {
            const may = who(c);
            return (
              <AppRow
                key={c.id}
                name={c.name}
                to={`/connectors/${c.id}`}
                act={
                  activeCompanyId && (c.sign_in?.needs_sign_in || signingIn === c.id) ? (
                    <SignInAgain
                      companyId={activeCompanyId}
                      connectorId={c.id}
                      onOpenChange={(open) => setSigningIn(open ? c.id : null)}
                    />
                  ) : undefined
                }
              >
                <ConnectorState connector={c} />
                {may && c.enabled ? <p>Who may use it: {may}</p> : null}
              </AppRow>
            );
          })}
      </ul>
      {connectors.some((c) => c.composio) || calls > 0 ? (
        <p className="apps-note" data-testid="composio-monthly-calls">
          {describeMonthlyCalls(calls)}
        </p>
      ) : null}
    </section>
  );
}

/** A connector's state in one line, without an address or a short name. */
export function ConnectorState({ connector }: { connector: Connector }) {
  const { sign_in: signIn, composio } = connector;
  const how = signIn
    ? signIn.account
      ? `Connected as ${capOutsideText(signIn.account, 60)}`
      : "Connected"
    : composio
      ? "Connected through Composio"
      : "Added by hand";
  if (signIn?.needs_sign_in) return <p className="app-you">Signed out. Your bots cannot use it.</p>;
  if (composio?.account_status === "expired") return <p className="app-you">Signed out of Composio. Open it to sign in again.</p>;
  if (!connector.enabled) return <p>Off. No bot can use it.</p>;
  if (composio && composio.account_status !== "active") {
    return <p>{composio.account_status === "pending" ? "Waiting for you to sign in, through Composio" : "Not connected, through Composio"}</p>;
  }
  return <p>{how}</p>;
}

function Advanced({
  companyId,
  apps,
  direct,
  found,
  onOpen,
}: {
  companyId: string;
  apps: readonly ComposioApp[];
  direct: (app: ComposioApp) => SignInApp | undefined;
  /** What was searched for is only in here. */
  found: boolean;
  onOpen: (target: AppTarget) => void;
}) {
  const navigate = useNavigate();
  const presets = useConnectorPresets();
  const keySet = Boolean(useComposioStatus().data?.key.set);
  const bringIn = useImportComposio();
  const [open, setOpen] = useState(false);
  const [adding, setAdding] = useState(false);
  const [said, setSaid] = useState<{ tone: "error" | "success"; text: string } | null>(null);

  async function importAll() {
    if (bringIn.isPending) return;
    setSaid(null);
    try {
      setSaid({ tone: "success", text: describeComposioImport(await bringIn.mutateAsync({ company_id: companyId })) });
    } catch (error) {
      setSaid({ tone: "error", text: formatErrorMessage(error, "Could not import accounts from Composio.") });
    }
  }

  return (
    <details className="apps-advanced" open={open || found} onToggle={(event) => setOpen(event.currentTarget.open)}>
      <summary>
        <ChevronRight aria-hidden="true" />
        Advanced
      </summary>
      <ul className="apps-list" aria-label="Other ways to connect">
        {apps.map((app) => {
          const itself = direct(app);
          return (
            <AppRow
              key={app.slug}
              name={itself ? `${itself.name} through Composio` : app.name}
              onPress={() => onOpen({ through: "composio", slug: app.slug })}
            >
              <p>
                {itself
                  ? `Its data passes through Composio, another company. Signing in to ${itself.name} above does not.`
                  : "Asks for a key from the app. Its data passes through Composio, another company."}
              </p>
            </AppRow>
          );
        })}
        <AppRow name="Any other MCP server" onPress={() => setAdding(true)}>
          <p>With its address, and a key or token if it asks for one.</p>
        </AppRow>
      </ul>
      {said ? (
        <InlineAlert tone={said.tone} className="mt-3">
          {said.text}
        </InlineAlert>
      ) : null}
      <p className="apps-note">
        {keySet ? (
          <>
            <button type="button" disabled={bringIn.isPending} onClick={() => void importAll()}>
              {bringIn.isPending ? "Importing…" : "Import from Composio"}
            </button>
            {" · "}
          </>
        ) : null}
        <Link to={COMPOSIO_SETTINGS_PATH}>Composio settings</Link>
      </p>
      <Sheet
        open={adding}
        onOpenChange={setAdding}
        title="Any other MCP server"
        description="For a server that is not in the list of apps."
      >
        {presets.data ? (
          <AddConnectorForm
            companyId={companyId}
            presets={presets.data}
            withComposio={false}
            onCancel={() => setAdding(false)}
            onCreated={(connector) => {
              setAdding(false);
              void navigate(`/connectors/${connector.id}`);
            }}
          />
        ) : (
          <>
            {presets.isError ? null : <LoadingState label="Loading…" />}
            <SheetStub
              error={presets.isError ? formatErrorMessage(presets.error, "Could not load this.") : null}
              out={
                <Button variant="ghost" onClick={() => setAdding(false)}>
                  Cancel
                </Button>
              }
            />
          </>
        )}
      </Sheet>
    </details>
  );
}
