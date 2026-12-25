import { useId, useState } from "react";
import { Link } from "react-router";
import { ExternalLink, Hourglass, KeyRound, Plug } from "lucide-react";
import {
  useComposioCliStatus,
  useComposioStatus,
  useComposioToolkits,
  useConnectComposio,
  useCreateConnector,
} from "../../api/hooks";
import { useApi } from "../../api/provider";
import { hasComposio, hasComposioCli } from "../../api/serverInfo";
import type {
  CompanyId,
  ComposioToolkit,
  Connector,
  ConnectorAuth,
  ConnectorPreset,
  ConnectorsCreateParams,
} from "../../api/types";
import { toolkitNeedsApiKey } from "../../lib/composio";
import { formatErrorMessage } from "../../lib/errors";
import { COMPOSIO_SETTINGS_PATH } from "../../lib/settings";
import { SheetStub } from "../Sheet";
import { PickRow } from "../ticket";
import { Button, Field, InlineAlert, Input, LoadingState } from "../ui";

type Step =
  | { kind: "choose" }
  | { kind: "preset"; preset: ConnectorPreset }
  | { kind: "custom" }
  | { kind: "composio_key"; toolkit: ComposioToolkit };

/** `My GitHub Server` becomes `mygithubserve`: lowercase letters and digits, 12 at most. */
export function suggestSlug(name: string): string {
  const slug = name.toLowerCase().replace(/[^a-z0-9]/g, "");
  return slug.replace(/^[0-9]+/, "").slice(0, 12);
}

