import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState, type ComponentProps } from "react";
import { describe, expect, it, vi } from "vitest";
import { NOW } from "../../test/bots";
import {
  ADA_CHAT,
  EMAIL_CHAT,
  EMAIL_START,
  EVERY_KIND,
  HITS,
  PARTY_START,
  RESULT_ROWS,
  longChat,
} from "../../test/botChat";
import { BotTranscript, type BotTranscriptProps } from "./BotTranscript";
import { BringOverSheet, type BringOverSheetProps } from "./BringOverSheet";
import { ChatComposer, type ChatComposerProps, type ComposerFiles } from "./ChatComposer";
import { ChatHead, type ChatHeadProps } from "./ChatHead";
import { ChatSearch } from "./ChatSearch";
import type { ChatEntry, ChatPlace, Hold, WorkRow } from "./chatTypes";
import {
  chatLines,
  costWords,
  countNew,
  dayWords,
  firstUnread,
  hasOpenRequest,
  holdWords,
  mainRequest,
  markWords,
  rowWords,
  spokenWords,
} from "./chatWords";
import { Results } from "./Results";

const at = (...date: [number, number, number, number, number]) => new Date(...date).getTime();
const reply = (seq: number, over: Partial<Extract<ChatEntry, { kind: "reply" }>> = {}): ChatEntry => ({
  seq,
  kind: "reply",
  state: "done",
  created_at: NOW,
  body: `Answer ${seq}`,
  ...over,
});
const link = (place: ChatPlace) => ({ href: `#${Object.values(place).join("/")}` });

function transcript(over: Partial<BotTranscriptProps> = {}) {
  const props: BotTranscriptProps = {
    chatId: "ada",
    bot: "Ada",
    entries: ADA_CHAT,
    now: NOW,
    onAct: vi.fn(),
    link,
    ...over,
  };
  const view = render(<BotTranscript {...props} />);
  return { props, ...view, again: (next: Partial<BotTranscriptProps>) => view.rerender(<BotTranscript {...props} {...next} />) };
}
const kinds = (container: HTMLElement) =>
  [...container.querySelectorAll(".chat-day, .chat-new, .chat-entry")].map((el) =>
    el instanceof HTMLElement && el.dataset.seq ? Number(el.dataset.seq) : el.textContent,
  );

describe("days, the New line and the count", () => {
  it("names a day by how long ago it is, over a change of the clocks too", () => {
    expect(dayWords(at(2026, 11, 24, 0, 1), NOW)).toBe("Today");
    expect(dayWords(at(2026, 11, 23, 23, 59), NOW)).toBe("Yesterday");
    expect(dayWords(at(2026, 11, 18, 9, 0), NOW)).toBe("Friday");
    expect(dayWords(at(2026, 11, 17, 9, 0), NOW)).toBe("17 December");
    expect(dayWords(at(2025, 11, 24, 9, 0), NOW)).toBe("24 December 2025");
    expect(dayWords(at(2026, 9, 24, 12, 0), at(2026, 9, 25, 12, 0))).toBe("Yesterday");
  });

  it("puts one divider before each day and the New line after what was read", () => {
    const { container } = transcript({
      entries: [reply(1, { created_at: at(2026, 11, 23, 9, 0) }), reply(2), { seq: 3, kind: "owner", created_at: NOW, body: "Hi" }, reply(4)],
      readThrough: 2,
    });
    // His own message is never new to him.
    expect(kinds(container)).toEqual(["Yesterday", 1, "Today", 2, 3, "New", 4]);
  });

  it("has no New line when all was read, or when nothing is known about it", () => {
    expect(firstUnread(EMAIL_CHAT, 3)).toBeUndefined();
    for (const readThrough of [3, null]) {
      const { container, unmount } = transcript({ entries: EMAIL_CHAT, readThrough });
      expect(container.querySelector(".chat-new")).toBeNull();
      unmount();
    }
  });

  it("keeps the line where it was while the chat is read, and takes it away when he sends", () => {
    const { container, again } = transcript({ entries: EMAIL_CHAT, readThrough: 2 });
    again({ entries: [...EMAIL_CHAT, reply(4)], readThrough: 4 });
    expect(kinds(container)).toEqual(["Today", 1, 2, "New", 3, 4]);
    again({ entries: [...EMAIL_CHAT, reply(4)], readThrough: 4, sent: 1 });
    expect(container.querySelector(".chat-new")).toBeNull();
  });

  it("counts messages and not quiet lines", () => {
    const note: ChatEntry = { seq: 3, kind: "note", created_at: NOW, body: "Stopped." };
    expect(countNew([reply(1), reply(2), note, reply(4)], 1)).toBe(2);
    expect(chatLines([], 1, NOW)).toEqual([]);
  });
});

