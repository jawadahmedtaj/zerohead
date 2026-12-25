import type {
  ComposioAccountStatus,
  ComposioImportResult,
  ComposioToolkit,
  ConnectorToolInfo,
} from "../api/types";

export function describeAccountStatus(status: ComposioAccountStatus): string {
  switch (status) {
    case "active":
      return "Connected";
    case "pending":
      return "Waiting for sign-in";
    case "expired":
      return "Sign-in expired";
    case "failed":
      return "Sign-in not finished";
    case "disconnected":
      return "Disconnected";
  }
}

export function hasNewerVersion(
  pinned: string,
  latest: string | null | undefined,
): boolean {
  if (!latest) return false;
  return latest.trim().length > 0 && latest.trim() !== pinned.trim();
}

export function describeMonthlyCalls(count: number): string {
  if (count <= 0) return "No Composio calls this month";
  if (count === 1) return "1 Composio call this month";
  return `${count.toLocaleString("en-US")} Composio calls this month`;
}

export function canChangeComposioKey(session: {
  hosted: boolean;
  isRemote: boolean;
}): boolean {
  return !session.hosted && !session.isRemote;
}

export function toolkitNeedsApiKey(toolkit: ComposioToolkit): boolean {
  const managedOAuth = toolkit.managed_auth_schemes.some(
    (scheme) => scheme.toUpperCase() === "OAUTH2" || scheme.toUpperCase() === "OAUTH1",
  );
  if (managedOAuth) return false;
  return toolkit.auth_schemes.some((scheme) => scheme.toUpperCase() === "API_KEY");
}

/** Puts read-only tools first, then alphabetical by name. */
export function sortToolsReadOnlyFirst(tools: readonly ConnectorToolInfo[]): ConnectorToolInfo[] {
  return [...tools].sort((a, b) => {
    const aRead = a.read_only ? 1 : 0;
    const bRead = b.read_only ? 1 : 0;
    if (aRead !== bRead) return bRead - aRead;
    return a.name.localeCompare(b.name);
  });
}

export function describeComposioImport(res: ComposioImportResult): string {
  const skipped = res.skipped ?? 0;
  const skippedNote = skipped > 0 ? ` (${skipped} skipped)` : "";
  if (res.imported.length > 0) {
    return `Imported ${res.imported.length}: ${res.imported.map((c) => c.name).join(", ")}${skippedNote}.`;
  }
  if (res.expired.length > 0) {
    return `Marked ${res.expired.length} vanished or revoked account(s) expired${skippedNote}.`;
  }
  if (skipped > 0) {
    return `No new active accounts imported (${skipped} skipped).`;
  }
  return "No new active accounts found in your Composio project.";
}

/** An app as the list of apps shows it, whether Composio's own list is known yet or not. */
export type ComposioApp = Pick<ComposioToolkit, "slug" | "name" | "description">;

/**
 * Shown while Composio is not set up, when nobody can be asked for its list: the apps most asked
 * for that zerohead does not sign in to by itself (`plan/52` §2).
 */
export const COMPOSIO_APPS: readonly ComposioApp[] = [
  { slug: "gmail", name: "Gmail", description: "Read, sort and send email." },
  { slug: "googlecalendar", name: "Google Calendar", description: "Meetings, who is in them, and free times." },
  { slug: "googledrive", name: "Google Drive", description: "Find, read and add files." },
  { slug: "slack", name: "Slack", description: "Read channels and send messages." },
  { slug: "github", name: "GitHub", description: "Issues, pull requests and code." },
  { slug: "hubspot", name: "HubSpot", description: "Contacts, companies and deals." },
  { slug: "asana", name: "Asana", description: "Tasks and projects." },
  { slug: "outlook", name: "Outlook", description: "Email and calendar from Microsoft." },
];

/** The apps zerohead signs in to by itself that can also go through Composio. */
export const ALSO_AT_COMPOSIO: readonly string[] = ["linear", "notion", "clickup"];

/** Whether an app at Composio is one that zerohead signs in to by itself. */
export function isSameApp(toolkitSlug: string, appId: string): boolean {
  return toolkitSlug === appId || toolkitSlug === `${appId}_mcp`;
}
