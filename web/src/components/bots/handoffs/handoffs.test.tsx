import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { MemoryRouter } from "react-router";
import { describe, expect, it, vi } from "vitest";
import {
  BRIEF,
  DONE_VIEW,
  DONE_WHEN,
  EVERY_STATE,
  GROUP,
  LONG_BRIEF,
  NOW,
  OUTSIDE,
  OUTSIDE_DEEP,
  REACH,
  RETURNED,
  asked,
  view,
} from "../../../test/handoffs";
import { Sheet } from "../../Sheet";
import type { EntryOf } from "../chatTypes";
import { HandoffCard, HandoffResult, type HandoffCardProps } from "./HandoffCard";
import { HandoffPermission, type HandoffPermissionProps } from "./HandoffPermission";
import type { AskedPlace, AskedRow, ReturnedRow } from "./handoffTypes";
import { askedLine, detailCost, groupNote, groupWords, namesWords, outsideAsker, returnedWords, stopWords } from "./handoffWords";
import { LimitCard } from "./LimitCard";
import { OutsideActionCard, OutsideDetails } from "./OutsideActionCard";
import { StopWorkSheet } from "./StopWorkSheet";
import { WorkDetail, type WorkDetailProps } from "./WorkDetail";

const link = (place: AskedPlace) => ({ href: `#${Object.values(place).join("/")}` });
const names = (within_: HTMLElement = document.body) =>
  within(within_).queryAllByRole("button").concat(within(within_).queryAllByRole("link")).map((el) => el.textContent);
/** Words that belong to the code and never to the owner. */
const CODE_WORDS = /\b(runs?|root|chain|hand-?offs?|token|null|undefined|NaN)\b/i;
const row = (id: string) => EVERY_STATE.find((each) => each.id === id)!;

/** A promise the test ends when it wants to. */
function later() {
  let resolve!: () => void;
  let reject!: (error: Error) => void;
  const promise = new Promise<void>((yes, no) => { resolve = yes; reject = no; });
  return { promise, resolve, reject };
}

