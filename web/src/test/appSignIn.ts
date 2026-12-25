import type { AppSignIn, Connector, SignInApp } from "../api/types";

/*
 * A small stand-in for `app_sign_in.*` and the connectors it makes (`plan/52`, API level 75), for
 * component tests and for browser tests that answer the page's socket themselves. Plain TypeScript.
 * It says what the server says, word for word: `web/e2e/app-sign-in.spec.ts` compares the two.
 */

export interface Failure {
  code: "invalid" | "conflict" | "not_found" | "internal";
  message: string;
}
/** The server's own sentences (`crates/server/src/app_sign_in.rs`). */
export const SAID = {
  gone: "This sign-in is no longer open. zerohead may have been restarted. Start it again.",
  timedOut: "The sign-in was not finished in ten minutes. Start it again.",
  cancelled: "The sign-in was cancelled.",
  replaced: "A newer sign-in took its place.",
  notHere:
    "This device is not the computer that runs zerohead. Open zerohead on that computer and sign in there, or turn on Remote access in Settings first.",
  refused: (app: string) => `Nothing was changed, because access was not allowed in ${app}.`,
  notAccepted: (app: string) => `${app} did not accept the sign-in. Start it again.`,
};

const failure = (code: Failure["code"], message: string): Failure => ({ code, message });

/** Never a real one: a page that shows, keeps or logs it is caught by looking for `state=`. */
export const signInUrl = (base: string, id: string) => `${base}/authorize?state=secret-${id}`;

export function signedInConnector(id: string, appId: string, name: string, over: Partial<Connector> = {}): Connector {
  return {
    id, kind: "mcp", slug: appId, name, url: `https://mcp.${appId}.example/mcp`, auth: { type: "bearer" }, headers: {}, enabled: true,
    approval: { type: "all_except", tools: ["list_issues", "search"] }, disabled_tools: [], preset: null, credential_set: true, created_at: 1, updated_at: 1,
    ...over,
    sign_in: {
      app_id: appId, account: "Acme", needs_sign_in: false, signed_in_at: 1,
      ...(appId === "clickup" ? { calls_last_day: 0, free_calls_per_day: 100 } : {}),
      ...over.sign_in,
    },
  };
}

const app = (id: string, name: string, summary: string, can: string[], note?: string): SignInApp => ({
  id, name, summary, can, connector_ids: [], ...(note ? { note } : {}),
});

export class FakeAppSignIn {
  apps: SignInApp[] = [
    app("linear", "Linear", "Your team's issues and projects.", [
      "Read issues, projects and comments.", "Create and change issues, after asking you.", "Write comments, after asking you.",
    ]),
    app("clickup", "ClickUp", "Tasks, docs and tracked time.", [
      "Read tasks, lists, docs and tracked time.", "Create and change tasks and docs, after asking you.", "Write comments and messages, after asking you.",
    ], "ClickUp allows 100 calls in 24 hours on its free plan. zerohead uses them only when a bot needs something from ClickUp."),
    app("notion", "Notion", "Your pages, notes and databases.", [
      "Search and read pages, notes and databases.", "Create and change pages, after asking you.", "Write comments, after asking you.",
    ]),
    app("granola", "Granola", "The notes of your meetings.", [
      "Find your meetings and read their notes.", "Read what was said, on Granola's paid plans.",
    ]),
  ];
  connectors: Connector[] = [];
  flows = new Map<string, AppSignIn>();
  unavailable: string | undefined;
  /** A browser on the computer comes back to the computer itself, any other through Connect. */
  onlyOnComputer = true;
  /** Where the apps' pages are. */
  base = "https://apps.example";
  calls: { method: string; params: Record<string, unknown> }[] = [];
  onEvent: (event: string, data: unknown) => void = () => {};
  #next = 0;

