import type { Agent, CompanyId, CompanySettings, Connector, ConnectorGrant, ConnectorId, ConnectorTestError } from "../api/types";

/*
 * Signing in to an app (`plan/52` §3): what the screens say and decide. Most owners are not
 * developers, so nothing here names how a sign-in works. The address of the app's page is never
 * kept, shown or logged: only the ID of a sign-in is, and only in this window.
 */

/**
 * The connectors the owner has to sign in to again, for the count and the lines of "Needs you".
 * One that is switched off can wait: nobody could use it anyway.
 */
export function connectorsToSignIn(connectors: readonly Connector[] | undefined): Connector[] {
  return (connectors ?? []).filter((c) => c.enabled && c.sign_in?.needs_sign_in === true);
}

/** What the page of an app is opened for: a new connection, or a connector that was signed out. */
export function signInKey(companyId: CompanyId, appId: string, connectorId?: ConnectorId): string {
  return `${companyId}:${connectorId ?? appId}`;
}

const PRESSED_KEY = "zerohead.app_sign_in";

/** The sign-in whose page was opened from this window, so a reload goes on with it. */
export function readPressed(key: string): string | null {
  try {
    const saved = JSON.parse(sessionStorage.getItem(PRESSED_KEY) ?? "null") as { key?: unknown; id?: unknown } | null;
    return saved?.key === key && typeof saved.id === "string" ? saved.id : null;
  } catch {
    return null;
  }
}

export function keepPressed(key: string, id: string): void {
  try {
    sessionStorage.setItem(PRESSED_KEY, JSON.stringify({ key, id }));
  } catch {
    // Without storage only a reload loses its place.
  }
}

export function forgetPressed(key: string): void {
  if (readPressed(key) === null) return;
  try {
    sessionStorage.removeItem(PRESSED_KEY);
  } catch {
    // Nothing to forget.
  }
}

/** Whether this browser runs on the computer that runs zerohead, as far as the address says. */
export function isOnComputer(session: { hosted: boolean; isRemote: boolean }, hostname: string): boolean {
  if (session.hosted || session.isRemote) return false;
  return hostname === "localhost" || hostname === "[::1]" || /^127(\.\d{1,3}){3}$/.test(hostname);
}

export interface Access {
  /** The company has to have loaded its settings for this to be known. */
  settings: CompanySettings | undefined;
  agents: readonly Agent[] | undefined;
  grants: readonly ConnectorGrant[] | undefined;
}

/** Who may use a connector, in words. Null until it is known. */
export function whoMayUse(connector: Connector, { settings, agents, grants }: Access): string | null {
  if (!connector.enabled) return "Nobody, because it is off";
  if (!settings) return null;
  if (!settings.granular_connector_access) return "All your bots";
  if (!agents || !grants) return null;
  const granted = new Set(grants.filter((g) => g.connector_id === connector.id).map((g) => g.agent_id));
  const may = agents.filter(
    (a) => granted.has(a.id) || (a.use_all_connectors ?? settings.agents_use_all_connectors),
  );
  if (may.length === 0) return "No bot yet";
  if (may.length === agents.length) return "All your bots";
  if (may.length > 3) return `${may.length} of your ${agents.length} bots`;
  return may.map((a) => a.name).join(", ");
}

/** What the bots may do with an app right after it was connected, in one line. */
export function startingRule(connector: Connector | undefined, settings: CompanySettings | undefined): string {
  if (settings?.outside_calls_need_approval === false) {
    return "Your bots may read and change things in it without asking you, as your company's settings say.";
  }
  switch (connector?.approval.type) {
    case "always":
      return "Your bots ask you before everything they do in it.";
    case "never":
      return "Your bots may read and change things in it without asking you.";
    default:
      return "Your bots may read in it. They ask you before they change anything.";
  }
}

/** The same on the app's page, as facts. A thing the owner changed in the list is said as such. */
export function whatBotsMay(
  connector: Connector,
  appName: string,
  settings: CompanySettings | undefined,
): { label: string; value: string }[] {
  const freely = settings?.outside_calls_need_approval === false;
  const rule = connector.approval.type;
  const read = freely || rule !== "always" ? "Allowed" : "They ask you first";
  const change = freely
    ? "Allowed without asking, as your company's settings say"
    : rule === "never"
      ? "Allowed without asking"
      : rule === "always"
        ? "They ask you first"
        : "They ask you first, except where you turned that off below";
  return [
    { label: "Read", value: read },
    { label: "Change something", value: change },
    { label: `Something new from ${appName}`, value: "Off until you allow it" },
  ];
}

/** How much of an app's daily allowance is used. Null for an app without one. */
export function dailyCalls(connector: Connector, appName: string): { line: string; full: boolean } | null {
  const used = connector.sign_in?.calls_last_day;
  const free = connector.sign_in?.free_calls_per_day;
  if (used == null) return null;
  const made = `Your bots used ${appName} ${used === 1 ? "once" : `${used} times`} in the last 24 hours.`;
  if (free == null) return { line: made, full: false };
  return used >= free
    ? { line: `${made} ${appName}'s free plan allows ${free}, so on that plan it may refuse more for a while.`, full: true }
    : { line: `${made} ${appName}'s free plan allows ${free}.`, full: false };
}

/** Why the app's list could not be shown. What the app itself said is not repeated: it is no help here. */
export function listProblem(error: ConnectorTestError, appName: string): string {
  switch (error.kind) {
    case "unauthorized":
      return `${appName} asks you to sign in again.`;
    case "timed_out":
      return `${appName} took too long to answer. Try again.`;
    case "unreachable":
      return `${appName} could not be reached. Try again later.`;
    default:
      return `${appName} gave an answer zerohead could not read. Try again later.`;
  }
}

/** The app an address names: `linear`, or `composio:gmail`. */
export type AppTarget = { through: "zerohead"; id: string } | { through: "composio"; slug: string };

export function readAppTarget(value: string | null): AppTarget | null {
  if (!value) return null;
  const composio = /^composio:([a-z0-9_-]{1,64})$/i.exec(value);
  if (composio) return { through: "composio", slug: composio[1]! };
  return /^[a-z0-9_-]{1,64}$/i.test(value) ? { through: "zerohead", id: value } : null;
}

export function appTargetParam(target: AppTarget): string {
  return target.through === "composio" ? `composio:${target.slug}` : target.id;
}