describe("the line of one bot that asked another", () => {
  function card(rows: readonly AskedRow[], over: Partial<HandoffCardProps> = {}) {
    const onAct = vi.fn<HandoffCardProps["onAct"]>();
    return { onAct, ...render(<HandoffCard bot="Ada" rows={rows} now={NOW} onAct={onAct} link={link} {...over} />) };
  }

  it.each<[string, string, string, string[]]>([
    ["yes", "Waiting for your yes", "needs", ["Open"]],
    ["turn", "Waiting: Bo does other work first. It starts by itself.", "still", ["Stop", "Open"]],
    ["room", "Waiting: this computer already does as much at once as you allow. It starts by itself.", "still", ["Stop", "Change the limit", "Open"]],
    ["usage", "Claude Code has no usage left until 14:00. It goes on by itself then.", "still", ["Stop", "Open"]],
    ["paused", "Bo is paused. It goes on once you resume Bo.", "still", ["Resume", "Stop", "Open"]],
    ["all_paused", "You paused bots that ask each other. This is kept until you turn it on again.", "still", ["Stop", "Open the setting", "Open"]],
    ["working", "Working, 4 min", "working", ["Stop", "Open"]],
    ["late", "Working, 25 h: Reading page 212", "working", ["Stop", "Open"]],
    ["budget", "Bo’s monthly budget is used up. The work is kept and goes on when there is room.", "needs", ["Raise budget", "Stop", "Open"]],
    ["limit", "The bots worked 12 times on your message, which is the limit. Continue allows 12 more.", "needs", ["Continue", "Stop", "Open"]],
    ["tool", "Codex is not connected, so Bo can’t work.", "needs", ["Stop", "Open Agent tools", "Open"]],
    ["approval", "Waiting on you: Add a file to Google Drive", "needs", ["Stop", "Open"]],
    ["question", "Bo asks you: Which price list counts?", "needs", ["Stop", "Open"]],
    ["browser", "Bo needs you in the browser: Sign in to the shop", "needs", ["Stop", "Open"]],
    ["review", "In review, waiting on you", "needs", ["Stop", "Open"]],
    ["done", "Finished in 6 min · $0.42", "still", ["Open"]],
    ["advice", "Gave advice in 1 min · Price not known", "still", ["Open"]],
    ["none", "Finished in 1 min. Ada wanted no answer.", "still", ["Open"]],
    ["reopened", "Finished in 6 min", "still", ["Open"]],
    ["failed", "Failed after 50 s: Claude Code lost its connection", "still", ["Open"]],
    ["stopped", "You stopped this after 2 min", "still", ["Open"]],
    ["stopped_by", "Ada stopped this", "still", ["Open"]],
    ["refused", "You said no, so Bo was not asked", "still", ["Open"]],
    ["archived", "Bo was archived, so this ended without a result", "still", ["Open"]],
    ["deleted", "Bo was deleted, so this ended without a result", "still", ["Open"]],
  ])("says what it is and what can be pressed: %s", (id, words, tone, buttons) => {
    const { container } = card([row(id)]);
    expect(screen.getByText(words)).toBeInTheDocument();
    expect(container.querySelector(".panel-dot")).toHaveAttribute("data-tone", tone);
    expect(names().sort()).toEqual([...buttons].sort());
    expect(container.textContent).not.toMatch(CODE_WORDS);
  });

  it("has a table for every state", () => {
    expect(new Set(EVERY_STATE.map((each) => each.state)).size).toBe(12);
  });

  it.each([
    ["yes", "Ada wants to ask Bo:"],
    ["working", "Ada asked Bo:"],
    ["refused", "Ada wanted to ask Bo:"],
  ])("names both bots: %s", (id, words) => {
    card([row(id)]);
    expect(screen.getByText((_, el) => el?.tagName === "B" && el.textContent === words)).toBeInTheDocument();
  });

  it("says that it takes long, and that it was opened again", () => {
    card([row("late")]);
    expect(screen.getByText("This takes more than 24 hours already. You can leave it or stop it.")).toBeInTheDocument();
    card([row("reopened")]);
    expect(screen.getByText("Its task was opened again later. Ada is not told.")).toBeInTheDocument();
  });

  it("takes an entry of the chat as it is", () => {
    const handoff: EntryOf<"handoff"> = { seq: 1, created_at: NOW, kind: "handoff", task_id: "41", bot: "Bo", what: "Look", state: "held", detail: "no room" };
    const result: EntryOf<"result"> = { seq: 2, created_at: NOW, kind: "result", task_id: "41", who: "Bo", body: "Done.", ended: "stopped" };
    const rows: AskedRow = handoff;
    const back: ReturnedRow = result;
    card([rows]);
    expect(screen.getByText("Held: no room")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Open what Ada asked Bo" })).toHaveAttribute("href", "#work/41");
    expect(returnedWords(back).lead).toBe("was stopped:");
  });

  it("leads to the settings and the work", () => {
    for (const [id, name, href] of [
      ["room", "Change the limit, for the work of Bo", "#run_limit"],
      ["tool", "Open Agent tools, for the work of Bo", "#agent_tools"],
      ["all_paused", "Open the setting, for the work of Bo", "#handoff_settings"],
      ["working", "Open what Ada asked Bo", "#work/working"],
    ] as const) {
      const { unmount } = card([row(id)]);
      expect(screen.getByRole("link", { name })).toHaveAttribute("href", href);
      unmount();
    }
  });

  it("sends one call for a press, however often it is pressed, and says what did not work", async () => {
    const call = later();
    const onAct = vi.fn(() => call.promise);
    card([row("limit")], { onAct });
    const go = screen.getByRole("button", { name: "Continue, for the work of Bo" });
    await userEvent.dblClick(go);
    expect(go).toHaveAttribute("aria-disabled", "true");
    expect(go).toHaveFocus();
    await userEvent.click(screen.getByRole("button", { name: "Stop the work of Bo" }));
    expect(onAct.mock.calls).toEqual([[{ do: "continue", id: "limit" }]]);
    call.reject(new Error("The computer is not reachable."));
    expect(await screen.findByRole("alert")).toHaveTextContent("The computer is not reachable.");
    expect(go).not.toHaveAttribute("aria-disabled");
    await userEvent.click(screen.getByRole("button", { name: "Stop the work of Bo" }));
    expect(onAct).toHaveBeenLastCalledWith({ do: "stop", id: "limit" });
  });

  it("puts several from one reply together, each with its own state and Stop", async () => {
    const { onAct } = card(GROUP);
    const group = screen.getByRole("region", { name: "What Ada asked 3 bots" });
    expect(within(group).getAllByRole("listitem")).toHaveLength(3);
    expect(within(group).getByText("1 waits on you · 1 working · 1 finished")).toBeInTheDocument();
    expect(within(group).getByText("Ada gets the results together and answers once.")).toBeInTheDocument();
    await userEvent.click(within(group).getByRole("button", { name: "Stop the work of Dee" }));
    expect(onAct).toHaveBeenCalledWith({ do: "stop", id: "g3" });
  });

  it("counts a group, and says nothing about an answer that is there or was not wanted", () => {
    expect(groupWords(EVERY_STATE, "Ada", NOW)).toBe("8 wait on you · 2 working · 5 waiting · 4 finished · 6 without a result");
    const over = GROUP.map((each) => ({ ...each, state: "done" as const, wait: null }));
    expect(groupNote(over, "Ada", NOW)).toBeNull();
    expect(groupNote(GROUP.map((each) => ({ ...each, reply: "none" as const })), "Ada", NOW)).toBeNull();
    expect(groupNote([asked()], "Ada", NOW)).toBeNull();
  });

  it("draws nothing for an empty group", () => {
    expect(card([]).container).toBeEmptyDOMElement();
  });
});

describe("what came back", () => {
  it.each<[Partial<ReturnedRow>, string]>([
    [{}, "Bo finished:"],
    [{ reply: "advice" }, "Bo gave advice:"],
    [{ ended: "failed", body: "" }, "Bo failed. There is no result."],
    [{ ended: "stopped" }, "Bo was stopped:"],
    [{ ended: "archived", body: " " }, "Bo was archived. There is no result."],
    [{ ended: "deleted", body: "" }, "Bo was deleted. There is no result."],
    [{ body: "" }, "Bo finished."],
  ])("%o", (over, words) => {
    render(<HandoffResult row={{ ...RETURNED, ...over }} link={link} />);
    expect(screen.getByText((_, el) => el?.tagName === "B" && el.textContent === words)).toBeInTheDocument();
  });

  it("has the time, the cost, its files and the way to all of it", () => {
    render(<HandoffResult row={RETURNED} link={link} files={<i>a file</i>} />);
    expect(screen.getByText("9:42 · $0.42")).toBeInTheDocument();
    expect(screen.getByText("a file")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Open the result of Bo" })).toHaveAttribute("href", "#work/h1");
  });
});

describe("Ada wants to ask Bo", () => {
  function question(over: Partial<HandoffPermissionProps> = {}) {
    const props: HandoffPermissionProps = {
      asker: "Ada",
      bot: "Bo",
      brief: BRIEF,
      done_when: DONE_WHEN,
      files: [{ id: "f", title: "price-list.pdf" }],
      now: NOW,
      onAnswer: vi.fn(async () => {}),
      ...over,
    };
    const drawn = render(<HandoffPermission {...props} />);
    return { props, ...drawn, again: (next: Partial<HandoffPermissionProps>) => drawn.rerender(<HandoffPermission {...props} {...next} />) };
  }

  it("shows the exact words, when it counts as done, the files and what Always means", () => {
    const { container } = question({ main: true });
    expect(screen.getByRole("region", { name: "Ada wants to ask Bo" })).toBeInTheDocument();
    expect([...container.querySelectorAll(".chat-as-typed")].map((el) => el.textContent)).toEqual([BRIEF, DONE_WHEN]);
    expect(within(screen.getByRole("list", { name: "Files that go along" })).getByText("price-list.pdf")).toBeInTheDocument();
    expect(screen.getByText("Always means Ada may ask Bo from now on, not the other way round. It never approves an outside action.")).toBeInTheDocument();
    expect(names()).toEqual(["Allow once", "Always allow", "No"]);
    expect(container.querySelectorAll(".btn-main")).toHaveLength(1);
    expect(container.textContent).not.toMatch(CODE_WORDS);
  });

  it("shows everything that is sent with a file", () => {
    question({ files: [{ id: "f", title: "The shop", caption: "Our prices", url: "https://example.com/list?for=ada" }] });
    const files = within(screen.getByRole("list", { name: "Files that go along" }));
    for (const words of ["The shop", "Our prices", "https://example.com/list?for=ada"]) expect(files.getByText(words)).toBeInTheDocument();
  });

  it("does not hide that a long text goes on", async () => {
    const { container } = question({ brief: LONG_BRIEF });
    const words = () => container.querySelector(".chat-as-typed")!.textContent;
    expect(words()).toMatch(/…$/);
    const more = screen.getByRole("button", { name: `Show all ${[...LONG_BRIEF].length.toLocaleString("en-US")} characters` });
    expect(more).toHaveAttribute("aria-expanded", "false");
    await userEvent.click(more);
    expect(words()).toBe(LONG_BRIEF);
    expect(screen.getByRole("button", { name: "Show less" })).toHaveAttribute("aria-expanded", "true");
  });

  it.each([["script", "script"], ["service", "web service"]] as const)("asks every time for the owner's own %s", (kind, word) => {
    question({ kind });
    expect(screen.getByText(`Bo is your own ${word}. zerohead does not see what it does with this, so you are asked every time.`)).toBeInTheDocument();
    expect(names()).toEqual(["Allow once", "No"]);
  });

  it.each([
    ["Allow once", "once", "You let Ada ask Bo this once."],
    ["Always allow", "always", "You let Ada always ask Bo."],
    ["No", "no", "You said no, so Ada did not ask Bo."],
  ])("%s is one call, and the answer takes the place of the buttons", async (name, answer, words) => {
    const call = later();
    const onAnswer = vi.fn(() => call.promise);
    question({ onAnswer });
    await userEvent.dblClick(screen.getByRole("button", { name }));
    await userEvent.click(screen.getByRole("button", { name: "No" }));
    expect(onAnswer.mock.calls).toEqual([[answer]]);
    call.resolve();
    const said = await screen.findByText(words);
    await waitFor(() => expect(said).toHaveFocus());
    expect(names()).toEqual([]);
  });

  it("stays open when the answer was not saved", async () => {
    question({ onAnswer: async () => { throw new Error("This question ended."); } });
    await userEvent.click(screen.getByRole("button", { name: "Allow once" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("This question ended.");
    expect(screen.getByRole("button", { name: "Allow once" })).not.toHaveAttribute("aria-disabled");
  });

  it("says that it was answered in the other place, and does not take the focus for it", () => {
    const { again } = question();
    again({ settled: { answer: "always", at: new Date(2026, 11, 24, 9, 42).getTime(), where: "Needs you" } });
    const said = screen.getByText("You let Ada always ask Bo in Needs you, 9:42.");
    expect(said).not.toHaveFocus();
    again({ settled: { answer: "ended" } });
    expect(screen.getByText("Ada no longer asks Bo. The question ended without an answer.")).toBeInTheDocument();
  });
});

describe("a step outside in work for another bot", () => {
  it("says who asked, for which task, where it goes and every word of it", () => {
    const { container } = render(<OutsideActionCard action={OUTSIDE} now={NOW} main onApprove={() => {}} look={{ href: "#work" }} />);
    const facts = [...container.querySelectorAll(".handoff-facts > div")].map((el) => el.textContent);
    expect(facts).toEqual(["Asked byBo, for Ada", "ForTask 41, Check the prices on every page", "Goes toGoogle Drive, in the folder Website"]);
    expect([...container.querySelectorAll(".chat-as-typed")].map((el) => el.textContent)).toEqual(OUTSIDE.sends.map((sent) => sent.text));
    expect(screen.getByText("This is exactly what is sent.")).toBeInTheDocument();
    expect(names()).toEqual(["Approve", "Look first"]);
    expect(container.querySelectorAll(".btn-main")).toHaveLength(1);
  });

  it("names every bot above it, and says when it cannot show every word", () => {
    expect(outsideAsker(OUTSIDE_DEEP)).toBe("Cy, for Bo, who works for Ada");
    expect(outsideAsker({ bot: "Cy", for: [] })).toBe("Cy");
    render(<OutsideActionCard action={OUTSIDE_DEEP} now={NOW} onApprove={() => {}} />);
    expect(screen.getByText("Secrets were taken out and long values cut here, so this is not every word of it.")).toBeInTheDocument();
    expect(names()).toEqual(["Show all 1,495 characters", "Approve"]);
  });

  it("only opens the confirmation, where the same facts and words stand", async () => {
    const onApprove = vi.fn();
    render(<OutsideActionCard action={OUTSIDE} now={NOW} onApprove={onApprove} />);
    await userEvent.click(screen.getByRole("button", { name: "Approve" }));
    expect(onApprove).toHaveBeenCalledTimes(1);
    expect(screen.getByRole("button", { name: "Approve" })).toBeInTheDocument();
    render(<Sheet open onOpenChange={() => {}} title={OUTSIDE.title}><OutsideDetails action={OUTSIDE} lead={[{ label: "Asked", value: "9:40" }]} /></Sheet>);
    const sheet = screen.getByRole("dialog");
    for (const words of ["Bo, for Ada", "This one time", "9:40"]) expect(within(sheet).getByText(words)).toBeInTheDocument();
    expect([...sheet.querySelectorAll(".tk-quote")].map((el) => el.textContent)).toEqual(OUTSIDE.sends.map((sent) => sent.text));
  });

  it("stands in two places, and what is answered in one is said in the other", async () => {
    function Page() {
      const [done, setDone] = useState(false);
      const at = new Date(2026, 11, 24, 9, 42).getTime();
      const settled = (where?: string) => (done ? { answer: "approved" as const, at, where } : undefined);
      return (
        <>
          <div data-testid="chat"><OutsideActionCard action={OUTSIDE} now={NOW} onApprove={() => setDone(true)} settled={settled()} /></div>
          <div data-testid="needs"><OutsideActionCard action={OUTSIDE} now={NOW} onApprove={() => setDone(true)} settled={settled("Ada’s chat")} /></div>
        </>
      );
    }
    render(<Page />);
    await userEvent.click(within(screen.getByTestId("chat")).getByRole("button", { name: "Approve" }));
    expect(screen.getByTestId("chat")).toHaveTextContent("Bo wants to add a file to Google Drive. You approved this, 9:42.");
    expect(screen.getByTestId("needs")).toHaveTextContent("Bo wants to add a file to Google Drive. You approved this in Ada’s chat, 9:42.");
    expect(names()).toEqual([]);
  });

  it("cannot be approved while its words are on the way or could not be loaded", async () => {
    const onApprove = vi.fn();
    const onRetry = vi.fn();
    const { rerender } = render(<OutsideActionCard action={{ ...OUTSIDE, sends: [], content: { state: "loading" } }} now={NOW} onApprove={onApprove} />);
    expect(screen.getByRole("status")).toHaveTextContent("Loading what would be sent…");
    await userEvent.click(screen.getByRole("button", { name: "Approve" }));
    rerender(<OutsideActionCard action={{ ...OUTSIDE, sends: [], content: { state: "failed", onRetry } }} now={NOW} onApprove={onApprove} />);
    expect(screen.getByRole("alert")).toHaveTextContent("What would be sent could not be loaded, so you can’t approve it yet.");
    await userEvent.click(screen.getByRole("button", { name: "Approve" }));
    expect(onApprove).not.toHaveBeenCalled();
    await userEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(onRetry).toHaveBeenCalledTimes(1);
    rerender(<OutsideActionCard action={{ ...OUTSIDE, content: { state: "ready" } }} now={NOW} onApprove={onApprove} />);
    await userEvent.click(screen.getByRole("button", { name: "Approve" }));
    expect(onApprove).toHaveBeenCalledTimes(1);
  });

  it("says that a text goes on, and opens the rest once", async () => {
    const onShow = vi.fn();
    const more = { chars: 12_345, busy: false, failed: false, onShow };
    const { rerender } = render(<OutsideActionCard action={{ ...OUTSIDE, content: { state: "ready", more } }} now={NOW} onApprove={() => {}} />);
    expect(screen.getByText("This is the beginning, word for word.")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Show all of it, 12,345 characters" }));
    expect(onShow).toHaveBeenCalledTimes(1);
    rerender(<OutsideActionCard action={{ ...OUTSIDE, content: { state: "ready", more: { ...more, busy: true } } }} now={NOW} onApprove={() => {}} />);
    await userEvent.click(screen.getByRole("button", { name: "Loading all of it…" }));
    expect(onShow).toHaveBeenCalledTimes(1);
  });

  it.each([
    [{ ...OUTSIDE, hidden: true }, "A stored sign-in was taken out here. Everything else is word for word."],
    [{ ...OUTSIDE, sends: [] }, "No words are sent with it."],
  ])("does not promise more than is there", (action, words) => {
    render(<OutsideActionCard action={action} now={NOW} onApprove={() => {}} />);
    expect(screen.getByText(words)).toBeInTheDocument();
  });

  it.each([
    [{ answer: "rejected" as const, where: "Telegram" }, "You said no to this in Telegram."],
    [{ answer: "ended" as const }, "The work ended, so this was not sent."],
  ])("%o", (settled, words) => {
    const { container } = render(<OutsideActionCard action={OUTSIDE} now={NOW} onApprove={() => {}} settled={settled} />);
    expect(container).toHaveTextContent(words);
  });
});

describe("the limit and Stop", () => {
  it("continues once for all of them", async () => {
    const call = later();
    const onContinue = vi.fn(() => call.promise);
    const onStop = vi.fn();
    const { container } = render(<LimitCard bot="Ada" others={["Bo", "Cy"]} runs={12} more={12} onContinue={onContinue} onStop={onStop} />);
    expect(screen.getByRole("region", { name: "Ada, Bo and Cy worked 12 times together on your message, which is the limit." })).toBeInTheDocument();
    expect(container.textContent).not.toMatch(CODE_WORDS);
    await userEvent.click(screen.getByRole("button", { name: "Stop" }));
    expect(onStop).toHaveBeenCalledTimes(1);
    await userEvent.dblClick(screen.getByRole("button", { name: "Continue" }));
    expect(onContinue).toHaveBeenCalledTimes(1);
    call.resolve();
    const said = await screen.findByText("You let the work go on, up to 12 more times.");
    await waitFor(() => expect(said).toHaveFocus());
  });

  it("says that it was continued elsewhere, or that it is over", () => {
    const { rerender } = render(<LimitCard bot="Ada" others={[]} runs={12} more={12} onContinue={async () => {}} settled={{ answer: "continued", where: "Needs you" }} />);
    expect(screen.getByText("You let the work go on in Needs you, up to 12 more times.")).toBeInTheDocument();
    rerender(<LimitCard bot="Ada" others={[]} runs={12} more={12} onContinue={async () => {}} settled={{ answer: "ended" }} />);
    expect(screen.getByText("The work ended at the limit.")).toBeInTheDocument();
    rerender(<LimitCard bot="Ada" others={[]} runs={12} more={12} onContinue={async () => {}} />);
    expect(screen.getByText("Ada worked 12 times on your message, which is the limit.")).toBeInTheDocument();
  });

  it.each([
    [{ below: [], requests: 0 }, "What Bo has so far is kept. Ada is told that it was stopped."],
    [{ below: ["Cy"], requests: 0 }, "Bo asked Cy for help, and that work stops too. What they have so far is kept. Ada is told that it was stopped."],
    [
      { below: ["Cy", "Dee"], requests: 2, approved: true },
      "Bo asked Cy and Dee for help, and their work stops too. The 2 things that wait for your answer are closed, and nothing is sent. Something you approved may already be done. What they have so far is kept. Ada is told that it was stopped.",
    ],
  ])("says what stops with it: %o", (reach, words) => {
    expect(stopWords({ bot: "Bo", asker: "Ada", ...reach })).toBe(words);
  });

  it("asks first, starting on the way out, and stops once", async () => {
    const call = later();
    const onStop = vi.fn(() => call.promise);
    const onClose = vi.fn();
    render(<StopWorkSheet open reach={REACH} onClose={onClose} onStop={onStop} />);
    const sheet = screen.getByRole("dialog", { name: "Stop Bo’s work?" });
    expect(within(sheet).getByRole("button", { name: "Go back" })).toHaveFocus();
    await userEvent.dblClick(within(sheet).getByRole("button", { name: "Stop the work" }));
    expect(onStop).toHaveBeenCalledTimes(1);
    expect(onClose).not.toHaveBeenCalled();
    call.resolve();
    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
  });

  it("writes names as a person does", () => {
    expect([[], ["Ada"], ["Ada", "Bo"], ["Ada", "Bo", "Cy"]].map(namesWords)).toEqual(["", "Ada", "Ada and Bo", "Ada, Bo and Cy"]);
  });
});

describe("the work, opened", () => {
  function detail(over: Partial<WorkDetailProps> = {}) {
    const props: WorkDetailProps = { view: view(), now: NOW, from: "Ada’s chat", onBack: vi.fn(), onAct: vi.fn(), link, ...over };
    const drawn = render(<MemoryRouter><WorkDetail {...props} /></MemoryRouter>);
    return { props, ...drawn };
  }
  const headings = () => screen.getAllByRole("heading", { level: 3 }).map((h) => h.textContent);

  it("shows the exact words, the files, the work so far and who asked whom", () => {
    const { container } = detail();
    expect(screen.getByRole("heading", { level: 2 })).toHaveTextContent("Ada asked Bo: Check the prices on every page");
    expect(headings()).toEqual(["What Ada sent", "What Bo did so far", "Who asked whom"]);
    expect([...container.querySelectorAll(".chat-as-typed")].map((el) => el.textContent)).toEqual([BRIEF, DONE_WHEN]);
    expect(screen.getByText("9:36. Bo got these words and files and nothing else from Ada.")).toBeInTheDocument();
    expect(screen.getByText("I read every page first and compare them after that.")).toBeInTheDocument();
    const above = screen.getAllByRole("listitem").filter((el) => el.closest(".handoff-above"));
    expect(above.map((el) => el.textContent)).toEqual(["You asked Ada", "Ada asked Bo"]);
    expect(container.textContent).not.toMatch(CODE_WORDS);
  });

  it("shows the result in full, with the work folded above it and what it cost", async () => {
    const { container } = detail({ view: DONE_VIEW, resultFiles: <i>prices.pdf</i>, task: { href: "#task" } });
    expect(headings()).toEqual(["What Ada sent", "What Bo did", "Result", "Who asked whom"]);
    expect(screen.getByRole("status")).toHaveTextContent("Finished in 6 min");
    expect(screen.getByText("$0.42 · Task 41")).toBeInTheDocument();
    expect(screen.getByRole("table")).toBeInTheDocument();
    expect(screen.getByText("prices.pdf")).toBeInTheDocument();
    expect(container.querySelector("details")).not.toHaveAttribute("open");
    await userEvent.click(screen.getByText("Show the 3 steps"));
    expect(container.querySelector("details")).toHaveAttribute("open");
    expect(screen.queryByRole("button", { name: /Stop/ })).toBeNull();
  });

  it.each([
    [{ state: "done", cost_e7: null }, "Price not known"],
    [{ state: "done" }, "Price not known"],
    [{ state: "done", cost_e7: 0, unpriced: true }, "Price not known"],
    [{ state: "done", cost_e7: 5_000_000, unpriced: true }, "At least $0.50"],
    [{ state: "done", cost_e7: 5_000_000, estimated: true }, "About $0.50"],
    [{ state: "working", cost_e7: 1_000_000 }, "$0.10 so far"],
    [{ state: "working" }, null],
    [{ state: "working", cost_e7: 0, unpriced: true }, null],
    [{ state: "refused" }, null],
  ] as const)("never says $0 for a cost it does not know: %o", (over, words) => {
    const each = view(over);
    expect(detailCost(each, askedLine(each, "Ada", NOW).live)).toBe(words);
  });

  it("puts what the bot needs before the work", () => {
    detail({ view: view(row("approval")), needs: <OutsideActionCard action={OUTSIDE} now={NOW} main onApprove={() => {}} /> });
    expect(headings().slice(0, 3)).toEqual(["What Ada sent", "What Bo needs from you", "What Bo did so far"]);
    expect(screen.getByRole("button", { name: "Stop the work" })).toBeInTheDocument();
  });

  it("does not say that something was sent before the owner said yes", () => {
    detail({ view: view({ state: "asking", wait: { for: "yes" }, story: [], files: [] }) });
    expect(headings()).toEqual(["What Ada wants to send", "Who asked whom"]);
    expect(screen.getByText("Nothing is sent to Bo before you say yes.")).toBeInTheDocument();
  });

  it("says when there is nothing, when it loads and when it failed", async () => {
    detail({ view: view({ state: "done", story: "failed" }) });
    expect(screen.getByRole("alert")).toHaveTextContent("This could not be loaded.");
    expect(screen.getByText("Bo wrote no result.")).toBeInTheDocument();
    detail({ view: "loading" });
    expect(screen.getAllByText("Loading…")).toHaveLength(1);
    const onRetry = vi.fn();
    detail({ view: "failed", onRetry });
    await userEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(onRetry).toHaveBeenCalledTimes(1);
  });

  it("takes the focus, sends a press once, and gives the focus back to the line", async () => {
    const onAct = vi.fn();
    function Page() {
      const [open, setOpen] = useState(false);
      return (
        <MemoryRouter>
          <HandoffCard bot="Ada" rows={[row("limit")]} now={NOW} onAct={onAct} link={() => ({ onPress: () => setOpen(true) })} />
          {open ? <WorkDetail view={view(row("limit"))} now={NOW} from="Ada’s chat" onBack={() => setOpen(false)} onAct={onAct} link={link} /> : null}
        </MemoryRouter>
      );
    }
    render(<Page />);
    const opener = screen.getByRole("button", { name: "Open what Ada asked Bo" });
    await userEvent.click(opener);
    const work = screen.getByRole("complementary", { name: "What Ada asked Bo" });
    expect(work).toHaveFocus();
    await userEvent.click(within(work).getByRole("button", { name: "Continue, for the work of Bo" }));
    await userEvent.click(within(work).getByRole("button", { name: "Stop the work" }));
    expect(onAct.mock.calls).toEqual([[{ do: "continue", id: "limit" }], [{ do: "stop", id: "limit" }]]);
    await userEvent.click(within(work).getByRole("button", { name: "Back to Ada’s chat" }));
    await waitFor(() => expect(opener).toHaveFocus());
  });
});
