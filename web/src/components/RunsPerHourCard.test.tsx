import { cleanup, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it } from "vitest";
import { RUN_USAGE_API_LEVEL, RUNS_PER_HOUR_API_LEVEL } from "../api/serverInfo";
import type { AgentRunUsage, InstanceSettings } from "../api/types";
import { renderInShell, type RpcHandlers } from "../test/harness";
import { mountHosted } from "../test/hostedHarness";
import { RunsPerHourCard } from "./RunsPerHourCard";

const LABEL = "Maximum runs each agent starts in an hour";

const SETTINGS: InstanceSettings = {
  max_runs: 2,
  default_max_runs: 2,
  min_max_runs: 1,
  max_max_runs: 64,
  max_runs_source: "default",
  runs_per_hour: 12,
  default_runs_per_hour: 12,
  min_runs_per_hour: 1,
  max_runs_per_hour: 240,
  runs_per_hour_source: "default",
};

const card = (handlers: RpcHandlers = {}, serverApiLevel = RUNS_PER_HOUR_API_LEVEL) =>
  renderInShell({
    entry: "/",
    routes: [{ index: true, element: <RunsPerHourCard /> }],
    handlers,
    serverApiLevel,
  });

afterEach(() => {
  cleanup();
  window.localStorage.clear();
});

describe("Settings → General → Runs per agent per hour", () => {
  it("stays hidden on a computer below its API level", async () => {
    await card({ "instance.settings": () => ({ settings: SETTINGS }) }, RUNS_PER_HOUR_API_LEVEL - 1);
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(screen.queryByTestId("runs-per-hour-card")).toBeNull();
  });

  it("checks the range, then saves only the hourly limit", async () => {
    const user = userEvent.setup();
    const { calls } = await card({
      "instance.settings": () => ({ settings: SETTINGS }),
      "instance.update_settings": (params) => ({
        settings: {
          ...SETTINGS,
          runs_per_hour: params.runs_per_hour as number,
          runs_per_hour_source: "setting",
        },
      }),
    });
    const updates = () => calls.filter((call) => call.method === "instance.update_settings");
    const input = await screen.findByLabelText(LABEL);
    expect(input).toHaveValue(12);
    expect(screen.getByText(/Default is 12 \(1–240\)\. At the limit/)).toBeInTheDocument();

    await user.clear(input);
    await user.type(input, "0");
    await user.click(screen.getByRole("button", { name: "Save" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Enter a whole number from 1 to 240.");
    expect(updates()).toHaveLength(0);

    await user.clear(input);
    await user.type(input, "30");
    await user.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(updates()).toHaveLength(1));
    expect(updates()[0]!.params).toEqual({ runs_per_hour: 30 });
    await waitFor(() => expect(screen.getByRole("button", { name: "Save" })).toBeDisabled());
    expect(input).toHaveValue(30);
  });

  it("is read-only when the server was started with the flag or the variable", async () => {
    for (const [source, named] of [
      ["flag", "--runs-per-hour"],
      ["env", "ZEROHEAD_RUNS_PER_HOUR"],
    ] as const) {
      await card({
        "instance.settings": () => ({
          settings: { ...SETTINGS, runs_per_hour: 0, runs_per_hour_source: source },
        }),
      });
      expect(await screen.findByTestId("runs-per-hour-value")).toHaveTextContent(
        "0 runs per agent per hour",
      );
      expect(screen.getByTestId("runs-per-hour-override")).toHaveTextContent(named);
      expect(screen.queryByRole("button", { name: "Save" })).toBeNull();
      cleanup();
    }
  });

  it("is read-only over Connect", async () => {
    const view = mountHosted(<RunsPerHourCard />, {
      respond: (method) => {
        if (method === "connect.status") {
          return {
            status: {},
            server: { version: "0.27.0", api_level: RUNS_PER_HOUR_API_LEVEL, min_app_level: 1 },
          };
        }
        if (method === "instance.settings") return { settings: SETTINGS };
        return undefined;
      },
    });
    await view.open();
    expect(await screen.findByTestId("runs-per-hour-value")).toHaveTextContent(
      "12 runs per agent per hour (default)",
    );
    expect(screen.getByTestId("runs-per-hour-remote")).toHaveTextContent(
      "Change this on the computer itself.",
    );
  });

  it("draws a bar per agent under the editor, and says when a full one can start again", async () => {
    const used = (n: number, runs: number, next: number | null = null): AgentRunUsage => ({
      company_id: n === 1 ? "company-2" : "company-1",
      company_name: n === 1 ? "South" : "North",
      agent_id: `agent-${n}`,
      agent_name: `Agent ${n}`,
      runs,
      next_start_at: next,
    });
    const user = userEvent.setup();
    await card(
      {
        "instance.settings": () => ({ settings: SETTINGS }),
        "instance.run_usage": () => ({
          agents: [used(1, 14, Date.now() + 60_000), used(2, 3), ...[3, 4, 5, 6].map((n) => used(n, 1))],
        }),
      },
      RUN_USAGE_API_LEVEL,
    );
    const full = await screen.findByRole("progressbar", { name: /^Agent 1 \(South\)/ });
    expect(full).toHaveAttribute("aria-valuenow", "100");
    expect(full).toHaveAttribute("aria-valuetext", "14 of 12 used");
    expect(screen.getAllByText(/Its next run can start at/)).toHaveLength(1);
    expect(screen.getByRole("progressbar", { name: /^Agent 2/ })).toHaveAttribute(
      "aria-valuenow",
      "25",
    );
    expect(screen.getAllByRole("progressbar")).toHaveLength(5);
    await user.click(screen.getByRole("button", { name: "Show all 6 agents" }));
    expect(screen.getAllByRole("progressbar")).toHaveLength(6);
  });

  it("says when nothing is used, and asks nothing below API level 70", async () => {
    const handlers: RpcHandlers = {
      "instance.settings": () => ({ settings: SETTINGS }),
      "instance.run_usage": () => ({ agents: [] }),
    };
    await card(handlers, RUN_USAGE_API_LEVEL);
    expect(await screen.findByText("No agent has started a run in the last hour.")).toBeInTheDocument();
    cleanup();
    const { calls } = await card(handlers);
    await screen.findByLabelText(LABEL);
    expect(screen.queryByTestId("run-usage")).toBeNull();
    expect(calls.some((call) => call.method === "instance.run_usage")).toBe(false);
  });
});
