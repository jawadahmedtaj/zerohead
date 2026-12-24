import { fireEvent, render, screen } from "@testing-library/react";
import { useRef } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Composer, sendOnEnter } from "./Composer";
import { Message } from "./Message";
import { replyMeta } from "./replyMeta";
import { Transcript } from "./Transcript";
import { useFollowLatest } from "./useFollowLatest";

afterEach(() => vi.unstubAllGlobals());

const byPointer = (coarse: boolean) =>
  vi.stubGlobal("matchMedia", (query: string) => ({ matches: coarse && query === "(pointer: coarse)" }));

describe("sendOnEnter", () => {
  function field() {
    const send = vi.fn();
    render(<textarea aria-label="Message" onKeyDown={(e) => sendOnEnter(e, send)} />);
    return { send, box: screen.getByLabelText("Message") };
  }

  it("sends on Enter and leaves every other way to press it alone", () => {
    byPointer(false);
    const { send, box } = field();
    for (const other of [{ key: "a" }, { key: "Enter", shiftKey: true }, { key: "Enter", isComposing: true }, { key: "Enter", keyCode: 229 }]) {
      // `true`: the browser still does what the key does.
      expect(fireEvent.keyDown(box, other)).toBe(true);
    }
    expect(send).not.toHaveBeenCalled();
    expect(fireEvent.keyDown(box, { key: "Enter" })).toBe(false);
    expect(send).toHaveBeenCalledTimes(1);
  });

  it("starts a new line on a touch screen", () => {
    byPointer(true);
    const { send, box } = field();
    expect(fireEvent.keyDown(box, { key: "Enter" })).toBe(true);
    expect(send).not.toHaveBeenCalled();
  });
});

describe("Composer", () => {
  const box = (reading: boolean, onShow = vi.fn()) => (
    <Composer reading={reading} onShow={onShow} field={<textarea aria-label="Message" />} action={<button>Send</button>} />
  );

  it("keeps the same field and its words while reading hides it", () => {
    const { rerender } = render(box(false));
    const field = screen.getByLabelText<HTMLTextAreaElement>("Message");
    field.value = "Half a thought";
    rerender(box(true));
    expect(screen.getByLabelText("Message")).toBe(field);
    rerender(box(false));
    expect(screen.getByLabelText("Message")).toBe(field);
    expect(field).toHaveValue("Half a thought");
    expect(screen.queryByTestId("chat-restore")).not.toBeInTheDocument();
  });

  it("says whether the box was asked for by keyboard, so only then it takes the focus", () => {
    const onShow = vi.fn();
    render(box(true, onShow));
    fireEvent.click(screen.getByTestId("chat-restore"), { detail: 1 });
    fireEvent.click(screen.getByTestId("chat-restore"), { detail: 0 });
    expect(onShow.mock.calls).toEqual([[false], [true]]);
  });
});

it("shows the owner's words as typed and a reply as Markdown", () => {
  render(
    <>
      <Message from="owner" text="Keep **this** as it is" />
      <Message from="reply" text="Make **that** bold" />
    </>,
  );
  expect(screen.getByText("Keep **this** as it is")).toBeInTheDocument();
  expect(screen.getByText("that").tagName).toBe("STRONG");
});

it("follows the latest message until the owner scrolls away, and again when asked", () => {
  const seen = vi.fn();
  let followAgain = () => {};
  function Chat({ text }: { text: string }) {
    const pane = useRef<HTMLDivElement>(null);
    const { endRef, follow, onScroll } = useFollowLatest(pane, 1, text);
    followAgain = follow;
    return (
      <Transcript ref={pane} data-testid="pane" onScroll={onScroll}>
        {text}
        <div ref={(end) => { if (end) end.scrollIntoView = seen; endRef.current = end; }} />
      </Transcript>
    );
  }
  const { rerender } = render(<Chat text="a" />);
  const pane = screen.getByTestId("pane");
  Object.defineProperties(pane, { scrollHeight: { value: 1000 }, clientHeight: { value: 400 } });
  const scrollTo = (top: number) => {
    pane.scrollTop = top;
    fireEvent.scroll(pane);
  };
  expect(seen).toHaveBeenCalledTimes(1);
  scrollTo(530);
  rerender(<Chat text="ab" />);
  expect(seen).toHaveBeenCalledTimes(2);
  scrollTo(520);
  rerender(<Chat text="abc" />);
  expect(seen).toHaveBeenCalledTimes(2);
  followAgain();
  rerender(<Chat text="abcd" />);
  expect(seen).toHaveBeenCalledTimes(3);
});

it("names tool, model, tokens and cost, and never makes up a price", () => {
  const reply = { adapter: "claude_code", model: "sonnet", input_tokens: 800, output_tokens: 400, cost_e7: 100_000 } as const;
  expect(replyMeta(reply)).toBe("Claude Code · sonnet · 1.2k tokens · $0.01");
  expect(replyMeta({ ...reply, cost_e7: null })).toBe("Claude Code · sonnet · 1.2k tokens");
  expect(replyMeta({ adapter: null, model: null, input_tokens: null, output_tokens: null, cost_e7: null })).toBeNull();
});
