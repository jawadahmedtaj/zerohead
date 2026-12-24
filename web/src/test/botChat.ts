import type { ChatEntry, SearchHit, ThreadStart } from "../components/bots/chatTypes";
import type { ResultRow } from "../components/bots/Results";

/*
 * Made-up conversations for the parts of Chats, with the words and times of
 * `plan/51-mockups/bots.html`. The company and `NOW` are those of `./bots.ts`.
 */

const on = (day: number, hour: number, minute: number, month = 11) => new Date(2026, month, day, hour, minute).getTime();
const today = (hour: number, minute: number) => on(24, hour, minute);

const done = { state: "done", model: "Opus 5.6" } as const;

/** Ada's main chat, as in the mockup. */
export const ADA_CHAT: ChatEntry[] = [
  { seq: 1, kind: "owner", created_at: on(23, 16, 2), body: "Can you write a plan for the launch?" },
  { seq: 2, kind: "reply", ...done, created_at: on(23, 16, 20), body: "Done. It is two pages, with one open question about the date.", cost_e7: 900_000, seconds: 1080, steps: ["Read the last launch plan", "Wrote two pages"] },
  { seq: 3, kind: "owner", created_at: today(9, 8), body: "Write the launch email and find a printer. Do both at once." },
  { seq: 4, kind: "reply", ...done, created_at: today(9, 8), body: "I started a thread for each. I keep an eye on them, and you can talk to me meanwhile.", cost_e7: 200_000, seconds: 5, steps: ["Started two threads"] },
  {
    seq: 5,
    kind: "work",
    created_at: today(9, 8),
    rows: [
      { task_id: "email", title: "Launch email", state: "done", by_bot: true, answer: "ready", cost_e7: 400_000 },
      { task_id: "printer", title: "Find a printer", state: "working", by_bot: true, step: "Comparing the prices of five printers" },
    ],
  },
  { seq: 6, kind: "work", created_at: today(9, 26), rows: [{ task_id: "party", title: "Party for the launch", state: "needs" }] },
  { seq: 7, kind: "owner", created_at: today(9, 36), body: "Are the prices on our site still right?" },
  { seq: 8, kind: "reply", ...done, created_at: today(9, 36), body: "I’ll ask Bo to check every page. Keep talking to me while he works.", cost_e7: 300_000, seconds: 12, steps: ["Read her notes about prices", "Asked Bo"], run_id: "r8" },
  { seq: 9, kind: "handoff", created_at: today(9, 36), task_id: "41", bot: "Bo", what: "Check the prices on every page", state: "needs" },
  { seq: 10, kind: "owner", created_at: today(9, 40), body: "Meanwhile, what else is open this week?" },
  { seq: 11, kind: "reply", ...done, created_at: today(9, 41), body: "Two things. Cy is building the launch page, and the launch email is planned for Friday.", cost_e7: 200_000, seconds: 6, steps: ["Looked at open work"] },
  {
    seq: 12,
    kind: "request",
    created_at: today(9, 41),
    id: "a1",
    request: { type: "approval", title: "Bo wants to add a file to Google Drive.", detail: "“Prices, checked 24 December”, in the folder Website. Ada asked for this work." },
  },
];

/** The thread "Launch email", which Ada started. The last reply is unread. */
export const EMAIL_CHAT: ChatEntry[] = [
  { seq: 1, kind: "reply", ...done, created_at: today(9, 11), body: "Three subject lines:\n\n1. Your prints, ready to hang\n2. New on the wall\n3. Pick a print, we do the rest", cost_e7: 200_000, seconds: 8, steps: ["Read the launch plan"] },
  { seq: 2, kind: "owner", created_at: today(9, 19), body: "The first one. It should go out on Friday morning." },
  { seq: 3, kind: "reply", ...done, created_at: today(9, 20), body: "The launch email has the subject “Your prints, ready to hang” and is planned for Friday at 9:00.", cost_e7: 200_000, seconds: 9, steps: ["Planned the email", "Saved it in this thread’s notes"] },
];
export const EMAIL_START: ThreadStart = {
  from: "bot",
  brief: "Write the launch email. Start with three subject lines. Friday morning is the best time to send it.",
  task_number: 40,
};

/** The thread "Party for the launch", which the owner started. It asks him something. */
export const PARTY_CHAT: ChatEntry[] = [
  { seq: 1, kind: "owner", created_at: today(9, 26), body: "Plan a small party for the launch, for about 20 people." },
  { seq: 2, kind: "reply", ...done, created_at: today(9, 30), body: "I can look for a place now. One thing decides which ones fit.", cost_e7: 200_000, seconds: 7, steps: ["Read the launch plan"] },
  { seq: 3, kind: "request", created_at: today(9, 30), id: "q1", request: { type: "question", question: "Indoors or outdoors?", options: ["Indoors", "Outdoors"] } },
];
export const PARTY_START: ThreadStart = {
  from: "main",
  state: "ready",
  up_to: today(9, 12),
  points: ["The launch plan is written.", "The launch email is a separate thread."],
};

