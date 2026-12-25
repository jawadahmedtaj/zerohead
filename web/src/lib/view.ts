import { useSyncExternalStore } from "react";
import { readStorage, writeStorage } from "../api/storage";
import { isChatsPath } from "./botChats/address";

/**
 * Chats and Workspace, two views of the same company (`plan/51` §3). The choice is kept in this
 * browser like the theme, and decides only where the app starts. Every address works in both, so
 * the address and not the choice says which view is on the screen.
 */
export type ViewChoice = "chats" | "workspace";

export const VIEW_KEY = "zerohead.view";
const PLACES_KEY = "zerohead.view_places";

const read = (): ViewChoice => (readStorage(VIEW_KEY) === "chats" ? "chats" : "workspace");

let chosen: ViewChoice | null = null;
const listeners = new Set<() => void>();

export function storedView(): ViewChoice {
  return (chosen ??= read());
}

export function setView(view: ViewChoice): void {
  // Kept here too, for a browser that refuses to store anything.
  chosen = view;
  writeStorage(VIEW_KEY, view === "chats" ? view : null);
  listeners.forEach((listener) => listener());
}

function subscribe(listener: () => void): () => void {
  // Another window of this browser chose.
  const stored = (event: StorageEvent) => {
    if (event.key !== VIEW_KEY && event.key !== null) return;
    chosen = read();
    listener();
  };
  listeners.add(listener);
  window.addEventListener("storage", stored);
  return () => {
    listeners.delete(listener);
    window.removeEventListener("storage", stored);
  };
}

/** The saved choice, for Settings. */
export function useViewChoice(): ViewChoice {
  return useSyncExternalStore(subscribe, storedView);
}

/** The view an address is in. */
export const viewOf = (pathname: string): ViewChoice => (isChatsPath(pathname) ? "chats" : "workspace");

/* ---- Where he was in each view, in this window ---- */

type Places = Partial<Record<ViewChoice, { owner: string; path: string }>>;
let places: Places | null = null;

function readPlaces(): Places {
  try {
    return (JSON.parse(sessionStorage.getItem(PLACES_KEY) ?? "null") as Places | null) ?? {};
  } catch {
    return {};
  }
}

/** `owner` is the computer and company the address belongs to. */
export function rememberPlace(owner: string, path: string): void {
  places = { ...(places ?? readPlaces()), [viewOf(path.split(/[?#]/)[0]!)]: { owner, path } };
  try {
    sessionStorage.setItem(PLACES_KEY, JSON.stringify(places));
  } catch {
    // Then it lasts as long as the page.
  }
}

/** Where to go in that view: the last place there of the same company, or its first screen. */
export function placeIn(view: ViewChoice, owner: string): string {
  const place = (places ??= readPlaces())[view];
  return place?.owner === owner ? place.path : view === "chats" ? "/chats" : "/";
}

/** For tests: as in a new window. */
export function forgetViews(): void {
  chosen = null;
  places = null;
}
