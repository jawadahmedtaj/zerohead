import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router";
import { describe, expect, it } from "vitest";
import type { Passage } from "../../lib/whatHappened";
import { Story } from "./Story";

const NOW = Date.UTC(2026, 11, 20, 12, 0, 0);

function renderStory(passages: Passage[]) {
  return render(
    <MemoryRouter>
      <Story passages={passages} now={NOW} base="/memory" />
    </MemoryRouter>,
  );
}

describe("Story", () => {
  it("keeps one stable wrapper and button focus across keyboard expansion and collapse with SafeMarkdown", async () => {
    const user = userEvent.setup();
    const markdown = [
      "Summary with **key finding** and `inline_code`.",
      "",
      "- First item",
      "- Second item with [Docs](https://example.com/docs)",
      "- Blocked [XSS](javascript:alert(1))",
      "",
      "```ts",
      "const status = 'ok';",
      "```",
      "",
      `<script>window.__xss = 1;</script>`,
      "![External](https://example.com/pixel.png)",
    ].join("\n");

    const { container } = renderStory([
      {
        key: "p-1",
        at: NOW - 60_000,
        tone: "said",
        parts: [{ kind: "text", text: "Summary with **key finding**…" }],
        full: markdown,
        did: [],
      },
    ]);

    // Collapsed: stable block wrapper (<div class="said">) with plain summary slot, no Markdown parsing.
    const wrapper = container.querySelector<HTMLElement>(".said")!;
    expect(wrapper.tagName).toBe("DIV");
    expect(wrapper).toHaveAttribute("data-tone", "said");
    expect(wrapper.querySelector(".said-summary")).not.toBeNull();
    expect(wrapper.querySelector(".said-md")).toBeNull();
    expect(wrapper.querySelector("strong")).toBeNull();
    expect(wrapper.querySelector("ul")).toBeNull();

    const toggleBtn = screen.getByRole("button", { name: "Show all" });
    expect(toggleBtn).toHaveAttribute("aria-expanded", "false");

    // Keyboard expand preserves focus on the exact same persistent button element.
    toggleBtn.focus();
    expect(toggleBtn).toHaveFocus();
    await user.keyboard("{Enter}");

    expect(container.querySelector(".said")).toBe(wrapper);
    expect(screen.getByRole("button", { name: "Show less" })).toBe(toggleBtn);
    expect(toggleBtn).toHaveAttribute("aria-expanded", "true");
    expect(toggleBtn).toHaveFocus();

    // Expanded: valid block structure, never block elements inside <p> or <span>.
    expect(wrapper.querySelector(".said-md")).not.toBeNull();
    expect(wrapper.querySelector(".said-summary")).toBeNull();
    expect(container.querySelector("p div, p p, p ul, p ol, p pre, span div, span p, span ul, span pre")).toBeNull();

    // Semantic Markdown elements rendered safely.
    expect(wrapper.querySelector("strong")).toHaveTextContent("key finding");
    const items = wrapper.querySelectorAll("ul > li");
    expect(items).toHaveLength(3);
    expect(items[0]).toHaveTextContent("First item");
    expect(wrapper.querySelector("p code")).toHaveTextContent("inline_code");
    expect(wrapper.querySelector("pre code")).toHaveTextContent("const status = 'ok';");

    const docsLink = screen.getByRole("link", { name: "Docs" });
    expect(docsLink).toHaveAttribute("href", "https://example.com/docs");
    expect(docsLink).toHaveAttribute("target", "_blank");
    expect(docsLink).toHaveAttribute("rel", "noopener noreferrer");

    // Hostile HTML, unsafe link schemes, and external <img> are neutralized.
    expect(container.querySelector("script")).toBeNull();
    expect(container.querySelector("img")).toBeNull();
    expect(screen.queryByRole("link", { name: "XSS" })).toBeNull();
    expect(screen.getByText("XSS")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "External" })).toHaveAttribute("href", "https://example.com/pixel.png");

    // Keyboard collapse preserves focus on the exact same persistent button element.
    await user.keyboard(" ");
    expect(container.querySelector(".said")).toBe(wrapper);
    expect(screen.getByRole("button", { name: "Show all" })).toBe(toggleBtn);
    expect(toggleBtn).toHaveAttribute("aria-expanded", "false");
    expect(toggleBtn).toHaveFocus();
    expect(wrapper.querySelector(".said-md")).toBeNull();
    expect(wrapper.querySelector(".said-summary")).not.toBeNull();
  });

  it("keeps failed and soft system passages as plain safe text with whitespace preserved when expanded", async () => {
    const user = userEvent.setup();
    const failedFull = "Failed after 2 min.\n**not bold**\n- not a list\n[not link](https://example.com)";
    const softFull = "Finished after 3 min.\n  indented `literal` line";

    const { container } = renderStory([
      {
        key: "p-fail",
        at: NOW - 120_000,
        tone: "failed",
        parts: [{ kind: "text", text: "Failed after 2 min.…" }],
        full: failedFull,
        did: [],
      },
      {
        key: "p-soft",
        at: NOW - 60_000,
        tone: "soft",
        parts: [{ kind: "text", text: "Finished after 3 min.…" }],
        full: softFull,
        did: [],
      },
    ]);

    const buttons = screen.getAllByRole("button", { name: "Show all" });
    expect(buttons).toHaveLength(2);
    await user.click(buttons[0]!);
    await user.click(buttons[1]!);

    const saidNodes = Array.from(container.querySelectorAll<HTMLElement>(".said"));
    expect(saidNodes).toHaveLength(2);

    for (const node of saidNodes) {
      expect(node.tagName).toBe("P");
      expect(node.querySelector(".said-md")).toBeNull();
      expect(node.querySelector("strong")).toBeNull();
      expect(node.querySelector("ul")).toBeNull();
      expect(node.querySelector("a")).toBeNull();
      expect(node.querySelector("code")).toBeNull();
    }

    expect(saidNodes[0]!.querySelector(".alert-icon")).not.toBeNull();
    expect(saidNodes[0]!.querySelector(".said-full")?.textContent).toBe(failedFull);
    expect(saidNodes[1]!.querySelector(".said-full")?.textContent).toBe(softFull);

    const collapseButtons = screen.getAllByRole("button", { name: "Show less" });
    expect(collapseButtons).toHaveLength(2);
    await user.click(collapseButtons[0]!);
    expect(saidNodes[0]!.querySelector(".said-full")).toBeNull();
  });
});
