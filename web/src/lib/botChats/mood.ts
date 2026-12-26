import type { BotChatsListResult, WorkStep } from "../../api/types";
import type { Cast } from "../../components/AgentFace";
import type { ThreadState } from "../../components/bots/types";
import type { Mood } from "../../components/character/moods";
import { botState, type WireBot } from "./rows";

const STEP: Record<WorkStep, Mood> = {
  reading: "read",
  remembering: "read",
  searching: "search",
  looking_up: "search",
  browsing: "search",
  writing: "write",
  planning: "write",
  running: "build",
  using_app: "build",
  thinking: "think",
};

/** In a thread only its own state counts. */
export const THREAD_MOOD: Record<ThreadState, Mood> = {
  needs: "needs",
  failed: "failed",
  working: "think",
  waiting: "idle",
  stopped: "idle",
  not_sent: "idle",
  done: "idle",
};

/** What a bot acts out: what waits for the owner, what it does at this moment, or how it went. */
export function botMood(bot: Pick<WireBot, "state" | "doing" | "preview" | "unread">): Mood {
  const { doing } = bot;
  switch (botState(bot)) {
    case "archived":
    case "paused":
      return "sleep";
    case "needs":
      return "needs";
    case "held":
      return doing?.is === "waits" && doing.wait.why === "budget_reached" ? "broke" : "needs";
    case "waiting":
      return doing?.is === "waits" && ["usage_full", "owner_limit", "automatic_limit"].includes(doing.wait.why) ? "tired" : "idle";
    case "working":
      if (doing?.is !== "run") return "build";
      if (doing.asking) return "ask";
      if (doing.purpose === "summary") return "read";
      return STEP[doing.step ?? "thinking"] ?? "think";
    case "idle":
      if (bot.preview?.kind === "failure") return "failed";
      // Something new that he has not read: it is proud of it until he has.
      return bot.unread > 0 ? "done" : "idle";
  }
}

export function castOf(bots: BotChatsListResult["bots"] | undefined): Cast {
  return new Map((bots ?? []).map((bot) => [bot.agent_id as string, { look: bot.look, mood: botMood(bot) }]));
}
