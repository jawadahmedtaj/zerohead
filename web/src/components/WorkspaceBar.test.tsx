import { useState } from "react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter, Route, Routes } from "react-router";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiProvider } from "../api/provider";
import type { MemorySearchHit } from "../api/types";
import { ZeroheadClient } from "../api/ws";
import { FakeWebSocket, SAMPLE_DEVICE } from "../test/fakeSocket";
import { ADA, COMPANY, NEVER_ANSWERED, renderInShell, RpcFailure, type RpcHandlers } from "../test/harness";
import { WorkspaceBar } from "./WorkspaceBar";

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
                // Defensive check: non-notes/people and traversal/malformed paths must never appear.
                hit("knowledge/q4-plan.md", "Knowledge Q4", 0.99),
                hit("decisions/q4-arch.md", "Decision Q4", 0.95),
                hit("skills/q4-review.md", "Skill Q4", 0.94),
                hit("teams/t1/q4.md", "Team Q4", 0.93),
                hit("notes/../knowledge/secret.md", "Traversal Q4", 0.98),
                hit("notes//empty-seg.md", "Empty Segment Q4", 0.97),
                hit("notes/bad\\slash.md", "Backslash Q4", 0.96),
                hit("notes/ctrl\nchar.md", "Control Q4", 0.96),
              ],
            };
          }
          return {
            hits: [
              hit("people/sarah-chen.md", "Sarah Chen", 0.85),
              hit("people/../decisions/hidden.md", "People Traversal", 0.99),
            ],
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

    for (const forbidden of [
      "Knowledge Q4",
      "Decision Q4",
      "Skill Q4",
      "Team Q4",
      "Traversal Q4",
      "Empty Segment Q4",
      "Backslash Q4",
      "Control Q4",
      "People Traversal",
    ]) {
      expect(within(dialog).queryByText(forbidden)).toBeNull();
    }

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

  it("hides query A hits immediately when query changes to B before B resolves", async () => {
    const { dialog, input } = await openSearch(
      {
        "memory.search": ({ query, folder }) => {
          if (query === "alpha" && folder === "notes") {
            return {
              hits: [hit("notes/2025-12-19-alpha.md", "Alpha Memo", 0.9, 1_766_100_000_000)],
            };
          }
          if (query === "beta") return NEVER_ANSWERED;
          return { hits: [] };
        },
      },
      56,
    );
    vi.useFakeTimers();

    fireEvent.change(input, { target: { value: "alpha" } });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(200);
    });
    expect(within(dialog).getByRole("link", { name: /Alpha Memo/ })).toBeInTheDocument();

    // Editing to "beta" immediately clears query A's hits before debounce/RPC finishes.
    fireEvent.change(input, { target: { value: "beta" } });
    expect(within(dialog).queryByRole("link", { name: /Alpha Memo/ })).toBeNull();
    expect(within(dialog).queryByRole("heading", { name: "Notes & People" })).toBeNull();
  });

  it("keeps surviving hits on partial RPC failure and deduplicates shared paths", async () => {
    const { dialog, input } = await openSearch(
      {
        "memory.search": ({ folder }) => {
          if (folder === "notes") {
            return {
              hits: [
                hit("notes/2025-12-19-dup.md", "Dup Low", 0.4, 1_766_100_000_000),
                hit("notes/2025-12-19-dup.md", "Dup High", 0.9, 1_766_100_000_000),
              ],
            };
          }
          throw new RpcFailure("internal", "people index busy");
        },
      },
      56,
    );
    vi.useFakeTimers();

    fireEvent.change(input, { target: { value: "dup" } });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(200);
    });

    const section = within(dialog).getByRole("region", { name: "Notes & People" });
    const links = within(section).getAllByRole("link");
    expect(links).toHaveLength(1);
    expect(links[0]).toHaveTextContent("Dup High");
    expect(links[0]).toHaveAttribute("href", "/memory/page/notes/2025-12-19-dup.md");
  });

  it("cancels recall on dialog Escape/close and navigates on Enter", async () => {
    const pending: string[] = [];
    const { sockets, dialog, input } = await openSearch(
      {
        "memory.search": () => NEVER_ANSWERED,
      },
      56,
    );
    const ws = sockets[0]!;
    const orig = ws.onSend;
    ws.onSend = (frame, socket) => {
      if (frame.method === "memory.search") {
        pending.push(frame.id);
        return;
      }
      orig?.(frame, socket);
    };
    vi.useFakeTimers();

    fireEvent.change(input, { target: { value: "cancelme" } });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(200);
    });
    expect(pending.length).toBeGreaterThan(0);

    // Escape closes the search dialog while recall is in flight.
    fireEvent.keyDown(dialog, { key: "Escape" });
    expect(screen.queryByRole("dialog")).toBeNull();

    // Late replies after close are discarded and do not reopen or pollute next open.
    await act(async () => {
      for (const id of pending) {
        ws.replyOk(id, { hits: [hit("notes/2025-12-19-stale.md", "Stale Close Hit", 0.9)] });
      }
      await Promise.resolve();
    });

    // Reopen, restore working handler, focus a recall link, and press Enter to navigate.
    ws.onSend = (frame, socket) => {
      if (frame.method === "memory.search") {
        const params = (frame.params ?? {}) as Record<string, unknown>;
        socket.replyOk(frame.id, {
          hits:
            params.folder === "notes"
              ? [hit("notes/2025-12-19-enter.md", "Enter Target", 0.9, 1_766_100_000_000)]
              : [],
        });
        return;
      }
      orig?.(frame, socket);
    };
    fireEvent.click(screen.getByRole("button", { name: "Search workspace" }));
    const reopened = screen.getByRole("dialog", { name: "Search workspace" });
    expect(within(reopened).queryByText("Stale Close Hit")).toBeNull();
    const reopenedInput = within(reopened).getByRole("searchbox");
    fireEvent.change(reopenedInput, { target: { value: "enter" } });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(200);
    });
    const link = within(reopened).getByRole("link", { name: /Enter Target/ });
    reopenedInput.focus();
    fireEvent.keyDown(reopenedInput, { key: "ArrowDown" });
    expect(document.activeElement).toBe(link);
    vi.useRealTimers();
    const user = userEvent.setup();
    await user.keyboard("{Enter}");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.getByText("Memory page")).toBeInTheDocument();
  });

  it("clears previous company hits and ignores stale replies when company switches", async () => {
    window.localStorage.setItem("zerohead.device_token", "tok-1");
    const pendingComp1: Array<{ id: string; folder: string }> = [];
    const sockets: FakeWebSocket[] = [];
    const client = new ZeroheadClient({
      createSocket: () => {
        const ws = new FakeWebSocket();
        ws.onSend = (frame, socket) => {
          const params = (frame.params ?? {}) as Record<string, unknown>;
          if (frame.method === "auth.login") {
            socket.replyOk(frame.id, {
              device: SAMPLE_DEVICE,
              server: { version: "0.1.0", api_level: 56, min_app_level: 1 },
            });
            return;
          }
          if (frame.method === "events.subscribe" || frame.method === "events.unsubscribe") {
            socket.replyOk(frame.id, {});
            return;
          }
          if (frame.method === "memory.search") {
            if (params.company_id === "comp-1" && params.query === "later") {
              pendingComp1.push({ id: frame.id, folder: String(params.folder ?? "") });
              return;
            }
            socket.replyOk(frame.id, {
              hits:
                params.company_id === "comp-1" && params.folder === "notes"
                  ? [hit("notes/2025-12-19-acme.md", "Acme Private Note", 0.9, 1_766_100_000_000)]
                  : [],
            });
            return;
          }
          socket.replyOk(frame.id, {});
        };
        sockets.push(ws);
        return ws;
      },
    });
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    let setActiveCompany!: (id: string) => void;
    function Harness() {
      const [cid, setCid] = useState("comp-1");
      setActiveCompany = setCid;
      return (
        <WorkspaceBar
          companyId={cid}
          companyName={cid === "comp-1" ? "Acme" : "Beta Co"}
          navigation={[{ to: "/", label: "Home" }]}
          agents={[ADA]}
          tasks={[]}
        />
      );
    }
    render(
      <QueryClientProvider client={queryClient}>
        <ApiProvider client={client}>
          <MemoryRouter initialEntries={["/"]}>
            <Routes>
              <Route path="/" element={<Harness />} />
            </Routes>
          </MemoryRouter>
        </ApiProvider>
      </QueryClientProvider>,
    );
    await act(async () => {
      sockets[0]!.triggerOpen();
    });

    fireEvent.click(screen.getByRole("button", { name: "Search workspace" }));
    const dialog = screen.getByRole("dialog", { name: "Search workspace" });
    const input = within(dialog).getByRole("searchbox");
    vi.useFakeTimers();

    // Query resolves for comp-1.
    fireEvent.change(input, { target: { value: "acme" } });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(200);
    });
    expect(within(dialog).getByText("Acme Private Note")).toBeInTheDocument();

    // Start an in-flight query on comp-1, then switch active company to comp-2.
    fireEvent.change(input, { target: { value: "later" } });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(200);
    });
    expect(pendingComp1).toHaveLength(2);

    act(() => {
      setActiveCompany("comp-2");
    });
    expect(within(dialog).queryByText("Acme Private Note")).toBeNull();

    // Late replies from comp-1 must be dropped after switching to comp-2.
    await act(async () => {
      for (const req of pendingComp1) {
        sockets[0]!.replyOk(req.id, {
          hits:
            req.folder === "notes"
              ? [hit("notes/2025-12-19-leak.md", "Comp1 Leak", 0.95, 1_766_100_000_000)]
              : [],
        });
      }
      await Promise.resolve();
    });
    expect(within(dialog).queryByText("Comp1 Leak")).toBeNull();
  });

  it("routes independent agents to /agents/:id and exposes no Assistants screen entry", async () => {
    const independent = { ...ADA, id: "agent-bo", name: "Bo", independent: true };
    const { dialog } = await openSearch(
      {
        "agents.list": () => ({ agents: [ADA, independent] }),
      },
      56,
    );
    expect(within(dialog).getByRole("link", { name: "Bo" })).toHaveAttribute("href", "/agents/agent-bo");
    expect(within(dialog).getByRole("link", { name: "Ada" })).toHaveAttribute("href", "/agents/agent-1");
    expect(within(dialog).queryByRole("link", { name: /Assistants/i })).toBeNull();
  });
});
