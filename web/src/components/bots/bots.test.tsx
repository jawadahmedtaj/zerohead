import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState, type ComponentProps } from "react";
import { MemoryRouter } from "react-router";
import { describe, expect, it, vi } from "vitest";
import {
  ALL_THREADS,
  BOTS,
  FILES,
  MANY_BOTS,
  MANY_WORK,
  NOW,
  RESULTS,
  ROUTINES,
  SETTINGS,
  SPENDING,
  TOOLS,
  bot,
  thread,
} from "../../test/bots";
import { botLine,
  botRing, findNames, foldThreads, orderBots, orderThreads, whenWords } from "./botList";
import { BotPanel, spendingWords, type BotPanelProps } from "./BotPanel";
import { BotRail, type BotRailProps } from "./BotRail";
import { NewBotSheet, type NewBotSheetProps } from "./NewBotSheet";
import { ThreadLines } from "./ThreadLines";

const ids = (threads: readonly { task_id: string }[]) => threads.map((t) => t.task_id);

describe("the order of the list", () => {
  it("puts threads that need the owner first, then working, waiting, stopped and done, newest first", () => {
    const shuffled = [ALL_THREADS[7]!, ALL_THREADS[2]!, ALL_THREADS[5]!, ALL_THREADS[1]!, ALL_THREADS[3]!, ALL_THREADS[6]!, ALL_THREADS[0]!, ALL_THREADS[4]!];
    expect(ids(orderThreads(shuffled))).toEqual(["t1", "t2", "t3", "t4", "t5", "t6", "t7", "t8"]);
  });

  it("puts a newer failure before an older question: they are one group", () => {
    const threads = [thread("ask", { state: "needs", last_at: 1 }), thread("fail", { state: "failed", last_at: 2 })];
    expect(ids(orderThreads(threads))).toEqual(["fail", "ask"]);
  });

  it("puts the lead first, then pinned, the rest newest first, and archived last", () => {
    const list = [
      bot("Old", { last_at: 1 }),
      bot("Gone", { state: "archived", last_at: 9, lead: true }),
      bot("New", { last_at: 5 }),
      bot("Pin", { pinned: true, last_at: 2 }),
      bot("Lead", { lead: true }),
      bot("Pinned later", { pinned: true, last_at: 3 }),
    ];
    expect(orderBots(list).map((b) => b.name)).toEqual(["Lead", "Pinned later", "Pin", "New", "Old", "Gone"]);
  });
});

describe("the words of a row", () => {
  it("says the state of a bot, and else the last thing said", () => {
    const said = { preview: "The layout is done." };
    expect(botLine(bot("A", said))).toBe("The layout is done.");
    expect(botLine(bot("A"))).toBe("Say hello");
    expect(botLine(bot("A", { ...said, state: "working" }))).toBe("Working");
    expect(botLine(bot("A", { ...said, state: "working", doing: "Checking prices" }))).toBe("Checking prices");
    expect(botLine(bot("A", { ...said, state: "needs" }))).toBe("Waiting on you");
    expect(botLine(bot("A", { ...said, state: "held" }))).toBe("Held, budget used up");
    expect(botLine(bot("A", { ...said, state: "paused" }))).toBe("Paused · The layout is done.");
    expect(botLine(bot("A", { ...said, state: "archived", read_only: true }))).toBe("Archived · The layout is done.");
    expect(botLine(bot("A", { read_only: true }))).toBe("Read only");
  });

  it("says a time today, a day within a week, then a date", () => {
    const at = (...date: [number, number, number, number, number]) => whenWords(new Date(...date).getTime(), NOW);
    expect(at(2026, 11, 24, 9, 5)).toBe("9:05");
    expect(at(2026, 11, 24, 0, 0)).toBe("0:00");
    expect(at(2026, 11, 23, 23, 59)).toBe("Wed");
    expect(at(2026, 11, 18, 0, 0)).toBe("Fri");
    expect(at(2026, 11, 17, 23, 59)).toBe("17 Dec");
    expect(at(2025, 11, 24, 9, 5)).toBe("24 Dec 2025");
    expect(whenWords(null, NOW)).toBe("");
  });

  it("never shows an unknown price as $0", () => {
    const base = { spent_e7: 0, unpriced: false, tool: "Codex" };
    expect(spendingWords(base)).toBe("Nothing yet · Codex");
    expect(spendingWords({ ...base, unpriced: true })).toBe("Price not known · Codex");
    expect(spendingWords({ ...base, unpriced: true, budget_e7: 50_000_000 })).toBe("Price not known · budget $5.00 · Codex");
    expect(spendingWords({ ...base, spent_e7: 32_000_000, unpriced: true, budget_e7: 50_000_000 })).toBe(
      "$3.20 of $5.00 · some replies have no known price · Codex",
    );
  });

  it("finds bots and threads whatever the case and accents", () => {
    const list = [bot("Zoé", { threads: [thread("a", { title: "Café am Markt" })] }), bot("Bo")];
    expect(findNames(list, " zoe ").map((hit) => hit.bot.name)).toEqual(["Zoé"]);
    expect(findNames(list, "CAFE").map((hit) => hit.thread?.title)).toEqual(["Café am Markt"]);
  });
});

