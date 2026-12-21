import { fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import * as provider from "../../api/provider";
import type { BrowserPolicy, BrowserStatus } from "../../api/types";
import { BROWSER_SETTINGS_PATH } from "../../lib/settings";
import { ADA, COMPANY, renderInShell, type RpcHandlers } from "../../test/harness";
import { CONNECT_STATUS, mountHosted, SERVER_INFO } from "../../test/hostedHarness";
import { AgentDetailPage } from "../AgentDetailPage";
import { SettingsPage } from "../SettingsPage";
import { BrowserCard } from "./BrowserCard";

const missingStatus: BrowserStatus = {
  status: "missing",
  ready: false,
  message: "No Chromium-based browser executable found.",
  install_hint: "Install Chrome, Chromium, Edge, or Brave on this computer.",
  warnings: [],
  config: {
    max_concurrent_pages: 4,
    idle_shutdown_secs: 600,
    updated_at: 0,
  },
  profiles: [],
  active_sessions: [],
};

const readyStatus: BrowserStatus = {
  status: "ok",
  ready: true,
  message: "Google Chrome 131.0 detected.",
  binary: {
    path: "/usr/bin/google-chrome",
    kind: "chrome",
    source: "path",
    version: "Google Chrome 131.0.6778.85",
    executable: true,
  },
  warnings: [],
  config: {
    binary_path: "/usr/bin/google-chrome",
    max_concurrent_pages: 6,
    idle_shutdown_secs: 900,
    updated_at: 100,
  },
  profiles: [
    {
      company_id: COMPANY.id,
      profile_dir: `/home/user/.local/share/zerohead/companies/${COMPANY.id}/browser`,
    },
  ],
  active_sessions: [],
};

const defaultPolicy: BrowserPolicy = {
  allow_localhost: false,
  allowed_domains: [],
  blocked_domains: [],
  approval_policy: "consequential_writes",
  updated_at: 1,
};

function mountSettings(handlers: RpcHandlers = {}, level = 62) {
  return renderInShell({
    entry: BROWSER_SETTINGS_PATH,
    routes: [{ path: "/settings/:section", element: <SettingsPage /> }],
    handlers: {
      "companies.list": () => ({ companies: [COMPANY] }),
      "browser.status": () => readyStatus,
      "browser.policy_get": () => ({ policy: defaultPolicy }),
      ...handlers,
    },
    serverApiLevel: level,
  });
}

afterEach(() => {
  window.localStorage.clear();
  vi.restoreAllMocks();
});

describe("Managed browser settings card", () => {
  it("hides the card and calls no browser RPCs below API level 62", async () => {
    const { calls } = await mountSettings({}, 61);
    await screen.findByTestId("openrouter-card");
    expect(screen.queryByTestId("browser-settings-card")).toBeNull();
    expect(calls.some((c) => c.method.startsWith("browser."))).toBe(false);
  });

  it("shows missing Chromium status with copyable install instructions and re-check", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", {
      value: { writeText },
      configurable: true,
    });
    let statusChecks = 0;
    await mountSettings({
      "browser.status": () => {
        statusChecks += 1;
        return statusChecks === 1 ? missingStatus : readyStatus;
      },
    });

    await screen.findByTestId("browser-install-instructions");
    expect(screen.getByText(/No Chromium-based browser executable found/)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: /Copy instructions/ }));
    await waitFor(() => expect(writeText).toHaveBeenCalledTimes(1));
    expect(writeText.mock.calls[0]?.[0]).toContain("google-chrome");

    fireEvent.click(screen.getAllByRole("button", { name: /Re-check/ })[0]!);
    await screen.findByText(/Google Chrome 131\.0 detected/);
    expect(screen.queryByTestId("browser-install-instructions")).toBeNull();
  });

  it("saves runtime settings (binary path, page cap, idle timeout) and resets company profile with confirmation", async () => {
    const { calls } = await mountSettings({
      "browser.config_set": (params) => ({
        config: {
          binary_path: params.binary_path || undefined,
          max_concurrent_pages: Number(params.max_concurrent_pages ?? 4),
          idle_shutdown_secs: Number(params.idle_shutdown_secs ?? 600),
          updated_at: 200,
        },
      }),
      "browser.profile_reset": () => ({ company_id: COMPANY.id, removed: true }),
    });

    const binaryInput = await screen.findByLabelText("Chromium binary path");
    fireEvent.change(binaryInput, { target: { value: "/opt/chromium/chrome" } });
    fireEvent.change(screen.getByLabelText("Concurrent page cap"), { target: { value: "8" } });
    fireEvent.change(screen.getByLabelText("Idle shutdown (seconds)"), { target: { value: "1200" } });
    fireEvent.click(screen.getByRole("button", { name: "Save runtime settings" }));

    await screen.findByText("Browser runtime settings saved.");
    expect(calls.find((c) => c.method === "browser.config_set")?.params).toEqual({
      binary_path: "/opt/chromium/chrome",
      max_concurrent_pages: 8,
      idle_shutdown_secs: 1200,
    });

    // Profile section shows isolated path and requires inline confirmation before resetting.
    expect(screen.getByText(readyStatus.profiles[0]!.profile_dir)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: /Reset profile/ }));
    expect(calls.some((c) => c.method === "browser.profile_reset")).toBe(false);
    fireEvent.click(screen.getByRole("button", { name: "Confirm reset profile" }));
    await screen.findByText(/Company browser profile reset/);
    expect(calls.find((c) => c.method === "browser.profile_reset")?.params).toEqual({
      company_id: COMPANY.id,
    });
  });

  it("saves company browser policy: approval tier, domain allowlist/blocklist, and localhost warning toggle", async () => {
    const { calls } = await mountSettings({
      "browser.policy_set": (params) => ({
        policy: {
          allow_localhost: Boolean(params.allow_localhost),
          allowed_domains: (params.allowed_domains as string[]) ?? [],
          blocked_domains: (params.blocked_domains as string[]) ?? [],
          approval_policy: (params.approval_policy as BrowserPolicy["approval_policy"]) ?? "consequential_writes",
          updated_at: 50,
        },
      }),
    });

    const policyForm = await screen.findByTestId("browser-policy-form");
    expect(policyForm.textContent).not.toContain("`");
    fireEvent.click(screen.getByLabelText(/All writes/));
    fireEvent.change(screen.getByLabelText("Domain allowlist"), {
      target: { value: "Example.com\n*.docs.example.com" },
    });
    fireEvent.change(screen.getByLabelText("Domain blocklist"), {
      target: { value: "billing.example.com" },
    });
    expect(screen.queryByTestId("browser-localhost-warning")).toBeNull();
    fireEvent.click(screen.getByLabelText(/Allow localhost dev previews/));
    expect(screen.getByTestId("browser-localhost-warning")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Save policy" }));
    await screen.findByText("Company browser policy saved.");
    expect(calls.find((c) => c.method === "browser.policy_set")?.params).toEqual({
      company_id: COMPANY.id,
      approval_policy: "all_writes",
      allow_localhost: true,
      allowed_domains: ["example.com", "*.docs.example.com"],
      blocked_domains: ["billing.example.com"],
    });
  });

  it("disables local-only binary/limits/reset controls when connected remotely over Connect", async () => {
    const useApiOrig = provider.useApi;
    vi.spyOn(provider, "useApi").mockImplementation(() => ({
      ...useApiOrig(),
      isRemote: true,
    }));

    await mountSettings();
    await screen.findByTestId("browser-local-only-note");
    expect(screen.getByLabelText("Chromium binary path")).toBeDisabled();
    expect(screen.getByLabelText("Concurrent page cap")).toBeDisabled();
    expect(screen.queryByRole("button", { name: "Save runtime settings" })).toBeNull();
    expect(screen.queryByRole("button", { name: /Reset profile/ })).toBeNull();
    // Company policy remains editable over Connect.
    expect(screen.getByLabelText(/Allow localhost dev previews/)).toBeEnabled();
  });

  it("disables local-only controls in hosted Connect mode as well", async () => {
    const view = mountHosted(<BrowserCard />, {
      respond: (method) => {
        if (method === "connect.status") {
          return { status: CONNECT_STATUS, server: { ...SERVER_INFO, api_level: 62 } };
        }
        if (method === "browser.status") return readyStatus;
        if (method === "browser.policy_get") return { policy: defaultPolicy };
      },
    });
    await view.open();
    await screen.findByTestId("browser-local-only-note");
    expect(screen.getByLabelText("Chromium binary path")).toBeDisabled();
  });
});