export function AddConnectorForm({
  companyId,
  presets,
  withComposio = true,
  onCreated,
  onCancel,
}: {
  companyId: CompanyId;
  presets: ConnectorPreset[];
  /** Off where the apps that go through Composio have a list of their own. */
  withComposio?: boolean;
  onCreated: (connector: Connector, meta?: { redirectUrl?: string }) => void;
  onCancel: () => void;
}) {
  const { connection } = useApi();
  const composioSupported = withComposio && hasComposio(connection.server);
  const composioStatus = useComposioStatus();
  const cliStatus = useComposioCliStatus();
  const keySet = composioSupported && Boolean(composioStatus.data?.key.set);
  const cliReady =
    withComposio &&
    hasComposioCli(connection.server) &&
    cliStatus.data?.phase === "signed_in" &&
    cliStatus.data.calls === "cli";
  const composioReady = keySet || cliReady;
  const [search, setSearch] = useState("");
  const toolkitsQuery = useComposioToolkits(search, composioReady);
  const connectComposio = useConnectComposio();
  const [connectError, setConnectError] = useState<string | null>(null);
  const [connectingSlug, setConnectingSlug] = useState<string | null>(null);
  // Nothing to choose from: the fields at once.
  const onlyCustom = !withComposio && presets.length === 0;
  const [step, setStep] = useState<Step>({ kind: onlyCustom ? "custom" : "choose" });

  async function startComposioConnect(toolkit: ComposioToolkit) {
    if (toolkitNeedsApiKey(toolkit)) {
      setStep({ kind: "composio_key", toolkit });
      return;
    }
    setConnectError(null);
    setConnectingSlug(toolkit.slug);
    try {
      const res = await connectComposio.mutateAsync({
        company_id: companyId,
        toolkit: toolkit.slug,
        name: toolkit.name,
      });
      if (res.redirect_url) {
        window.open(res.redirect_url, "_blank", "noopener,noreferrer");
      }
      onCreated(res.connector, res.redirect_url ? { redirectUrl: res.redirect_url } : undefined);
    } catch (err) {
      setConnectError(formatErrorMessage(err, `Could not connect ${toolkit.name}.`));
    } finally {
      setConnectingSlug(null);
    }
  }

  if (step.kind === "choose") {
    const toolkits = toolkitsQuery.data ?? [];
    const shownToolkits = [...toolkits].sort((a, b) => Number(b.featured) - Number(a.featured));

    return (
      <>
        {composioSupported ? (
          <div className="tk-part">
            <div className="flex items-center justify-between gap-2">
              <h3 className="tk-part-title">Composio apps</h3>
              <Link
                to={COMPOSIO_SETTINGS_PATH}
                onClick={onCancel}
                className="tk-link inline-flex min-h-11 items-center text-[13px] text-[var(--text-secondary)] sm:min-h-0"
              >
                Composio settings
              </Link>
            </div>
            {!composioStatus.data && !cliStatus.data ? (
              <p className="tk-note">Checking Composio…</p>
            ) : !composioReady ? (
              <>
                <p className="tk-say">
                  {hasComposioCli(connection.server)
                    ? "Turn on Composio in Settings and sign in. Or use a project key instead."
                    : "Connect Gmail, Google Calendar, Slack, GitHub, Linear, Notion and other apps through your own Composio project. Save your Composio API key in Settings first."}
                </p>
                <Link
                  to={COMPOSIO_SETTINGS_PATH}
                  onClick={onCancel}
                  className="tk-link inline-flex min-h-11 items-center"
                >
                  Open Settings → Composio
                </Link>
              </>
            ) : (
              <>
                <Input
                  aria-label="Search Composio apps"
                  placeholder="Search Composio apps (Gmail, Slack, Notion…)"
                  value={search}
                  onChange={(event) => setSearch(event.target.value)}
                />
                {toolkitsQuery.isLoading ? (
                  <LoadingState label="Loading Composio apps…" />
                ) : toolkitsQuery.isError ? (
                  <InlineAlert className="mt-3">
                    {formatErrorMessage(toolkitsQuery.error, "Could not load Composio apps.")}
                  </InlineAlert>
                ) : shownToolkits.length === 0 ? (
                  <p className="tk-note">No matching Composio apps.</p>
                ) : (
                  <ul className="tk-list" aria-label="Composio apps">
                    {shownToolkits.map((tk) => {
                      const isApiKey = toolkitNeedsApiKey(tk);
                      const pending = connectingSlug === tk.slug && connectComposio.isPending;
                      return (
                        <li key={tk.slug}>
                          <div className="min-w-0 flex-1 basis-44">
                            <p className="font-semibold">{tk.name}</p>
                            {tk.description ? (
                              <p className="text-[13px] text-[var(--text-muted)]">{tk.description}</p>
                            ) : null}
                          </div>
                          <Button
                            disabled={connectComposio.isPending}
                            onClick={() => void startComposioConnect(tk)}
                          >
                            {isApiKey ? (
                              <KeyRound className="h-3.5 w-3.5" aria-hidden="true" />
                            ) : (
                              <ExternalLink className="h-3.5 w-3.5" aria-hidden="true" />
                            )}
                            {pending ? "Connecting…" : `Connect ${tk.name}`}
                          </Button>
                        </li>
                      );
                    })}
                  </ul>
                )}
              </>
            )}
          </div>
        ) : null}

        {presets.length > 0 ? (
          <div className="tk-part">
            <h3 className="tk-part-title">MCP presets</h3>
            <ul className="tk-list" aria-label="Presets">
              {presets.map((preset) => {
                const ready = preset.status === "ready";
                return (
                  <li key={preset.id}>
                    <div className="min-w-0 flex-1 basis-44">
                      <p>
                        <span className="font-semibold">{preset.name}</span>{" "}
                        <span className="text-[13px] text-[var(--text-muted)]">
                          {ready ? "Works now" : "Waiting on sign-in"}
                        </span>
                      </p>
                      <p className="text-[13px] text-[var(--text-muted)]">{preset.status_note}</p>
                    </div>
                    {ready ? (
                      <Button onClick={() => setStep({ kind: "preset", preset })}>
                        <Plug className="h-3.5 w-3.5" aria-hidden="true" />
                        Add {preset.name}
                      </Button>
                    ) : (
                      <Button disabled>
                        <Hourglass className="h-3.5 w-3.5" aria-hidden="true" />
                        Cannot be added yet
                      </Button>
                    )}
                  </li>
                );
              })}
            </ul>
          </div>
        ) : null}

        <div className="tk-part">
          <p className="font-semibold">Any other MCP server</p>
          <p className="text-[13px] text-[var(--text-muted)]">
            Give its address. An address must be https, or http on this computer only.
          </p>
          <Button className="mt-2.5" onClick={() => setStep({ kind: "custom" })}>
            Add a custom server
          </Button>
        </div>
        <SheetStub
          error={connectError}
          out={
            <Button variant="ghost" onClick={onCancel}>
              Cancel
            </Button>
          }
        />
      </>
    );
  }

  if (step.kind === "composio_key") {
    return (
      <ComposioApiKeyFields
        companyId={companyId}
        toolkit={step.toolkit}
        onBack={() => setStep({ kind: "choose" })}
        onCreated={(connector) => onCreated(connector)}
      />
    );
  }

  return (
    <ConnectorFields
      companyId={companyId}
      preset={step.kind === "preset" ? step.preset : null}
      onBack={() => (onlyCustom ? onCancel() : setStep({ kind: "choose" }))}
      onCreated={(connector) => onCreated(connector)}
    />
  );
}

