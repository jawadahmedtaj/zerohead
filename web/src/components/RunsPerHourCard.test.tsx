import { cleanup, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it } from "vitest";
import { RUNS_PER_HOUR_API_LEVEL } from "../api/serverInfo";
import type { InstanceSettings } from "../api/types";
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
});
