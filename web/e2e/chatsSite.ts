import fs from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import type { Page, WebSocketRoute } from "@playwright/test";
import { botEntry, botRun, FakeBotChats, isFailure } from "../src/test/botChats";
import { WEB_DIR } from "./server";

const TYPES: Record<string, string> = {
  ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".svg": "image/svg+xml", ".png": "image/png",
  ".webp": "image/webp", ".woff2": "font/woff2", ".webmanifest": "application/manifest+json", ".json": "application/json",
};

/** Serves the built app from a copy, with its first page for every address, as the computer does. */
export async function serveApp(): Promise<{ dir: string; baseUrl: string; close: () => void }> {
  const built = path.join(WEB_DIR, "dist");
  if (!fs.existsSync(path.join(built, "index.html"))) throw new Error("Build the app first: pnpm --dir web build");
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "zerohead-chats-"));
  fs.cpSync(built, dir, { recursive: true });
  const server = http.createServer((request, response) => {
    const name = decodeURIComponent(new URL(request.url!, "http://localhost").pathname);
    if (name.startsWith("/api/")) {
      response.writeHead(200, { "content-type": "application/json" }).end("{}");
      return;
    }
    const asked = path.join(dir, name);
    const file = asked.startsWith(dir) && fs.existsSync(asked) && fs.statSync(asked).isFile() ? asked : path.join(dir, "index.html");
    response.writeHead(200, { "content-type": TYPES[path.extname(file)] ?? "application/octet-stream" });
    fs.createReadStream(file).pipe(response);
  });
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
  return {
    dir,
    baseUrl: `http://127.0.0.1:${(server.address() as { port: number }).port}`,
    close() {
      server.close();
      fs.rmSync(dir, { recursive: true, force: true });
    },
  };
}

const MIN = 60_000;
export const COMPANY = { id: "acme", name: "Acme", created_at: 1, updated_at: 1 };
const agent = (id: string, name: string, title: string, extra: object = {}) => ({
  id, name, title, reports_to: null, adapter: "claude_code", adapter_config: { model: "opus", effort: "high" }, status: "active", trust: "trusted",
  heartbeat_interval_s: null, instructions: "", created_at: 1, updated_at: 1, ...extra,
});
export const ADA = agent("ada", "Ada", "Engineer");
const BO = agent("bo", "Bo", "Research");
const CY = agent("cy", "Cy", "Design");
const DEE = agent("dee", "Dee", "Support", { status: "paused" });

/** A company with four bots, one busy chat and threads in every state. */
export function company(now = Date.now()): FakeBotChats {
  const fake = new FakeBotChats();
  const at = (minutes: number) => now - minutes * MIN;
  fake.bot(ADA, { task_id: "chat-ada", lead: true });
  const email = { task_id: "t-email", number: 41, title: "Launch email", is_main: false };
  const approval = {
    id: "ap-1", kind: "general", title: "Send the launch email to 40 people", details: "On Friday at 9:00.", agent_id: "ada", run_id: "r-4", task_id: "chat-ada",
    blocked_task: false, status: "pending" as const, decided_by: null, decided_at: null, reason: null, created_at: at(6), updated_at: at(6),
  };
  fake.chat("ada", "chat-ada", [
    botEntry(1, "owner", { at: at(60 * 25), text: "Can you look at the launch plan? It is on Friday." }),
    botEntry(2, "reply", { at: at(60 * 25 - 1), text: "I read it. **Two things** are open:\n\n- the email\n- a printer for the posters", run: botRun("r-2"), starred: true }),
    botEntry(3, "owner", { at: at(40), text: "Write the launch email and find a printer. Do both at once." }),
    botEntry(4, "reply", { at: at(39), text: "I started a thread for each.", run: botRun("r-4", { cost_e7: undefined, unpriced: true }) }),
    botEntry(5, "work", { at: at(39), source: email }),
    botEntry(6, "work", { at: at(39), source: { task_id: "t-printer", number: 42, title: "Find a printer", is_main: false } }),
    botEntry(7, "brought", { at: at(12), text: "The email has the subject “Your prints, ready to hang”.", source: email }),
    botEntry(8, "request", { at: at(6), approval_id: "ap-1", approval }),
  ]);
  fake.thread("ada", "t-email", "Launch email", [
    botEntry(1, "owner", { at: at(38), text: "Write a short email for the launch." }),
    botEntry(2, "reply", { at: at(30), text: "Here it is. The subject is “Your prints, ready to hang”.", run: botRun("r-e") }),
  ], { start: { source: "summary", text: "- The launch is on Friday\n- 40 people get the email\n- Ada signs with your name", up_to: at(41), source_task_id: "chat-ada", through_seq: 2, can_return: false } });
  fake.thread("ada", "t-printer", "Find a printer", [botEntry(1, "owner", { at: at(38), text: "Compare five printers." })]);
  fake.thread("ada", "t-party", "Party for the launch", [
    botEntry(1, "owner", { at: at(20), text: "Plan a small party." }),
    botEntry(2, "reply", { at: at(19), text: "I found two places.", run: botRun("r-p") }),
  ]);
  fake.ask("t-party", { id: "ask-1", kind: "decision", title: "Which place shall I book?", options: ["The garden", "The studio"], run_id: "r-p", created_at: at(19) });
  fake.thread("ada", "t-form", "Test the form on Safari", [
    botEntry(1, "owner", { at: at(70), text: "Does the sign-up form work on an old iPhone?" }),
    botEntry(2, "failure", { at: at(68), run: botRun("r-f", { status: "failed", error: "Claude Code lost its connection" }) }),
  ], { state: "failed" });
  fake.bot(BO, { task_id: "chat-bo", pinned: true });
  fake.chat("bo", "chat-bo", [botEntry(1, "reply", { at: at(3), text: "Three prices are out of date.", run: botRun("r-b") })], { last_read_seq: 0, unread: 1 });
  fake.bot(CY, { task_id: "chat-cy", muted: true });
  fake.chat("cy", "chat-cy", [botEntry(1, "owner", { at: at(60 * 60), text: "Make the poster darker" })]);
  fake.wait("chat-cy", { why: "budget_reached", budget_id: "b", scope: "agent" });
  Object.assign(fake.bots.get("cy")!, { state: "held", doing: { is: "waits", wait: { why: "budget_reached", budget_id: "b", scope: "agent" } } });
  fake.bot(DEE, { state: "paused" });
  Object.assign(fake.bots.get("ada")!, { state: "needs", doing: { is: "ask", kind: "approval", item_id: "i", title: "Send the launch email" } });
  fake.begin("t-printer", "r-printer");
  fake.results = [
    { kind: "work", at: at(100), title: "Launch plan", task_id: "chat-ada", seq: 2, task: { id: "w-1", number: 12, title: "Launch plan", kind: "work", status: "done" } },
    { kind: "star", at: at(60 * 25), title: "I read it. Two things are open", task_id: "chat-ada", seq: 2 },
  ];
  return fake;
}

