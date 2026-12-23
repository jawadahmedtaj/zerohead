import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router";
import { afterEach, describe, expect, it } from "vitest";
import { ApiProvider } from "../../api/provider";
import { OPERATOR_API_LEVEL } from "../../api/serverInfo";
import type { OperatorAdapterInfo, OperatorConfigView } from "../../api/types";
import { ZeroheadClient } from "../../api/ws";
import { FakeWebSocket, SAMPLE_DEVICE } from "../../test/fakeSocket";
import { COMPANY, NEVER_ANSWERED, renderInShell, RpcFailure, type RpcHandlers } from "../../test/harness";
import { OperatorCard } from "./OperatorCard";

const ADAPTERS: OperatorAdapterInfo[] = [
  {
    adapter: "claude_code",
    eligible: false,
    reason: "Strict MCP configuration still permits plugins and hooks.",
  },
  {
    adapter: "codex",
    eligible: false,
    reason: "Read-only sandbox permits built-in file and shell tools.",
  },
  {
    adapter: "pi",
    eligible: true,
    reason: "Requires connected Pi 1.7.0, an OpenRouter key and openrouter/vendor/model.",
  },
];

const INITIAL_VIEW: OperatorConfigView = {
  config: {
    enabled: false,
    adapter: null,
    model: null,
    effort: null,
    max_turns_per_hour: 30,
  },
  adapters: ADAPTERS,
  turns_last_hour: 3,
};

afterEach(() => {
  cleanup();
  window.localStorage.clear();
});

function baseHandlers(extra: RpcHandlers = {}): RpcHandlers {
  return {
    "companies.list": () => ({ companies: [COMPANY] }),
    "operator.config_get": () => INITIAL_VIEW,
    "harness.list": () => ({
      harnesses: [
        {
          harness: "pi",
          state: "connected",
          version: "1.7.0",
          path: "/usr/local/bin/pi",
          install: { supported: false, command: null, run: null },
          check: null,
        },
      ],
    }),
    "openrouter.status": () => ({ key: { set: true }, verified_at: 1000 }),
    "openrouter.models": () => ({
      source: "fallback",
      models: [
        {
          id: "anthropic/claude-sonnet-4-5",
          label: "Anthropic: Claude Sonnet 4.5",
          resolved_id: null,
          description: null,
          context_window: null,
          effort_levels: ["low", "medium", "high"],
          default_effort: null,
          effort_model_ids: {},
          is_default: true,
          secondary: false,
          subscription_note: null,
          source: "fallback",
        },
      ],
    }),
    ...extra,
  };
}