describe("Per-agent managed browser toggle", () => {
  it("hides the Managed browser line below API level 62", async () => {
    window.localStorage.setItem("zerohead.agent_settings_open", "1");
    await renderInShell({
      entry: `/agents/${ADA.id}`,
      routes: [{ path: "/agents/:agentId", element: <AgentDetailPage /> }],
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [ADA] }),
        "agents.get": () => ({ agent: ADA }),
      },
      serverApiLevel: 61,
    });
    await screen.findByTestId("agent-settings");
    expect(screen.queryByRole("button", { name: /Managed browser/ })).toBeNull();
  });

  it("shows Managed browser line at API level 62 and saves browser_enabled via agents.update", async () => {
    window.localStorage.setItem("zerohead.agent_settings_open", "1");
    let currentAgent = { ...ADA, browser_enabled: false };
    const { calls } = await renderInShell({
      entry: `/agents/${ADA.id}`,
      routes: [{ path: "/agents/:agentId", element: <AgentDetailPage /> }],
      handlers: {
        "companies.list": () => ({ companies: [COMPANY] }),
        "agents.list": () => ({ agents: [currentAgent] }),
        "agents.get": () => ({ agent: currentAgent }),
        "agents.update": (params) => {
          currentAgent = {
            ...currentAgent,
            browser_enabled: Boolean(params.browser_enabled),
          };
          return { agent: currentAgent };
        },
      },
      serverApiLevel: 62,
    });

    const row = await screen.findByRole("button", { name: /Managed browser/ });
    expect(row).toHaveTextContent("Off");
    fireEvent.click(row);
    const toggle = await screen.findByRole("switch", { name: "Allow managed browser" });
    expect(toggle).not.toBeChecked();
    fireEvent.click(toggle);
    fireEvent.click(screen.getByRole("button", { name: "Save" }));

    await waitFor(() => {
      expect(calls.find((c) => c.method === "agents.update")?.params).toEqual({
        company_id: COMPANY.id,
        agent_id: ADA.id,
        browser_enabled: true,
      });
    });
  });
});