  answer(method: string, params: Record<string, unknown>): unknown {
    this.calls.push({ method, params });
    switch (method) {
      case "app_sign_in.apps":
        return { apps: this.apps.map((a) => this.#seen(a)), ...(this.unavailable ? { unavailable: this.unavailable } : {}) };
      case "app_sign_in.start":
        return { sign_in: this.#start(params.app_id as string | undefined, params.connector_id as string | undefined) };
      case "app_sign_in.get":
        return {
          sign_in: this.flows.get(params.sign_in_id as string) ?? gone(params.sign_in_id as string),
        };
      case "app_sign_in.cancel": {
        const flow = this.flows.get(params.sign_in_id as string);
        if (!flow) return { sign_in: gone(params.sign_in_id as string) };
        return { sign_in: flow.state === "waiting" ? this.#over(flow, "ended", SAID.cancelled) : flow };
      }
      case "connectors.list":
        return { connectors: this.connectors };
    }
    throw failure("internal", `The test does not answer ${method}.`);
  }

  asked = (method: string) => this.calls.filter((call) => call.method === method);
  /** The sign-in that waits. */
  get waiting(): AppSignIn {
    const flow = [...this.flows.values()].find((f) => f.state === "waiting");
    if (!flow) throw new Error("no sign-in waits");
    return flow;
  }

  /** The owner said yes on the app's page. */
  finish(flow = this.waiting, over: Partial<Connector> = {}): Connector {
    const { name } = this.apps.find((a) => a.id === flow.app_id)!;
    const old = this.connectors.find((c) => c.id === flow.connector_id);
    const connector = old
      ? { ...old, updated_at: Date.now(), sign_in: { ...old.sign_in!, needs_sign_in: false, signed_in_at: Date.now() } }
      : signedInConnector(`c-${flow.app_id}-${++this.#next}`, flow.app_id, this.#free(name), over);
    this.connectors = [...this.connectors.filter((c) => c.id !== connector.id), connector];
    this.onEvent(old ? "connector.updated" : "connector.created", { connector });
    this.#change({ ...flow, state: "connected", connector_id: connector.id });
    return connector;
  }
  /** With "" there is no reason. The computer always gives one, but the type lets it leave it out. */
  refuse = (reason?: string) => void this.#over(this.waiting, "refused", reason ?? SAID.refused(this.#name()));
  end = (reason = SAID.timedOut) => void this.#over(this.waiting, "ended", reason);
  fail = (reason?: string) => void this.#over(this.waiting, "failed", reason ?? SAID.notAccepted(this.#name()));
  /** The app ended the sign-in of a connector. */
  signOut(id: string): void {
    const connector = this.connectors.find((c) => c.id === id)!;
    connector.sign_in = { ...connector.sign_in!, needs_sign_in: true };
    this.onEvent("connector.updated", { connector });
  }

  #name = () => this.apps.find((a) => a.id === this.waiting.app_id)!.name;
  /** A second account of the same app is told apart by a number. */
  #free(name: string): string {
    const taken = new Set(this.connectors.map((c) => c.name));
    let n = 1;
    while (taken.has(n === 1 ? name : `${name} ${n}`)) n += 1;
    return n === 1 ? name : `${name} ${n}`;
  }
  #seen(a: SignInApp): SignInApp {
    // The newest, when one waits for a new connection and one for a connector there is.
    const flow = [...this.flows.values()].reverse().find((f) => f.app_id === a.id && f.state === "waiting");
    return {
      ...a,
      connector_ids: this.connectors.filter((c) => c.sign_in?.app_id === a.id).map((c) => c.id),
      ...(flow ? { sign_in: flow } : {}),
    };
  }
  #start(appId?: string, connectorId?: string): AppSignIn {
    const id = appId ?? this.connectors.find((c) => c.id === connectorId)?.sign_in?.app_id;
    if (!id || (appId && connectorId)) throw failure("invalid", "name an app or a connector");
    if (this.unavailable) throw failure("conflict", this.unavailable);
    for (const flow of this.flows.values()) {
      if (flow.state === "waiting" && flow.app_id === id && flow.connector_id === connectorId) {
        this.#over(flow, "ended", SAID.replaced);
      }
    }
    const sign_in: AppSignIn = {
      id: `flow-${++this.#next}`, app_id: id, state: "waiting", only_on_computer: this.onlyOnComputer, ends_at: Date.now() + 600_000,
      ...(connectorId ? { connector_id: connectorId } : {}),
    };
    sign_in.url = signInUrl(this.base, sign_in.id);
    this.#change(sign_in);
    return sign_in;
  }
  #over(flow: AppSignIn, state: AppSignIn["state"], reason?: string): AppSignIn {
    const { url: _gone, ...rest } = flow;
    return this.#change({ ...rest, state, ...(reason ? { reason } : {}) });
  }
  #change(flow: AppSignIn): AppSignIn {
    this.flows.set(flow.id, flow);
    this.onEvent("app_sign_in.changed", { sign_in: flow });
    return flow;
  }
}

/** What is said of a sign-in this computer does not know, after a restart. */
const gone = (id: string): AppSignIn => ({ id, app_id: "", state: "ended", only_on_computer: false, ends_at: 0, reason: SAID.gone });

export function isFailure(error: unknown): error is Failure {
  return typeof error === "object" && error !== null && "code" in error && "message" in error;
}