function Lines(props: Partial<ComponentProps<typeof ThreadLines>>) {
  const [open, setOpen] = useState(false);
  return (
    <ThreadLines
      botName="Ada"
      threads={ALL_THREADS}
      open={open}
      onToggle={() => setOpen(!open)}
      link={(t) => ({ href: `/t/${t.task_id}` })}
      {...props}
    />
  );
}

describe("ThreadLines", () => {
  const rows = () => screen.getAllByRole("link").map((row) => row.getAttribute("href")!.slice(3));
  const lines = (container: HTMLElement) =>
    [...container.querySelectorAll("line")].map((line) => line.getAttribute("data-tone"));

  it("says of each row what it is, and always shows the word", async () => {
    render(<Lines />);
    await userEvent.click(screen.getByRole("button"));
    expect(screen.getAllByRole("link").map((row) => row.getAttribute("aria-label"))).toEqual([
      "Party for the launch, thread with Ada, Needs you",
      "Test the form on Safari, thread with Ada, Failed",
      "Find a printer, thread with Ada, Working",
      "Compare three hosts, thread with Ada, Waiting",
      "New thread, thread with Ada, Not sent",
      "Old price list, thread with Ada, Stopped",
      "Launch email, thread with Ada, Done, new",
      "Which font loads faster?, thread with Ada, Done",
    ]);
    for (const row of screen.getAllByRole("link")) {
      const word = row.getAttribute("aria-label")!.split("thread with Ada, ")[1]!;
      expect(within(row).getByText(word)).toBeInTheDocument();
    }
  });

  it("draws one main line and a branch in each thread's colour", () => {
    const { container, rerender } = render(<Lines open threads={ALL_THREADS} />);
    expect(lines(container)).toEqual([
      "working",
      "needs", "needs", "working", "still", "still", "still", "done", "done",
    ]);
    rerender(<Lines open threads={ALL_THREADS.filter((t) => t.state !== "working")} />);
    expect(lines(container)[0]).toBe("still");
  });

  it("moves the main line for a thread that works out of sight", () => {
    const threads = [1, 2, 3].map((n) => thread(`n${n}`, { state: "needs" }));
    const { container } = render(<Lines threads={[...threads, thread("w", { state: "working" })]} />);
    expect(rows()).toEqual(["n1", "n2", "n3"]);
    expect(lines(container)).toEqual(["working", "needs", "needs", "needs"]);
  });

  it("has a toggle only from the fourth thread on", () => {
    const { rerender, container } = render(<Lines threads={ALL_THREADS.slice(0, 3)} />);
    expect(screen.queryByRole("button")).not.toBeInTheDocument();
    rerender(<Lines threads={ALL_THREADS.slice(0, 4)} />);
    expect(screen.getByRole("button", { name: "1 more, threads of Ada" })).toHaveTextContent(/^1 more$/);
    rerender(<Lines threads={[]} />);
    expect(container).toBeEmptyDOMElement();
  });

  it("says how many of the rest need the owner and how many work", () => {
    const threads = [
      ...[1, 2, 3, 4].map((n) => thread(`n${n}`, { state: "needs", last_at: n })),
      thread("f", { state: "failed", last_at: 0 }),
      thread("w", { state: "working" }),
    ];
    const { rerender } = render(<Lines threads={threads} />);
    expect(screen.getByRole("button", { name: "3 more, threads of Ada, 2 need you, 1 working" })).toHaveTextContent(
      "3 more2 need you · 1 working",
    );
    rerender(<Lines threads={threads.slice(0, 4)} />);
    expect(screen.getByRole("button")).toHaveTextContent("1 more1 needs you");
  });

  it("opens and closes with the focus on the toggle", async () => {
    render(<Lines />);
    const toggle = screen.getByRole("button", { name: "5 more, threads of Ada" });
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    await userEvent.tab();
    await userEvent.tab();
    await userEvent.tab();
    await userEvent.tab();
    expect(toggle).toHaveFocus();
    await userEvent.keyboard("{Enter}");
    expect(rows()).toHaveLength(8);
    expect(toggle).toHaveFocus();
    expect(toggle).toHaveAttribute("aria-expanded", "true");
    expect(toggle).toHaveAccessibleName("Show less, threads of Ada");
    await userEvent.keyboard(" ");
    expect(rows()).toEqual(["t1", "t2", "t3"]);
    expect(toggle).toHaveFocus();
  });

  it("keeps the thread being read in the list", () => {
    render(<Lines currentId="t7" />);
    expect(rows()).toEqual(["t1", "t2", "t3", "t7"]);
    expect(screen.getByRole("link", { current: "page" })).toHaveAttribute("href", "/t/t7");
    expect(screen.getByRole("button")).toHaveTextContent("4 more");
  });

  it("has no toggle that would hide nothing", () => {
    const four = orderThreads(ALL_THREADS.slice(0, 4));
    expect(foldThreads(four, true, "t4").hideable).toEqual([]);
    expect(foldThreads(four, false, "t4").shown).toHaveLength(4);
  });
});