describe("entries", () => {
  it("draws every kind", () => {
    const { container } = transcript({ entries: EVERY_KIND });
    const drawn = new Set([...container.querySelectorAll<HTMLElement>(".chat-entry")].map((el) => el.dataset.kind));
    expect(drawn).toEqual(new Set(EVERY_KIND.map((entry) => entry.kind)));
    for (const words of [
      "Older messages summarised",
      "Fresh start. Ada no longer uses the messages above.",
      "This reply was stopped.",
      "This reply failed: Claude Code lost its connection",
      "From Ada’s main chat · 9:00",
      "This chat has cost $0.24 so far.",
      "You answered: Indoors",
      "Writing…",
    ]) {
      expect(screen.getByText(words)).toBeInTheDocument();
    }
    expect(screen.getByText(/^You brought this from the thread/)).toHaveTextContent("You brought this from the thread “Find a printer”");
    expect(screen.getByText(/^The final answer of the thread/)).toHaveTextContent("The final answer of the thread “Launch email”");
    expect(screen.getByRole("link", { name: "Open the main chat" })).toHaveAttribute("href", "#main");
    expect(screen.getByRole("link", { name: "Open the thread Find a printer" })).toHaveAttribute("href", "#thread/printer");
    // What the bot wrote is Markdown. What the owner wrote stays as typed.
    expect(screen.getByText("six").tagName).toBe("STRONG");
    expect(screen.getByText(/Look in Germany first/)).toHaveClass("chat-as-typed");
  });

  it("never lets an agent's text become a page element, a picture or a script address", () => {
    const { container } = transcript({
      entries: [reply(1, { body: '<img src=x onerror=alert(1)> ![p](https://example.com/p.png) [x](javascript:alert(1)) <b>bold</b>' })],
    });
    const box = container.querySelector(".chat-box")!;
    expect(box.querySelector("img, b, script")).toBeNull();
    expect([...box.querySelectorAll("a")].map((a) => a.getAttribute("href"))).toEqual(["https://example.com/p.png"]);
  });

  it("draws nothing while a reply has no word yet", () => {
    const { container } = transcript({ entries: [reply(1, { state: "writing", body: "" })] });
    expect(container.querySelector(".chat-entry")).toBeEmptyDOMElement();
  });

  it("says what a reply cost, and never $0 for a price that is not known", () => {
    expect(costWords({ cost_e7: 200_000 })).toBe("$0.02");
    expect(costWords({ cost_e7: 200_000, estimated: true })).toBe("About $0.02");
    expect(costWords({ cost_e7: 200_000, unpriced: true })).toBe("At least $0.02");
    expect(costWords({ cost_e7: null })).toBe("Price not known");
    expect(costWords({ cost_e7: 0, unpriced: true })).toBe("Price not known");
    expect(costWords({ cost_e7: 0 })).toBeNull();
    expect(costWords({})).toBeNull();
    const { container } = transcript({ entries: EVERY_KIND });
    expect(container).not.toHaveTextContent("$0.00");
  });

  it("folds what the bot did, with the tool, the cost and the way to the log", () => {
    transcript({ entries: [reply(1, { steps: ["Read a page"], seconds: 12, model: "Opus 5.6", cost_e7: 300_000, run_id: "r1" })] });
    const fold = screen.getByText("What Ada did · 12 s").closest("details")!;
    expect(fold.open).toBe(false);
    expect(within(fold).getByText("Read a page")).toBeInTheDocument();
    expect(within(fold).getByText("Opus 5.6 · $0.03")).toBeInTheDocument();
    expect(within(fold).getByRole("link", { name: "Show the raw log" })).toHaveAttribute("href", "#log/r1");
  });

  it("says how a message gets out, and what to do when it did not", async () => {
    const onAct = vi.fn();
    const mine = (delivery: Extract<ChatEntry, { kind: "owner" }>["delivery"]): ChatEntry[] => [
      { seq: 1.6, kind: "owner", created_at: NOW, body: "Hello", delivery },
    ];
    const { again, container } = transcript({ entries: mine({ key: "k", state: "sending" }), onAct, messageMenu: () => [] });
    expect(screen.getByText("Sending")).toBeInTheDocument();
    // Nothing can be done with it before the computer has it.
    expect(screen.queryByRole("button", { name: "More for your message" })).toBeNull();
    again({ entries: mine({ key: "k", state: "sending", percent: 40 }) });
    expect(container.querySelector(".chat-time")).toHaveTextContent("Sending40%");
    await userEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(onAct).toHaveBeenLastCalledWith({ do: "cancel_upload", key: "k" });
    again({ entries: mine({ key: "k", state: "offline" }) });
    expect(screen.getByText("Waiting for the connection")).toBeInTheDocument();
    again({ entries: mine({ key: "k", state: "failed", error: "The disk is full." }) });
    expect(screen.getByRole("alert")).toHaveTextContent("The disk is full.");
    await userEvent.click(screen.getByRole("button", { name: "Send again" }));
    expect(onAct).toHaveBeenLastCalledWith({ do: "send_again", key: "k" });
    await userEvent.click(screen.getByRole("button", { name: "Edit" }));
    expect(onAct).toHaveBeenLastCalledWith({ do: "take_out", key: "k" });
  });

  it("asks for what a reply did only when its fold is opened", () => {
    const steps = vi.fn(() => <span>Read the plan</span>);
    const { container } = transcript({ entries: [reply(1, { cost_e7: 200_000 })], steps });
    expect(steps).not.toHaveBeenCalled();
    const fold = container.querySelector("details")!;
    fold.open = true;
    fireEvent(fold, new Event("toggle"));
    expect(within(fold).getByText("Read the plan")).toBeInTheDocument();
    expect(within(fold).getByText(/\$0\.02/)).toBeInTheDocument();
  });

  it("draws a card by itself, and offers Retry only where the screen says so", async () => {
    const onAct = vi.fn();
    transcript({
      entries: [
        { seq: 1, kind: "card", created_at: NOW },
        reply(2, { state: "failed", body: "", error: "It broke.", retry: false }),
        reply(3, { state: "stopped" }),
      ],
      cards: (entry) => (entry.kind === "card" ? <p>Three prices</p> : null),
      onAct,
    });
    expect(screen.getByText("Three prices")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(onAct).toHaveBeenCalledExactlyOnceWith({ do: "retry_reply", seq: 3 });
  });

  it("goes to a quoted message, or asks for it when it is not here", async () => {
    const onFind = vi.fn();
    const quoting = (seq: number): ChatEntry[] => [reply(1), reply(2, { quote: { seq, from: "owner", text: "Before" } })];
    const { container, again } = transcript({ entries: quoting(1), onFind });
    await userEvent.click(screen.getByRole("button", { name: "Reply to you: Before" }));
    const found = container.querySelector('[data-seq="1"]');
    await waitFor(() => expect(found).toHaveFocus());
    expect(found).toHaveAttribute("data-marked");
    again({ entries: quoting(-5), onFind });
    await userEvent.click(screen.getByRole("button", { name: "Reply to you: Before" }));
    expect(onFind).toHaveBeenCalledWith(-5);
  });

  it("asks the screen for the menu of a message when it opens, and gives the focus back", async () => {
    const onPress = vi.fn();
    const messageMenu = vi.fn(() => [{ id: "star", label: "Star", note: "In Results", onPress }]);
    transcript({ entries: [reply(1)], messageMenu });
    expect(messageMenu).not.toHaveBeenCalled();
    await userEvent.click(screen.getByRole("button", { name: "More for this message" }));
    await userEvent.click(await screen.findByRole("menuitem", { name: /Star/ }));
    expect(onPress).toHaveBeenCalledTimes(1);
    await waitFor(() => expect(screen.getByRole("button", { name: "More for this message" })).toHaveFocus());
  });

  it("does not draw an entry again when only the functions of the screen changed", () => {
    const files = vi.fn(() => null);
    const { again } = transcript({ entries: ADA_CHAT, files });
    const before = files.mock.calls.length;
    const newer = vi.fn(() => null);
    again({ files: newer, onAct: vi.fn(), now: NOW + 60_000 });
    expect(files.mock.calls.length + newer.mock.calls.length).toBe(before);
  });
});

describe("what waits for the owner", () => {
  it("gives only the newest approval or change the main button, and calls the newest function", async () => {
    const first = vi.fn();
    const onAct = vi.fn();
    const entries: ChatEntry[] = [
      { seq: 1, kind: "request", id: "a", created_at: NOW, request: { type: "approval", title: "Send the mail" } },
      { seq: 2, kind: "request", id: "b", created_at: NOW, request: { type: "change", file: "soul.md", added: "Be kind." } },
      { seq: 3, kind: "request", id: "q", created_at: NOW, request: { type: "question", question: "When?", options: ["Now"] } },
    ];
    const { again } = transcript({ entries, onAct: first });
    again({ entries, onAct });
    expect(mainRequest(entries)).toBe("b");
    expect(screen.getByRole("button", { name: "Use it" })).toHaveClass("btn-main");
    expect(screen.getByRole("button", { name: "Approve" })).not.toHaveClass("btn-main");
    for (const name of ["Approve", "Use it", "Ignore", "Now"]) await userEvent.click(screen.getByRole("button", { name }));
    expect(onAct.mock.calls.map(([act]) => act)).toEqual([
      { do: "approve", id: "a" },
      { do: "accept", id: "b" },
      { do: "ignore", id: "b" },
      { do: "answer", id: "q", answer: "Now" },
    ]);
    expect(first).not.toHaveBeenCalled();
    expect(screen.getByRole("link", { name: "Look first" })).toHaveAttribute("href", "#request/a");
  });

  it("knows when Send has to be a plain button", () => {
    const open = (request: Extract<ChatEntry, { kind: "request" }>["request"], closed?: string): ChatEntry[] => [
      { seq: 1, kind: "request", id: "x", created_at: NOW, request, closed },
    ];
    expect(hasOpenRequest(ADA_CHAT)).toBe(true);
    expect(hasOpenRequest(open({ type: "question", question: "?", options: [] }))).toBe(true);
    expect(hasOpenRequest(open({ type: "question", question: "?", options: [] }, "Answered"))).toBe(false);
    // A suggestion can be left alone.
    expect(hasOpenRequest(open({ type: "bring", text: "x" }))).toBe(false);
    expect(mainRequest(open({ type: "approval", title: "x" }, "You approved this."))).toBeNull();
  });

  const row = (over: Partial<WorkRow>): WorkRow => ({ task_id: "t", title: "T", state: "done", ...over });
  it.each<[string, Partial<WorkRow>, string, string[]]>([
    ["working", { state: "working", step: "Reading", cost_e7: 500_000 }, "Reading · $0.05", ["stop"]],
    ["failed", { state: "failed", step: "It lost its connection." }, "Failed: It lost its connection.", ["retry"]],
    ["failed for good, the bot waits", { state: "failed", by_bot: true, can_retry: false }, "Failed", ["dismiss"]],
    ["stopped", { state: "stopped", can_retry: true }, "Stopped", ["retry"]],
    ["done, the owner's own", { answer: "ready" }, "Done. Nothing brought over yet.", ["bring"]],
    ["done, the bot waits", { answer: "ready", by_bot: true }, "Done. Nothing brought over yet.", ["bring", "dismiss"]],
    ["too long", { answer: "too_long", by_bot: true, cost_e7: null }, "Done. The answer is too long to come over · Price not known", ["bring", "dismiss"]],
    ["brought", { answer: "brought", by_bot: true }, "Done. The result is in this chat.", []],
    ["archived", { state: "working", archived: true }, "Archived", []],
    ["a task", { is_task: true }, "Done", []],
    ["at the limit", { state: "needs", hold: { why: "limit", runs: 12 } }, "Ada worked 12 times on one message, which is the limit. Continue allows 12 more.", ["hold"]],
    ["waiting for room", { state: "waiting", hold: { why: "room", limit: "threads" } }, "Waiting: three threads are working already. It starts by itself.", ["stop"]],
  ])("says the state of a thread on the card: %s", (_, over, words, actions) => {
    expect(rowWords(row(over), "Ada", NOW)).toEqual({ words, actions });
  });

  it("names each button of the live card after its thread", async () => {
    const { props } = transcript();
    const card = screen.getAllByRole("list", { name: "Threads of Ada" })[0]!;
    await userEvent.click(within(card).getByRole("button", { name: "Bring over the result of Launch email" }));
    await userEvent.click(within(card).getByRole("button", { name: "Dismiss the result of Launch email" }));
    await userEvent.click(within(card).getByRole("button", { name: "Stop Find a printer" }));
    expect(vi.mocked(props.onAct).mock.calls.map(([act]) => act)).toEqual([
      { do: "bring", task_id: "email" },
      { do: "dismiss", task_id: "email" },
      { do: "stop", task_id: "printer" },
    ]);
    expect(within(card).getByRole("link", { name: "Open Find a printer" })).toHaveAttribute("href", "#thread/printer");
  });

  it("goes on with the thread whose card was pressed", async () => {
    const onAct = vi.fn();
    const rows: WorkRow[] = [{ task_id: "t1", title: "Launch email", state: "needs", hold: { why: "limit", runs: 12 } }];
    transcript({ entries: [{ seq: 1, kind: "work", created_at: NOW, rows }], onAct });
    await userEvent.click(screen.getByRole("button", { name: "Continue for Launch email" }));
    expect(onAct).toHaveBeenCalledWith({ do: "continue", task_id: "t1" });
  });

  it("stops work of another bot only while it goes on, and opens it by its own ID", async () => {
    const onAct = vi.fn();
    const link = vi.fn(() => ({ onPress: () => {} }));
    const entry = { seq: 1, kind: "handoff", created_at: NOW, id: "h:1", task_id: "1", bot: "Bo", what: "Look" } as const;
    const { unmount } = transcript({ entries: [{ ...entry, state: "working", seconds: 240 }], onAct, link });
    expect(screen.getByText("Working, 4 min")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Stop the work of Bo" }));
    expect(onAct).toHaveBeenCalledWith({ do: "asked", act: { do: "stop", id: "h:1" } });
    expect(link).toHaveBeenCalledWith({ to: "handoff", id: "h:1" });
    unmount();
    transcript({ entries: [{ ...entry, state: "failed", detail: "No answer" }], onAct, link });
    expect(screen.getByText("Failed: No answer")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /^Stop/ })).toBeNull();
  });

  it("opens the work of an older computer as a task", () => {
    const link = vi.fn(() => ({ onPress: () => {} }));
    transcript({ entries: [{ seq: 1, kind: "handoff", created_at: NOW, task_id: "41", bot: "Bo", what: "Look", state: "done" }], link });
    expect(link).toHaveBeenCalledWith({ to: "work", id: "41" });
  });

  it("puts what was asked in one reply into one group", () => {
    const row = (seq: number, bot: string) => ({ seq, kind: "handoff", created_at: NOW, id: `h${seq}:1`, bot, what: "Look", state: "working" }) as const;
    const rows = [row(1, "Bo"), row(2, "Cy")];
    transcript({ entries: [{ ...rows[1]!, group: rows, seqs: [1, 2] }] });
    expect(within(screen.getByRole("region", { name: "What Ada asked 2 bots" })).getAllByRole("listitem")).toHaveLength(2);
  });
});