/** Every kind of entry, and every state that changes how one looks. */
export const EVERY_KIND: ChatEntry[] = [
  { seq: 1, kind: "summary", created_at: on(3, 9, 0, 10), body: "- The launch is on **14 January**.\n- Prices are always shown with tax." },
  { seq: 2, kind: "reset", created_at: on(12, 9, 0) },
  { seq: 3, kind: "owner", created_at: on(21, 9, 0), starred: true, body: "Who else sells something like this?\nLook in Germany first." },
  { seq: 4, kind: "reply", state: "stopped", created_at: on(21, 9, 1), body: "Two come to mind. The first is", seconds: 9, model: "GPT 6.3 Astra", cost_e7: null, steps: ["Searched the web"] },
  { seq: 5, kind: "reply", ...done, created_at: on(21, 9, 9), starred: true, quote: { seq: 3, from: "owner", text: "Who else sells something like this?" }, body: "I found **six**.\n\n| Shop | Close to us |\n|---|---|\n| Nordlicht | Yes |\n| Wandbild | No |\n\nRead more on [their site](https://example.com).", seconds: 95, cost_e7: 500_000, unpriced: true, run_id: "r5" },
  { seq: 6, kind: "from_main", created_at: on(22, 9, 0), body: "Look at Austria too." },
  { seq: 7, kind: "note", created_at: on(22, 9, 1), body: "You brought this to Ada’s chat and to memory.md.", place: { to: "main" }, place_label: "Open the main chat" },
  { seq: 8, kind: "brought", created_at: on(22, 9, 2), title: "Find a printer", task_id: "printer", body: "Druckhaus Mitte prints 200 pieces in A2 for **€310**." },
  { seq: 9, kind: "brought", created_at: on(22, 9, 3), title: "Launch email", task_id: "email", by_itself: true, body: "It goes out on Friday at 9:00." },
  { seq: 10, kind: "result", created_at: on(23, 9, 42), task_id: "41", who: "Bo", ended: "done", body: "Three of 18 prices are out of date." },
  { seq: 11, kind: "handoff", created_at: on(23, 9, 43), task_id: "44", bot: "Cy", what: "Fix the three prices", state: "working", seconds: 240 },
  { seq: 12, kind: "notice", created_at: on(23, 9, 44), body: "This chat has cost $0.24 so far." },
  { seq: 13, kind: "failure", created_at: on(23, 9, 45), body: "The reply reached 10 minutes. What it had so far is kept.", as_work: true, retry: true },
  { seq: 14, kind: "reply", state: "failed", created_at: today(8, 50), body: "The layout is", error: "Claude Code lost its connection", seconds: 30, cost_e7: 0, unpriced: true },
  {
    seq: 15,
    kind: "work",
    created_at: today(9, 0),
    rows: [
      { task_id: "t1", title: "Compare three hosts", state: "waiting", hold: { why: "room", limit: "computer" } },
      { task_id: "t2", title: "Test the form on Safari", state: "failed", step: "Claude Code lost its connection" },
      { task_id: "t3", title: "Old price list", state: "stopped" },
      { task_id: "t4", title: "Name for the shop", state: "needs", hold: { why: "budget" } },
      { task_id: "t5", title: "Write the whole handbook", state: "done", by_bot: true, answer: "too_long", cost_e7: null },
      { task_id: "t6", title: "Launch email", state: "done", by_bot: true, answer: "brought", cost_e7: 400_000 },
      { task_id: "t7", title: "Draw ten posters", state: "needs", hold: { why: "limit", runs: 12 } },
      { task_id: "t8", title: "Old ideas", state: "done", archived: true },
    ],
  },
  { seq: 16, kind: "request", created_at: today(9, 1), id: "l1", request: { type: "limit", runs: 12 } },
  { seq: 17, kind: "request", created_at: today(9, 2), id: "b1", request: { type: "bring", text: "The party is on **16 January**, indoors." } },
  { seq: 18, kind: "request", created_at: today(9, 3), id: "q0", request: { type: "question", question: "Indoors?", options: [] }, closed: "You answered: Indoors" },
  { seq: 19, kind: "request", created_at: today(9, 4), id: "c1", request: { type: "change", file: "soul.md", removed: "Sign with the company’s name.", added: "Sign every reply with the owner’s name." } },
  { seq: 20, kind: "owner", created_at: today(9, 40), body: "And the prices?", waiting: true },
  { seq: 21, kind: "reply", state: "writing", created_at: today(9, 41), body: "So far three are out of" },
];

