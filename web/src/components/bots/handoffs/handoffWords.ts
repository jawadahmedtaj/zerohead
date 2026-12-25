import type { LineTone } from "../botList";
import { costWords, pointWords, secondsWords } from "../chatWords";
import type {
  AskedAbove,
  AskedAct,
  AskedPlace,
  AskedRow,
  AskedView,
  AskedWait,
  OutsideAction,
  QuestionAnswer,
  ReturnedRow,
  Settled,
} from "./handoffTypes";

/* The words, the colour and the buttons of bots that ask each other: no element, no state. */

export const idOf = (row: Pick<AskedRow, "id" | "task_id">): string => row.id ?? row.task_id ?? "";

/** "Ada", "Ada and Bo", "Ada, Bo and Cy". */
export function namesWords(names: readonly string[]): string {
  return names.length < 2 ? (names[0] ?? "") : `${names.slice(0, -1).join(", ")} and ${names.at(-1)}`;
}

const sentence = (text: string) => (/[.!?…]$/.test(text.trim()) ? text.trim() : `${text.trim()}.`);

export interface AskedButton {
  word: string;
  act?: AskedAct;
  place?: AskedPlace;
}

export interface AskedLine {
  /** "asked", "wants to ask" or "wanted to ask", between the two names. */
  verb: string;
  words: string;
  tone: LineTone;
  /** It has not ended yet. */
  live: boolean;
  /** A second sentence under it. */
  more?: string;
  /** What gets it going again. */
  button?: AskedButton;
  stop: boolean;
}

interface WaitWords {
  words: string;
  tone: LineTone;
  button?: AskedButton;
}

function waitWords(wait: AskedWait, bot: string, id: string, now: number): WaitWords {
  const needs = (words: string, button?: AskedButton): WaitWords => ({ words, tone: "needs", button });
  const still = (words: string, button?: AskedButton): WaitWords => ({ words, tone: "still", button });
  switch (wait.for) {
    case "turn":
      return still(`Waiting: ${bot} does other work first. It starts by itself.`);
    case "room":
      return still("Waiting: this computer already does as much at once as you allow. It starts by itself.", {
        word: "Change the limit",
        place: { to: "run_limit" },
      });
    case "usage":
      return still(
        wait.resets_at
          ? `${wait.tool} has no usage left until ${pointWords(wait.resets_at, now)}. It goes on by itself then.`
          : `${wait.tool} has no usage left for now. It goes on by itself when there is some again.`,
      );
    case "budget":
      return needs(`${wait.whose ?? `${bot}’s monthly budget`} is used up. The work is kept and goes on when there is room.`, {
        word: "Raise budget",
        act: { do: "raise_budget", id },
      });
    case "limit":
      return needs(
        `The bots worked ${wait.runs} times on your message, which is the limit. Continue allows ${wait.more ?? wait.runs} more.`,
        { word: "Continue", act: { do: "continue", id } },
      );
    case "tool":
      return needs(`${wait.tool} is not connected, so ${bot} can’t work.`, {
        word: "Open Agent tools",
        place: { to: "agent_tools" },
      });
    case "paused":
      return still(`${bot} is paused. It goes on once you resume ${bot}.`, {
        word: "Resume",
        act: { do: "resume", id },
      });
    case "all_paused":
      return still("You paused bots that ask each other. This is kept until you turn it on again.", {
        word: "Open the setting",
        place: { to: "handoff_settings" },
      });
    // The request has its own card, in this chat and in what **Open** shows. The line only names it.
    case "yes":
      return needs("Waiting for your yes");
    case "approval":
      return needs(wait.what ? `Waiting on you: ${wait.what}` : "Waiting for your approval");
    case "question":
      return needs(wait.what ? `${bot} asks you: ${wait.what}` : `${bot} asks you something`);
    case "browser":
      return needs(wait.what ? `${bot} needs you in the browser: ${wait.what}` : `${bot} needs you in the browser`);
    case "action":
      return needs(wait.what ? `${bot} needs you: ${wait.what}` : `${bot} needs you`);
    case "other":
      return (wait.needs_you ? needs : still)(wait.words, wait.button);
  }
}