/** Ada started three threads in one reply, one of them is done, and a reply ran out of time. */
export function working(now = Date.now()): FakeBotChats {
  const fake = company(now);
  fake.startThreads("ada", [
    { id: "t-prices", title: "Compare five printers for the posters", brief: "Compare **five printers** in town.\n\n- price of 200 posters\n- how fast they are", state: "done", held: true, answer: "ready", cost_e7: 1_200_000 },
    { id: "t-guests", title: "Write the guest list", brief: "Write the list.", step: "using_app", cost_e7: 300_000 },
    { id: "t-hall", title: "Ask for the hall", brief: "Ask.", state: "failed", held: true, can_retry: true, failed: botRun("r-h", { status: "failed", error: "Claude Code lost its connection" }) },
  ]);
  fake.add("t-prices", "result", { text: "**Blue Press** is the cheapest: $40 for 200 posters, in two days.", run: botRun("r-w"), task: fake.works.get("t-prices-task")!.work.task });
  fake.end("chat-ada", "I have the first half of the plan.", { status: "timed_out", ended_by_time: 600_000, started_at: now - 600_000 });
  fake.of("chat-ada").entries.at(-1)!.as_work = true;
  return fake;
}

export const task = (id: string, title: string, status: string, ago: number) => ({
  id, number: 1, title, description: "", status, kind: "work", priority: "medium", project_id: null, assignee_agent_id: "ada", parent_task_id: null,
  created_by: "user", checkout_run_id: null, status_version: 1, blocked_by: [], created_at: 1, updated_at: Date.now() - ago * MIN,
});