describe("what a thread starts from", () => {
  it("folds the bot's request, and opens it", async () => {
    transcript({ entries: EMAIL_CHAT, start: EMAIL_START });
    const row = screen.getByRole("button", { name: "Ada started this thread · Task 40 · The request" });
    expect(screen.getByText(/^Write the launch email\. Start/)).not.toBeVisible();
    await userEvent.click(row);
    expect(row).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByText(/^Write the launch email\. Start/)).toBeVisible();
  });

  it("lets the owner change the points, one on each line", async () => {
    const onSavePoints = vi.fn(async () => {});
    transcript({ entries: EMAIL_CHAT, start: { ...PARTY_START, changed: true } as typeof PARTY_START, onSavePoints });
    await userEvent.click(screen.getByRole("button", { name: /^Starts from Ada’s chat, up to 9:12 · 2 points/ }));
    expect(screen.getByText("Changed. It counts from your next message.")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Edit" }));
    const field = screen.getByLabelText("Points");
    await userEvent.type(field, "\n\n  A third one. ");
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(onSavePoints).toHaveBeenCalledWith(["The launch plan is written.", "The launch email is a separate thread.", "A third one."]);
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("can start without the summary, and says what to do when it failed", async () => {
    const { props, again } = transcript({ entries: [], start: { from: "main", state: "unsent", up_to: NOW } });
    expect(screen.getByText(/up to 9:45/)).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Start without it" }));
    again({ entries: [], start: { from: "main", state: "without" } });
    await userEvent.click(screen.getByRole("button", { name: "Use the summary" }));
    again({ entries: EMAIL_CHAT, start: { from: "main", state: "failed", up_to: NOW, error: "No answer." } });
    await userEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(vi.mocked(props.onAct).mock.calls.map(([act]) => act)).toEqual([
      { do: "start_without", without: true },
      { do: "start_without", without: false },
      { do: "retry_start" },
    ]);
    await userEvent.click(screen.getByRole("button", { name: "Write it myself" }));
    expect(screen.getByLabelText("Points")).toHaveValue("");
  });
});

describe("the transcript around its entries", () => {
  it("draws the newest entries of a long chat and not all of them", () => {
    const { container } = transcript({ entries: longChat(2000) });
    const drawn = container.querySelectorAll(".chat-entry");
    expect(drawn.length).toBeLessThanOrEqual(80);
    expect((drawn[drawn.length - 1] as HTMLElement).dataset.seq).toBe("2000");
  });

  it("draws around an old entry it is opened at, and marks it", async () => {
    const { container } = transcript({ entries: longChat(2000), target: { seq: 700 } });
    await waitFor(() => expect(container.querySelector('[data-seq="700"]')).toHaveAttribute("data-marked"));
    expect(container.querySelector('[data-seq="2000"]')).toBeNull();
  });

  it("offers older messages, says when they failed, and the way to the newest", async () => {
    const onLoad = vi.fn();
    const onNewest = vi.fn();
    const { again } = transcript({ older: { loading: false, onLoad }, newer: { loading: false, onLoad, onNewest } });
    await userEvent.click(screen.getByRole("button", { name: "Load earlier messages" }));
    again({ older: { loading: false, failed: true, onLoad } });
    await userEvent.click(within(screen.getByRole("alert")).getByRole("button", { name: "Try again" }));
    expect(onLoad).toHaveBeenCalledTimes(2);
    again({ newer: { loading: false, onLoad, onNewest } });
    await userEvent.click(screen.getByRole("button", { name: "Go to the newest messages" }));
    expect(onNewest).toHaveBeenCalledTimes(1);
  });

  it("says that it loads, that it failed, and that nothing was said yet", async () => {
    const onRetry = vi.fn();
    const { again } = transcript({ entries: undefined });
    expect(screen.getByRole("status")).toHaveTextContent("Loading the chat with Ada…");
    again({ entries: undefined, failed: { onRetry } });
    await userEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(onRetry).toHaveBeenCalled();
    again({ entries: [] });
    expect(screen.getByText("Say hello to Ada. Nothing runs until you write.")).toBeInTheDocument();
  });

  it("says a new reply once and whole, and nothing of what was there or is loaded later", () => {
    const { again } = transcript({ entries: [reply(5)] });
    const live = screen.getByRole("status");
    expect(live).toBeEmptyDOMElement();
    again({ entries: [reply(5), reply(6, { state: "writing", body: "Three" })] });
    again({ entries: [reply(5), reply(6, { state: "writing", body: "Three prices" })] });
    expect(live).toBeEmptyDOMElement();
    again({ entries: [reply(5), reply(6, { body: "Three **prices** are old." })] });
    expect(live).toHaveTextContent(/^Ada: Three prices are old\.$/);
    again({ entries: [reply(4), reply(5), reply(6, { body: "Three **prices** are old.", starred: true })] });
    expect(live).toHaveTextContent(/^Ada: Three prices are old\.$/);
  });

  it("speaks a long answer only in part, and an open request", () => {
    expect(spokenWords(reply(1, { body: "word ".repeat(500) }), "Ada")!.length).toBeLessThan(420);
    expect(spokenWords(ADA_CHAT.at(-1)!, "Ada")).toBe("Ada needs you: Bo wants to add a file to Google Drive.");
    expect(spokenWords({ seq: 1, kind: "work", created_at: NOW, rows: [] }, "Ada")).toBeNull();
  });
});

describe("the message box", () => {
  const noFiles: ComposerFiles = {
    enabled: true,
    audio: true,
    files: [],
    errors: [],
    progress: null,
    add: vi.fn(),
    cancel: vi.fn(),
    remove: vi.fn(),
    mediaTarget: () => ({}),
  };
  function composer(over: Partial<ChatComposerProps> = {}) {
    const props: ChatComposerProps = {
      bot: "Ada",
      now: NOW,
      draft: "Hello",
      onDraft: vi.fn(),
      onSend: vi.fn(),
      onAct: vi.fn(),
      link,
      ...over,
    };
    render(<ChatComposer {...props} />);
    return { props, send: screen.getByRole("button", { name: "Send" }), field: screen.getByRole("textbox") };
  }

  it("sends by its button and by Enter, and nothing when there is nothing", async () => {
    const { props, send, field } = composer();
    await userEvent.click(send);
    fireEvent.keyDown(field, { key: "Enter" });
    expect(props.onSend).toHaveBeenCalledTimes(2);
    fireEvent.change(field, { target: { value: "Hello!" } });
    expect(props.onDraft).toHaveBeenCalledWith("Hello!");
  });

  it.each<[string, Partial<ChatComposerProps>]>([
    ["empty", { draft: "  " }],
    ["on its way", { sending: true }],
    ["a tool that cannot take it", { problem: "Pi takes at most 20,000 bytes." }],
    ["over 64,000 characters", { draft: "é".repeat(64_001) }],
    ["archived", { status: { is: "held", hold: { why: "archived" } } }],
  ])("cannot send: %s", async (_, over) => {
    const { props, send, field } = composer(over);
    expect(send).toBeDisabled();
    fireEvent.keyDown(field, { key: "Enter" });
    expect(props.onSend).not.toHaveBeenCalled();
  });

  it("sends files without any text, and shows and removes what goes along", async () => {
    const remove = vi.fn();
    const onNoQuote = vi.fn();
    const { props, send } = composer({
      draft: "",
      files: { ...noFiles, files: [new File(["x"], "shop.jpg")], errors: ["big.mov — too large"], remove },
      quote: { seq: 1, from: "bot", text: "Which one?" },
      onNoQuote,
    });
    expect(screen.getByRole("alert")).toHaveTextContent("big.mov — too large");
    const chips = screen.getByRole("list", { name: "Goes with your message" });
    expect(within(chips).getAllByRole("listitem")[0]).toHaveTextContent("Reply to Ada: Which one?");
    await userEvent.click(within(chips).getByRole("button", { name: "Remove the quote" }));
    await userEvent.click(within(chips).getByRole("button", { name: "Remove shop.jpg" }));
    expect(onNoQuote).toHaveBeenCalled();
    expect(remove).toHaveBeenCalledWith(0);
    await userEvent.click(send);
    expect(props.onSend).toHaveBeenCalled();
  });

  it("goes on writing and sending while the bot answers, with Stop beside what it does", async () => {
    const { props, send } = composer({ status: { is: "working", step: "Comparing prices" } });
    expect(screen.getByText("Comparing prices. You can keep writing.")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Stop" }));
    expect(props.onAct).toHaveBeenCalledWith({ do: "stop_reply" });
    expect(send).toBeEnabled();
  });

  it("makes Send a plain button while something waits for the owner", () => {
    expect(composer({ plainSend: true }).send).not.toHaveClass("btn-main");
  });

  it.each<[Hold, string, string | undefined]>([
    [{ why: "budget" }, "Ada’s monthly budget is used up. Your message is kept.", "Raise budget"],
    [{ why: "usage", tool: "Claude Code", resets_at: at(2026, 11, 24, 14, 0) }, "Claude Code has no usage left until 14:00. Your message is kept and answered then.", undefined],
    [{ why: "limit", runs: 12 }, "Ada worked 12 times on one message, which is the limit. Continue allows 12 more.", "Continue"],
    [{ why: "room", limit: "computer" }, "Waiting: this computer already runs as much at once as you allow. It starts by itself.", "Change the limit"],
    [{ why: "messages", per_hour: 60, again_at: at(2026, 11, 24, 10, 5) }, "You sent Ada 60 messages in an hour, which is the limit. Your message is kept and answered after 10:05.", undefined],
    [{ why: "archived" }, "Ada is archived. You can read this chat, but not write in it.", undefined],
    [{ why: "archived_thread" }, "This thread is archived. Writing in it restores it.", "Restore"],
    [{ why: "paused" }, "Ada is paused. It answers what you write once you resume it.", "Resume"],
  ])("says why there is no answer and what to press: %o", (hold, words, button) => {
    composer({ status: { is: "held", hold } });
    expect(screen.getByText(words)).toBeInTheDocument();
    if (button) expect(screen.getByText(button)).toBeInTheDocument();
    expect(holdWords(hold, "Ada", NOW).words).toBe(words);
  });

  it("gives the screen's own field everything it needs", () => {
    render(
      <ChatComposer bot="Ada" now={NOW} inThread draft="x" onDraft={() => {}} onSend={() => {}} onAct={() => {}} link={link}
        field={(props) => <output data-testid="field">{JSON.stringify(props)}</output>} />,
    );
    expect(JSON.parse(screen.getByTestId("field").textContent!)).toMatchObject({ value: "x", placeholder: "Write in this thread", rows: 1, disabled: false });
  });
});

describe("bringing something over", () => {
  function sheet(over: Partial<BringOverSheetProps> = {}) {
    const onBring = vi.fn<BringOverSheetProps["onBring"]>(async () => {});
    function Page() {
      const [open, setOpen] = useState(true);
      return (
        <>
          <button onClick={() => setOpen(true)}>open</button>
          <BringOverSheet open={open} onOpenChange={setOpen} bot="Ada" text="Friday at 9:00." byBot={false} onBring={onBring} {...over} />
        </>
      );
    }
    render(<Page />);
    return { onBring: (over.onBring as typeof onBring) ?? onBring };
  }

  it("brings the exact text once, with the ticks", async () => {
    const { onBring } = sheet({ byBot: true });
    const field = screen.getByLabelText("Text");
    expect(field).toHaveValue("Friday at 9:00.");
    await userEvent.clear(field);
    await userEvent.type(field, " Friday. ");
    await userEvent.click(screen.getByLabelText("Add to memory.md as well"));
    await userEvent.click(screen.getByLabelText("Always do this for threads Ada starts"));
    await userEvent.dblClick(screen.getByRole("button", { name: "Bring over" }));
    expect(onBring.mock.calls).toEqual([[{ text: "Friday.", to_memory: true, always: true }]]);
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("offers Always only for a thread the bot started, and says what happens", () => {
    sheet();
    expect(screen.queryByLabelText(/Always do this/)).toBeNull();
    expect(screen.getByText(/Nothing runs now\. Ada reads it with your next message/)).toBeInTheDocument();
  });

  it("wants a text over 2,000 characters shortened, and never sends an empty one", async () => {
    const { onBring } = sheet({ text: "😀".repeat(2_010) });
    expect(screen.getByRole("alert")).toHaveTextContent("This has 2,010 characters. Shorten it to 2,000, so 10 fewer.");
    expect(screen.getByRole("button", { name: "Bring over" })).toBeDisabled();
    await userEvent.clear(screen.getByLabelText("Text"));
    await userEvent.click(screen.getByRole("button", { name: "Bring over" }));
    expect(screen.getByRole("alert")).toHaveTextContent("Write what the main chat should know.");
    expect(onBring).not.toHaveBeenCalled();
  });

  it("keeps a changed text when it is closed or did not go over", async () => {
    sheet({ onBring: async () => { throw new Error("The thread was archived."); } });
    await userEvent.type(screen.getByLabelText("Text"), " Sharp.");
    await userEvent.click(screen.getByRole("button", { name: "Bring over" }));
    expect(await screen.findByText("The thread was archived.")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Go back" }));
    await userEvent.click(screen.getByRole("button", { name: "open" }));
    expect(screen.getByLabelText("Text")).toHaveValue("Friday at 9:00. Sharp.");
  });
});

describe("search and results", () => {
  const search = (over: Partial<ComponentProps<typeof ChatSearch>> = {}) =>
    render(<ChatSearch search="launch" hits={HITS} now={NOW} link={(hit) => ({ href: `#${hit.task_id}/${hit.seq}` })} {...over} />);

  it("marks the words found whatever the case and accents, and starts close to a late one", () => {
    const words = (text: string, wanted: string) => markWords(text, wanted).map((p) => (p.found ? `[${p.text}]` : p.text)).join("");
    expect(words("Café and CAFE", "cafe")).toBe("[Café] and [CAFE]");
    expect(words("Cafe\u0301 now", "cafe now")).toBe("[Cafe\u0301] [now]");
    expect(words("plain", "  ")).toBe("plain");
    expect(words("aaa", "aa a")).toBe("[aa][a]");
    expect(words("This is a rather long line before the word we look for", "look")).toBe("…before the word we [look] for");
    expect(words("İstanbul", "istanbul")).toBe("[İstanbul]");
  });

  it("says where each message was said, and leads there", () => {
    const { container } = search();
    const links = screen.getAllByRole("link");
    expect(links.map((a) => a.getAttribute("href"))).toEqual(["#ada/1", "#email/3", "#old/4"]);
    expect(links[0]).toHaveTextContent("You: Can you write a plan for the launch?");
    expect(links[2]).toHaveTextContent("Archived: Find a printer");
    expect(container.querySelectorAll("mark")).toHaveLength(3);
  });

  it("says that it searches, found nothing or failed, and has more", async () => {
    const onRetry = vi.fn();
    const onLoad = vi.fn();
    const { rerender } = search({ hits: "loading" });
    expect(screen.getByRole("status")).toHaveTextContent("Searching messages…");
    const show = (over: Partial<ComponentProps<typeof ChatSearch>>) =>
      rerender(<ChatSearch search=" launch " hits={HITS} now={NOW} link={() => ({})} {...over} />);
    show({ hits: [] });
    expect(screen.getByRole("status")).toHaveTextContent("No message found for “launch”.");
    show({ hits: "failed", onRetry });
    await userEvent.click(screen.getByRole("button", { name: "Try again" }));
    show({ more: { loading: false, onLoad } });
    await userEvent.click(screen.getByRole("button", { name: "Show more messages" }));
    expect(onRetry).toHaveBeenCalled();
    expect(onLoad).toHaveBeenCalled();
  });

  it("lists results by what they are, each with its way back to the chat", async () => {
    const back = vi.fn();
    render(<Results bot="Ada" now={NOW} rows={RESULT_ROWS.map((row) => ({ ...row, back: { onPress: () => back(row.id) } }))} />);
    expect(screen.getAllByRole("heading").map((h) => h.textContent)).toEqual(["Results of Ada", "Files", "Finished work", "Hand-offs", "Starred messages"]);
    for (const name of [/^Show Launch plan/, /^Show Write the launch email/, /^Show Find our competitors/, /^Two things/]) {
      await userEvent.click(screen.getByRole("button", { name }));
    }
    expect(back.mock.calls.flat()).toEqual(["f1", "w1", "h1", "s1"]);
  });

  it("says when there are no results", () => {
    render(<Results bot="Ada" now={NOW} rows={[]} />);
    expect(screen.getByText(/^Nothing yet\./)).toBeInTheDocument();
  });
});

describe("the top row", () => {
  function head(over: Partial<ChatHeadProps> = {}) {
    const props: ChatHeadProps = {
      bot: "Ada",
      state: "idle",
      doing: "Waiting for Bo",
      role: "Lead",
      model: { name: "Opus 5.6", effort: "High", onPress: vi.fn() },
      onNewThread: vi.fn(),
      menu: () => [{ id: "mute", label: "Mute", onPress: () => {} }],
      panelOpen: false,
      onPanel: vi.fn(),
      onBack: vi.fn(),
      ...over,
    };
    render(<ChatHead {...props} />);
    return props;
  }

  it("says who it is, what it does and what applies in this chat", async () => {
    const props = head({ answerOnly: true });
    expect(screen.getByRole("heading", { name: "Ada" })).toBeInTheDocument();
    expect(screen.getByText("Lead · Waiting for Bo")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Model: Answer only · Opus 5.6 · High. Change" }));
    await userEvent.click(screen.getByRole("button", { name: "New thread" }));
    await userEvent.click(screen.getByRole("button", { name: "Ada’s work and files" }));
    for (const called of [props.model.onPress, props.onNewThread, props.onPanel]) expect(called).toHaveBeenCalledTimes(1);
  });

  it("names a thread, whose bot it is, and leads to the main chat", async () => {
    const onPress = vi.fn();
    head({ thread: { title: "Launch email", main: { onPress } }, doing: "Done", onNewThread: undefined });
    expect(screen.getByRole("heading", { name: "Launch email" })).toBeInTheDocument();
    expect(screen.getByText("Thread with Ada · Done")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "New thread" })).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "More for this thread" }));
    await userEvent.click(await screen.findByRole("menuitem", { name: "Open the main chat" }));
    expect(onPress).toHaveBeenCalledTimes(1);
  });
});
