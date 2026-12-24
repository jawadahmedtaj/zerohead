import { act, cleanup, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it } from "vitest";
import type { Routine } from "../api/types";
import { useApi } from "../api/provider";
import { ADA, COMPANY, renderInShell, type RpcHandlers } from "../test/harness";
import { RoutineDetailPage } from "./RoutineDetailPage";
import { RoutinesPage, visibleRoutines } from "./RoutinesPage";

afterEach(() => {
  cleanup();
  window.localStorage.clear();
});

const ROUTES = [
  { path: "routines", element: <RoutinesPage /> },
  { path: "routines/:routineId", element: <RoutineDetailPage /> },
];

const ROUTINE: Routine = {
  id: "routine-1",
  title: "Morning check",
  instructions: "Read the inbox.",
  agent_id: ADA.id,
  schedule: { kind: "daily", at: "09:00" },
  time_zone: "UTC",
  paused: false,
  notify: "each_time",
  next_due_at: Date.UTC(2030, 0, 1, 9, 0),
  created_at: 1,
  updated_at: 1,
};

function computer() {
  const handlers: RpcHandlers = {
    "agents.list": () => ({ agents: [ADA] }),
    "routines.list": () => ({ routines: [ROUTINE] }),
    "tasks.list": () => ({ tasks: [] }),
    "routines.run_now": () => {
      throw new Error("not reached in this test");
    },
  };
  return handlers;
}

describe("Routines (plan/20)", () => {
  it("asks nothing of a computer older than routines, on the list or a routine's page", async () => {
    for (const entry of ["/routines", "/routines/routine-1"]) {
      const { calls } = await renderInShell({ entry, routes: ROUTES, handlers: computer(), serverApiLevel: 16 });
      const main = await screen.findByRole("main");
      expect(
        await within(main).findByText("This computer runs a zerohead without routines. Update it to use them."),
      ).toBeInTheDocument();
      expect(within(main).queryByRole("button", { name: "New routine" })).toBeNull();
      expect(calls.filter((c) => c.method.startsWith("routines."))).toEqual([]);
      // Nor its tasks: a computer that knows no `routine_id` would answer with every task.
      expect(calls.filter((c) => c.method === "tasks.list" && "routine_id" in c.params)).toEqual([]);
      cleanup();
    }
  });

  it("lists each routine in words at level 17, and Run now asks before it sends anything", async () => {
    const { calls } = await renderInShell({
      entry: "/routines/routine-1",
      routes: ROUTES,
      handlers: computer(),
      serverApiLevel: 17,
    });
    const main = await screen.findByRole("main");
    expect(await within(main).findByRole("heading", { level: 1, name: "Morning check" })).toBeInTheDocument();
    await userEvent.click(within(main).getByRole("button", { name: "Run now" }));
    expect(await screen.findByRole("dialog", { name: "Give Ada this task now?" })).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Go back" }));
    expect(calls.filter((c) => c.method === "routines.run_now")).toEqual([]);
  });
});

let switchCompany: (id: string) => void = () => undefined;
function ListPage() {
  switchCompany = useApi().setActiveCompanyId;
  return <RoutinesPage />;
}
const LIST_ROUTES = [
  { path: "routines", element: <ListPage /> },
  { path: "routines/:routineId", element: <p>routine page</p> },
];
const OTHER = { ...COMPANY, id: "comp-2", name: "Globex" };
const BO = { ...ADA, id: "agent-bo", name: "Bo", archived_at: 5 };

function routineOf(id: string, over: Partial<Routine>): Routine {
  return { ...ROUTINE, id, title: id, ...over };
}
const LIST: Routine[] = [
  routineOf("Undated", { next_due_at: undefined }),
  routineOf("Later", { next_due_at: 300 }),
  routineOf("Bo paused", { agent_id: BO.id, paused: true, next_due_at: undefined }),
  routineOf("Sooner", { next_due_at: 100 }),
  routineOf("Also later", { next_due_at: 300 }),
];

function listComputer(routines: Routine[] = LIST) {
  const handlers: RpcHandlers = {
    "companies.list": () => ({ companies: [COMPANY, OTHER] }),
    "agents.list": (p) => ({ agents: p.archived ? [BO] : p.deleted ? [] : [ADA] }),
    "routines.list": (p) => ({ routines: p.company_id === COMPANY.id ? routines : [routineOf("Globex job", {})] }),
  };
  return handlers;
}

