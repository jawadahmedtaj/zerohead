import { act, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ADA, COMPANY, NEVER_ANSWERED, renderInShell } from "../test/harness";
import { joinPages, mergeEntries, newChatKey, useBotChat, useBotChats, useLiveReply, useSetChatModel } from "./botChats";
import { BOT_CHATS_API_LEVEL } from "./serverInfo";
import type { BotConversation, BotEntriesPage, BotEntry, BotRow } from "./types";

const entry = (seq: number, text = `m${seq}`) =>
  ({ seq, kind: "owner", at: seq, text, generation: 1 }) as unknown as BotEntry;

const chat = (extra: Partial<BotConversation> = {}) =>
  ({
    task_id: "main",
    agent_id: ADA.id,
    title: "Ada",
    is_main: true,
    generation: 1,
    model: { model: "sonnet", model_from: "bot", effort_from: "bot" },
    ...extra,
  }) as BotConversation;

const page = (seqs: number[], revision = 1, extra: Partial<BotEntriesPage> = {}): BotEntriesPage => ({
  chat: chat(),
  entries: seqs.map((seq) => entry(seq)),
  has_before: false,
  has_after: false,
  revision,
  ...extra,
});

afterEach(() => {
  vi.unstubAllGlobals();
  window.localStorage.clear();
});

describe("newChatKey", () => {
  it("is new each time, also where a browser has no randomUUID", () => {
    expect(newChatKey()).not.toBe(newChatKey());
    const real = globalThis.crypto;
    vi.stubGlobal("crypto", { getRandomValues: (bytes: Uint8Array<ArrayBuffer>) => real.getRandomValues(bytes) });
    const keys = [newChatKey(), newChatKey()];
    expect(keys[0]).toMatch(/^[0-9a-f]{32}$/);
    expect(keys[0]).not.toBe(keys[1]);
  });
});

describe("pages of one chat", () => {
  it("keeps an entry that did not change as the same object", () => {
    const known = [entry(1), entry(2)];
    const merged = mergeEntries(known, [entry(2), entry(3)]);
    expect(merged.map((e) => e.seq)).toEqual([1, 2, 3]);
    expect(merged[1]).toBe(known[1]);
    expect(mergeEntries(known, [entry(2, "changed")])[1]?.text).toBe("changed");
  });

  it("joins pages that touch and replaces those that do not", () => {
    const known = page([4, 5], 2, { has_before: true });
    const joined = joinPages(known, page([2, 3], 1));
    expect(joined.entries.map((e) => e.seq)).toEqual([2, 3, 4, 5]);
    expect([joined.has_before, joined.revision]).toEqual([false, 2]);
    expect(joinPages(known, page([1, 2])).entries.map((e) => e.seq)).toEqual([1, 2]);
  });
});

function Probe() {
  const list = useBotChats(COMPANY.id);
  const open = useBotChat(COMPANY.id, "main");
  const set = useSetChatModel();
  return (
    <>
      <p>bots {list.data?.bots.map((bot) => `${bot.name} ${bot.unread}`).join(", ")}</p>
      <p>entries {open.data?.entries.map((e) => e.seq).join(" ")}</p>
      <p>model {open.data?.chat.model.model}</p>
      <button type="button" onClick={() => set.mutate({ company_id: COMPANY.id, task_id: "main", model: "opus" })}>
        Opus
      </button>
    </>
  );
}

async function show(serverApiLevel: number) {
  const state = { unread: 0, last: 1, model: "sonnet", others: [] as string[], lost: false };
  const rows = () =>
    [
      { agent_id: ADA.id, name: "Ada", unread: state.unread, threads: [] },
      { agent_id: "bo", name: "Bo", unread: 0, threads: [] },
      ...state.others.map((name) => ({ agent_id: name, name, unread: 0, threads: [] })),
    ] as unknown as BotRow[];
  const shown = await renderInShell({
    entry: "/probe",
    routes: [{ path: "probe", element: <Probe /> }],
    serverApiLevel,
    handlers: {
      "bot_chats.list": (p) =>
        state.lost
          ? NEVER_ANSWERED
          : {
              ready: true,
              revision: state.last,
              bots: rows().filter((bot) => !p.agent_ids || (p.agent_ids as string[]).includes(bot.agent_id)),
            },
      "bot_chats.entries": () =>
        page(Array.from({ length: state.last }, (_, i) => i + 1), state.last, {
          chat: chat({ model: { model: state.model, model_from: "bot", effort_from: "bot" } }),
        }),
      "bot_chats.set_model": (p) => {
        state.model = p.model as string;
        return { chat: chat({ model: { model: state.model, model_from: "chat", effort_from: "bot" } }) };
      },
    },
  });
  const asked = (method: string) => shown.calls.filter((c) => c.method === method);
  return { ...shown, state, asked };
}

