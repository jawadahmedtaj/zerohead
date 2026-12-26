import { lazy, Suspense } from "react";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { createMemoryRouter, Outlet, RouterProvider } from "react-router";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { appRoutes } from "../App";
import { RouteError } from "./RouteError";

const GONE = "Failed to fetch dynamically imported module: http://localhost:4747/assets/InboxPage-old.js";

function open(message: string) {
  const reload = vi.fn();
  const Broken = lazy(() => Promise.reject(new TypeError(message)));
  const router = createMemoryRouter([
    {
      path: "/",
      element: <><p>The shell</p><Outlet /></>,
      children: [
        {
          index: true,
          element: <Suspense fallback={null}><Broken /></Suspense>,
          errorElement: <RouteError reload={reload} />,
        },
      ],
    },
  ]);
  render(<RouterProvider router={router} />);
  return reload;
}

describe("a screen that cannot be drawn", () => {
  beforeEach(() => {
    window.sessionStorage.clear();
    vi.spyOn(console, "error").mockImplementation(() => {});
    vi.stubGlobal("fetch", vi.fn(async () => new Response("")));
  });
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  it("loads the page again by itself when an update took its file away", async () => {
    const reload = open(GONE);
    await vi.waitFor(() => expect(reload).toHaveBeenCalledTimes(1));
    expect(screen.getByText("The shell")).toBeInTheDocument();
  });

  it("does not load again and again, and does so on a press", async () => {
    window.sessionStorage.setItem("zerohead.reloaded_at", String(Date.now()));
    const reload = open(GONE);
    const button = await screen.findByRole("button", { name: "Try again" });
    expect(reload).not.toHaveBeenCalled();
    await userEvent.click(button);
    await vi.waitFor(() => expect(reload).toHaveBeenCalledTimes(1));
  });

  it("stays while the computer does not answer", async () => {
    vi.stubGlobal("fetch", vi.fn(async () => Promise.reject(new TypeError("offline"))));
    const reload = open(GONE);
    expect(await screen.findByText(/zerohead is not answering/)).toBeInTheDocument();
    expect(reload).not.toHaveBeenCalled();
  });

  it("says any other failure in plain words and waits", async () => {
    const reload = open("x is undefined");
    expect(await screen.findByText("This screen did not open")).toBeInTheDocument();
    expect(screen.queryByText(/x is undefined/)).not.toBeInTheDocument();
    expect(reload).not.toHaveBeenCalled();
  });

  it("covers every screen of the app", () => {
    for (const route of [...appRoutes, ...(appRoutes[1]?.children ?? [])]) {
      expect(route.errorElement, route.path).toBeTruthy();
    }
  });
});
