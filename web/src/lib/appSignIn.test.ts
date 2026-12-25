import { afterEach, describe, expect, it } from "vitest";
import type { Agent, CompanySettings, ConnectorGrant } from "../api/types";
import { signedInConnector } from "../test/appSignIn";
import { ADA } from "../test/harness";
import {
  connectorsToSignIn,
  dailyCalls,
  forgetPressed,
  isOnComputer,
  keepPressed,
  listProblem,
  readAppTarget,
  readPressed,
  startingRule,
  whatBotsMay,
  whoMayUse,
} from "./appSignIn";

const settings = (over: Partial<CompanySettings> = {}) =>
  ({ granular_connector_access: false, agents_use_all_connectors: false, outside_calls_need_approval: true, ...over }) as CompanySettings;

describe("what needs a new sign-in", () => {
  it("is every signed-out connector that is on, and nothing else", () => {
    const out = { sign_in: { app_id: "linear", needs_sign_in: true, signed_in_at: 1 } };
    const fine = signedInConnector("a", "linear", "Linear");
    const signedOut = signedInConnector("b", "notion", "Notion", out);
    const off = signedInConnector("c", "clickup", "ClickUp", { ...out, enabled: false });
    const { sign_in: _none, ...byHand } = signedInConnector("d", "x", "By hand");
    expect(connectorsToSignIn([fine, signedOut, off, byHand])).toEqual([signedOut]);
    expect(connectorsToSignIn(undefined)).toEqual([]);
  });
});

describe("the sign-in a window goes on with", () => {
  afterEach(() => sessionStorage.clear());

  it("is kept by its ID, for one app of one company", () => {
    keepPressed("acme:linear", "flow-1");
    expect(readPressed("acme:linear")).toBe("flow-1");
    expect(readPressed("home:linear")).toBeNull();
    forgetPressed("home:linear");
    expect(readPressed("acme:linear")).toBe("flow-1");
    forgetPressed("acme:linear");
    expect(readPressed("acme:linear")).toBeNull();
    sessionStorage.setItem("zerohead.app_sign_in", "{broken");
    expect(readPressed("acme:linear")).toBeNull();
  });
});

describe("words about access", () => {
  const linear = signedInConnector("a", "linear", "Linear");
  const agent = (id: string, name: string, over: Partial<Agent> = {}): Agent => ({ ...ADA, id, name, ...over });
  const grant = (agent_id: string): ConnectorGrant => ({ agent_id, connector_id: "a", scope: { type: "connector" }, created_at: 1 });
  const agents = [agent("1", "Ada"), agent("2", "Bo"), agent("3", "Cy", { use_all_connectors: true })];

  it("says who may use an app", () => {
    const granular = settings({ granular_connector_access: true });
    expect(whoMayUse(linear, { settings: settings(), agents, grants: [] })).toBe("All your bots");
    expect(whoMayUse({ ...linear, enabled: false }, { settings: settings(), agents, grants: [] })).toMatch(/off/);
    expect(whoMayUse(linear, { settings: undefined, agents, grants: [] })).toBeNull();
    expect(whoMayUse(linear, { settings: granular, agents, grants: [grant("1")] })).toBe("Ada, Cy");
    expect(whoMayUse(linear, { settings: granular, agents: agents.slice(0, 2), grants: [] })).toBe("No bot yet");
    const all = settings({ granular_connector_access: true, agents_use_all_connectors: true });
    expect(whoMayUse(linear, { settings: all, agents, grants: [] })).toBe("All your bots");
    const but = [...agents, agent("4", "Dee", { use_all_connectors: false }), agent("5", "Eve")];
    expect(whoMayUse(linear, { settings: all, agents: but, grants: [] })).toBe("4 of your 5 bots");
  });

  it("never says that bots ask when the company turned asking off", () => {
    expect(startingRule(linear, settings())).toBe("Your bots may read in it. They ask you before they change anything.");
    const free = settings({ outside_calls_need_approval: false });
    expect(startingRule(linear, free)).toMatch(/without asking you/);
    expect(whatBotsMay(linear, "Linear", free)[1]!.value).toMatch(/without asking/);
    const asks = { ...linear, approval: { type: "always" as const } };
    expect(whatBotsMay(asks, "Linear", settings())[0]!.value).toBe("They ask you first");
    expect(whatBotsMay(linear, "Linear", settings())[2]!.value).toBe("Off until you allow it");
  });

  it("counts an app's daily allowance", () => {
    const with_ = (used?: number, free?: number) =>
      signedInConnector("a", "clickup", "ClickUp", {
        sign_in: { app_id: "clickup", needs_sign_in: false, signed_in_at: 1, calls_last_day: used, free_calls_per_day: free },
      });
    expect(dailyCalls(linear, "Linear")).toBeNull();
    expect(dailyCalls(with_(1, 100), "ClickUp")).toEqual({
      line: "Your bots used ClickUp once in the last 24 hours. ClickUp's free plan allows 100.",
      full: false,
    });
    expect(dailyCalls(with_(100, 100), "ClickUp")!.full).toBe(true);
  });
});

it("knows the computer's own browser by its address", () => {
  const here = { hosted: false, isRemote: false };
  expect(["localhost", "127.0.0.1", "[::1]"].every((name) => isOnComputer(here, name))).toBe(true);
  expect(isOnComputer(here, "192.168.1.20")).toBe(false);
  expect(isOnComputer(here, "127.0.0.1.example.com")).toBe(false);
  expect(isOnComputer({ hosted: true, isRemote: false }, "localhost")).toBe(false);
  expect(isOnComputer({ hosted: false, isRemote: true }, "localhost")).toBe(false);
});

it("reads the app an address names, and nothing odd", () => {
  expect(readAppTarget("linear")).toEqual({ through: "zerohead", id: "linear" });
  expect(readAppTarget("composio:gmail")).toEqual({ through: "composio", slug: "gmail" });
  expect(readAppTarget("https://evil.example")).toBeNull();
  expect(readAppTarget(null)).toBeNull();
});

it("says why a list could not be shown without a technical word", () => {
  for (const kind of ["unauthorized", "timed_out", "unreachable", "protocol"]) {
    const words = listProblem({ kind, stage: "connect", detail: "the MCP server refused the credential" }, "Linear");
    expect(words).toMatch(/^Linear /);
    expect(words).not.toMatch(/MCP|server|credential|token/i);
  }
});