describe("the hooks", () => {
  it("ask an older computer for nothing", async () => {
    const { asked } = await show(BOT_CHATS_API_LEVEL - 1);
    await screen.findByText("bots");
    expect([...asked("bot_chats.list"), ...asked("bot_chats.entries")]).toHaveLength(0);
  });

  it("ask only for the bot and the chat a change names", async () => {
    const { asked, emit, state } = await show(BOT_CHATS_API_LEVEL);
    await screen.findByText("bots Ada 0, Bo 0");
    await screen.findByText("entries 1");
    const before = { list: asked("bot_chats.list").length, entries: asked("bot_chats.entries").length };
    state.unread = 1;
    state.last = 2;
    await emit("bot_chat.changed", {
      agent_id: ADA.id, task_id: "main", generation: 1, last_seq: 2, last_read_seq: 1, revision: 2,
    });
    await screen.findByText("bots Ada 1, Bo 0");
    await screen.findByText("entries 1 2");
    expect(asked("bot_chats.list")).toHaveLength(before.list + 1);
    expect(asked("bot_chats.list").at(-1)?.params.agent_ids).toEqual([ADA.id]);
    expect(asked("bot_chats.entries")).toHaveLength(before.entries + 1);
  });

  it("keep a bot whose request was cut short by the next change", async () => {
    const { emit, state } = await show(BOT_CHATS_API_LEVEL);
    await screen.findByText("bots Ada 0, Bo 0");
    for (const id of ["Cy", "Dot"]) {
      state.lost = id === "Cy";
      state.others.push(id);
      await emit("agent.created", { agent: { ...ADA, id, name: id } });
    }
    await screen.findByText("bots Ada 0, Bo 0, Cy 0, Dot 0");
  });

  it("ask once for the whole list when an answer is older than what is there", async () => {
    const { asked, emit, state } = await show(BOT_CHATS_API_LEVEL);
    await screen.findByText("bots Ada 0, Bo 0");
    const before = asked("bot_chats.list").length;
    // As after a restart of a computer whose clock was set back.
    state.last = 0;
    state.unread = 1;
    await emit("agent.updated", { agent: ADA });
    await screen.findByText("bots Ada 1, Bo 0");
    const since = asked("bot_chats.list").slice(before).map((call) => call.params.agent_ids);
    expect(since).toEqual([[ADA.id], undefined]);
  });

  it("show the chosen model, and the bot's own when the bot changes", async () => {
    const { emit, state } = await show(BOT_CHATS_API_LEVEL);
    await screen.findByText("model sonnet");
    await act(async () => screen.getByRole("button", { name: "Opus" }).click());
    await screen.findByText("model opus");
    state.model = "gpt-5";
    await emit("agent.updated", { agent: { ...ADA, adapter: "codex" } });
    await waitFor(() => expect(screen.getByText("model gpt-5")).toBeInTheDocument());
  });
});

function LiveProbe() {
  return <p>{useLiveReply(COMPANY.id, "main", "run")}</p>;
}

it("resumes live text by byte offset, ignoring duplicate and other-chat pieces", async () => {
  const offsets: number[] = [];
  const { emit } = await renderInShell({
    entry: "/probe",
    routes: [{ path: "probe", element: <LiveProbe /> }],
    serverApiLevel: 77,
    handlers: {
      "bot_chats.live": ({ offset }) => {
        offsets.push(offset as number);
        return offset ? { seq: 6, text: "abc", more: false } : { seq: 3, text: "雪", more: false };
      },
    },
  });
  await screen.findByText("雪");
  const delta = { task_id: "main", run_id: "run", seq: 6, text: "c" };
  await emit("bot_chat.delta", { ...delta, task_id: "other" });
  await emit("bot_chat.delta", delta);
  await screen.findByText("雪abc");
  await emit("bot_chat.delta", delta);
  await emit("bot_chat.delta", { ...delta, seq: 7, text: "!" });
  await screen.findByText("雪abc!");
  expect(offsets).toEqual([0, 3]);
});