describe("OperatorCard (Settings → Tools & integrations #operator)", () => {
  it("renders nothing and makes zero operator RPCs below API level 65", async () => {
    const { calls } = await renderInShell({
      entry: "/settings/tools",
      routes: [{ path: "settings/tools", element: <OperatorCard /> }],
      serverApiLevel: OPERATOR_API_LEVEL - 1,
      handlers: baseHandlers(),
    });
    expect(screen.queryByTestId("operator-card")).toBeNull();
    expect(calls.filter((c) => c.method.startsWith("operator."))).toHaveLength(0);
  });

  it("shows only eligible adapters, explains safety exclusions, validates input, and saves locally", async () => {
    const user = userEvent.setup();
    const { calls } = await renderInShell({
      entry: "/settings/tools#operator",
      routes: [{ path: "settings/tools", element: <OperatorCard /> }],
      serverApiLevel: OPERATOR_API_LEVEL,
      handlers: baseHandlers({
        "operator.config_set": (params) => ({
          config: params,
          adapters: ADAPTERS,
          turns_last_hour: 3,
        }),
      }),
    });

    const card = await screen.findByTestId("operator-card");
    expect(card).toHaveAttribute("id", "operator");
    expect(await within(card).findByTestId("operator-hourly-usage")).toHaveTextContent(
      "Used 3 of 30 turns in the last hour.",
    );

    // Adapter dropdown offers ONLY eligible adapters (Pi) + Not configured.
    const adapterSelect = within(card).getByLabelText("Eligible adapter") as HTMLSelectElement;
    const optionValues = Array.from(adapterSelect.options).map((o) => o.value);
    expect(optionValues).toEqual(["", "pi"]);

    // Safety exclusions list explains why excluded adapters are not eligible.
    const exclusions = within(card).getByTestId("operator-exclusions");
    expect(exclusions).toHaveTextContent("Why other adapters are excluded (2)");
    expect(exclusions).toHaveTextContent("Strict MCP configuration still permits plugins and hooks.");
    expect(exclusions).toHaveTextContent("Read-only sandbox permits built-in file and shell tools.");

    // Effort dropdown omits `ultra`.
    const effortSelect = within(card).getByLabelText("Effort") as HTMLSelectElement;
    const effortValues = Array.from(effortSelect.options).map((o) => o.value);
    expect(effortValues).not.toContain("ultra");
    expect(effortValues).toContain("medium");

    // Enable operator and verify placeholder is generic openrouter/vendor/model.
    const modelInput = within(card).getByLabelText("Model");
    expect(modelInput).toHaveAttribute("placeholder", "openrouter/vendor/model");
    await user.click(within(card).getByLabelText("Enable operator"));
    await user.type(modelInput, "anthropic/claude");
    await user.click(within(card).getByRole("button", { name: "Save operator settings" }));
    expect(await within(card).findByRole("alert")).toHaveTextContent(
      /openrouter\/vendor\/model/,
    );
    expect(calls.filter((c) => c.method === "operator.config_set")).toHaveLength(0);

    // Reject non-integer limits without parseInt truncation (e.g. "30.5", "30abc").
    await user.clear(modelInput);
    await user.type(modelInput, "openrouter/vendor/model");
    const turnsInput = within(card).getByLabelText("Max turns per hour");
    for (const bad of ["30.5", "30abc"]) {
      await user.clear(turnsInput);
      await user.type(turnsInput, bad);
      await user.click(within(card).getByRole("button", { name: "Save operator settings" }));
      expect(await within(card).findByRole("alert")).toHaveTextContent(/whole number between 1 and 240/);
    }
    expect(calls.filter((c) => c.method === "operator.config_set")).toHaveLength(0);

    // Pick valid OpenRouter model, effort, and hourly limit, then save.
    await user.selectOptions(effortSelect, "high");
    await user.clear(turnsInput);
    await user.type(turnsInput, "45");
    await user.click(within(card).getByRole("button", { name: "Save operator settings" }));

    await waitFor(() =>
      expect(calls.filter((c) => c.method === "operator.config_set")).toHaveLength(1),
    );
    expect(calls.find((c) => c.method === "operator.config_set")?.params).toEqual({
      enabled: true,
      adapter: "pi",
      model: "openrouter/vendor/model",
      effort: "high",
      max_turns_per_hour: 45,
    });
    expect(within(card).getByRole("status")).toHaveTextContent("Operator settings saved.");
  });

  it("supports explicit Turn off and clear configuration (null adapter/model/effort), empty eligible adapters, and blocks save while loading or failed", async () => {
    const user = userEvent.setup();
    const { calls } = await renderInShell({
      entry: "/settings/tools#operator",
      routes: [{ path: "settings/tools", element: <OperatorCard /> }],
      serverApiLevel: OPERATOR_API_LEVEL,
      handlers: baseHandlers({
        "harness.list": () => ({ harnesses: [] }),
        "openrouter.status": () => ({ key: { set: false } }),
        "operator.config_get": () => ({
          config: {
            enabled: true,
            adapter: "pi",
            model: "openrouter/vendor/model",
            effort: "medium",
            max_turns_per_hour: 30,
          },
          adapters: ADAPTERS,
          turns_last_hour: 1,
        }),
        "operator.config_set": (params) => ({
          config: params,
          adapters: ADAPTERS,
          turns_last_hour: 1,
        }),
      }),
    });

    const card = await screen.findByTestId("operator-card");
    const clearBtn = await within(card).findByRole("button", {
      name: "Turn off and clear configuration",
    });
    await user.click(clearBtn);
    await waitFor(() =>
      expect(calls.filter((c) => c.method === "operator.config_set")).toHaveLength(1),
    );
    expect(calls.find((c) => c.method === "operator.config_set")?.params).toEqual({
      enabled: false,
      adapter: null,
      model: null,
      effort: null,
      max_turns_per_hour: 30,
    });
    expect(within(card).getByRole("status")).toHaveTextContent(
      "Operator turned off and configuration cleared.",
    );

    // Empty eligible adapters list: no invented fallback.
    cleanup();
    await renderInShell({
      entry: "/settings/tools#operator",
      routes: [{ path: "settings/tools", element: <OperatorCard /> }],
      serverApiLevel: OPERATOR_API_LEVEL,
      handlers: baseHandlers({
        "operator.config_get": () => ({
          config: INITIAL_VIEW.config,
          adapters: ADAPTERS.filter((a) => !a.eligible),
          turns_last_hour: 0,
        }),
      }),
    });
    const emptyCard = await screen.findByTestId("operator-card");
    expect(await within(emptyCard).findByTestId("operator-no-eligible")).toHaveTextContent(
      "No eligible adapters are reported by this computer.",
    );
    expect(within(emptyCard).queryByLabelText("Eligible adapter")).toBeNull();

    // Failed load disables saving.
    cleanup();
    await renderInShell({
      entry: "/settings/tools#operator",
      routes: [{ path: "settings/tools", element: <OperatorCard /> }],
      serverApiLevel: OPERATOR_API_LEVEL,
      handlers: baseHandlers({
        "operator.config_get": () => {
          throw new RpcFailure("internal", "config unreadable");
        },
      }),
    });
    const errCard = await screen.findByTestId("operator-card");
    expect(await within(errCard).findByRole("alert")).toHaveTextContent("config unreadable");
    expect(within(errCard).getByRole("button", { name: "Save operator settings" })).toBeDisabled();

    // Still loading disables saving.
    cleanup();
    await renderInShell({
      entry: "/settings/tools#operator",
      routes: [{ path: "settings/tools", element: <OperatorCard /> }],
      serverApiLevel: OPERATOR_API_LEVEL,
      handlers: baseHandlers({
        "operator.config_get": () => NEVER_ANSWERED,
      }),
    });
    const loadingCard = await screen.findByTestId("operator-card");
    expect(
      within(loadingCard).getByRole("button", { name: "Save operator settings" }),
    ).toBeDisabled();
  });

  it("renders read-only local-only guidance over hosted Connect and never calls operator.config_set", async () => {
    const sockets: FakeWebSocket[] = [];
    const calls: string[] = [];
    const client = new ZeroheadClient({
      relay: { deviceId: "dev-hosted", deviceName: "Browser" },
      createSocket: () => {
        const ws = new FakeWebSocket();
        ws.onSend = (frame, socket) => {
          calls.push(frame.method);
          if (frame.method === "connect.status") {
            socket.replyOk(frame.id, {
              status: { linked: true, relay: "connected", devices: [] },
              server: { version: "0.25.1", api_level: OPERATOR_API_LEVEL, min_app_level: 1 },
            });
            return;
          }
          if (frame.method === "operator.config_get") {
            socket.replyOk(frame.id, {
              config: {
                enabled: true,
                adapter: "pi",
                model: "openrouter/anthropic/claude-sonnet-4-5",
                effort: "medium",
                max_turns_per_hour: 25,
              },
              adapters: ADAPTERS,
              turns_last_hour: 4,
            });
            return;
          }
          if (frame.method === "harness.list") {
            socket.replyOk(frame.id, { harnesses: [] });
            return;
          }
          if (frame.method === "openrouter.status") {
            socket.replyOk(frame.id, { key: { set: true } });
            return;
          }
          if (frame.method === "openrouter.models") {
            socket.replyOk(frame.id, { source: "fallback", models: [] });
            return;
          }
          if (frame.method === "devices.list") {
            socket.replyOk(frame.id, { devices: [SAMPLE_DEVICE] });
            return;
          }
          socket.replyOk(frame.id, {});
        };
        sockets.push(ws);
        return ws;
      },
    });
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });

    render(
      <QueryClientProvider client={queryClient}>
        <ApiProvider client={client} hosted>
          <MemoryRouter initialEntries={["/settings/tools#operator"]}>
            <OperatorCard />
          </MemoryRouter>
        </ApiProvider>
      </QueryClientProvider>,
    );

    await act(async () => {
      sockets[0]!.triggerOpen();
    });

    const readonly = await screen.findByTestId("operator-remote-readonly");
    expect(readonly).toHaveTextContent(
      "To change these settings, open zerohead on the computer running it.",
    );
    expect(readonly).toHaveTextContent("openrouter/anthropic/claude-sonnet-4-5");
    expect(readonly).toHaveTextContent("25 turns/hour");
    expect(screen.queryByRole("button", { name: /Save operator settings/ })).toBeNull();
    expect(calls).not.toContain("operator.config_set");
  });
});