/** What the rest of the app asks for. */
const REST: Record<string, (params: Record<string, unknown>) => unknown> = {
  "events.subscribe": () => ({}),
  "companies.list": () => ({ companies: [COMPANY, { ...COMPANY, id: "home", name: "Personal" }] }),
  "agents.list": (p) => ({ agents: p.archived || p.deleted ? [] : [ADA, BO, CY, DEE] }),
  "tasks.list": () => ({ tasks: [task("w-1", "Launch plan", "done", 100), task("w-2", "Check the prices on the pricing page", "in_progress", 5), task("w-3", "Order the posters", "todo", 9)] }),
  "runs.list": () => ({ runs: [] }),
  "runs.log": (p) => ({ entries: p.run_id === "r-printer" ? [{ seq: 1, at: 1, event: { type: "text", text: "I have a list of five printers." } }] : [{ seq: 1, at: 1, event: { type: "tool_call", name: "Read", summary: "launch.md" } }, { seq: 2, at: 2, event: { type: "tool_result", name: "Read", ok: true, summary: "" } }] }),
  "runs.cancel": () => ({}),
  "projects.list": () => ({ projects: [] }),
  "teams.list": () => ({ teams: [] }),
  "memory.list": () => ({ pages: [] }),
  "memory.proposals": () => ({ proposals: [] }),
  "approvals.list": () => ({ approvals: [] }),
  "budgets.list": () => ({ budgets: [{ id: "b", scope: "agent", agent_id: "ada", limit_e7: 200_000_000 }] }),
  "costs.summary": () => ({ rows: [{ agent_id: "ada", cost_e7: 32_000_000, estimated_cost_e7: 0, unpriced_input_tokens: 0, unpriced_output_tokens: 0 }] }),
  "costs.by_task": () => ({ rows: [] }),
  "usage.windows": () => ({ windows: [] }),
  "harness.list": () => ({ harnesses: [{ harness: "claude_code", state: "connected", install: {}, sign_in: { state: "unknown" } }] }),
  "harness.models": () => ({ catalogs: [] }),
  "inbox.list": () => ({ items: [], unread_count: 0, needs_count: 5 }),
  "routines.list": () => ({ routines: [] }),
  "remotes.list": () => ({ remotes: [], local_name: "This computer" }),
  "update.status": () => ({ mode: "off", running: "0.9.0", phase: { state: "idle" }, runs_going: 0, can_update: false }),
  "openrouter.status": () => ({ key: { set: false } }),
  "connectors.list": () => ({ connectors: [] }),
  "triggers.list": () => ({ triggers: [] }),
  "voice.status": () => ({ mode: "local", provider: "whisper_cli", api_key_set: false, whisper_detected: true, ready: true, checks: [], model_presets: [] }),
  "standalone_chat.list": () => ({ chats: [] }),
  "assistants.list_threads": () => ({ threads: [] }),
  "inbox.mark_read": () => ({ items: [] }),
  "slash.catalog": () => ({ entries: [] }),
  "skills.list": () => ({ skills: [] }),
  "bot_files.get": () => ({ agent_id: "ada", revision: 1, company_read: false, files: [{ path: "soul.md", approved: "Be kind.", state: "saved" }, { path: "memory.md", approved: "", state: "saved" }] }),
};

export interface Computer {
  fake: FakeBotChats;
  /** Puts another company's chats in its place, for the next page. */
  use: (fake: FakeBotChats) => void;
  /** Every method that was called, in order. */
  asked: string[];
  /** The connection breaks, and nothing answers until `back`. */
  cut: () => Promise<void>;
  back: () => void;
  /** Answers wait this long. */
  delay: number;
  /** What it says of itself when the page signs in. */
  level: number;
  /** Answers in place of the ones above, by method. */
  rest: Record<string, (params: Record<string, unknown>) => unknown>;
  /** Tells the page something that is no change of a chat. */
  tell: (event: string, data: unknown) => void;
}

/** Answers the socket of the page itself: no zerohead server and no agent is needed. */
export async function answer(page: Page, fake: FakeBotChats): Promise<Computer> {
  let open: WebSocketRoute | null = null;
  let down = false;
  let seq = 0;
  const computer: Computer = {
    fake,
    use: (next) => {
      computer.fake = next;
      next.onEvent = (event, data) => computer.tell(event, data);
    },
    asked: [],
    delay: 0,
    level: 75,
    rest: {},
    cut: async () => {
      down = true;
      await open?.close({ code: 1006 }).catch(() => open?.close());
    },
    back: () => {
      down = false;
    },
    tell: (event, data) => open?.send(JSON.stringify({ event, company_id: COMPANY.id, seq: ++seq, data })),
  };
  computer.use(fake);
  await page.routeWebSocket(/\/ws$/, (socket) => {
    if (down) return void socket.close();
    open = socket;
    socket.onMessage(async (message) => {
      const { id, method, params = {} } = JSON.parse(String(message)) as { id: string; method: string; params?: Record<string, unknown> };
      computer.asked.push(method);
      if (computer.delay) await new Promise((done) => setTimeout(done, computer.delay));
      const reply = (frame: object) => open === socket && !down && socket.send(JSON.stringify({ id, ...frame }));
      if (method === "auth.login") {
        return reply({ ok: true, result: { device: { id: "dev-1", name: "Test", created_at: 1, last_seen_at: 1, revoked_at: null }, server: { version: "0.9.0", api_level: computer.level, min_app_level: 1 } } });
      }
      try {
        const result = method.startsWith("bot_chats.") ? computer.fake.answer(method, params) : await (computer.rest[method] ?? REST[method])?.(params);
        if (result === undefined) return reply({ ok: false, error: { code: "not_found", message: `The test does not answer ${method}.` } });
        reply({ ok: true, result });
      } catch (error) {
        if (!isFailure(error)) throw error;
        reply({ ok: false, error });
      }
    });
  });
  await page.addInitScript((id) => {
    localStorage.setItem("zerohead.device_token", "tok-1");
    localStorage.setItem("zerohead.active_company_id", id);
  }, COMPANY.id);
  return computer;
}
