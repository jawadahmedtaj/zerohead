import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router";
import { afterEach, describe, expect, it } from "vitest";
import { ApiProvider } from "../api/provider";
import type { Activity } from "../api/types";
import { ZeroheadClient } from "../api/ws";
import { FakeWebSocket, SAMPLE_DEVICE, type SentFrame } from "../test/fakeSocket";
import { ActivityPage } from "./ActivityPage";

function makeActivity(id: string, action: string, entityId: string): Activity {
  return {
    id,
    actor: "user",
    action,
    entity_type: "task",
    entity_id: entityId,
    details: { note: action },
    created_at: 10_000,
  };
}

describe("ActivityPage", () => {
  afterEach(() => {
    window.localStorage.clear();
  });

  function mountActivityPage(
    onFrame: (frame: SentFrame, ws: FakeWebSocket) => void,
  ) {
    window.localStorage.setItem("zerohead.device_token", "tok-1");
    window.localStorage.setItem("zerohead.active_company_id", "comp-a");

    const sockets: FakeWebSocket[] = [];
    const client = new ZeroheadClient({
      baseReconnectMs: 60_000,
      maxReconnectMs: 60_000,
      jitterRatio: 0,
      createSocket: () => {
        const ws = new FakeWebSocket();
        ws.onSend = onFrame;
        sockets.push(ws);
        return ws;
      },
    });
    const queryClient = new QueryClient({
      defaultOptions: { queries: { retry: false, staleTime: 30_000 } },
    });

    render(
      <QueryClientProvider client={queryClient}>
        <ApiProvider client={client}>
          <MemoryRouter initialEntries={["/activity"]}>
            <ActivityPage />
          </MemoryRouter>
        </ApiProvider>
      </QueryClientProvider>,
    );

    return { sockets, client, queryClient };
  }

  it("still keeps previous activity visible while loading more pages for the same company", async () => {
    const user = userEvent.setup();
    const firstPage: Activity[] = Array.from({ length: 50 }, (_, idx) =>
      makeActivity(`act-${idx + 1}`, `alpha.event.${idx + 1}`, `task-${idx + 1}`),
    );
    let pendingMoreId: string | null = null;

    const { sockets } = mountActivityPage((frame, ws) => {
      switch (frame.method) {
        case "auth.login":
          ws.replyOk(frame.id, { device: SAMPLE_DEVICE });
          break;
        case "events.subscribe":
        case "events.unsubscribe":
          ws.replyOk(frame.id, {});
          break;
        case "activity.list":
          if (frame.params?.limit === 50) {
            ws.replyOk(frame.id, { activity: firstPage });
          } else {
            pendingMoreId = frame.id;
          }
          break;
        case "agents.list":
          ws.replyOk(frame.id, { agents: [] });
          break;
        case "tasks.list":
          ws.replyOk(frame.id, { tasks: [] });
          break;
        case "projects.list":
          ws.replyOk(frame.id, { projects: [] });
          break;
      }
    });

    await act(async () => {
      sockets[0]!.triggerOpen();
    });

    expect(await screen.findByText("alpha.event.1")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Load more" }));

    await waitFor(() => {
      expect(pendingMoreId).not.toBeNull();
    });
    // Same company paging MUST keep existing rows visible while loading more
    expect(screen.getByText("alpha.event.1")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Loading more…" })).toBeDisabled();

    // Finish loading page 2
    await act(async () => {
      sockets[0]!.replyOk(pendingMoreId!, {
        activity: [
          ...firstPage,
          makeActivity("act-51", "alpha.event.51", "task-51"),
        ],
      });
    });

    expect(await screen.findByText("alpha.event.51")).toBeInTheDocument();
  });
});