const LONG = "Donaudampfschifffahrtselektrizitätenhauptbetriebswerkbauunterbeamtengesellschaft".repeat(2);
const ARABIC = "تم الانتهاء من مراجعة جميع الأسعار على الموقع، وثلاثة منها قديمة. هل أطلب من سي إصلاحها؟";

/** Long words, code, wide tables and other scripts. */
export const HARD_CHAT: ChatEntry[] = [
  { seq: 1, kind: "owner", created_at: today(9, 0), body: `${LONG} https://example.com/${"a".repeat(180)}`, quote: { seq: 0, from: "bot", text: `${LONG} ${LONG}` } },
  { seq: 2, kind: "reply", ...done, model: LONG, created_at: today(9, 1), body: `# ${LONG}\n\n${LONG}\n\n\`\`\`\n${"wide code ".repeat(30)}\n\`\`\`\n\n| ${"column | ".repeat(12)}\n|${"---|".repeat(12)}\n| ${"value | ".repeat(12)}`, steps: [LONG], cost_e7: 200_000 },
  { seq: 3, kind: "owner", created_at: today(9, 2), body: "راجع الأسعار من فضلك، ثم أخبرني." },
  { seq: 4, kind: "reply", ...done, created_at: today(9, 3), body: ARABIC, quote: { seq: 3, from: "owner", text: "راجع الأسعار من فضلك، ثم أخبرني." }, cost_e7: 200_000, steps: ["قرأ الأسعار"] },
  { seq: 5, kind: "work", created_at: today(9, 4), rows: [{ task_id: "x", title: LONG, state: "failed", step: LONG }, { task_id: "y", title: "ابحث عن مطبعة رخيصة في برلين", state: "working", step: ARABIC }] },
  { seq: 6, kind: "handoff", created_at: today(9, 5), task_id: "z", bot: LONG, what: LONG, state: "failed", detail: LONG },
  { seq: 7, kind: "brought", created_at: today(9, 6), title: LONG, task_id: "x", body: LONG },
  { seq: 8, kind: "request", created_at: today(9, 7), id: "q", request: { type: "question", question: `${ARABIC} ${LONG}`, options: [LONG, "نعم", "لا"] } },
  { seq: 9, kind: "request", created_at: today(9, 8), id: "c", request: { type: "change", file: "memory.md", added: `${LONG}\n${ARABIC}` } },
];

/** A long chat over many days: `count` entries, the last one today. */
export function longChat(count: number, first = 1): ChatEntry[] {
  return Array.from({ length: count }, (_, i): ChatEntry => {
    const seq = first + i;
    const created_at = today(9, 30) - (first + count - 1 - seq) * 47 * 60_000;
    if (seq % 9 === 0) return { seq, kind: "note", created_at, body: `Note ${seq}` };
    if (seq % 3 === 1) return { seq, kind: "owner", created_at, body: `Question ${seq}. What is still open for the launch?` };
    return {
      seq,
      kind: "reply",
      ...done,
      created_at,
      body: `**Answer ${seq}.** The layout is done.\n\n${"I looked at the page again and it holds. ".repeat((seq % 5) + 1)}\n\n- The form\n- The prices`,
      seconds: seq % 60,
      cost_e7: 200_000,
      steps: ["Looked at open work", "Read a page"],
    };
  });
}

export const HITS: SearchHit[] = [
  { agent_id: "ada", bot: "Ada", task_id: "ada", seq: 1, at: on(23, 16, 2), from: "owner", text: "Can you write a plan for the launch?" },
  { agent_id: "ada", bot: "Ada", task_id: "email", thread: "Launch email", seq: 3, at: today(9, 20), from: "bot", text: "The launch email has the subject “Your prints, ready to hang” and is planned for Friday at 9:00." },
  { agent_id: "ada", bot: "Ada", task_id: "old", thread: "Find a printer", archived: true, seq: 4, at: on(12, 9, 20), from: "bot", text: "Druckhaus Mitte can print it in time. It is the cheapest of the five I asked before the launch, and it is close to you." },
];

const nothing = () => {};
export const RESULT_ROWS: ResultRow[] = [
  { id: "f1", kind: "file", title: "Launch plan", note: "Two pages", at: on(23, 16, 20), open: { onPress: nothing }, back: { onPress: nothing } },
  { id: "w1", kind: "work", title: "Write the launch email", note: "In the thread Launch email", at: today(9, 20), open: { onPress: nothing }, back: { onPress: nothing } },
  { id: "h1", kind: "handoff", title: "Find our competitors", note: "Bo did this", at: on(12, 11, 31), open: { onPress: nothing }, back: { onPress: nothing } },
  { id: "s1", kind: "star", title: "Two things. Cy is building the launch page, and the launch email is planned for Friday.", note: "Ada", at: today(9, 41), back: { onPress: nothing } },
];