/** The line under "Ada asked Bo: …" (plan 51 §5), in every state it can have. */
export function askedLine(row: AskedRow, asker: string, now: number): AskedLine {
  const { bot, detail } = row;
  const seconds = row.seconds ?? (row.since === undefined ? undefined : Math.max(0, Math.round((now - row.since) / 1000)));
  const time = seconds === undefined ? "" : secondsWords(seconds);
  const wait = row.wait ? waitWords(row.wait, bot, idOf(row), now) : null;
  const live = (words: string, tone: LineTone): AskedLine => ({
    verb: "asked",
    words,
    tone,
    live: true,
    stop: true,
    ...(row.late ? { more: "This takes more than 24 hours already. You can leave it or stop it." } : {}),
    ...wait,
  });
  const ended = (words: string, verb = "asked"): AskedLine => {
    const cost = costWords(row);
    return {
      verb,
      words: cost ? `${words.replace(/\.$/, "")} · ${cost}` : words,
      tone: "still",
      live: false,
      stop: false,
      ...(row.reopened ? { more: `Its task was opened again later. ${asker} is not told.` } : {}),
      ...(row.result_held
        ? {
            more: `You paused bots that ask each other, so ${asker} gets this when you turn it on again.`,
            button: { word: "Open the setting", place: { to: "handoff_settings" as const } },
          }
        : {}),
    };
  };
  const and = (words: string) => (detail ? `${words}: ${detail}` : words);

  switch (row.state) {
    case "asking":
      // Nothing was started, so there is nothing to stop: No in the question ends it.
      return { ...live("Waiting for your yes", "needs"), verb: "wants to ask", stop: false };
    case "waiting":
      return live(detail ? `Waiting: ${detail}` : "Waiting for its turn. It starts by itself.", "still");
    case "working":
      return live(and(time ? `Working, ${time}` : "Working"), "working");
    case "needs":
      return live(and("Waiting on you"), "needs");
    case "held":
      return live(and("Held"), "needs");
    case "review":
      return live(and("In review, waiting on you"), "needs");
    case "done":
      if (row.reply === "advice") return ended(time ? `Gave advice in ${time}` : "Gave advice");
      return ended(`${time ? `Finished in ${time}` : "Finished"}${row.reply === "none" ? `. ${asker} wanted no answer.` : ""}`);
    case "failed":
      return ended(and(time ? `Failed after ${time}` : "Failed"));
    case "stopped":
      return ended(`${row.stopped_by ?? "You"} stopped this${time ? ` after ${time}` : ""}`);
    case "refused":
      return ended(`You said no, so ${bot} was not asked`, "wanted to ask");
    case "archived":
      return ended(`${bot} was archived, so this ended without a result`);
    case "deleted":
      return ended(`${bot} was deleted, so this ended without a result`);
  }
}

/** "1 waits on you · 2 working · 1 finished", over a group. */
export function groupWords(rows: readonly AskedRow[], asker: string, now: number): string {
  const lines = rows.map((row) => askedLine(row, asker, now));
  const count = (is: (line: AskedLine, i: number) => boolean) => lines.filter(is).length;
  const needs = count((line) => line.live && line.tone === "needs");
  const working = count((line) => line.tone === "working");
  const waiting = count((line) => line.live && line.tone === "still");
  const finished = count((_, i) => rows[i]!.state === "done");
  const without = rows.length - needs - working - waiting - finished;
  return [
    needs && `${needs} ${needs === 1 ? "waits" : "wait"} on you`,
    working && `${working} working`,
    waiting && `${waiting} waiting`,
    finished && `${finished} finished`,
    without && `${without} without a result`,
  ]
    .filter(Boolean)
    .join(" · ");
}

/** What the asking bot does with the results of a group. Null: nothing is left to say. */
export function groupNote(rows: readonly AskedRow[], asker: string, now: number): string | null {
  const wanted = rows.filter((row) => row.reply !== "none" && row.state !== "refused");
  if (wanted.length < 2 || !wanted.some((row) => askedLine(row, asker, now).live)) return null;
  return `${asker} gets the results together and answers once.`;
}

