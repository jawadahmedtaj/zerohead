import { fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { NOW } from "../../test/bots";
import { AnswerOnlyLine } from "./AnswerOnly";
import { ChatComposer } from "./ChatComposer";
import { ChatHead, type ChatHeadProps } from "./ChatHead";

/* What the parts of a chat have for API level 77. Without these properties they are as before. */

function onPhone(yes: boolean) {
  vi.stubGlobal("matchMedia", (query: string) => ({ matches: yes && query.includes("max-width"), addEventListener: () => {}, removeEventListener: () => {} }));
}
afterEach(() => vi.unstubAllGlobals());

function head(over: Partial<ChatHeadProps> = {}) {
  const props: ChatHeadProps = {
    bot: "Ada", state: "idle", doing: "Idle", role: "Lead",
    model: { name: "Opus 5.6", effort: "High", onPress: vi.fn() },
    onNewThread: vi.fn(),
    menu: () => [{ id: "clear", label: "Delete the messages", onPress: () => {} }],
    panelOpen: false, onPanel: vi.fn(), onBack: vi.fn(),
    ...over,
  };
  render(<ChatHead {...props} />);
  return props;
}

describe("the top row", () => {
  it("has the choice itself in place of the button for it, and the switch", async () => {
    const onPress = vi.fn();
    head({ picker: <button type="button">Codex</button>, only: { on: false, onPress } });
    expect(screen.getByRole("button", { name: "Codex" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /^Model:/ })).toBeNull();
    const only = screen.getByRole("button", { name: "Answer only" });
    expect(only).toHaveAttribute("aria-pressed", "false");
    await userEvent.click(only);
    expect(onPress).toHaveBeenCalledTimes(1);
  });

  it("presses the switch once while it is being saved", async () => {
    const onPress = vi.fn();
    head({ only: { on: true, busy: true, onPress } });
    await userEvent.click(screen.getByRole("button", { name: "Answer only" }));
    expect(onPress).not.toHaveBeenCalled();
  });

  it("keeps the switch in the row of a phone, and puts New thread and the model into the menu", async () => {
    onPhone(true);
    const props = head({ only: { on: true, onPress: vi.fn() }, answerOnly: true });
    expect(screen.getByRole("button", { name: "Answer only" })).toHaveAttribute("aria-pressed", "true");
    // The button with the model is hidden by the stylesheet there.
    expect(document.querySelector(".chat-who p")).toHaveTextContent(/^Answer only · /);
    expect(screen.queryByRole("button", { name: "New thread" })).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "More for Ada" }));
    expect(await screen.findByRole("menuitem", { name: "Model: Opus 5.6 · High" })).toBeInTheDocument();
    await userEvent.click(screen.getByRole("menuitem", { name: "New thread" }));
    expect(props.onNewThread).toHaveBeenCalledTimes(1);
  });

  it("keeps New thread in the row of a phone where there is no switch", () => {
    onPhone(true);
    head();
    expect(screen.getByRole("button", { name: "New thread" })).toBeInTheDocument();
  });
});

it("says what Answer only means, and offers to turn it off only where that is possible", async () => {
  const onOff = vi.fn();
  const { rerender } = render(<AnswerOnlyLine bot="Ada" onOff={onOff} />);
  expect(screen.getByText(/reads its memory and what you send here, and changes nothing/)).toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: "Turn off" }));
  expect(onOff).toHaveBeenCalledTimes(1);
  rerender(<AnswerOnlyLine bot="Ada" />);
  expect(screen.queryByRole("button")).toBeNull();
});

describe("the length of a message", () => {
  const box = (draft: string, counted?: boolean) =>
    render(<ChatComposer bot="Ada" now={NOW} draft={draft} onDraft={() => {}} onSend={() => {}} onAct={() => {}} link={() => ({})} counted={counted} />);

  it("is said when it comes close to the most, quietly", () => {
    box("a".repeat(61_000), true);
    const count = screen.getByText("61,000 of 64,000 characters");
    expect(screen.getByRole("textbox")).toHaveAttribute("aria-describedby", count.id);
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.getByRole("button", { name: "Send" })).toBeEnabled();
  });

  it.each([
    ["a short one", "Hello", true],
    ["on an older computer", "a".repeat(61_000), undefined],
  ])("is not said for %s", (_name, draft, counted) => {
    box(draft, counted);
    expect(screen.queryByText(/of 64,000 characters/)).toBeNull();
  });

  it("is a problem over the most, and the message stays in the box", () => {
    box("a".repeat(64_002), true);
    expect(screen.getByRole("alert")).toHaveTextContent("This message is 2 characters too long. The most is 64,000.");
    expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
    fireEvent.keyDown(screen.getByRole("textbox"), { key: "Enter" });
    expect((screen.getByRole("textbox") as HTMLTextAreaElement).value).toHaveLength(64_002);
  });
});
