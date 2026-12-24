import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ConfirmSheet } from "./ConfirmSheet";
import { Sheet, SheetStub } from "./Sheet";
import { Check, Facts, PickRow } from "./ticket";
import { Button, Field, Input } from "./ui";

const dialog = () => screen.getByRole("dialog");
const scrolls = () => dialog().querySelector<HTMLElement>(".tk-body")!;
const stub = () => dialog().querySelector<HTMLElement>(".tk-stub")!;

describe("Sheet, the ticket", () => {
  it("keeps the buttons and the error on the stub, and still submits with Enter", async () => {
    const user = userEvent.setup();
    const save = vi.fn();
    function Form() {
      const [error, setError] = useState<string | null>(null);
      return (
        <Sheet open title="New thing" onOpenChange={() => {}}>
          <form
            id="thing"
            onSubmit={(e) => {
              e.preventDefault();
              save();
              setError("That did not work.");
            }}
          >
            <Field label="Name" htmlFor="name">
              <Input id="name" autoFocus />
            </Field>
            <SheetStub error={error} out={<Button variant="ghost">Cancel</Button>}>
              <Button type="submit" form="thing" variant="primary">
                Create
              </Button>
            </SheetStub>
          </form>
        </Sheet>
      );
    }
    render(<Form />);
    expect(within(scrolls()).queryByRole("button")).toBeNull();
    expect(within(stub()).getAllByRole("button").map((b) => b.textContent)).toEqual(["Cancel", "Create"]);
    expect(screen.getByLabelText("Name")).toHaveFocus();
    await user.keyboard("Eve{Enter}");
    expect(save).toHaveBeenCalledTimes(1);
    expect(within(stub()).getByRole("alert")).toHaveTextContent("That did not work.");
  });

  it("has a name and a description, its own or the title", () => {
    const { rerender } = render(
      <Sheet open title="Hire Bo" description="Ada asks to hire an agent" onOpenChange={() => {}}>
        <Facts facts={[{ label: "Asked by", value: "Ada" }]} />
      </Sheet>,
    );
    expect(dialog()).toHaveAccessibleName("Hire Bo");
    expect(dialog()).toHaveAccessibleDescription("Ada asks to hire an agent");
    expect(screen.getByRole("term")).toHaveTextContent("Asked by");
    expect(screen.getByRole("definition")).toHaveTextContent("Ada");
    // A long title is all there, as plain text, and set smaller.
    const long = `**Bold** <b>words</b> ${"and more ".repeat(20)}`.trim();
    rerender(
      <Sheet open title={long} description="Ada asks to hire an agent" onOpenChange={() => {}}>
        <p>Facts</p>
      </Sheet>,
    );
    expect(screen.getByRole("heading", { name: long })).toHaveAttribute("data-long");
    rerender(
      <Sheet open title="New task" onOpenChange={() => {}}>
        <p>Fields</p>
      </Sheet>,
    );
    expect(dialog()).toHaveAccessibleDescription("New task");
  });

  it("gives the focus back to what opened it, also when another dialog takes its place", async () => {
    const user = userEvent.setup();
    function Team() {
      const [step, setStep] = useState<"edit" | "delete" | null>(null);
      return (
        <>
          <button onClick={() => setStep("edit")}>Design</button>
          <Sheet open={step === "edit"} title="Design" onOpenChange={() => setStep(null)}>
            <SheetStub out={<Button onClick={() => setStep("delete")}>Delete team</Button>} />
          </Sheet>
          <ConfirmSheet
            open={step === "delete"}
            title="Delete Design?"
            body="Nobody is in Design."
            action="Delete team"
            calm
            onConfirm={async () => {}}
            onClose={() => setStep("edit")}
          />
        </>
      );
    }
    render(<Team />);
    const opener = screen.getByRole("button", { name: "Design" });
    await user.click(opener);
    await user.keyboard("{Escape}");
    await waitFor(() => expect(opener).toHaveFocus());

    await user.click(opener);
    await user.click(screen.getByRole("button", { name: "Delete team" }));
    await waitFor(() => expect(screen.getByRole("button", { name: "Go back" })).toHaveFocus());
    await user.keyboard("{Enter}");
    await screen.findByRole("dialog", { name: "Design" });
    await user.keyboard("{Escape}");
    await waitFor(() => expect(opener).toHaveFocus());
  });

  it("asks a calm question with an outline button and any other with the filled one", () => {
    const props = { open: true, title: "Sure?", body: "It ends now.", onConfirm: async () => {}, onClose: () => {} };
    const { rerender } = render(<ConfirmSheet {...props} action="Stop" calm />);
    expect(dialog()).toHaveAttribute("data-tone", "calm");
    expect(screen.getByRole("button", { name: "Stop" })).not.toHaveClass("btn-main");
    rerender(<ConfirmSheet {...props} action="Make the task" />);
    expect(dialog()).toHaveAttribute("data-tone", "normal");
    expect(screen.getByRole("button", { name: "Make the task" })).toHaveClass("btn-main");
  });

  it("names a choice by its line, and a check by its words", async () => {
    const user = userEvent.setup();
    render(
      <Sheet open title="New routine" onOpenChange={() => {}}>
        <PickRow label="Agent" hint="It gets the tasks." defaultValue="a">
          <option value="a">Ada</option>
          <option value="b">Bo</option>
        </PickRow>
        <Check label="Tell me" hint="On your phone." />
      </Sheet>,
    );
    const agent = screen.getByRole("combobox", { name: "Agent" });
    await user.selectOptions(agent, "b");
    expect(agent).toHaveValue("b");
    await user.click(screen.getByText("Tell me"));
    expect(screen.getByRole("checkbox", { name: "Tell me" })).toBeChecked();
  });

  describe("with an on-screen keyboard", () => {
    afterEach(() => vi.unstubAllGlobals());
    it("stays above it, without the picture, and comes back", () => {
      const view = Object.assign(new EventTarget(), { height: 768, offsetTop: 0, scale: 1 });
      vi.stubGlobal("visualViewport", view);
      vi.stubGlobal("innerHeight", 768);
      render(
        <Sheet open title="New task" onOpenChange={() => {}}>
          <p>Fields</p>
        </Sheet>,
      );
      const resize = (change: Partial<typeof view>) =>
        act(() => {
          Object.assign(view, change);
          view.dispatchEvent(new Event("resize"));
        });
      expect(dialog()).not.toHaveAttribute("data-keyboard");
      resize({ height: 460, offsetTop: 20 });
      expect(dialog()).toHaveAttribute("data-keyboard", "open");
      expect(dialog().style.getPropertyValue("--tk-top")).toBe("20px");
      expect(dialog().style.getPropertyValue("--tk-bottom")).toBe("288px");
      // A pinch zoom is not a keyboard.
      resize({ height: 384, scale: 2 });
      expect(dialog()).not.toHaveAttribute("data-keyboard");
      expect(dialog().style.getPropertyValue("--tk-bottom")).toBe("");
    });
  });
});
