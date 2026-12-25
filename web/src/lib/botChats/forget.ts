/*
 * The owner's unsent words are kept in the browser. This takes them out of it, for a sign-out: the
 * next person at a shared browser must not find them. It needs nothing else, so any screen can call it.
 */

export const DRAFT_PREFIX = "zerohead.bot_draft.";
export const OUTBOX_PREFIX = "zerohead.bot_outbox.";

const listeners = new Set<() => void>();
/** For what is kept in memory too. */
export function onForget(forget: () => void): void {
  listeners.add(forget);
}

export function forgetBotChats(): void {
  // First what is in memory: it would write itself back.
  listeners.forEach((forget) => forget());
  try {
    for (const key of Object.keys(localStorage)) {
      if (key.startsWith(DRAFT_PREFIX) || key.startsWith(OUTBOX_PREFIX)) localStorage.removeItem(key);
    }
  } catch {
    // Storage that is switched off holds nothing.
  }
}
