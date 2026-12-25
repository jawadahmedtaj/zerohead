import type {
  AskedAbove,
  AskedRow,
  AskedView,
  OutsideAction,
  ReturnedRow,
} from "../components/bots/handoffs/handoffTypes";
import type { StopReach } from "../components/bots/handoffs/handoffWords";
import type { Did, Passage } from "../lib/whatHappened";
import type { HandoffSettings } from "../pages/settings/HandoffsCard";
import { NOW } from "./bots";

/*
 * Made-up work that bots gave each other, with the names, words and times of
 * `plan/51-mockups/bots.html`: for the unit tests and the test page of `e2e/bots/`.
 */

const today = (hour: number, minute: number) => new Date(2026, 11, 24, hour, minute).getTime();
const LONG = "Donaudampfschifffahrtselektrizitätenhauptbetriebswerkbauunterbeamtengesellschaft";
const ARABIC = "راجع الأسعار في كل صفحة من صفحات الموقع";

export function asked(over: Partial<AskedRow> = {}): AskedRow {
  return { id: "h1", task_id: "41", bot: "Bo", what: "Check the prices on every page", state: "working", ...over };
}

/** Every state, in the order of the plan, with a name for the tests and the page. */
export const EVERY_STATE: readonly (AskedRow & { id: string })[] = (
  [
    ["yes", { state: "asking", task_id: undefined, wait: { for: "yes", request_id: "q1" } }],
    ["turn", { state: "waiting", wait: { for: "turn" } }],
    ["room", { state: "waiting", wait: { for: "room" } }],
    ["usage", { state: "waiting", wait: { for: "usage", tool: "Claude Code", resets_at: today(14, 0) } }],
    ["paused", { state: "waiting", wait: { for: "paused" } }],
    ["all_paused", { state: "waiting", wait: { for: "all_paused" } }],
    ["working", { state: "working", seconds: 240 }],
    ["late", { state: "working", seconds: 90_000, late: true, detail: "Reading page 212" }],
    ["budget", { state: "held", wait: { for: "budget" } }],
    ["limit", { state: "held", wait: { for: "limit", runs: 12 } }],
    ["tool", { state: "held", wait: { for: "tool", tool: "Codex" } }],
    ["approval", { state: "needs", wait: { for: "approval", request_id: "a1", what: "Add a file to Google Drive" } }],
    ["question", { state: "needs", wait: { for: "question", request_id: "q2", what: "Which price list counts?" } }],
    ["browser", { state: "needs", wait: { for: "browser", request_id: "b1", what: "Sign in to the shop" } }],
    ["review", { state: "review" }],
    ["done", { state: "done", seconds: 360, cost_e7: 4_200_000 }],
    ["advice", { state: "done", seconds: 95, reply: "advice", cost_e7: null }],
    ["none", { state: "done", seconds: 95, reply: "none" }],
    ["reopened", { state: "done", seconds: 360, reopened: true }],
    ["failed", { state: "failed", seconds: 50, detail: "Claude Code lost its connection" }],
    ["stopped", { state: "stopped", seconds: 120 }],
    ["stopped_by", { state: "stopped", stopped_by: "Ada" }],
    ["refused", { state: "refused", task_id: undefined }],
    ["archived", { state: "archived" }],
    ["deleted", { state: "deleted" }],
  ] as const
).map(([id, over]) => ({ ...asked(over), id }));

/** Three asked in one reply. */
export const GROUP: AskedRow[] = [
  asked({ id: "g1", seconds: 240 }),
  asked({ id: "g2", bot: "Cy", what: "Find out which font loads faster", state: "done", seconds: 95, cost_e7: 1_200_000 }),
  asked({ id: "g3", bot: "Dee", what: "Ask the printer for a date", state: "needs", wait: { for: "approval", request_id: "a2", what: "Send an email to Druckhaus Mitte" } }),
];

export const HARD_ROWS: AskedRow[] = [
  asked({ id: "x1", bot: LONG, what: `${LONG} ${LONG}`, state: "failed", detail: `${LONG}${LONG}` }),
  asked({ id: "x2", bot: "مساعدة المبيعات", what: ARABIC, state: "held", wait: { for: "budget", whose: `The budget of ${LONG}` } }),
];

export const RETURNED: ReturnedRow = {
  id: "h1",
  task_id: "41",
  who: "Bo",
  ended: "done",
  created_at: today(9, 42),
  body: "Three of 18 prices are out of date: Poster A2, Mug and Gift card.",
  cost_e7: 4_200_000,
};

export const BRIEF =
  "Check the price on every page of our site against the price list in Drive. Tell me which pages are wrong and what the right price is.\n\nDon’t change the site.";