export function ComposioApiKeyFields({
  companyId,
  toolkit,
  onBack,
  onCreated,
}: {
  companyId: CompanyId;
  toolkit: ComposioToolkit;
  onBack: () => void;
  onCreated: (connector: Connector) => void;
}) {
  const connect = useConnectComposio();
  const [apiKey, setApiKey] = useState("");
  const formId = useId();
  const [error, setError] = useState<string | null>(null);

  async function submit(event: React.FormEvent) {
    event.preventDefault();
    setError(null);
    const trimmed = apiKey.trim();
    if (!trimmed) return;
    try {
      const res = await connect.mutateAsync({
        company_id: companyId,
        toolkit: toolkit.slug,
        name: toolkit.name,
        api_key: trimmed,
      });
      setApiKey("");
      onCreated(res.connector);
    } catch (err) {
      setError(formatErrorMessage(err, `Could not connect ${toolkit.name}.`));
    }
  }

  return (
    <form id={formId} onSubmit={(event) => void submit(event)}>
      <h3 className="tk-say font-semibold">Connect {toolkit.name}</h3>
      <Field
        label={`${toolkit.name} API key`}
        htmlFor="composio-toolkit-api-key"
        hint="Typed once. Sent to Composio to connect this app and never stored by zerohead."
      >
        <Input
          id="composio-toolkit-api-key"
          type="password"
          autoComplete="new-password"
          value={apiKey}
          required
          disabled={connect.isPending}
          onChange={(event) => setApiKey(event.target.value)}
        />
      </Field>
      <SheetStub
        error={error}
        out={
          <Button variant="ghost" onClick={onBack} disabled={connect.isPending}>
            Back
          </Button>
        }
      >
        <Button
          type="submit"
          form={formId}
          variant="primary"
          disabled={connect.isPending || !apiKey.trim()}
        >
          {connect.isPending ? "Connecting…" : `Connect ${toolkit.name}`}
        </Button>
      </SheetStub>
    </form>
  );
}

