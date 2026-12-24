import type { ModelOption } from "../api/types";
import type {
  BotRow,
  BotTool,
  PanelFile,
  PanelRow,
  PanelSetting,
  PanelSpending,
  PanelWork,
  ThreadRow,
} from "../components/bots/types";

/*
 * A made-up company for the parts of Chats: the unit tests, and the page of `e2e/bots/` the browser
 * test takes its pictures of. Names and times are those of `plan/51-mockups/bots.html`.
 */

/** Thursday 24 December 2026, 9:45 on this device. */
export const NOW = new Date(2026, 11, 24, 9, 45).getTime();
const today = (hour: number, minute: number) => new Date(2026, 11, 24, hour, minute).getTime();

export function thread(task_id: string, over: Partial<ThreadRow> = {}): ThreadRow {
  return { task_id, title: `Thread ${task_id}`, state: "done", last_at: NOW, unread: 0, ...over };
}

export function bot(name: string, over: Partial<BotRow> = {}): BotRow {
  return {
    agent_id: name.toLowerCase(),
    name,
    state: "idle",
    unread: 0,
    lead: false,
    pinned: false,
    muted: false,
    read_only: false,
    threads: [],
    ...over,
  };
}

export const ADA_THREADS: ThreadRow[] = [
  thread("email", { title: "Launch email", last_at: today(9, 20), unread: 1 }),
  thread("party", { title: "Party for the launch", state: "needs", last_at: today(9, 30) }),
  thread("printer", { title: "Find a printer", state: "working", last_at: today(9, 12) }),
];

/** The mockup's list. */
export const BOTS: BotRow[] = [
  bot("Ada", {
    lead: true,
    preview: "Two things. Cy is building the launch page, and the launch email is planned for Friday.",
    last_at: today(9, 41),
    threads: ADA_THREADS,
  }),
  bot("Bo", { state: "needs", preview: "You: Who else sells this?", last_at: today(9, 40), unread: 1 }),
  bot("Cy", {
    state: "working",
    doing: "Building the launch page",
    last_at: today(8, 55),
    threads: [
      thread("safari", { title: "Test the form on Safari", state: "failed", last_at: today(8, 40) }),
      thread("font", { title: "Which font loads faster?", last_at: new Date(2026, 11, 21, 10, 4).getTime() }),
    ],
  }),
  bot("Dee", { state: "needs", last_at: new Date(2026, 11, 22, 14, 10).getTime(), unread: 1 }),
];

/** Every state of a thread. */
export const ALL_THREADS: ThreadRow[] = [
  thread("t1", { title: "Party for the launch", state: "needs", last_at: today(9, 30) }),
  thread("t2", { title: "Test the form on Safari", state: "failed", last_at: today(8, 40) }),
  thread("t3", { title: "Find a printer", state: "working", last_at: today(9, 12) }),
  thread("t4", { title: "Compare three hosts", state: "waiting", last_at: today(9, 10) }),
  thread("t5", { title: "New thread", state: "not_sent", last_at: today(9, 9) }),
  thread("t6", { title: "Old price list", state: "stopped", last_at: today(8, 2) }),
  thread("t7", { title: "Launch email", state: "done", last_at: today(9, 20), unread: 1 }),
  thread("t8", { title: "Which font loads faster?", state: "done", last_at: today(7, 4) }),
];

const LONG = "Donaudampfschifffahrtselektrizitätenhauptbetriebswerkbauunterbeamtengesellschaft";

/** Every state of a bot, with names and lines too long for the list and in other scripts. */
export const MANY_BOTS: BotRow[] = [
  bot("Ada", { lead: true, state: "working", doing: "Comparing the prices of five printers", last_at: today(9, 41), threads: ALL_THREADS }),
  bot(LONG, {
    pinned: true,
    muted: true,
    preview: `You: ${LONG} ${LONG}`,
    last_at: today(9, 40),
    unread: 128,
    threads: [thread("long", { title: `${LONG} und noch mehr`, state: "needs" })],
  }),
  bot("مساعدة المبيعات والتسويق في الشرق الأوسط", {
    preview: "تم الانتهاء من مراجعة جميع الأسعار على الموقع",
    last_at: today(9, 20),
    unread: 2,
    threads: [thread("rtl", { title: "ابحث عن مطبعة رخيصة في برلين أو هامبورغ", state: "working" })],
  }),
  bot("営業サポート担当の長い名前のボット", { muted: true, preview: "三つの価格が古くなっています。", last_at: today(8, 30) }),
  bot("Eve", { state: "held", last_at: new Date(2026, 11, 21, 10, 0).getTime() }),
  bot("Fay", { state: "paused", preview: "I read the last ten mails.", last_at: new Date(2026, 11, 12, 10, 0).getTime() }),
  bot("Gil", { read_only: true, preview: "Done.", last_at: new Date(2026, 10, 3, 10, 0).getTime() }),
  bot("Hal", { state: "archived", preview: "Bye.", last_at: new Date(2025, 11, 30, 10, 0).getTime() }),
  bot("Ida"),
];

const nothing = () => {};

export const WORK: PanelWork[] = [
  { id: "41", state: "needs", title: "Check the prices on every page", note: "Bo is waiting on you", onPress: nothing },
  { id: "42", state: "planned", title: "Send the launch email on Friday", note: "You, in Workspace", onPress: nothing },
  { id: "38", state: "closed", title: "Write the launch plan", note: "You, in chat", onPress: nothing },
];
export const MANY_WORK: PanelWork[] = [
  ...WORK,
  { id: "39", state: "working", title: "Build the launch page", note: "You, in Workspace", onPress: nothing },
  ...["Fix the menu on phones", "Find our competitors", "Answer this week’s mail"].map(
    (title, i): PanelWork => ({ id: `c${i}`, state: "closed", title, onPress: nothing }),
  ),
];
export const RESULTS: PanelRow[] = [{ id: "plan", title: "Launch plan", note: "Yesterday", onPress: nothing }];
export const FILES: PanelFile[] = [
  { id: "soul", title: "soul.md", onPress: nothing },
  { id: "memory", title: "memory.md", onPress: nothing },
  { id: "pages", title: "Notes, people, skills", folder: true, onPress: nothing },
];
export const ROUTINES: PanelRow[] = [
  { id: "r1", title: "Morning inbox check", note: "Every weekday at 9:00", onPress: nothing },
];
export const SPENDING: PanelSpending = {
  spent_e7: 32_000_000,
  unpriced: false,
  budget_e7: 200_000_000,
  tool: "Claude Code",
  onPress: nothing,
};
export const SETTINGS: PanelSetting[] = [
  { id: "model", title: "Runs on", value: "Opus 5.6, High", onPress: nothing },
  { id: "alerts", title: "Alerts", value: "On", note: "You are always told when something needs you", onPress: nothing },
];

const model = (id: string, label: string): ModelOption => ({
  id,
  label,
  effort_levels: [],
  is_default: false,
  secondary: false,
  source: "fallback",
});

export const TOOLS: BotTool[] = [
  { harness: "claude_code", models: [model("opus", "Opus 5.6"), model("sonnet", "Sonnet 5.6")] },
  { harness: "codex", models: [model("astra", "GPT 6.3 Astra")] },
];
