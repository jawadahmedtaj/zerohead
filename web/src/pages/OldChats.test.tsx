import { act, cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it } from "vitest";
import { appRoutes } from "../App";
import type { Company, StandaloneChatSummary } from "../api/types";
import { forgetViews } from "../lib/view";
import { FakeBotChats } from "../test/botChats";
import { ADA, COMPANY, renderInShell, RpcFailure, type RpcHandlers } from "../test/harness";

const old: StandaloneChatSummary = {
  id: "old", title: "Packing list", adapter: "claude_code", model: null, effort: null,
  company_id: null, company_name: null, created_at: 1, updated_at: 2, last_message_at: 2,
  last_preview: "Bring a rope", archived_at: 3, is_running: false,
};

async function open(entry: string, level: number, initial = [old], companies: Company[] = [COMPANY], extra: RpcHandlers = {}) {
  let chats = initial;
  const fake = new FakeBotChats();
  fake.bot(ADA, { task_id: "main" });
  fake.bot({ id: "archived", name: "Cy" }, { closed: "archived" });
  const botMethods: RpcHandlers = {};
  for (const method of ["list", "entries", "read", "create_thread", "search"]) {
    botMethods[`bot_chats.${method}`] = (p) => fake.answer(`bot_chats.${method}`, p);
  }
  const shell = await renderInShell({
    entry, serverApiLevel: level, companies, root: appRoutes, routes: [],
    handlers: {
      ...botMethods,
      "companies.list": () => ({ companies }),
      "agents.list": (p) => ({ agents: p.archived || p.deleted ? [] : [ADA] }),
      "harness.list": () => ({ harnesses: [{ harness: "claude_code", state: "connected", install: {} }] }),
      "slash.catalog": () => ({ entries: [] }),
      "personal_skills.list": () => ({ skills: [] }),
      "personal_skills.sources.list": () => ({ sources: [] }),
      "instance.settings": () => ({ settings: { max_runs: 2, runs_per_hour: 12 } }),
      "standalone_chat.list": (p) => ({ chats: chats.filter((chat) => p.include_archived || !chat.archived_at) }),
      "standalone_chat.get": (p) => ({
        chat: chats.find((chat) => chat.id === p.chat_id), has_more: !p.before_message_id,
        messages: p.before_message_id
          ? [{ id: "question", role: "user", content: "What should I pack?", created_at: 1, status: "complete" }]
          : [{ id: "reply", role: "assistant", content: "Bring a **rope**", created_at: 2, status: "complete" }],
      }),
      "standalone_chat.attachments": () => ({ attachments: [{
        id: "file", kind: "link", message_id: "reply", chat_id: "old", title: "Map", url: "https://example.org/map",
      }] }),
      "standalone_chat.ui_blocks": () => [
        { id: "ask", turn_id: "reply", status: "active", created_at: 1, payload: {
          kind: "decision_card", title: "Which route?", fields: [{ input: "text", key: "route", label: "Route" }],
        } },
        { id: "check", turn_id: "reply", status: "active", created_at: 2, payload: {
          kind: "checklist_card", title: "Supplies", interactive: true, items: [{ label: "Water", checked: true }],
        } },
      ],
      "standalone_chat.delete": (p) => {
        chats = chats.filter((chat) => chat.id !== p.chat_id);
        return { deleted: true };
      },
      ...extra,
    },
  });
  const go = (path: string) => act(async () => void shell.router.navigate(path));
  const asked = (method: string) => shell.calls.filter((call) => call.method === method).map((call) => call.params);
  return { ...shell, asked, go };
}

afterEach(() => {
  cleanup();
  localStorage.clear();
  sessionStorage.clear();
  forgetViews();
});

const button = (name: string) => screen.findByRole("button", { name }, { timeout: 5000 });
const settings = () => screen.findByRole("heading", { name: "Appearance" }, { timeout: 5000 });