/** "Bo finished:", before what came back. */
export function returnedWords(row: ReturnedRow): { lead: string; note: string } {
  const lead = {
    done: row.reply === "advice" ? "gave advice" : "finished",
    failed: "failed",
    stopped: "was stopped",
    archived: "was archived",
    deleted: "was deleted",
  }[row.ended];
  const cost = costWords(row);
  return { lead: `${lead}${row.body.trim() ? ":" : row.ended === "done" ? "." : ". There is no result."}`, note: cost ?? "" };
}

/** What it cost, when that is a question already. It is never $0 when it is not known. */
export function detailCost(view: AskedView, live: boolean): string | null {
  const cost = costWords(view);
  if (cost) return live && view.cost_e7 ? `${cost} so far` : live ? null : cost;
  return live || view.cost_e7 !== undefined || ["refused", "asking"].includes(view.state) ? null : "Price not known";
}

export function aboveWords({ by, bot }: AskedAbove): string {
  switch (by.is) {
    case "owner":
      return `You asked ${bot}`;
    case "bot":
      return `${by.name} asked ${bot}`;
    case "routine":
      return `The routine “${by.title}” gave ${bot} the work`;
    case "trigger":
      return `The trigger “${by.title}” gave ${bot} the work`;
    case "other":
      return `${bot} worked by itself`;
  }
}

function placed(words: string, settled: Settled<string>, now: number): string {
  const where = settled.where ? ` in ${settled.where}` : "";
  return `${words}${where}${settled.at === undefined ? "" : `, ${pointWords(settled.at, now)}`}.`;
}

/** What the question became, and where it was answered when that was not here. */
export function questionSettled(
  settled: Settled<QuestionAnswer | "ended">,
  asker: string,
  bot: string,
  now: number,
): string {
  switch (settled.answer) {
    case "once":
      return placed(`You let ${asker} ask ${bot} this once`, settled, now);
    case "always":
      return placed(`You let ${asker} always ask ${bot}`, settled, now);
    case "no":
      return placed(`You said no, so ${asker} did not ask ${bot}`, settled, now);
    case "ended":
      return `${asker} no longer asks ${bot}. The question ended without an answer.`;
  }
}

export function outsideSettled(settled: Settled<"approved" | "rejected" | "ended">, now: number): string {
  switch (settled.answer) {
    case "approved":
      return placed("You approved this", settled, now);
    case "rejected":
      return placed("You said no to this", settled, now);
    case "ended":
      return "The work ended, so this was not sent.";
  }
}

/** "Bo, for Ada", and for more bots "Cy, for Bo, who works for Ada". */
export function outsideAsker({ bot, for: above }: Pick<OutsideAction, "bot" | "for">): string {
  const [first, ...rest] = above;
  if (!first) return bot;
  return [`${bot}, for ${first}`, ...rest.map((name) => `who works for ${name}`)].join(", ");
}

export const outsideTask = ({ task, task_number }: Pick<OutsideAction, "task" | "task_number">) =>
  task_number ? `Task ${task_number}, ${task}` : task;

/** What stops together with the work that is stopped. */
export interface StopReach {
  bot: string;
  asker: string;
  /** The bots it asked, and those they asked. */
  below: readonly string[];
  /** Questions and approvals of theirs that are still open. */
  requests: number;
  /** Something outside was approved already, so it may be done. */
  approved?: boolean;
}

export function stopWords({ bot, asker, below, requests, approved }: StopReach): string {
  const several = below.length > 1;
  return [
    below.length > 0 &&
      `${bot} asked ${namesWords(below)} for help, and ${several ? "their work" : "that work"} stops too.`,
    requests > 0 &&
      (requests === 1
        ? "What waits for your answer is closed, and nothing is sent."
        : `The ${requests} things that wait for your answer are closed, and nothing is sent.`),
    approved && "Something you approved may already be done.",
    `What ${below.length > 0 ? "they have" : `${bot} has`} so far is kept. ${asker} is told that it was stopped.`,
  ]
    .filter(Boolean)
    .join(" ");
}

export const limitWords = (bot: string, others: readonly string[], runs: number) =>
  sentence(
    `${others.length > 0 ? `${namesWords([bot, ...others])} worked ${runs} times together` : `${bot} worked ${runs} times`} on your message, which is the limit`,
  );
