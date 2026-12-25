import type { AdapterKind, BotWait } from "../../api/types";
import type { Hold } from "../../components/bots/chatTypes";
import { pointWords } from "../../components/bots/chatWords";
import { ADAPTER_LABELS } from "../format";

/** How much more **Continue** allows (`roots.continue`). */
const CONTINUE_ALLOWS = 12;

export const toolName = (adapter: AdapterKind) => ADAPTER_LABELS[adapter] ?? adapter;

/** Why the next message is not answered yet, for the line above the message box and the cards. */
export function waitHold(wait: BotWait, bot: string, now: number): Hold {
  const other = (words: string, more: Partial<Extract<Hold, { why: "other" }>> = {}): Hold => ({
    why: "other",
    words,
    ...more,
  });
  switch (wait.why) {
    case "next_pass":
      return other(`${bot} starts in a moment.`);
    case "run_limit":
      return { why: "limit", runs: wait.root.used, more: CONTINUE_ALLOWS };
    case "unknown_start":
      return other(`zerohead can’t tell what started this, so it does not begin. Write to ${bot} again.`, {
        needs_you: true,
      });
    case "updating":
      return other("zerohead is being updated. It starts by itself after that.");
    case "paused":
      return { why: "paused" };
    case "lane_busy":
      return other(`Waiting for what ${bot} does before it. It starts by itself.`);
    case "threads_busy":
      return { why: "room", limit: "threads" };
    case "folder_in_use":
      return other(`Waiting: ${bot} already works in the folder of this project. It starts by itself.`);
    case "owner_limit":
      return wait.per_hour > 0
        ? { why: "messages", per_hour: wait.per_hour, again_at: wait.until }
        : other(`${bot} is set to answer no messages. You can change that in ${bot}’s settings, beside this chat.`, {
            needs_you: true,
          });
    case "automatic_limit":
      return other(
        `${bot} worked ${wait.per_hour} times by itself in an hour, which is the limit. It goes on ${
          wait.until ? `after ${pointWords(wait.until, now)}` : "a little later"
        }.`,
      );
    case "spend_fault":
      return other("What was spent could not be recorded, so nothing starts until you have looked at it.", {
        needs_you: true,
        button: "Open Spending",
        place: { to: "spending" },
      });
    case "budget_reached":
      if (!wait.budget_id) return other("The budget could not be checked, so nothing starts. It is tried again by itself.");
      return wait.scope === "company"
        ? { why: "budget", whose: "The company’s monthly budget" }
        : wait.scope === "team"
          ? { why: "budget", whose: "The team’s monthly budget" }
          : { why: "budget" };
    case "budget_reserved":
      return other("Waiting for room in the budget. It starts when something else has ended.");
    case "sandbox_required":
      return { why: "sandbox" };
    case "not_connected":
      return { why: "tool", tool: toolName(wait.adapter) };
    case "key_missing":
      return other(`OpenRouter is not set up on this computer, so ${bot} can’t answer. Your message is kept.`, {
        needs_you: true,
        button: "Set it up",
        place: { to: "openrouter" },
      });
    case "usage_full":
      return { why: "usage", tool: toolName(wait.adapter), resets_at: wait.until };
    case "computer_full":
      return { why: "room", limit: "computer" };
    case "unknown":
      return other("It could not be checked whether this may start. It is tried again by itself.");
  }
}

/** The same in a few words, for the line under a bot's name. */
export function waitLine(wait: BotWait, now: number): string {
  const until = (at: number | undefined, words: string) => (at ? `Waits until ${pointWords(at, now)}, ${words}` : `Waits, ${words}`);
  switch (wait.why) {
    case "next_pass":
      return "Starts in a moment";
    case "run_limit":
      return "Stopped at its limit, waiting on you";
    case "unknown_start":
      return "Waiting on you";
    case "updating":
      return "Waits for the update";
    case "paused":
      return "Paused";
    case "lane_busy":
      return "Waits for its turn";
    case "threads_busy":
    case "computer_full":
      return "Waits for room";
    case "folder_in_use":
      return "Waits for the project folder";
    case "owner_limit":
      return wait.per_hour > 0 ? until(wait.until, "message limit") : "Set to answer no messages";
    case "automatic_limit":
      return until(wait.until, "hourly limit");
    case "spend_fault":
      return "Held until you look at Spending";
    case "budget_reached":
      if (!wait.budget_id) return "Held, budget not checked";
      return `Held, ${wait.scope === "agent" || !wait.scope ? "" : `${wait.scope} `}budget used up`;
    case "budget_reserved":
      return "Waits for room in the budget";
    case "sandbox_required":
      return "Can’t chat without a sandbox";
    case "not_connected":
      return `${toolName(wait.adapter)} is not connected`;
    case "key_missing":
      return "OpenRouter is not set up";
    case "usage_full":
      return until(wait.until, "no usage left");
    case "unknown":
      return "Waits, tried again soon";
  }
}

/** It goes on only when the owner does something. Everything else ends by itself. */
export function waitNeedsYou(wait: BotWait): boolean {
  switch (wait.why) {
    case "run_limit":
    case "unknown_start":
    case "spend_fault":
    case "sandbox_required":
    case "not_connected":
    case "key_missing":
      return true;
    case "budget_reached":
      return wait.budget_id !== undefined;
    case "owner_limit":
      return wait.per_hour === 0;
    default:
      return false;
  }
}
