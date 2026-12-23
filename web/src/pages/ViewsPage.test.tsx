import { fireEvent, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it } from "vitest";
import { COMPANY, renderInShell } from "../test/harness";
import { HomePage } from "./HomePage";
import ViewsPage from "./ViewsPage";

const routes = [
  { path: "/", element: <HomePage /> },
  { path: "/views/:id?", element: <ViewsPage /> },
];

const view = {
  company_id: COMPANY.id, id: "week", title: "What changed this week?", description: null,
  sections: [{ kind: "spend_comparison", days: 7 }], created_at: 1, updated_at: 1,
};
const results = [{ kind: "metric_table", title: "Agent spend", columns: ["Period"], rows: [["Latest"]] }];

it("creates, reads, edits and confirms deletion of a saved view", async () => {
  const user = userEvent.setup();
  let saved: unknown[] = [];
  const { calls } = await renderInShell({
    entry: "/views", routes, serverApiLevel: 66,
    handlers: {
      "lenses.list": () => saved,
      "lenses.create": (p) => (saved = [{ ...view, ...p }])[0],
      "lenses.update": (p) => (saved = [{ ...view, ...p }])[0],
      "lenses.delete": () => { saved = []; return {}; },
      "lenses.evaluate": () => results,
    },
  });
  await user.click(await screen.findByRole("button", { name: "New view" }));
  await user.type(screen.getByLabelText("Title"), "Weekly");
  await user.selectOptions(screen.getByLabelText("Show"), "spend_comparison");
  await user.click(screen.getByText("Save view"));
  expect(await screen.findByRole("heading", { name: "Weekly" })).toBeVisible();
  expect(await screen.findByRole("cell", { name: "Latest" })).toBeVisible();
  await user.click(screen.getByText("Edit view"));
  await user.type(screen.getByLabelText("Title"), " review");
  await user.click(screen.getByText("Save view"));
  expect(await screen.findByRole("heading", { name: "Weekly review" })).toBeVisible();
  await user.click(screen.getByText("Delete view"));
  expect(calls.some((c) => c.method === "lenses.delete")).toBe(false);
  await user.click(screen.getByText("Confirm delete"));
  expect(await screen.findByText("New view")).toBeVisible();
  expect(saved).toHaveLength(0);
  expect(calls.filter((c) => c.method === "lenses.create")[0]?.params.sections).toEqual(view.sections);
});

it("pins saved views on Home and opens question-shaped titles locally with Enter", async () => {
  const user = userEvent.setup();
  const { calls } = await renderInShell({
    entry: "/", routes, serverApiLevel: 66,
    handlers: {
      "operator.config_get": () => ({ config: { enabled: true, adapter: "pi", model: "openrouter/vendor/model" } }),
      "lenses.list": () => [view],
      "lenses.evaluate": () => results,
    },
  });
  const pinned = await screen.findByRole("region", { name: "Pinned views" });
  expect(within(pinned).getByText(view.title)).toHaveAttribute("href", "/views/week");
  fireEvent.keyDown(window, { key: "k", ctrlKey: true });
  const dialog = await screen.findByRole("dialog", { name: "Search workspace" });
  await within(dialog).findByRole("link", { name: view.title });
  await user.type(within(dialog).getByRole("searchbox"), view.title + "{Enter}");
  expect(await screen.findByRole("heading", { name: view.title })).toBeVisible();
  expect(calls.some((c) => c.method === "operator.ask")).toBe(false);
});

it("does not query or show views on an Operator-only server", async () => {
  const { calls } = await renderInShell({ entry: "/views", routes, serverApiLevel: 65, handlers: {} });
  expect(await screen.findByText(/API level 66/)).toBeVisible();
  expect(calls.some((c) => c.method.startsWith("lenses."))).toBe(false);
});
