import type { ChatPlace } from "../../components/bots/chatTypes";
import type { Go } from "../../components/bots/types";
import { AGENT_TOOLS_PATH } from "../../lib/harness";
import { HANDOFFS_SETTINGS_PATH } from "../../lib/settings";
import { OPENROUTER_SETTINGS_PATH } from "../../lib/openrouter";

/** Where the places outside Chats are, in Workspace. */
export function outsidePath(place: ChatPlace): string | null {
  switch (place.to) {
    case "work":
      return `/tasks/${place.id}`;
    case "request":
      return `/approvals/${place.id}`;
    case "log":
      return `/runs/${place.run_id}`;
    case "old_chats":
      return "/chat";
    case "run_limit":
      return "/settings/general#concurrency";
    case "agent_tools":
      return AGENT_TOOLS_PATH;
    case "openrouter":
      return OPENROUTER_SETTINGS_PATH;
    case "handoff_settings":
      return HANDOFFS_SETTINGS_PATH;
    case "spending":
      return "/budgets";
    default:
      return null;
  }
}

/** A link of the app: the address for a new tab, and the press that keeps the page. */
export type GoTo = (path: string, options?: { replace?: boolean; state?: unknown }) => void;
export const linkTo = (go: GoTo, path: string): Go => ({ href: path, onPress: () => go(path) });
/** One that lies over the chat, so its way back is the browser's Back. */
export const linkOver = (go: GoTo, path: string): Go => ({ href: path, onPress: () => go(path, { state: { over: true } }) });