function titles(): string[] {
  const list = screen.getByRole("list", { name: "Routines" });
  return within(list)
    .getAllByRole("link")
    .map((link) => link.querySelector(".task-title")?.textContent ?? "");
}

/** The one state button drawn as chosen: `tasks.css` styles it only inside `.grouping`. */
function expectChosen(main: HTMLElement, name: string) {
  const chosen = main.querySelectorAll('.grouping .filter[aria-pressed="true"]');
  expect(chosen).toHaveLength(1);
  expect(chosen[0]).toHaveAccessibleName(name);
}

describe("Routines list filters", () => {
  it("orders without touching the loaded list: soonest first, undated last, ties stable", () => {
    const copy = [...LIST];
    const sorted = visibleRoutines(LIST, { show: "all", agent: "", order: "due" }).map((r) => r.id);
    expect(sorted).toEqual(["Sooner", "Later", "Also later", "Undated", "Bo paused"]);
    expect(LIST).toEqual(copy);
  });

  it("filters by state and agent together, resets, and keeps the totals and links", async () => {
    const { calls } = await renderInShell({ entry: "/routines", routes: LIST_ROUTES, handlers: listComputer(), serverApiLevel: 17 });
    const main = await screen.findByRole("main");
    expect(await within(main).findByRole("heading", { level: 1, name: "5 routines, 1 paused." })).toBeInTheDocument();
    expect(titles()).toEqual(["Undated", "Later", "Bo paused", "Sooner", "Also later"]);
    expectChosen(main, "All");
    const before = calls.length;

    const agent = within(main).getByRole("combobox", { name: "Filter by agent" });
    const options = within(agent).getAllByRole("option").map((o) => o.textContent);
    expect(options).toEqual(["Any agent", "Ada", "Bo"]);

    await userEvent.click(within(main).getByRole("button", { name: "Paused" }));
    expect(within(main).getByRole("button", { name: "Paused" })).toHaveAttribute("aria-pressed", "true");
    expectChosen(main, "Paused");
    expect(titles()).toEqual(["Bo paused"]);
    expect(within(main).getByRole("link", { name: /Bo paused/ })).toHaveAttribute("href", "/routines/Bo paused");

    await userEvent.selectOptions(agent, ADA.id);
    expect(within(main).queryByRole("list", { name: "Routines" })).toBeNull();
    expect(within(main).getByRole("status")).toHaveTextContent("No routines match these filters.");
    expect(within(main).queryByText(/Nothing runs on a schedule yet/)).toBeNull();
    expect(within(main).getByRole("heading", { level: 1, name: "5 routines, 1 paused." })).toBeInTheDocument();

    await userEvent.click(within(main).getByRole("button", { name: "Active" }));
    expectChosen(main, "Active");
    await userEvent.selectOptions(within(main).getByRole("combobox", { name: "Order routines" }), "due");
    expect(titles()).toEqual(["Sooner", "Later", "Also later", "Undated"]);

    await userEvent.click(within(main).getByRole("button", { name: "Reset" }));
    expect(titles()).toEqual(["Undated", "Later", "Bo paused", "Sooner", "Also later"]);
    expect(within(main).getByRole("combobox", { name: "Filter by agent" })).toHaveValue("");
    expect(within(main).getByRole("button", { name: "All" })).toHaveAttribute("aria-pressed", "true");
    expectChosen(main, "All");
    expect(calls.slice(before)).toEqual([]);
  });

  it("keeps the empty state for no routines and starts each company with its own view", async () => {
    await renderInShell({ entry: "/routines", routes: LIST_ROUTES, handlers: listComputer(), serverApiLevel: 17 });
    const main = await screen.findByRole("main");
    await within(main).findByRole("heading", { level: 1, name: "5 routines, 1 paused." });
    await userEvent.click(within(main).getByRole("button", { name: "Paused" }));
    await act(async () => switchCompany(OTHER.id));
    expect(await within(main).findByRole("heading", { level: 1, name: "1 routine." })).toBeInTheDocument();
    expect(within(main).getByRole("button", { name: "All" })).toHaveAttribute("aria-pressed", "true");
    expect(titles()).toEqual(["Globex job"]);
    cleanup();

    await renderInShell({ entry: "/routines", routes: LIST_ROUTES, handlers: listComputer([]), serverApiLevel: 17 });
    const empty = await screen.findByRole("main");
    expect(await within(empty).findByText(/Nothing runs on a schedule yet/)).toBeInTheDocument();
    expect(within(empty).queryByRole("group", { name: "Show routines" })).toBeNull();
  });
});