export const DONE_WHEN = "You have looked at all 18 pages, and every wrong price has its right one beside it.";
export const LONG_BRIEF = `${BRIEF}\n\n${"Write down the address of the page, the price you found and the price it should have. ".repeat(24)}`;

const did = (key: string, text: string, steps: string[] = []): Did => ({
  key,
  tone: "plain",
  parts: [{ kind: "text", text }],
  steps: steps.map((step, i) => ({ key: `${key}-${i}`, at: today(9, 37), tone: "plain", parts: [{ kind: "text", text: step }] })),
});
const said = (key: string, at: number, text: string, more: Partial<Passage> = {}): Passage => ({
  key,
  at,
  tone: "said",
  parts: [{ kind: "text", text }],
  did: [],
  ...more,
});

export const STORY: Passage[] = [
  said("s1", today(9, 36), "I read every page first and compare them after that.", {
    did: [did("d1", "Read 18 pages of the site.", ["Read the page Poster A2.", "Read the page Mug.", "Read the page Gift card."])],
  }),
  said("s2", today(9, 39), "Three prices do not match the list.", { did: [did("d2", "Read the price list in Google Drive.")] }),
];

/** The owner asked Ada, and Ada asked Bo. */
export const ABOVE: AskedAbove[] = [{ by: { is: "owner" }, bot: "Ada", go: { onPress: () => {} } }];

export function view(over: Partial<AskedView> = {}): AskedView {
  return {
    ...asked({ seconds: 300 }),
    asker: "Ada",
    number: 41,
    sent_at: today(9, 36),
    brief: BRIEF,
    done_when: DONE_WHEN,
    files: [{ id: "f1", title: "price-list.pdf", go: { onPress: () => {} } }],
    above: ABOVE,
    story: STORY,
    ...over,
  };
}

export const DONE_VIEW = view({
  state: "done",
  seconds: 360,
  cost_e7: 4_200_000,
  story: [...STORY, said("s3", today(9, 42), "You approved one file for Google Drive.", { tone: "soft" })],
  result:
    "Three of 18 prices are out of date.\n\n| Page | On the site | In the list |\n|---|---|---|\n| Poster A2 | €24 | €27 |\n| Mug | €12 | €14 |\n| Gift card | €20 | €25 |\n\nThe file in Drive has the right ones.",
});

export const HARD_VIEW = view({
  bot: LONG,
  what: `${LONG} ${LONG}`,
  state: "failed",
  detail: `${LONG}${LONG}`,
  brief: `${LONG_BRIEF}\n${ARABIC}\nhttps://example.com/${"a".repeat(180)}`,
  files: [{ id: "f", title: `${LONG}.pdf` }],
  above: [
    { by: { is: "routine", title: `${LONG} every Monday` }, bot: "Ada" },
    { by: { is: "bot", name: "Ada" }, bot: LONG, go: { onPress: () => {} } },
  ],
  unpriced: true,
  cost_e7: null,
  result: `${LONG}\n\n${ARABIC}`,
});

export const OUTSIDE: OutsideAction = {
  id: "a1",
  title: "Bo wants to add a file to Google Drive.",
  bot: "Bo",
  for: ["Ada"],
  task: "Check the prices on every page",
  task_number: 41,
  to: "Google Drive, in the folder Website",
  sends: [
    { label: "Name of the file", text: "Prices, checked 24 December" },
    { label: "What is in it", text: "Poster A2: €27, not €24\nMug: €14, not €12\nGift card: €25, not €20" },
  ],
};
/** Two bots deep, with a long text. */
export const OUTSIDE_DEEP: OutsideAction = {
  id: "a2",
  title: "Cy wants to send an email.",
  bot: "Cy",
  for: ["Bo", "Ada"],
  task: "Ask the printer for a date",
  to: "druckerei@example.com",
  sends: [{ text: `Good morning,\n\n${"We would like to print 200 posters in A2 and need them before the launch. ".repeat(20)}` }],
  shortened: true,
};

export const REACH: StopReach = { bot: "Bo", asker: "Ada", below: ["Cy", "Dee"], requests: 1, approved: true };

export const HANDOFF_SETTINGS: HandoffSettings = {
  mode: "team",
  paused: false,
  pairs: [
    { from_id: "ada", to_id: "cy" },
    { from_id: "dee", to_id: "bo" },
  ],
  revision: 3,
};
export const AGENT_NAMES: Record<string, string> = { ada: "Ada", bo: "Bo", cy: "Cy", dee: "Dee", long: LONG };
export { NOW };