function Rail(props: Partial<BotRailProps>) {
  const [open, setOpen] = useState<string[]>([]);
  return (
    <BotRail
      bots={BOTS}
      now={NOW}
      link={(place) => ({ href: `/${Object.values(place).join("/")}` })}
      onView={() => {}}
      search=""
      onSearch={() => {}}
      onNewBot={() => {}}
      needsYou={5}
      companies={[{ id: "a", name: "Acme" }]}
      companyId="a"
      onCompany={() => {}}
      openThreads={open}
      onToggleThreads={(id) => setOpen(open.includes(id) ? open.filter((x) => x !== id) : [...open, id])}
      {...props}
    />
  );
}

describe("BotRail", () => {
  it("says why no bot can be shown, and not that there are none", () => {
    render(<Rail bots={[]} notice={<p>Chats could not be prepared.</p>} />);
    expect(screen.getByText("Chats could not be prepared.")).toBeInTheDocument();
    expect(screen.queryByText(/No bots yet/)).toBeNull();
  });

  it("shows a bot that goes on by itself without the owner’s colour", () => {
    expect(botLine(bot("A", { state: "waiting", doing: "Waits until 12:01, no usage left" }))).toBe("Waits until 12:01, no usage left");
    expect(botLine(bot("A", { state: "waiting" }))).toBe("Waiting");
    expect(botRing("waiting")).toBeNull();
    expect(botRing("held")).toBe("you");
  });

  it("names each bot with its state, time and unread count, and marks the open one", () => {
    render(<Rail current={{ to: "bot", agent_id: "bo" }} />);
    const list = screen.getByRole("navigation", { name: "Chats" });
    expect(within(list).getByRole("link", { name: "Bo, Waiting on you, 9:40, 1 new" })).toHaveAttribute("aria-current", "page");
    expect(within(list).getByRole("link", { name: /^Ada, lead, Two things\./ })).not.toHaveAttribute("aria-current");
    expect(within(list).getByRole("link", { name: "Needs you, 5" })).toHaveAttribute("href", "/needs");
  });

  it("marks the thread and not its bot when a thread is open", () => {
    render(<Rail current={{ to: "thread", agent_id: "ada", task_id: "party" }} />);
    expect(screen.getAllByRole("link", { current: "page" }).map((row) => row.getAttribute("href"))).toEqual([
      "/thread/ada/party",
    ]);
  });

  it("keeps the time and the count beside a name of any length, and says muted, held and archived", () => {
    render(<Rail bots={MANY_BOTS} />);
    const long = screen.getByRole("link", { name: /^Donau.*, pinned, You: .*, 9:40, 99\+ new, muted$/ });
    expect(within(long).getByText("99+ new")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Eve, Held, budget used up, Mon" })).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Hal, Archived · Bye., 30 Dec 2025" })).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Ida, Say hello" })).toBeInTheDocument();
  });

  it("opens the threads of one bot only", async () => {
    render(<Rail bots={[bot("Ada", { threads: ALL_THREADS }), bot("Bo", { threads: ALL_THREADS })]} />);
    await userEvent.click(screen.getByRole("button", { name: "5 more, threads of Ada" }));
    expect(within(screen.getByRole("list", { name: "Threads of Ada" })).getAllByRole("link")).toHaveLength(8);
    expect(within(screen.getByRole("list", { name: "Threads of Bo" })).getAllByRole("link")).toHaveLength(3);
  });

  it("has an empty, a loading and a failed state", async () => {
    const onNewBot = vi.fn();
    const onRetry = vi.fn();
    const { rerender } = render(<Rail bots={[]} needsYou={0} onNewBot={onNewBot} />);
    expect(screen.getByText(/No bots yet/)).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Needs you, nothing waits" })).toBeInTheDocument();
    await userEvent.click(screen.getByText("New bot"));
    expect(onNewBot).toHaveBeenCalledTimes(1);
    rerender(<Rail bots={[]} state="loading" />);
    expect(screen.getByRole("status")).toHaveTextContent("Loading your bots…");
    rerender(<Rail bots={[]} state="failed" onRetry={onRetry} />);
    expect(screen.getByRole("alert")).toHaveTextContent("Your bots could not be loaded.");
    await userEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(onRetry).toHaveBeenCalledTimes(1);
  });

  it("finds names itself and leaves messages to the screen", async () => {
    function Searching() {
      const [search, setSearch] = useState("");
      return <Rail search={search} onSearch={setSearch} />;
    }
    const { unmount } = render(<Searching />);
    const box = screen.getByLabelText("Search bots and messages");
    await userEvent.type(box, "printer");
    expect(screen.getByRole("list", { name: "Bots and threads found" })).toHaveTextContent("Find a printerThread with Ada");
    await userEvent.type(box, "x");
    expect(screen.getByRole("status")).toHaveTextContent("Nothing found for “printerx”.");
    await userEvent.click(screen.getByRole("button", { name: "Clear the search" }));
    expect(box).toHaveValue("");
    expect(box).toHaveFocus();
    expect(screen.getByRole("list", { name: "Threads of Ada" })).toBeInTheDocument();
    unmount();
    render(<Rail search="zzz" searchResults={<p>2 messages</p>} />);
    expect(screen.getByText("2 messages")).toBeInTheDocument();
    expect(screen.queryByText(/Nothing found/)).not.toBeInTheDocument();
  });

  it("has the menu with what leads somewhere and the other companies", async () => {
    const onCompany = vi.fn();
    render(
      <Rail
        link={(place) => (place.to === "old_chats" ? {} : { href: `/${place.to}` })}
        companies={[{ id: "a", name: "Acme" }, { id: "b", name: "Bakery" }]}
        onCompany={onCompany}
      />,
    );
    await userEvent.click(screen.getByRole("button", { name: "Menu of Acme" }));
    expect(screen.getAllByRole("menuitem").map((item) => item.textContent)).toEqual([
      "Company memory",
      "Routines",
      "Spending",
      "Settings",
    ]);
    expect(screen.getByRole("menuitem", { name: "Routines" })).toHaveAttribute("href", "/routines");
    expect(screen.getByRole("menuitemradio", { name: "Acme" })).toBeChecked();
    await userEvent.click(screen.getByRole("menuitemradio", { name: "Bakery" }));
    expect(onCompany.mock.calls).toEqual([["b"]]);
  });

  it("switches the view, and presses a link without loading the page unless a new tab was asked for", async () => {
    const onView = vi.fn();
    const onPress = vi.fn();
    render(<Rail onView={onView} link={() => ({ href: "#there", onPress })} />);
    await userEvent.click(screen.getByRole("button", { name: "Chats" }));
    await userEvent.click(screen.getByRole("button", { name: "Workspace" }));
    expect(onView.mock.calls).toEqual([["workspace"]]);
    const user = userEvent.setup();
    const row = screen.getByRole("link", { name: "Bo, Waiting on you, 9:40, 1 new" });
    await user.click(row);
    expect(onPress).toHaveBeenCalledTimes(1);
    await user.keyboard("{Control>}");
    await user.click(row);
    expect(onPress).toHaveBeenCalledTimes(1);
  });
});

