import type { AppSignIn, Connector, SignInApp } from "../api/types";

/*
 * A small stand-in for `app_sign_in.*` and the connectors it makes (`plan/52`, API level 75), for
 * component tests and for browser tests that answer the page's socket themselves. Plain TypeScript.
 */

export interface Failure {
  code: "invalid" | "conflict" | "not_found" | "internal";
  message: string;
}
const failure = (code: Failure["code"], message: string): Failure => ({ code, message });

/** Never a real one: a page that shows, keeps or logs it is caught by looking for `state=`. */
export const signInUrl = (base: string, id: string) => `${base}/authorize?state=secret-${id}`;

export function signedInConnector(id: string, appId: string, name: string, over: Partial<Connector> = {}): Connector {
  return {
    id, kind: "mcp", slug: appId, name, url: `https://mcp.${appId}.example/mcp`, auth: { type: "bearer" }, headers: {}, enabled: true,
    approval: { type: "all_except", tools: ["list_issues", "search"] }, disabled_tools: [], preset: null, credential_set: true, created_at: 1, updated_at: 1,
    ...over,
    sign_in: { app_id: appId, account: "Acme", needs_sign_in: false, signed_in_at: 1, ...over.sign_in },
  };
}

const app = (id: string, name: string, summary: string, can: string[], note?: string): SignInApp => ({
  id, name, summary, can, connector_ids: [], ...(note ? { note } : {}),
});

export class FakeAppSignIn {
  apps: SignInApp[] = [
    app("linear", "Linear", "Tasks and projects", ["Find and read issues, projects and comments.", "Make issues, change them and comment on them."]),
    app("clickup", "ClickUp", "Tasks, docs and time", ["Find and read tasks, lists and docs.", "Make tasks, change them and track time."], "ClickUp's free plan allows 100 calls a day."),
    app("notion", "Notion", "Pages and notes", ["Find and read pages and databases.", "Write pages and change them."]),
    app("granola", "Granola", "Notes of meetings", ["Find and read the notes of your meetings."]),
  ];
  connectors: Connector[] = [];
  flows = new Map<string, AppSignIn>();
  unavailable: string | undefined;
  onlyOnComputer = false;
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
          sign_in: this.flows.get(params.sign_in_id as string) ?? {
            id: params.sign_in_id, app_id: "linear", state: "ended", only_on_computer: false, ends_at: 1,
            reason: "zerohead was restarted, which ended the sign-in.",
          },
        };
      case "app_sign_in.cancel": {
        const flow = this.flows.get(params.sign_in_id as string);
        if (!flow) throw failure("not_found", "That sign-in is over.");
        return { sign_in: flow.state === "waiting" ? this.#over(flow, "ended", "You cancelled it.") : flow };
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
      : signedInConnector(`c-${flow.app_id}-${++this.#next}`, flow.app_id, name, over);
    this.connectors = [...this.connectors.filter((c) => c.id !== connector.id), connector];
    this.onEvent(old ? "connector.updated" : "connector.created", { connector });
    this.#change({ ...flow, state: "connected", connector_id: connector.id });
    return connector;
  }
  refuse = (reason?: string) => void this.#over(this.waiting, "refused", reason);
  end = (reason?: string) => void this.#over(this.waiting, "ended", reason);
  fail = (reason?: string) => void this.#over(this.waiting, "failed", reason);
  /** The app ended the sign-in of a connector. */
  signOut(id: string): void {
    const connector = this.connectors.find((c) => c.id === id)!;
    connector.sign_in = { ...connector.sign_in!, needs_sign_in: true };
    this.onEvent("connector.updated", { connector });
  }

  #seen(a: SignInApp): SignInApp {
    const flow = [...this.flows.values()].find((f) => f.app_id === a.id && f.state === "waiting");
    return {
      ...a,
      connector_ids: this.connectors.filter((c) => c.sign_in?.app_id === a.id).map((c) => c.id),
      ...(flow ? { sign_in: flow } : {}),
    };
  }
  #start(appId?: string, connectorId?: string): AppSignIn {
    const id = appId ?? this.connectors.find((c) => c.id === connectorId)?.sign_in?.app_id;
    if (!id || (appId && connectorId)) throw failure("invalid", "Name an app or a connector.");
    for (const flow of this.flows.values()) {
      if (flow.state === "waiting" && flow.app_id === id && flow.connector_id === connectorId) {
        this.#over(flow, "ended", "It was started again in another window.");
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

export function isFailure(error: unknown): error is Failure {
  return typeof error === "object" && error !== null && "code" in error && "message" in error;
}
