import { onForget } from "./forget";

/*
 * What the owner sees of Chats while he is in Workspace or in another chat, for the way back. It
 * lasts as long as the page: a reload starts at the newest message again.
 */

/** The first entry in view and how far under the top it stood. `null`: he was at the end. */
export type ReadPlace = { seq: number; top: number } | null;

const places = new Map<string, ReadPlace>();

export interface KeptPlace {
  /** Where to begin, or undefined to begin as a chat that is opened. */
  begin: ReadPlace | undefined;
  note: (place: ReadPlace) => void;
}

/** `back`: he comes back to the chat, and did not open it anew. */
export function keptPlace(chat: string, back: boolean): KeptPlace {
  return { begin: back ? places.get(chat) : undefined, note: (place) => places.set(chat, place) };
}

export const wasRead = (chat: string): boolean => places.has(chat);

/** The list: which bots show all their threads, and how far it was scrolled. */
export interface KeptList {
  open: readonly string[];
  top: number;
}
const lists = new Map<string, KeptList>();
export const keptList = (company: string): KeptList => lists.get(company) ?? { open: [], top: 0 };
export const keepList = (company: string, change: Partial<KeptList>): void => {
  lists.set(company, { ...keptList(company), ...change });
};

onForget(() => {
  places.clear();
  lists.clear();
});