function ConnectorFields({
  companyId,
  preset,
  onBack,
  onCreated,
}: {
  companyId: CompanyId;
  preset: ConnectorPreset | null;
  onBack: () => void;
  onCreated: (connector: Connector) => void;
}) {
  const create = useCreateConnector();
  const formId = useId();
  const [server, setServer] = useState(preset?.servers[0]?.slug ?? "");
  const [name, setName] = useState("");
  const [slug, setSlug] = useState("");
  const [slugTouched, setSlugTouched] = useState(false);
  const [url, setUrl] = useState("");
  const [authType, setAuthType] = useState<ConnectorAuth["type"]>("bearer");
  const [headerName, setHeaderName] = useState("");
  const [credential, setCredential] = useState("");
  const [error, setError] = useState<string | null>(null);

  const auth: ConnectorAuth = preset
    ? preset.auth
    : authType === "header"
      ? { type: "header", name: headerName.trim() }
      : { type: authType };
  const needsCredential = auth.type !== "none";

  async function submit(event: React.FormEvent) {
    event.preventDefault();
    setError(null);
    const params: ConnectorsCreateParams = preset
      ? {
          company_id: companyId,
          preset_id: preset.id,
          preset_server: server,
          ...(credential ? { credential } : {}),
        }
      : {
          company_id: companyId,
          name: name.trim(),
          slug: slug.trim(),
          url: url.trim(),
          auth,
          ...(needsCredential && credential ? { credential } : {}),
        };
    try {
      const connector = await create.mutateAsync(params);
      // The secret is not kept anywhere once it is sent.
      setCredential("");
      onCreated(connector);
    } catch (err) {
      setError(formatErrorMessage(err, "Could not add the connector."));
    }
  }

  return (
    <form id={formId} onSubmit={(event) => void submit(event)}>
      <h3 className="tk-say font-semibold">
        {preset ? `Add ${preset.name}` : "Add a custom server"}
      </h3>
      {preset ? (
        <>
          {preset.servers.length > 1 ? (
            <PickRow
              label="Server"
              id="connector-server"
              value={server}
              onChange={(event) => setServer(event.target.value)}
            >
              {preset.servers.map((s) => (
                <option key={s.slug} value={s.slug}>
                  {s.name}
                </option>
              ))}
            </PickRow>
          ) : null}
          <p className="tk-note break-all">
            {preset.servers.find((s) => s.slug === server)?.url}
          </p>
        </>
      ) : (
        <>
          <Field label="Name" htmlFor="connector-name">
            <Input
              id="connector-name"
              value={name}
              maxLength={64}
              required
              onChange={(event) => {
                setName(event.target.value);
                if (!slugTouched) setSlug(suggestSlug(event.target.value));
              }}
            />
          </Field>
          <Field
            label="Short name"
            htmlFor="connector-slug"
            hint="Up to 12 lowercase letters and digits. Agents see its tools as x_<short name>_<tool>."
          >
            <Input
              id="connector-slug"
              value={slug}
              maxLength={12}
              required
              autoCapitalize="none"
              onChange={(event) => {
                setSlugTouched(true);
                setSlug(event.target.value.toLowerCase());
              }}
            />
          </Field>
          <Field label="Address" htmlFor="connector-url" hint="The server's MCP address, https://… ">
            <Input
              id="connector-url"
              type="text"
              inputMode="url"
              value={url}
              required
              autoCapitalize="none"
              onChange={(event) => setUrl(event.target.value)}
            />
          </Field>
          <PickRow
            label="Authentication"
            id="connector-auth"
            value={authType}
            onChange={(event) => setAuthType(event.target.value as ConnectorAuth["type"])}
          >
            <option value="bearer">Bearer token</option>
            <option value="header">A header of its own</option>
            <option value="none">None</option>
          </PickRow>
          {authType === "header" ? (
            <Field label="Header name" htmlFor="connector-header">
              <Input
                id="connector-header"
                value={headerName}
                required
                onChange={(event) => setHeaderName(event.target.value)}
              />
            </Field>
          ) : null}
        </>
      )}
      {needsCredential ? (
        <Field
          label="Credential"
          htmlFor="connector-credential"
          hint={
            preset
              ? preset.credential
              : "Typed once. zerohead keeps it sealed and never shows it again."
          }
        >
          <Input
            id="connector-credential"
            type="password"
            autoComplete="new-password"
            value={credential}
            required
            onChange={(event) => setCredential(event.target.value)}
          />
        </Field>
      ) : null}
      <SheetStub
        error={error}
        out={
          <Button variant="ghost" onClick={onBack} disabled={create.isPending}>
            Back
          </Button>
        }
      >
        <Button type="submit" form={formId} variant="primary" disabled={create.isPending}>
          {create.isPending ? "Adding…" : "Add connector"}
        </Button>
      </SheetStub>
    </form>
  );
}