describe("the computer decides whether Chat still takes messages", () => {
  for (const level of [73, 75, 76]) {
    for (const history of [false, true]) {
      it(`routes links and navigation at level ${level}, history ${history}`, async () => {
        const { go, router } = await open("/settings/general", level, history ? [old] : []);
        await settings();
        const side = within(screen.getByRole("complementary", { name: "Sidebar" }));
        const tabs = within(screen.getByRole("navigation", { name: "Primary navigation" }));
        for (const nav of [side, tabs]) {
          expect(Boolean(nav.queryByRole("link", { name: "Chat" }))).toBe(level < 76);
        }
        expect(side.getByRole("link", { name: "Skills" })).toHaveAttribute("href", "/skills");
        expect(Boolean(tabs.queryByRole("link", { name: "Team" }))).toBe(level === 76);
        const link = () => screen.queryByRole("link", { name: "Old chats" });
        if (level === 76 && history) await waitFor(() => expect(link()).toHaveAttribute("href", "/chat"));
        else expect(link()).toBeNull();
        await go("/chat");
        if (level < 76) {
          expect(await button("New chat")).toBeInTheDocument();
          if (history) await go("/chat/old");
          expect(await screen.findByLabelText("Chat message")).toBeInTheDocument();
        } else if (!history) {
          await waitFor(() => expect(router.state.location.pathname).toBe("/chats"));
        } else {
          expect(await screen.findByRole("searchbox", { name: "Search old chats" })).toBeInTheDocument();
        }
        await go("/chats");
        await userEvent.click(await button("Menu of Acme"));
        const menu = within(await screen.findByRole("menu"));
        expect(Boolean(menu.queryByRole("menuitem", { name: "Old chats" }))).toBe(level < 76 || history);
      });
    }
  }

  it("routes the command to bots and removes the standalone destination", async () => {
    const { router } = await open("/settings/general", 76);
    await settings();
    await userEvent.keyboard("{Control>}k{/Control}");
    await userEvent.type(await screen.findByRole("searchbox"), "Open Chat");
    await userEvent.click(await screen.findByRole("button", { name: /Open Chats/ }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/chats"));
  });

  it("keeps the words and shows the computer's refusal in an older window", async () => {
    await open("/chat/old", 75, [{ ...old, archived_at: null }], [COMPANY], {
      "standalone_chat.send": () => { throw new RpcFailure("conflict", "Old chats are read-only."); },
    });
    const box = await screen.findByLabelText("Chat message");
    await userEvent.type(box, "My unsent words{Enter}");
    expect(await screen.findByText("Old chats are read-only.")).toBeInTheDocument();
    expect(box).toHaveValue("My unsent words");
    expect(screen.getByRole("link", { name: "Open Chats" })).toHaveAttribute("href", "/chats");
  });

  it("keeps Settings, Skills and history without a company", async () => {
    const { go, asked } = await open("/", 76, [old], []);
    await button("Only a company");
    expect(screen.queryByText("Just chat without a company")).toBeNull();
    await go("/skills");
    await screen.findByRole("heading", { name: "Skills" });
    await go("/settings");
    await settings();
    await userEvent.click(await screen.findByRole("link", { name: "Old chats" }));
    await userEvent.click(await screen.findByRole("link", { name: /Packing list/ }));
    await userEvent.click(await button("Continue with a bot"));
    expect(await screen.findByText(/Create a company and a bot/)).toBeInTheDocument();
    expect(asked("bot_chats.create_thread")).toEqual([]);
  });
});

describe("Old chats", () => {
  it("searches archived previews, reads older messages, files and cards without write controls", async () => {
    const { asked } = await open("/chat", 76, [old, { ...old, id: "other", title: "Other", last_preview: null }]);
    const search = await screen.findByRole("searchbox", { name: "Search old chats" });
    await userEvent.type(search, "ROPE");
    expect(within(screen.getByTestId("chat-list")).getAllByRole("link")).toHaveLength(1);
    await userEvent.click(screen.getByRole("link", { name: /Packing list/ }));
    expect(await screen.findByText("rope")).toBeInTheDocument();
    const transcript = within(screen.getByTestId("chat-messages"));
    expect(await transcript.findByRole("link", { name: /Map/ })).toHaveAttribute("href", "https://example.org/map");
    await screen.findByText("Which route?");
    await screen.findByText("Water");
    expect(screen.queryByRole("checkbox")).toBeNull();
    expect(screen.queryByRole("textbox")).toBeNull();
    expect(screen.queryByTestId("company-context-pill")).toBeNull();
    expect(screen.queryByTestId("chat-composer")).toBeNull();
    await userEvent.click(await button("Load earlier messages"));
    expect(await screen.findByText("What should I pack?")).toBeInTheDocument();
    expect(asked("standalone_chat.get").at(-1)).toMatchObject({ chat_id: "old", before_message_id: "reply" });
    expect(asked("standalone_chat.resolve_ui_block")).toEqual([]);
  });

  it("confirms deletion and leaves history when the last chat disappears", async () => {
    const { asked, router } = await open("/chat/old", 76);
    await userEvent.click(await button("Delete chat"));
    await userEvent.click(await button("Go back"));
    expect(asked("standalone_chat.delete")).toEqual([]);
    await userEvent.click(await button("Delete chat"));
    await userEvent.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Delete chat" }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/chats"));
    expect(asked("standalone_chat.delete")).toEqual([{ chat_id: old.id }]);
  });

  it("reuses the thread key after a lost answer", async () => {
    const { asked } = await open("/chat/old", 76, [old], [COMPANY], {
      "bot_chats.create_thread": () => { throw new RpcFailure("internal", "Answer lost."); },
    });
    await userEvent.click(await button("Continue with a bot"));
    await userEvent.selectOptions(await screen.findByRole("combobox", { name: "Bot in Acme" }), ADA.id);
    expect(screen.getByText(/This chat was independent/)).toBeInTheDocument();
    await userEvent.click(await button("Start thread"));
    await screen.findByText("Answer lost.");
    await userEvent.click(await button("Start thread"));
    await waitFor(() => expect(asked("bot_chats.create_thread")).toHaveLength(2));
    const [first, retry] = asked("bot_chats.create_thread");
    expect(retry).toEqual(first);
  });

  it.each([true, false])("opens a thread only after a choice, company linked = %s", async (linked) => {
    const other = { ...COMPANY, id: "other", name: "North" };
    const company = linked ? other : COMPANY;
    const source = linked ? { ...old, company_id: other.id, company_name: other.name } : old;
    const { asked, router } = await open("/chat/old", 76, [source], [COMPANY, other]);
    await userEvent.click(await button("Continue with a bot"));
    const pick = await screen.findByRole("combobox", { name: `Bot in ${company.name}` });
    expect(screen.queryByRole("option", { name: "Cy" })).toBeNull();
    expect(await button("Start thread")).toBeDisabled();
    await userEvent.selectOptions(pick, ADA.id);
    expect(screen.getByText(/Ada will see a summary/)).toBeInTheDocument();
    expect(asked("bot_chats.create_thread")).toEqual([]);
    await userEvent.click(await button("Start thread"));
    await waitFor(() => expect(router.state.location.pathname).toMatch(/^\/chats\/agent-1\/thread-/));
    expect(asked("bot_chats.create_thread")).toEqual([{
      company_id: company.id, agent_id: ADA.id, key: expect.any(String), from: { at: "old_chat", chat_id: old.id },
    }]);
    expect(asked("bot_chats.send")).toEqual([]);
    expect(asked("standalone_chat.delete")).toEqual([]);
  });
});
