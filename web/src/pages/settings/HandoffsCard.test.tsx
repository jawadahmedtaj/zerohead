import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { AGENT_NAMES, HANDOFF_SETTINGS } from "../../test/handoffs";
import { HandoffsCard, type HandoffsCardProps } from "./HandoffsCard";

function card(over: Partial<HandoffsCardProps> = {}) {
  const props: HandoffsCardProps = {
    settings: HANDOFF_SETTINGS,
    nameOf: (id) => AGENT_NAMES[id]!,
    onMode: vi.fn(async () => {}),
    onPaused: vi.fn(async () => {}),
    onRemove: vi.fn(async () => {}),
    ...over,
  };
  const drawn = render(<HandoffsCard {...props} />);
  return { props, ...drawn, again: (next: Partial<HandoffsCardProps>) => drawn.rerender(<HandoffsCard {...props} {...next} />) };
}

describe("agents that ask each other", () => {
  it("offers three choices, each with what it means, and says what is always asked", () => {
    const { container } = card();
    const choices = screen.getAllByRole("radio");
    expect(choices.map((el) => el.getAttribute("aria-describedby") && document.getElementById(el.getAttribute("aria-describedby")!)!.textContent)).toEqual([
      "Agents do not ask each other for work.",
      "An agent may ask the agents below it and in its own team. Before it asks any other agent, you are asked.",
      "An agent may ask any other agent, and you are not asked.",
    ]);
    expect(screen.getByRole("radio", { name: /^Its team/ })).toBeChecked();
    expect(container).toHaveTextContent("You are always asked before work goes to your own script or web service, when an agent with low trust asks, and for an agent that works on its own.");
    expect(container).toHaveTextContent("an outside action through zerohead in such work waits for your approval.");
    // Settings says agent, and none of the words of the code.
    expect(container.textContent).not.toMatch(/\b(bots?|runs?|hand-?offs?|root|chain|token)\b/i);
  });

  it("sends one change for a choice, shows it at once, and goes back when it was refused", async () => {
    let refuse!: (error: Error) => void;
    const onMode = vi.fn(() => new Promise<void>((_, reject) => { refuse = reject; }));
    card({ onMode });
    await userEvent.click(screen.getByRole("radio", { name: /^Off/ }));
    expect(screen.getByRole("radio", { name: /^Off/ })).toBeChecked();
    await userEvent.click(screen.getByRole("radio", { name: /^Anyone/ }));
    expect(onMode.mock.calls).toEqual([["off"]]);
    refuse(new Error("It was changed on another device."));
    expect(await screen.findByRole("alert")).toHaveTextContent("It was changed on another device.");
    expect(screen.getByRole("radio", { name: /^Its team/ })).toBeChecked();
  });

  it("lists who may always ask whom, and removes one after a question", async () => {
    const { props, again } = card();
    const list = screen.getByRole("list", { name: "Always allowed" });
    expect(within(list).getAllByRole("listitem").map((el) => el.textContent)).toEqual(["Ada may ask CyRemove", "Dee may ask BoRemove"]);
    await userEvent.click(screen.getByRole("button", { name: "Remove: Dee may ask Bo" }));
    const sheet = screen.getByRole("dialog", { name: "Ask you again before Dee asks Bo?" });
    expect(within(sheet).getByRole("button", { name: "Go back" })).toHaveFocus();
    expect(props.onRemove).not.toHaveBeenCalled();
    await userEvent.dblClick(within(sheet).getByRole("button", { name: "Remove" }));
    expect(props.onRemove).toHaveBeenCalledTimes(1);
    expect(props.onRemove).toHaveBeenCalledWith({ from_id: "dee", to_id: "bo" });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    again({ settings: { ...HANDOFF_SETTINGS, pairs: HANDOFF_SETTINGS.pairs.slice(0, 1) } });
    await waitFor(() => expect(screen.getByRole("heading", { name: "Always allowed" })).toHaveFocus());
  });

  it("says when nobody is allowed yet, and that the list does not count while it is off", () => {
    const { again } = card({ settings: { ...HANDOFF_SETTINGS, pairs: [] } });
    expect(screen.getByText(/^Nobody yet\./)).toBeInTheDocument();
    again({ settings: { ...HANDOFF_SETTINGS, mode: "off" } });
    expect(screen.getByText("These do not count while this is off.")).toBeInTheDocument();
  });

  it("pauses all, and says what happens to work under way", async () => {
    const { props, again } = card();
    expect(screen.getByRole("status")).toHaveTextContent("Work under way goes on to its end, and its results wait until you resume.");
    await userEvent.dblClick(screen.getByRole("button", { name: "Pause all" }));
    expect(props.onPaused).toHaveBeenCalledWith(true);
    const paused = { ...HANDOFF_SETTINGS, paused: true };
    again({ settings: paused });
    expect(screen.getByRole("status")).toHaveTextContent("Its results wait until you resume.");
    again({ settings: paused, held: 1 });
    expect(screen.getByRole("status")).toHaveTextContent("1 result waits for you to resume.");
    again({ settings: paused, held: 2 });
    expect(screen.getByRole("status")).toHaveTextContent("2 results wait for you to resume.");
    expect(screen.getByRole("button", { name: "Resume" })).toHaveFocus();
    await userEvent.click(screen.getByRole("button", { name: "Resume" }));
    expect(props.onPaused).toHaveBeenLastCalledWith(false);
  });

  it("sends one call while the first is on its way", async () => {
    const onPaused = vi.fn(() => new Promise<void>(() => {}));
    card({ onPaused });
    await userEvent.dblClick(screen.getByRole("button", { name: "Pause all" }));
    expect(onPaused).toHaveBeenCalledTimes(1);
  });

  it("says that it loads or could not be loaded", async () => {
    const onRetry = vi.fn();
    const { again } = card({ settings: "loading" });
    expect(screen.getByRole("status")).toHaveTextContent("Loading…");
    again({ settings: "failed", onRetry });
    await userEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(onRetry).toHaveBeenCalledTimes(1);
  });
});
