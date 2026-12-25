import { cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import * as provider from "../api/provider";
import type { Agent, BotFileInfo, BotFilesView, MemoryProposal } from "../api/types";
import { AgentMemoryScope } from "../components/memory/AgentMemoryScope";
import { ADA, RpcFailure, renderInShell } from "../test/harness";
import { AgentDetailPage } from "./AgentDetailPage";
import { AgentsPage } from "./AgentsPage";
import { HomePage } from "./HomePage";
import { InboxPage } from "./InboxPage";
import { MemoryPagesPage } from "./MemoryPagesPage";
import { MemoryPageViewPage } from "./MemoryPageViewPage";
import { MemorySearchPage } from "./MemorySearchPage";
import { RunDetailPage } from "./RunDetailPage";
import { RunFeedbackBar } from "../components/skills/RunFeedbackBar";
import { SlashMenu } from "../components/slash/SlashMenu";

/**
 * An agent's own files on screen (`plan/51` §6): its `soul.md` and `memory.md`, the owner's
 * decisions about them, and the memory every agent has from API level 72.
 */

const TEAM: Agent = { ...ADA, instructions: "Be brief.", independent: false };
const SOL: Agent = { ...ADA, id: "agent-sol", name: "Sol", title: "Assistant", independent: true };
const BO: Agent = { ...ADA, id: "agent-bo", name: "Bo", title: "Designer" };
const IDS = { company_id: "comp-1", agent_id: ADA.id };

const soul = (over: Partial<BotFileInfo> = {}): BotFileInfo => ({
  path: "soul.md",
  approved: "Be brief.",
  state: "saved",
  ...over,
});
const notes = (over: Partial<BotFileInfo> = {}): BotFileInfo => ({
  path: "memory.md",
  approved: "Likes tea.",
  state: "saved",
  ...over,
});
const CHANGED = soul({
  state: "changed",
  review_id: "review-1",
  observed: "Be loud.",
  observed_hash: "hash-1",
  diff: "diff --git a/soul.md b/soul.md\nindex 1..2 100644\n--- a/soul.md\n+++ b/soul.md\n@@ -1 +1 @@\n-Be brief.\n\\ No newline at end of file\n+Be loud.\n\\ No newline at end of file\n",
});
const SUGGESTED = notes({
  proposal: { review_id: "review-2", text: "Likes tea.\nHates noise.", message: "You told me so", created_at: 1 },
});

const ROUTES = [
  { index: true, element: <HomePage /> },
  { path: "agents", element: <AgentsPage /> },
  { path: "agents/:agentId", element: <AgentDetailPage /> },
  { path: "inbox", element: <InboxPage /> },
  { path: "runs/:runId", element: <RunDetailPage /> },
  { path: "feedback", element: <RunFeedbackBar runId="run-1" agentId={ADA.id} agentName="Ada" /> },
  {
    path: "agents/:agentId/memory",
    element: <AgentMemoryScope />,
    children: [
      { index: true, element: <MemoryPagesPage /> },
      { path: "search", element: <MemorySearchPage /> },
      { path: "page/*", element: <MemoryPageViewPage /> },
    ],
  },
];

type Params = Record<string, unknown>;

/** The computer: the agents, and one agent's files that each call may change. */
async function open(options: {
  entry?: string;
  agent?: Agent;
  others?: Agent[];
  files?: BotFileInfo[];
  company_read?: boolean;
  level?: number;
  resolve?: (params: Params, view: BotFilesView) => BotFilesView;
  extra?: Record<string, (p: Params) => unknown>;
}) {
  window.localStorage.setItem("zerohead.agent_settings_open", "1");
  const user = userEvent.setup();
  const agent = options.agent ?? TEAM;
  const state: { view: BotFilesView } = {
    view: {
      agent_id: agent.id,
      revision: 7,
      company_read: options.company_read ?? false,
      files: options.files ?? [soul(), notes()],
    },
  };
  const everyone = [agent, ...(options.others ?? [])];
  const rendered = await renderInShell({
    entry: options.entry ?? `/agents/${agent.id}`,
    routes: ROUTES,
    serverApiLevel: options.level ?? 72,
    handlers: {
      "agents.list": (p) => ({ agents: p.archived || p.deleted ? [] : everyone.filter((a) => !a.archived_at) }),
      "agents.get": (p) => ({ agent: everyone.find((a) => a.id === p.agent_id) }),
      "bot_files.get": (p) =>
        p.agent_id === agent.id
          ? state.view
          : { agent_id: p.agent_id, revision: 0, company_read: false, files: [soul(), notes()] },
      "bot_files.resolve": (p) => (state.view = options.resolve?.(p, state.view) ?? state.view),
      "bot_files.set_access": (p) =>
        (state.view = { ...state.view, revision: 8, company_read: Boolean(p.company_read) }),
      ...options.extra,
    },
  });
  const sent = (method: string) => rendered.calls.filter((c) => c.method === method).map((c) => c.params);
  return { user, state, sent, ...rendered };
}

afterEach(() => vi.restoreAllMocks());

const main = () => within(screen.getByRole("main"));
const settled = (view: BotFilesView, ...files: BotFileInfo[]): BotFilesView => ({ ...view, revision: 9, files });

describe("the files on an agent's page", () => {
  it("shows its notes beside its instructions, with each file's state", async () => {
    await open({});
    const section = await screen.findByTestId("agent-notes");
    expect(await within(section).findByText("Likes tea.")).toBeInTheDocument();
    expect(section).toHaveTextContent("It reads the first 4,000 characters in every run");
    expect(screen.getByTestId("file-soul.md")).toHaveTextContent("soul.md Saved on the computer.");
    expect(screen.getByTestId("file-memory.md")).toHaveTextContent("memory.md Saved on the computer.");
    expect(screen.queryByRole("list", { name: "Files that wait for you" })).toBeNull();
  });

  it("says a file that waits, is too large or has a double, with nothing to press", async () => {
    await open({
      files: [
        soul({ state: "too_large", long: true, approved: "x".repeat(9_000) }),
        notes({ state: "unavailable", lookalikes: ["MEMORY.md"] }),
      ],
    });
    const first = await screen.findByTestId("file-soul.md");
    expect(first).toHaveTextContent("Over 256 KiB, so no file is written");
    expect(first).toHaveTextContent("This has 9,000 characters, which is long.");
    const second = screen.getByTestId("file-memory.md");
    expect(second).toHaveTextContent("Its folder on the computer cannot be opened");
    expect(second).toHaveTextContent("There is also MEMORY.md in the folder. Only memory.md is used.");
    expect(within(first).queryByRole("button")).toBeNull();
    expect(within(second).queryByRole("button")).toBeNull();
  });

  it("saves the notes over exactly what was shown, once", async () => {
    let content = "Likes tea.";
    const { user, sent, state } = await open({
      extra: {
        "memory.read": () => ({ page: { path: "memory.md", title: "memory.md", content, revision: "rev-1" } }),
        "memory.write": (p) => {
          content = String(p.content);
          state.view = settled(state.view, soul(), notes({ approved: content }));
          return { change: { id: "", paths: [], changed: true }, revision: "rev-2" };
        },
      },
    });
    await user.click(await screen.findByRole("button", { name: "Notes. Press to change." }));
    const field = screen.getByRole("textbox", { name: "Notes" });
    await user.clear(field);
    await user.type(field, "Likes coffee.");
    await user.dblClick(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(sent("memory.write")).toHaveLength(1));
    expect(sent("memory.write")[0]).toEqual({
      ...IDS,
      path: "memory.md",
      content: "Likes coffee.",
      base_revision: "rev-1",
    });
    expect(await screen.findByRole("button", { name: "Notes. Press to change." })).toHaveTextContent("Likes coffee.");
  });

  it("writes nothing over notes that changed since they were shown", async () => {
    const { user, sent } = await open({
      extra: {
        "memory.read": () => ({
          page: { path: "memory.md", title: "memory.md", content: "Written by Ada.", revision: "rev-5" },
        }),
      },
    });
    await user.click(await screen.findByRole("button", { name: "Notes. Press to change." }));
    await user.type(screen.getByRole("textbox", { name: "Notes" }), " And coffee.");
    await user.click(screen.getByRole("button", { name: "Save" }));
    expect(await screen.findByText(/changed in the meantime/)).toBeInTheDocument();
    expect(sent("memory.write")).toHaveLength(0);
    expect(screen.getByRole("textbox", { name: "Notes" })).toHaveValue("Likes tea. And coffee.");
  });

  it("keeps one line open at a time, the notes included", async () => {
    const { user } = await open({});
    await user.click(await screen.findByRole("button", { name: "Notes. Press to change." }));
    await user.click(screen.getByRole("button", { name: "Instructions. Press to change." }));
    expect(screen.queryByRole("textbox", { name: "Notes" })).toBeNull();
    expect(screen.getByRole("textbox", { name: "Instructions" })).toHaveValue("Be brief.");
  });

  it("says so when the files cannot be loaded, and asks again", async () => {
    let fail = true;
    const { user } = await open({
      extra: {
        "bot_files.get": () => {
          if (fail) throw new RpcFailure("internal", "disk");
          return { agent_id: ADA.id, revision: 1, company_read: false, files: [soul(), notes()] };
        },
      },
    });
    const section = await screen.findByTestId("agent-notes");
    const again = await within(section).findByRole("button", { name: "Try again" });
    fail = false;
    await user.click(again);
    expect(await within(section).findByText("Likes tea.")).toBeInTheDocument();
  });

  it("asks an older computer for nothing and stays as it was", async () => {
    const { calls } = await open({ level: 71 });
    await main().findByRole("heading", { level: 1, name: "Ada" });
    await new Promise((r) => setTimeout(r, 50));
    expect(calls.some((c) => c.method.startsWith("bot_files."))).toBe(false);
    expect(screen.queryByTestId("agent-notes")).toBeNull();
    expect(screen.queryByTestId("file-soul.md")).toBeNull();
    expect(screen.queryByText(/not a lock/)).toBeNull();
  });
});

describe("a decision about a file", () => {
  const look = async (user: ReturnType<typeof userEvent.setup>) => {
    const list = await screen.findByRole("list", { name: "Files that wait for you" });
    await user.click(within(list).getByRole("button", { name: "Look at it" }));
    return screen.findByRole("dialog");
  };

  it("shows what changed and uses it, with exactly what was shown", async () => {
    const { user, sent } = await open({
      files: [CHANGED, notes()],
      resolve: (_p, view) => settled(view, soul({ approved: "Be loud." }), notes()),
    });
    const dialog = await look(user);
    expect(dialog).toHaveAccessibleName("Ada's soul.md was changed");
    expect(within(dialog).getByRole("button", { name: "Not now" })).toHaveFocus();
    const diff = within(dialog).getByRole("region", { name: "What changed in soul.md" });
    expect(diff).toHaveTextContent("Removed: Be brief.");
    expect(diff).toHaveTextContent("Added: Be loud.");
    // Nothing only a developer reads.
    expect(diff).not.toHaveTextContent(/index|@@|newline/);
    await user.dblClick(within(dialog).getByRole("button", { name: "Use it" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(sent("bot_files.resolve")).toEqual([
      { ...IDS, review_id: "review-1", expected_revision: 7, observed_hash: "hash-1", decision: "use" },
    ]);
    expect(await screen.findByText("Ada uses the new soul.md from its next run on.")).toBeInTheDocument();
    expect(screen.queryByRole("list", { name: "Files that wait for you" })).toBeNull();
  });

  it("puts the saved text back", async () => {
    const { user, sent } = await open({
      files: [CHANGED, notes()],
      resolve: (_p, view) => settled(view, soul(), notes()),
    });
    const dialog = await look(user);
    await user.click(within(dialog).getByRole("button", { name: "Put it back" }));
    expect(await screen.findByText("The saved text is back in soul.md.")).toBeInTheDocument();
    expect(sent("bot_files.resolve")[0]).toMatchObject({ decision: "restore", observed_hash: "hash-1" });
  });

  it("shows a conflict's new state, says so once, and sends nothing by itself", async () => {
    let first = true;
    const { user, sent, state } = await open({
      files: [CHANGED, notes()],
      resolve: (p, view) => {
        if (first) {
          first = false;
          state.view = {
            ...view,
            files: [
              {
                ...CHANGED,
                review_id: "review-3",
                observed: "Be silent.",
                observed_hash: "hash-3",
                diff: "@@ -1 +1 @@\n-Be brief.\n+Be silent.\n",
              },
              notes(),
            ],
          };
          throw new RpcFailure("conflict", "The file changed again. Look at it again.");
        }
        expect(p.decision).toBe("use");
        return settled(view, soul({ approved: "Be silent." }), notes());
      },
    });
    const dialog = await look(user);
    await user.click(within(dialog).getByRole("button", { name: "Use it" }));
    expect(await within(dialog).findByText("This changed in the meantime. Here is how it is now.")).toBeInTheDocument();
    expect(within(dialog).getByRole("region")).toHaveTextContent("Be silent.");
    expect(sent("bot_files.resolve")).toHaveLength(1);
    await user.click(within(dialog).getByRole("button", { name: "Use it" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(sent("bot_files.resolve")[1]).toMatchObject({ review_id: "review-3", observed_hash: "hash-3" });
  });

  it("offers nothing to press when another device settled it first", async () => {
    const { user, state } = await open({
      files: [CHANGED, notes()],
      resolve: (_p, view) => {
        state.view = settled(view, soul(), notes());
        throw new RpcFailure("conflict", "This was already decided. Look at it again.");
      },
    });
    const dialog = await look(user);
    await user.click(within(dialog).getByRole("button", { name: "Put it back" }));
    expect(await within(dialog).findByText(/Nothing about soul.md waits for you any more/)).toBeInTheDocument();
    expect(within(dialog).getAllByRole("button").map((b) => b.textContent)).toEqual(["Close"]);
  });

  it("keeps the dialog and says why when a decision cannot be saved", async () => {
    const { user } = await open({
      files: [CHANGED, notes()],
      resolve: () => {
        throw new RpcFailure("invalid", "Not like this.");
      },
    });
    const dialog = await look(user);
    await user.click(within(dialog).getByRole("button", { name: "Use it" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("Not like this.");
    expect(within(dialog).getByRole("button", { name: "Use it" })).toBeEnabled();
  });

  it("shows what the agent suggests and why, and can ignore it", async () => {
    const { user, sent } = await open({
      files: [soul(), SUGGESTED],
      resolve: (_p, view) => settled(view, soul(), notes()),
    });
    const dialog = await look(user);
    expect(dialog).toHaveAccessibleName("Ada suggests a change to memory.md");
    expect(dialog).toHaveTextContent("You told me so");
    const diff = within(dialog).getByRole("region");
    expect(diff).toHaveTextContent("Added: Hates noise.");
    expect(diff).not.toHaveTextContent("Removed:");
    await user.click(within(dialog).getByRole("button", { name: "Ignore" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    // A suggestion is not about a file on the computer, so no hash goes with it.
    expect(sent("bot_files.resolve")).toEqual([
      { ...IDS, review_id: "review-2", expected_revision: 7, decision: "ignore" },
    ]);
  });

  it("asks about a deleted file in its own words, without a hash", async () => {
    const { user, sent } = await open({
      files: [soul({ state: "deleted", review_id: "review-4", diff: "@@ -1 +0,0 @@\n-Be brief.\n" }), notes()],
      resolve: (_p, view) => settled(view, soul({ approved: "" }), notes()),
    });
    const dialog = await look(user);
    expect(dialog).toHaveTextContent("Leave it empty means Ada has no instructions from its next run on.");
    await user.click(within(dialog).getByRole("button", { name: "Leave it empty" }));
    await waitFor(() => expect(sent("bot_files.resolve")).toHaveLength(1));
    expect(sent("bot_files.resolve")[0]).toEqual({
      ...IDS,
      review_id: "review-4",
      expected_revision: 7,
      decision: "use",
    });
  });

  it("only puts back what cannot be read, and only where zerohead can", async () => {
    const unusable = soul({
      state: "unusable",
      review_id: "review-5",
      problem: "soul.md is not a file. The approved text is used until you decide.",
    });
    const { user, state, sent } = await open({ files: [unusable, notes()] });
    const dialog = await look(user);
    expect(dialog).toHaveTextContent("soul.md is not a file. Ada keeps using the saved text.");
    expect(within(dialog).queryByRole("button", { name: "Use it" })).toBeNull();
    expect(within(dialog).queryByRole("button", { name: "Put it back" })).toBeNull();
    // Moved away on the computer and something readable for zerohead to replace in its place.
    state.view = { ...state.view, files: [{ ...unusable, observed_hash: "hash-9" }, notes()] };
    await user.click(within(dialog).getByRole("button", { name: "Look again" }));
    await user.click(await within(dialog).findByRole("button", { name: "Put it back" }));
    await waitFor(() => expect(sent("bot_files.resolve")).toHaveLength(1));
    expect(sent("bot_files.resolve")[0]).toMatchObject({ observed_hash: "hash-9", decision: "restore" });
  });

  it("says when the change is too long to show", async () => {
    const { diff: _d, observed: _o, ...rest } = CHANGED;
    const { user } = await open({ files: [{ ...rest, shortened: true }, notes()] });
    const dialog = await look(user);
    expect(dialog).toHaveTextContent("The change is too long to show here. Open soul.md on the computer");
  });

  it("can be opened from the text it is about too", async () => {
    const { user } = await open({ files: [CHANGED, SUGGESTED] });
    await user.click(await screen.findByRole("button", { name: "Decide about the file" }));
    expect(await screen.findByRole("dialog", { name: "Ada's soul.md was changed" })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Not now" }));
    await user.click(screen.getByRole("button", { name: "Look at the suggestion" }));
    expect(await screen.findByRole("dialog", { name: "Ada suggests a change to memory.md" })).toBeInTheDocument();
  });

  it("is the same on another computer, where nothing about these files is refused", async () => {
    const original = provider.useApi;
    vi.spyOn(provider, "useApi").mockImplementation(() => ({ ...original(), isRemote: true }));
    const { user, sent } = await open({
      files: [CHANGED, notes()],
      resolve: (_p, view) => settled(view, soul(), notes()),
    });
    const dialog = await look(user);
    await user.click(within(dialog).getByRole("button", { name: "Put it back" }));
    await waitFor(() => expect(sent("bot_files.resolve")).toHaveLength(1));
    expect(screen.getByRole("button", { name: "Notes. Press to change." })).toBeInTheDocument();
  });

  it("has no control for an archived agent, and says what would", async () => {
    const { review_id: _r, ...unasked } = CHANGED;
    await open({
      agent: { ...TEAM, status: "paused", archived_at: Date.now() - 1000 },
      files: [unasked, notes()],
    });
    expect(await screen.findByTestId("file-soul.md")).toHaveTextContent("Restore Ada to decide about it.");
    expect(screen.queryByRole("list", { name: "Files that wait for you" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Notes. Press to change." })).toBeNull();
    expect(within(screen.getByTestId("file-soul.md")).queryByRole("button")).toBeNull();
  });
});

describe("where the owner hears of it", () => {
  it("is Home, the sidebar and Team once the files were read, asking for no other agent", async () => {
    const { router, sent } = await open({ files: [CHANGED, notes()], others: [BO] });
    await screen.findByRole("list", { name: "Files that wait for you" });
    await router.navigate("/");
    const card = await main().findByRole("region", { name: "What needs you" });
    expect(card).toHaveTextContent("Ada's soul.md was changed outside zerohead.");
    expect(within(card).getByRole("link", { name: "Look at it" })).toHaveAttribute("href", `/agents/${ADA.id}`);
    expect(main().getByRole("heading", { level: 1 })).toHaveTextContent("One thing needs you.");
    await router.navigate("/agents");
    const team = await main().findByRole("list", { name: "Your team" });
    expect(within(team).getByRole("link", { name: /Ada/ })).toHaveTextContent("soul.md waits for you");
    expect(within(team).getByRole("link", { name: /Bo/ })).not.toHaveTextContent("waits for you");
    expect(sent("bot_files.get").some((p) => p.agent_id === BO.id)).toBe(false);
  });

  it("is Home when the computer names the agent, before its page was ever open", async () => {
    const { emit, sent } = await open({ entry: "/", files: [soul(), SUGGESTED], others: [BO] });
    await main().findByRole("heading", { level: 1, name: "All quiet." });
    expect(sent("bot_files.get")).toHaveLength(0);
    await emit("bot_files.changed", { agent_id: ADA.id, revision: 8 });
    expect(await main().findByText(/suggests a change to its memory.md/)).toBeInTheDocument();
    expect(sent("bot_files.get").map((p) => p.agent_id)).toEqual([ADA.id]);
  });

  it("goes away everywhere when it is settled on another device", async () => {
    const { emit, state, router } = await open({ files: [CHANGED, notes()] });
    await screen.findByRole("list", { name: "Files that wait for you" });
    await router.navigate("/");
    await main().findByText(/was changed outside zerohead/);
    state.view = settled(state.view, soul(), notes());
    await emit("bot_files.changed", { agent_id: ADA.id, revision: 9 });
    expect(await main().findByRole("heading", { level: 1, name: "All quiet." })).toBeInTheDocument();
  });

  it("shows on Home, Team and the sidebar from Inbox after a reload with no bot_files.get per agent", async () => {
    const inboxItem = {
      id: "bf-reload",
      kind: "bot_file",
      source: "system",
      title: "Ada's instructions were changed outside zerohead",
      body: "Ada keeps using the text saved in zerohead until you decide.",
      options: [],
      agent_id: ADA.id,
      bot_file_path: "soul.md",
      created_at: Date.now() - 1000,
      updated_at: Date.now() - 1000,
    };
    const { router, sent } = await open({
      entry: "/",
      others: [BO],
      extra: {
        "inbox.list": () => ({ items: [inboxItem], unread_count: 1, needs_count: 1 }),
      },
    });
    const card = await main().findByRole("region", { name: "What needs you" });
    expect(card).toHaveTextContent("Ada's soul.md was changed outside zerohead.");
    expect(main().getByRole("heading", { level: 1 })).toHaveTextContent("One thing needs you.");
    await router.navigate("/agents");
    const team = await main().findByRole("list", { name: "Your team" });
    expect(within(team).getByRole("link", { name: /Ada/ })).toHaveTextContent("soul.md waits for you");
    expect(within(team).getByRole("link", { name: /Bo/ })).not.toHaveTextContent("waits for you");
    expect(sent("bot_files.get")).toHaveLength(0);
  });

  it("opens BotFileSheet straight at the file when coming from Inbox", async () => {
    const inboxItem = {
      id: "bf-open",
      kind: "bot_file",
      source: "system",
      title: "Ada's instructions were changed outside zerohead",
      body: "Ada keeps using the text saved in zerohead until you decide.",
      options: [],
      agent_id: ADA.id,
      bot_file_path: "soul.md",
      created_at: Date.now() - 1000,
      updated_at: Date.now() - 1000,
    };
    const { user, router } = await open({
      entry: "/inbox",
      files: [CHANGED, notes()],
      extra: {
        "inbox.list": () => ({ items: [inboxItem], unread_count: 1, needs_count: 1 }),
        "inbox.mark_read": () => ({ items: [{ ...inboxItem, read_at: Date.now() }] }),
      },
    });
    const needs = await screen.findByTestId("inbox-needs-list");
    await user.click(within(needs).getByRole("button", { name: "Look at it" }));
    const dialog = await screen.findByRole("dialog", { name: "Ada's soul.md was changed" });
    expect(dialog).toBeInTheDocument();
    expect(router.state.location.pathname).toBe(`/agents/${ADA.id}`);
    expect(router.state.location.search).toBe("");
  });
});

describe("the memory every agent has", () => {
  const PROPOSAL: MemoryProposal = {
    id: "p1",
    path: "knowledge/trip.md",
    content: "# Trip\n",
    author: { name: "Ada", id: "agent:agent-1" },
    message: "Add trip",
    created_at: Date.now() - 5000,
  };
  const memory = {
    "memory.list": (p: Params) => ({
      pages: p.agent_id
        ? [{ path: "knowledge/tea.md", title: "Own tea", changed_at: 1, changed_by: null }]
        : [{ path: "knowledge/tea.md", title: "Company tea", changed_at: 1, changed_by: null }],
    }),
    "memory.proposals": (p: Params) => ({ proposals: p.agent_id === ADA.id ? [PROPOSAL] : [] }),
    "memory.search": (p: Params) => ({
      hits: [
        { path: "knowledge/tea.md", title: "Own tea", snippet: [], score: 1, ...(p.both ? { scope: "mine" } : {}) },
        ...(p.both
          ? [{ path: "knowledge/tea.md", title: "Company tea", snippet: [], score: 1, scope: "company" }]
          : []),
      ],
    }),
  };

  it("is on a team agent's page, with who reads it and the plain warning once", async () => {
    await open({ extra: memory });
    const section = await screen.findByTestId("agent-memory");
    await waitFor(() =>
      expect(section).toHaveTextContent(
        "Ada has a memory of its own, with 1 page. Only Ada reads it. It uses company memory as well.",
      ),
    );
    expect(screen.getAllByText(/it is not a lock/)).toHaveLength(1);
    expect(within(section).getByRole("link", { name: "1 page waits for your review" })).toHaveAttribute(
      "href",
      `/agents/${ADA.id}/memory/proposals`,
    );
  });

  it("counts a low-trust team agent's proposals on Home, and asks no trusted one", async () => {
    const { sent } = await open({ entry: "/", agent: { ...TEAM, trust: "low" }, others: [BO], extra: memory });
    expect(await main().findByRole("link", { name: "Read it" })).toHaveAttribute(
      "href",
      `/agents/${ADA.id}/memory/proposals`,
    );
    expect(sent("memory.proposals").map((p) => p.agent_id ?? "company").sort()).toEqual([ADA.id, "company"]);
  });

  it("is searched with company memory, and each hit says and opens its own", async () => {
    const { user, sent } = await open({ entry: `/agents/${ADA.id}/memory`, extra: memory });
    expect(await main().findByText(/What others should know goes in/)).toBeInTheDocument();
    expect(main().getAllByText(/it is not a lock/)).toHaveLength(1);
    await user.type(main().getByRole("searchbox", { name: "Search memory" }), "tea");
    const hits = await main().findByRole("list", { name: "Pages matching tea" });
    expect(within(hits).getByRole("link", { name: /Own tea/ })).toHaveTextContent("Only Ada reads it");
    expect(within(hits).getByRole("link", { name: /Own tea/ })).toHaveAttribute(
      "href",
      `/agents/${ADA.id}/memory/page/knowledge/tea.md`,
    );
    expect(within(hits).getByRole("link", { name: /Company tea/ })).toHaveTextContent("Company memory");
    expect(within(hits).getByRole("link", { name: /Company tea/ })).toHaveAttribute(
      "href",
      "/memory/page/knowledge/tea.md",
    );
    expect(sent("memory.search")[0]).toMatchObject({ agent_id: ADA.id, both: true });
  });

  it("is searched alone on an older computer", async () => {
    const { user, sent } = await open({
      entry: `/agents/${SOL.id}/memory/search`,
      agent: SOL,
      level: 71,
      extra: memory,
    });
    await user.type(await main().findByRole("searchbox"), "tea");
    expect(await main().findByText("Own tea")).toBeInTheDocument();
    expect(sent("memory.search")[0]).not.toHaveProperty("both");
    expect(main().queryByText(/reads it/)).toBeNull();
  });

  it("sends the address of a file of its own to its page", async () => {
    const { router } = await open({ entry: `/agents/${ADA.id}/memory/page/soul.md`, extra: memory });
    await waitFor(() => expect(router.state.location.pathname).toBe(`/agents/${ADA.id}`));
  });
});

describe("company memory for an agent on its own", () => {
  it("is a line with a switch that says what it gives and when", async () => {
    const { user, sent } = await open({ agent: SOL });
    const section = await screen.findByTestId("agent-memory");
    await waitFor(() => expect(section).toHaveTextContent("It does not read company memory."));
    await user.click(await screen.findByRole("button", { name: /^Reads company memory/ }));
    await user.click(screen.getByRole("switch", { name: "Reads company memory" }));
    expect(screen.getByText(/It never writes there, and the folders of teams stay closed/)).toBeInTheDocument();
    expect(screen.getByText(/holds from its next call/)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(section).toHaveTextContent("You let it read company memory as well."));
    expect(sent("bot_files.set_access")).toEqual([
      { company_id: "comp-1", agent_id: SOL.id, company_read: true, expected_revision: 7 },
    ]);
  });

  it("is not offered to an agent in the team, which has it, nor on an older computer", async () => {
    const { calls } = await open({});
    await screen.findByText("Likes tea.");
    expect(screen.queryByRole("button", { name: /^Reads company memory/ })).toBeNull();
    expect(calls.some((c) => c.method === "bot_files.set_access")).toBe(false);
  });

  it("asks for the files again after a refusal, so the next press can work", async () => {
    let refuse = true;
    const { user, sent, state } = await open({
      agent: SOL,
      extra: {
        "bot_files.set_access": (p) => {
          if (refuse) {
            refuse = false;
            state.view = { ...state.view, revision: 12 };
            throw new RpcFailure("conflict", "This changed in the meantime. Look at it again.");
          }
          return { ...state.view, company_read: Boolean(p.company_read) };
        },
      },
    });
    await user.click(await screen.findByRole("button", { name: /^Reads company memory/ }));
    await user.click(screen.getByRole("switch", { name: "Reads company memory" }));
    const asked = sent("bot_files.get").length;
    await user.click(screen.getByRole("button", { name: "Save" }));
    expect(await screen.findByText("This changed in the meantime. Look at it again.")).toBeInTheDocument();
    await waitFor(() => expect(sent("bot_files.get").length).toBeGreaterThan(asked));
    await user.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(sent("bot_files.set_access")).toHaveLength(2));
    expect(sent("bot_files.set_access")[1]).toMatchObject({ expected_revision: 12 });
  });
});

describe("two pages with one path", () => {
  const use = (id: string, over: Params = {}) => ({
    id,
    skill_path: "skills/post.md",
    run_id: "run-1",
    agent_id: ADA.id,
    created_at: 1,
    ...over,
  });
  const context = {
    "skills.run_context": () => ({
      feedback: null,
      used_skills: [use("u1", { memory_agent_id: ADA.id }), use("u2"), use("u3", { legacy: true })],
    }),
    "skills.feedback": (p: Params) => ({ feedback: { id: "fb", run_id: "run-1", rating: p.rating, note: "" } }),
    "tasks.create": (p: Params) => ({ task: { id: "t1", ...p } }),
  };

  it("are two skills in feedback, each named, opened and corrected in its own memory", async () => {
    const { user, sent } = await open({ entry: "/feedback", extra: context });
    await user.click(await screen.findByRole("button", { name: "Fix skill (3)" }));
    const own = screen.getByRole("button", { name: "skills/post.md only Ada" });
    const company = screen.getByRole("button", { name: "skills/post.md company" });
    expect(screen.getByRole("button", { name: "skills/post.md memory not known" })).toBeInTheDocument();
    expect(own).toHaveAttribute("aria-pressed", "true");
    expect(screen.getAllByRole("link", { name: "Edit inline" }).map((a) => a.getAttribute("href"))).toEqual([
      `/agents/${ADA.id}/memory/skills/skills%2Fpost.md`,
      "/memory/skills/skills%2Fpost.md",
      "/memory/skills/skills%2Fpost.md",
    ]);

    await user.click(screen.getByRole("button", { name: "Thumbs up" }));
    await waitFor(() => expect(sent("skills.feedback")).toHaveLength(1));
    expect(sent("skills.feedback")[0]).toMatchObject({ skill_path: "skills/post.md", skill_memory: "mine" });

    await user.click(company);
    expect(own).toHaveAttribute("aria-pressed", "false");
    await user.type(screen.getByLabelText("Correction note"), "No prices.");
    await user.click(screen.getByRole("button", { name: "Ask Ada to update skill" }));
    await waitFor(() => expect(sent("tasks.create")).toHaveLength(1));
    expect(sent("skills.feedback")[1]).toMatchObject({ skill_memory: "company", note: "No prices." });
    expect(String(sent("tasks.create")[0]?.description)).toContain(
      "update `skills/post.md` in company memory (scope `company`)",
    );
  });

  it("leaves it to the computer when an old use cannot say which memory", async () => {
    const { user, sent } = await open({
      entry: "/feedback",
      extra: {
        ...context,
        "skills.run_context": () => ({ feedback: null, used_skills: [use("u3", { legacy: true })] }),
      },
    });
    await user.click(await screen.findByRole("button", { name: "Thumbs up" }));
    await waitFor(() => expect(sent("skills.feedback")).toHaveLength(1));
    expect(sent("skills.feedback")[0]).not.toHaveProperty("skill_memory");
  });

  it("are two entries in the slash menu, and the words are as before on an older computer", async () => {
    const entry = (scope: "agent" | "company") => ({
      name: "post",
      qualified_name: `${scope}:post`,
      requires_qualification: scope === "company",
      kind: "skill" as const,
      execution_mode: "skill_expansion" as const,
      label: "Post",
      description: "Post it",
      skill_scope: scope,
      skill_path: "skills/post.md",
      connector_statuses: [],
      runs_without_args: true,
    });
    const menu = (
      <SlashMenu
        id="m"
        active={0}
        choose={() => {}}
        options={[{ label: "Skills", start: 0, entries: [entry("agent"), entry("company")] }]}
      />
    );
    for (const [level, first] of [
      [72, "only this agent"],
      [71, "agent"],
    ] as const) {
      const { container } = await renderInShell({
        entry: "/menu",
        routes: [{ path: "menu", element: menu }],
        handlers: {},
        serverApiLevel: level,
      }).then(() => ({ container: document.body }));
      const options = within(container).getAllByRole("option");
      expect(options[0]).toHaveTextContent("/post");
      await waitFor(() => expect(options[0]!.querySelector("small")).toHaveTextContent(new RegExp(`^${first}$`)));
      expect(options[1]).toHaveTextContent("/company:post");
      expect(options[1]!.querySelector("small")).toHaveTextContent("company");
      cleanup();
    }
  });

  it("open where the run read them: company memory first for an agent in the team", async () => {
    const run = {
      id: "run-1",
      agent_id: ADA.id,
      task_id: null,
      status: "succeeded",
      started_at: 1,
      finished_at: 2,
      exit_code: 0,
      created_at: 1,
      updated_at: 2,
    };
    const read = (seq: number, summary: string) => [
      { seq, at: seq, event: { type: "tool_call", name: "mcp__zerohead__memory_read", summary } },
      { seq: seq + 1, at: seq + 1, event: { type: "tool_result", name: "mcp__zerohead__memory_read", ok: true, summary: "" } },
    ];
    const page = (path: string, title: string) => ({ path, title, changed_at: 1, changed_by: null });
    await open({
      entry: "/runs/run-1",
      extra: {
        "runs.get": () => ({ run }),
        "runs.log": () => ({
          entries: [
            ...read(1, "knowledge/both.md"),
            { seq: 3, at: 3, event: { type: "text", text: "One." } },
            ...read(4, "knowledge/own.md"),
            { seq: 6, at: 6, event: { type: "text", text: "Two." } },
            ...read(7, "memory.md"),
            { seq: 9, at: 9, event: { type: "text", text: "Three." } },
          ],
        }),
        "memory.list": (p) => ({
          pages: p.agent_id
            ? [page("knowledge/both.md", "Own both"), page("knowledge/own.md", "Own page")]
            : [page("knowledge/both.md", "Company both")],
        }),
      },
    });
    expect(await main().findByRole("link", { name: "Company both" })).toHaveAttribute(
      "href",
      "/memory/page/knowledge/both.md",
    );
    expect(await main().findByRole("link", { name: "Own page" })).toHaveAttribute(
      "href",
      `/agents/${ADA.id}/memory/page/knowledge/own.md`,
    );
    expect(main().getByRole("link", { name: /memory/i })).toHaveAttribute(
      "href",
      `/agents/${ADA.id}/memory/page/memory.md`,
    );
  });
});

describe("a skill an agent in the team proposes", () => {
  it("is reviewed in the memory it waits in", async () => {
    const item = (id: string, proposal_id: string) => ({
      id,
      kind: "skill_proposal",
      source: "system",
      title: `Update ${proposal_id}`,
      body: "Add a step.",
      options: [],
      agent_id: ADA.id,
      proposal_id,
      read_at: 1,
      created_at: 1,
      updated_at: 1,
    });
    const { user, sent } = await open({
      entry: "/inbox",
      extra: {
        "inbox.list": () => ({ items: [item("i1", "p-own"), item("i2", "p-company")], unread_count: 0, needs_count: 2 }),
        "memory.proposals": (p) => ({
          proposals: [
            {
              id: p.agent_id ? "p-own" : "p-company",
              path: "skills/post.md",
              content: "",
              author: { id: "agent:agent-1", name: "Ada" },
              message: "",
              created_at: 1,
            },
          ],
        }),
        "memory.approve": () => ({ change: { id: "c", paths: [] } }),
      },
    });
    const list = await screen.findByTestId("inbox-needs-list");
    await waitFor(() =>
      expect(
        within(list)
          .getAllByRole("link", { name: "Review in Proposals" })
          .map((a) => a.getAttribute("href")),
      ).toEqual([`/agents/${ADA.id}/memory/proposals`, "/memory/proposals"]),
    );
    for (const button of within(list).getAllByRole("button", { name: "Approve" })) await user.click(button);
    await waitFor(() => expect(sent("memory.approve")).toHaveLength(2));
    expect(sent("memory.approve").map((p) => p.agent_id)).toEqual([ADA.id, undefined]);
  });
});
