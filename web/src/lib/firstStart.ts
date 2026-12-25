import { useSyncExternalStore } from "react";
import type { Company, CompanyId, RemoteId } from "../api/types";
import { onForget } from "./botChats/forget";

/**
 * The first start (`plan/51` §3) makes a company and a bot with one press. What was typed, and how
 * far a press got, is kept for this window: a look at Agent tools loses nothing, and a start whose
 * second half was refused is finished by the next press instead of being made again.
 */
export interface FirstStart {
  name: string;
  what: string;
  company: string;
  /** The computer it was pressed on. */
  owner?: string;
  /** The company's name at the last press. Its answer may never have come. */
  tried?: string;
  /** The company it made. */
  company_id?: CompanyId;
}

const KEY = "zerohead.first_start";
const EMPTY: FirstStart = { name: "", what: "", company: "Personal" };

let state: FirstStart | null = null;
let busy = false;
const listeners = new Set<() => void>();

export function firstStart(): FirstStart {
  if (!state) {
    try {
      state = { ...EMPTY, ...(JSON.parse(sessionStorage.getItem(KEY) ?? "null") as FirstStart | null) };
    } catch {
      state = EMPTY;
    }
  }
  return state;
}

export function changeFirstStart(change: Partial<FirstStart>): void {
  state = { ...firstStart(), ...change };
  try {
    sessionStorage.setItem(KEY, JSON.stringify(state));
  } catch {
    // Then it lasts as long as the page.
  }
  listeners.forEach((listener) => listener());
}

/** While a press is at work the screen stays, though the company it made is there already. */
export function setStarting(next: boolean): void {
  busy = next;
  state = { ...firstStart() };
  listeners.forEach((listener) => listener());
}

/** It is done, or the owner goes on without a bot. */
export function endFirstStart(): void {
  state = null;
  busy = false;
  try {
    sessionStorage.removeItem(KEY);
  } catch {
    // Nothing was kept.
  }
  listeners.forEach((listener) => listener());
}
onForget(endFirstStart);

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export function useFirstStart(): FirstStart {
  return useSyncExternalStore(subscribe, firstStart);
}

export const computerKey = (remoteId: RemoteId | null): string => remoteId ?? "local";

/** Whether one is under way on this computer: at work, or with a company and no bot yet. */
export function startsHere(start: FirstStart, owner: string, companies: readonly Company[]): boolean {
  if (start.owner !== owner) return false;
  if (busy) return true;
  if (start.company_id) return companies.some((company) => company.id === start.company_id);
  // The company was made and the answer was lost.
  return start.tried !== undefined && companies.length === 1 && companies[0]!.name === start.tried;
}