function Panel(props: Partial<BotPanelProps>) {
  return (
    <BotPanel
      botName="Ada"
      onClose={() => {}}
      work={MANY_WORK}
      threads={ALL_THREADS}
      threadLink={(t) => ({ href: `/t/${t.task_id}` })}
      onNewThread={() => {}}
      results={RESULTS}
      files={FILES}
      routines={ROUTINES}
      spending={SPENDING}
      settings={SETTINGS}
      {...props}
    />
  );
}

describe("BotPanel", () => {
  const titles = () => screen.getAllByRole("heading", { level: 3 }).map((heading) => heading.textContent);

  it("has its sections in order, and leaves out the ones with nothing in them", () => {
    const { rerender } = render(<Panel companyMemory={{ href: "/memory" }} threadNotes={{ href: "/notes" }} />);
    expect(titles()).toEqual([
      "Needs you", "In progress", "Planned", "Closed", "Threads", "Results", "This thread", "Ada’s files",
      "Shared with every bot in a team", "Routines", "Spending this month", "Settings",
    ]);
    rerender(<Panel work={[]} threads={[]} results={[]} routines={[]} spending={undefined} settings={[]} />);
    expect(titles()).toEqual(["Threads", "Results", "Ada’s files"]);
    expect(screen.getByText("Nothing yet.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "New thread" })).toBeInTheDocument();
  });

  it("says where the files are shown what is not protected", () => {
    render(<Panel />);
    const files = screen.getByRole("region", { name: "Ada’s files" });
    expect(files).toHaveTextContent("soul.mdmemory.mdNotes, people, skills");
    expect(files).toHaveTextContent("could open another bot’s files");
    expect(files).toHaveTextContent("cannot take back what a bot has already read");
  });

  it("lists every thread with its word, and the archived ones at the end", () => {
    render(<Panel currentThreadId="t8" archivedThreads={{ count: 2, href: "/archived" }} />);
    const threads = screen.getByRole("region", { name: "Threads" });
    const rows = within(threads).getAllByRole("link").map((row) => row.textContent);
    expect(rows).toHaveLength(9);
    expect(rows[0]).toBe("Party for the launchNeeds you");
    expect(rows.at(-1)).toBe("Archived threads2");
    expect(within(threads).getByRole("link", { current: "page" })).toHaveAttribute("href", "/t/t8");
  });

  it("cuts a long list of closed work and shows it whole when asked", async () => {
    render(<Panel />);
    const closed = screen.getByRole("region", { name: "Closed" });
    expect(within(closed).getAllByRole("listitem")).toHaveLength(3);
    await userEvent.click(within(closed).getByRole("button", { name: "Show all 4" }));
    expect(within(closed).getAllByRole("listitem")).toHaveLength(4);
    expect(within(closed).getByRole("button", { name: "Show less" })).toHaveFocus();
  });

  it("says of each section that it loads or failed, and tries that one again", async () => {
    const onRetry = vi.fn();
    const { rerender } = render(<Panel work="loading" />);
    expect(within(screen.getByRole("region", { name: "Work" })).getByRole("status")).toHaveTextContent("Loading…");
    rerender(<Panel routines="failed" onRetry={onRetry} />);
    const routines = screen.getByRole("region", { name: "Routines" });
    expect(within(routines).getByRole("alert")).toHaveTextContent("Could not be loaded.");
    await userEvent.click(within(routines).getByRole("button", { name: "Try again" }));
    expect(onRetry.mock.calls).toEqual([["routines"]]);
  });

  it("closes with Close on a computer and Back on a phone", async () => {
    const onClose = vi.fn();
    render(<Panel onClose={onClose} />);
    await userEvent.click(screen.getByRole("button", { name: "Close" }));
    await userEvent.click(screen.getByRole("button", { name: "Back to the chat" }));
    expect(onClose).toHaveBeenCalledTimes(2);
  });
});

describe("NewBotSheet", () => {
  function NewBotDialog(props: Partial<NewBotSheetProps>) {
    const [open, setOpen] = useState(true);
    return (
      <MemoryRouter>
        <button type="button" onClick={() => setOpen(true)}>Again</button>
        <NewBotSheet
          open={open}
          onOpenChange={setOpen}
          tools={TOOLS}
          agentTools={{ href: "/tools" }}
          onCreate={async () => {}}
          {...props}
        />
      </MemoryRouter>
    );
  }
  const type = async (name: string, what: string) => {
    if (name) await userEvent.type(screen.getByLabelText("Name"), name);
    if (what) await userEvent.type(screen.getByLabelText("What should it do?"), what);
  };
  const create = () => userEvent.click(screen.getByRole("button", { name: "Create bot" }));

  it("makes a bot with the chosen tool and model", async () => {
    const onCreate = vi.fn(async () => {});
    render(<NewBotDialog onCreate={onCreate} />);
    expect(screen.getByLabelText("Name")).toHaveFocus();
    await type(" Mia ", "Answers customers");
    await userEvent.selectOptions(screen.getByLabelText("Runs on"), "codex");
    await userEvent.click(screen.getByLabelText("Model"));
    await userEvent.click(screen.getByRole("option", { name: /GPT 6\.3 Astra/ }));
    await create();
    expect(onCreate).toHaveBeenCalledWith({ name: "Mia", what: "Answers customers", harness: "codex", model: "astra" });
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  });

  it("does not take one tool's model to another", async () => {
    const onCreate = vi.fn(async () => {});
    render(<NewBotDialog onCreate={onCreate} />);
    await type("Mia", "Answers customers");
    await userEvent.click(screen.getByLabelText("Model"));
    await userEvent.click(screen.getByRole("option", { name: /Sonnet 5\.6/ }));
    await userEvent.selectOptions(screen.getByLabelText("Runs on"), "codex");
    await create();
    expect(onCreate).toHaveBeenCalledWith(expect.objectContaining({ harness: "codex", model: null }));
  });

  it("asks for what is missing, and makes one bot for two presses", async () => {
    let done = () => {};
    const onCreate = vi.fn(() => new Promise<void>((resolve) => { done = resolve; }));
    render(<NewBotDialog onCreate={onCreate} />);
    await create();
    expect(screen.getByRole("alert")).toHaveTextContent("Give the bot a name.");
    await type("Mia", "");
    await create();
    expect(screen.getByRole("alert")).toHaveTextContent("Say what the bot should do.");
    expect(onCreate).not.toHaveBeenCalled();
    await type("", "Answers customers");
    const button = screen.getByRole("button", { name: "Create bot" });
    act(() => {
      button.click();
      button.click();
    });
    expect(onCreate).toHaveBeenCalledTimes(1);
    expect(screen.getByRole("button", { name: "Creating…" })).toBeDisabled();
    await act(async () => done());
  });

  it("says why it did not work and keeps what was typed, also when closed", async () => {
    render(<NewBotDialog onCreate={async () => { throw new Error("That name is taken."); }} />);
    await type("Mia", "Answers customers");
    await create();
    expect(await screen.findByRole("alert")).toHaveTextContent("That name is taken.");
    await userEvent.click(screen.getByRole("button", { name: "Cancel" }));
    await userEvent.click(screen.getByRole("button", { name: "Again" }));
    expect(screen.getByLabelText("Name")).toHaveValue("Mia");
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("asks to connect a tool when there is none, without setup words", () => {
    render(<NewBotDialog tools={[]} />);
    const dialog = screen.getByRole("dialog", { name: "New bot" });
    expect(dialog).toHaveTextContent("No tool is connected on this computer yet.");
    expect(dialog).not.toHaveTextContent(/key|token|command|webhook/i);
    expect(screen.getByRole("link", { name: "Open Agent tools" })).toHaveAttribute("href", "/tools");
    expect(screen.queryByRole("button", { name: "Create bot" })).not.toBeInTheDocument();
  });

  it("waits for the tools, and can check them again", async () => {
    const onRetryTools = vi.fn();
    const { rerender } = render(<NewBotDialog tools="loading" />);
    expect(screen.getByRole("status")).toHaveTextContent("Checking your tools…");
    expect(screen.getByRole("button", { name: "Create bot" })).toBeDisabled();
    rerender(<NewBotDialog tools="failed" onRetryTools={onRetryTools} />);
    await userEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(onRetryTools).toHaveBeenCalledTimes(1);
  });
});
