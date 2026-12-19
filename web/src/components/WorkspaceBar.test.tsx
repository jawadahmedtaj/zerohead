import { act, fireEvent, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { MemorySearchHit } from "../api/types";
import { ADA, COMPANY, NEVER_ANSWERED, renderInShell, RpcFailure, type RpcHandlers } from "../test/harness";

function hit(path: string, title: string, score: number, capturedAt?: number): MemorySearchHit {
  return {
    path,
    title,
    snippet: [{ text: title, matched: true }],
    score,
    ...(capturedAt !== undefined ? { captured_at: capturedAt } : {}),
  };
}

async function openSearch(handlers: RpcHandlers = {}, level = 56) {
  const view = await renderInShell({
    entry: "/",
    routes: [
      { path: "/", element: <p>Home</p> },
      { path: "/memory/page/*", element: <p>Memory page</p> },
    ],
    serverApiLevel: level,
    handlers: {
      "companies.list": () => ({ companies: [COMPANY] }),
      "agents.list": () => ({ agents: [ADA] }),
      ...handlers,
    },
  });
  fireEvent.click(await screen.findByRole("button", { name: "Search workspace" }));
  const dialog = await screen.findByRole("dialog", { name: "Search workspace" });
  const input = within(dialog).getByRole("searchbox");
  return { ...view, dialog, input };
}

afterEach(() => {
  window.localStorage.clear();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

describe("WorkspaceBar Notes & People recall", () => {
  it("does not call memory.search below API level 56", async () => {
    const { calls, input } = await openSearch({}, 55);
    vi.useFakeTimers();
    fireEvent.change(input, { target: { value: "roadmap" } });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(400);
    });
    expect(calls.filter((c) => c.method === "memory.search")).toHaveLength(0);
    expect(screen.queryByRole("heading", { name: "Notes & People" })).toBeNull();
  });

  it("ignores queries shorter than 2 characters and debounces by 180ms", async () => {
    const { calls, input } = await openSearch(
      {
        "memory.search": ({ folder }) => ({
          hits:
            folder === "notes"
              ? [hit("notes/2025-12-19-launch.md", "Launch memo", 0.9, 1_766_100_000_000)]
              : [],
        }),
      },
      56,
    );
    vi.useFakeTimers();

    // 1 character: no recall call even after 180ms.
    fireEvent.change(input, { target: { value: "l" } });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(250);
    });
    expect(calls.filter((c) => c.method === "memory.search")).toHaveLength(0);

    // Rapid typing resets the 180ms debounce window.
    fireEvent.change(input, { target: { value: "la" } });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(120);
    });
    expect(calls.filter((c) => c.method === "memory.search")).toHaveLength(0);

    fireEvent.change(input, { target: { value: "launch" } });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(179);
    });
    expect(calls.filter((c) => c.method === "memory.search")).toHaveLength(0);

    await act(async () => {
      await vi.advanceTimersByTimeAsync(2);
    });
    const searchCalls = calls.filter((c) => c.method === "memory.search");
    expect(searchCalls).toHaveLength(2);
    expect(searchCalls.map((c) => c.params.folder).sort()).toEqual(["notes", "people"]);
    for (const c of searchCalls) {
      expect(c.params.query).toBe("launch");
      expect(c.params.recency_weighted).toBe(true);
    }
    expect(screen.getByRole("heading", { name: "Notes & People" })).toBeInTheDocument();
  });

  it("renders only notes/ and people/ hits under Notes & People with memoryPageHref links", async () => {
    const { dialog, input } = await openSearch(
      {
        "memory.search": ({ folder }) => {
          if (folder === "notes") {
            return {
              hits: [
                hit("notes/2025-12-19-q4-plan.md", "Q4 Launch Plan", 0.92, 1_766_100_000_000),
                // Defensive check: non-notes/people paths must never appear in Notes & People.
                hit("knowledge/q4-plan.md", "Knowledge Q4", 0.99),
                hit("decisions/q4-arch.md", "Decision Q4", 0.95),
                hit("skills/q4-review.md", "Skill Q4", 0.94),
                hit("teams/t1/q4.md", "Team Q4", 0.93),
              ],
            };
          }
          return {
            hits: [hit("people/sarah-chen.md", "Sarah Chen", 0.85)],
          };
        },
      },
      56,
    );
    vi.useFakeTimers();

    fireEvent.change(input, { target: { value: "q4" } });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(200);
    });

    const section = within(dialog).getByRole("region", { name: "Notes & People" });
    const links = within(section).getAllByRole("link");
    expect(links).toHaveLength(2);
    expect(links[0]).toHaveAttribute("href", "/memory/page/notes/2025-12-19-q4-plan.md");
    expect(links[0]).toHaveTextContent("Q4 Launch Plan");
    expect(links[1]).toHaveAttribute("href", "/memory/page/people/sarah-chen.md");
    expect(links[1]).toHaveTextContent("Sarah Chen");

    expect(within(dialog).queryByText("Knowledge Q4")).toBeNull();
    expect(within(dialog).queryByText("Decision Q4")).toBeNull();
    expect(within(dialog).queryByText("Skill Q4")).toBeNull();
    expect(within(dialog).queryByText("Team Q4")).toBeNull();

    // Navigating via the hit link closes the search dialog and routes to the memory page.
    fireEvent.click(links[0]!);
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.getByText("Memory page")).toBeInTheDocument();
  });

  it("drops stale out-of-order responses when query changes", async () => {
    const pending: Array<{ id: string; query: string; folder: string }> = [];
    const { sockets, dialog, input } = await openSearch(
      {
        "memory.search": () => NEVER_ANSWERED,
      },
      56,
    );
    vi.useFakeTimers();

    const ws = sockets[0]!;
    const originalOnSend = ws.onSend;
    ws.onSend = (frame, socket) => {
      if (frame.method === "memory.search") {
        const params = (frame.params ?? {}) as Record<string, unknown>;
        pending.push({
          id: frame.id,
          query: String(params.query ?? ""),
          folder: String(params.folder ?? ""),
        });
        return;
      }
      originalOnSend?.(frame, socket);
    };

    // First query ("alpha") fires after 180ms and stays in flight.
    fireEvent.change(input, { target: { value: "alpha" } });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(200);
    });
    expect(pending.filter((p) => p.query === "alpha")).toHaveLength(2);

    // Second query ("beta") fires after another 180ms.
    fireEvent.change(input, { target: { value: "beta" } });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(200);
    });
    const betaReqs = pending.filter((p) => p.query === "beta");
    const alphaReqs = pending.filter((p) => p.query === "alpha");
    expect(betaReqs).toHaveLength(2);

    // Newer "beta" resolves first.
    await act(async () => {
      for (const req of betaReqs) {
        ws.replyOk(req.id, {
          hits:
            req.folder === "notes"
              ? [hit("notes/2025-12-19-beta.md", "Beta Note", 0.9, 1_766_100_000_000)]
              : [],
        });
      }
      await Promise.resolve();
    });
    expect(within(dialog).getByText("Beta Note")).toBeInTheDocument();

    // Older "alpha" resolves late — must be ignored!
    await act(async () => {
      for (const req of alphaReqs) {
        ws.replyOk(req.id, {
          hits:
            req.folder === "notes"
              ? [hit("notes/2025-12-10-alpha.md", "Stale Alpha Note", 0.95, 1_765_000_000_000)]
              : [],
        });
      }
      await Promise.resolve();
    });
    expect(within(dialog).getByText("Beta Note")).toBeInTheDocument();
    expect(within(dialog).queryByText("Stale Alpha Note")).toBeNull();
  });

  it("degrades silently on memory.search RPC error without crashing Workspace Search", async () => {
    const { dialog, input } = await openSearch(
      {
        "memory.search": () => {
          throw new RpcFailure("internal", "index busy");
        },
      },
      56,
    );
    vi.useFakeTimers();

    fireEvent.change(input, { target: { value: "ada" } });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(200);
    });

    // Local matches (Ada) remain usable and no Notes & People section or error banner crashes UI.
    expect(within(dialog).getByRole("link", { name: "Ada" })).toBeInTheDocument();
    expect(within(dialog).queryByRole("heading", { name: "Notes & People" })).toBeNull();
  });

  it("caps merged Notes & People results to 6 sorted hits and supports Arrow keyboard navigation", async () => {
    const { dialog, input } = await openSearch(
      {
        "memory.search": ({ folder }) => {
          if (folder === "notes") {
            return {
              hits: [1, 2, 3, 4].map((n) =>
                hit(`notes/2025-12-1${n}-note-${n}.md`, `Note ${n}`, 0.5 + n * 0.1, 1_766_000_000_000 + n),
              ),
            };
          }
          return {
            hits: [1, 2, 3, 4].map((n) =>
              hit(`people/person-${n}.md`, `Person ${n}`, 0.45 + n * 0.1),
            ),
          };
        },
      },
      56,
    );
    vi.useFakeTimers();

    fireEvent.change(input, { target: { value: "sync" } });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(200);
    });

    const section = within(dialog).getByRole("region", { name: "Notes & People" });
    const links = within(section).getAllByRole("link");
    expect(links).toHaveLength(6);
    expect(links[0]).toHaveTextContent("Note 4");
    expect(links[1]).toHaveTextContent("Person 4");

    // ArrowDown moves focus from the search input into the first result link.
    input.focus();
    fireEvent.keyDown(input, { key: "ArrowDown" });
    expect(document.activeElement).toBe(links[0]);
    fireEvent.keyDown(links[0]!, { key: "ArrowDown" });
    expect(document.activeElement).toBe(links[1]);
    fireEvent.keyDown(links[1]!, { key: "ArrowUp" });
    expect(document.activeElement).toBe(links[0]);
  });
});
