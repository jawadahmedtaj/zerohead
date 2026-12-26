import { useEffect, useMemo, useSyncExternalStore } from "react";
import { useSendToBot } from "../../api/botChats";
import { useApi } from "../../api/provider";
import type { ZeroheadClient } from "../../api/ws";
import { abortAttachmentUpload, stageTaskAttachment } from "../attachmentUpload";
import { Drafts, type Draft } from "./drafts";
import { onForget } from "./forget";
import { Outbox, type OutMessage } from "./outbox";

/* The drafts and the outbox of this browser, for the screens. */

const storage = () => {
  try {
    return globalThis.localStorage ?? null;
  } catch {
    return null;
  }
};

let allDrafts: Drafts | undefined;
export const drafts = () => (allDrafts ??= new Drafts(storage()));

/** One for each connection, so a message never goes to another computer than it was written for. */
let outboxes = new WeakMap<ZeroheadClient, Outbox>();
let latestOutbox: Outbox | undefined;

/** Files that were added and not sent, for coming back to a conversation. A reload loses them. */
export const heldFiles = new Map<string, File[]>();

onForget(() => {
  allDrafts?.drop();
  latestOutbox?.drop();
  forgetStores();
});

/** For tests: as after a reload. */
export function forgetStores() {
  allDrafts = undefined;
  outboxes = new WeakMap();
  heldFiles.clear();
}

export function useDraft(chat: string): Draft {
  const store = drafts();
  return useSyncExternalStore(store.subscribe, () => store.get(chat));
}

/** The conversations of this company that hold a draft, by task. It changes only when one comes or goes. */
export function useHeldDrafts(prefix: string): ReadonlySet<string> {
  const store = drafts();
  const held = useSyncExternalStore(store.subscribe, store.heldKeys);
  return useMemo(
    () => new Set([...held].filter((key) => key.startsWith(prefix)).map((key) => key.slice(prefix.length))),
    [held, prefix],
  );
}

/** The messages on their way. It goes on when the screen is left, and waits for the connection. */
export function useOutbox(): Outbox {
  const { client, connection, activeRemoteId } = useApi();
  const { mutateAsync } = useSendToBot();
  const outbox = useMemo(() => {
    const ports = {
      send: mutateAsync,
      stage: (message: OutMessage, file: File, progress: (bytes: number) => void, signal: AbortSignal) =>
        stageTaskAttachment({ client, companyId: message.company_id, file, signal, onProgress: progress }),
      unstage: (id: string) => void abortAttachmentUpload(client, id),
      connected: () => client.getSnapshot().state === "connected",
    };
    const known = outboxes.get(client);
    if (known) {
      known.use(ports);
      return known;
    }
    const made = new Outbox(ports, storage(), activeRemoteId ?? "local");
    outboxes.set(client, made);
    latestOutbox = made;
    return made;
  }, [activeRemoteId, client, mutateAsync]);
  const connected = connection.state === "connected";
  useEffect(() => {
    if (connected) outbox.resume();
  }, [connected, outbox]);
  return outbox;
}

export function useOutMessages(outbox: Outbox, chat: string): readonly OutMessage[] {
  const all = useSyncExternalStore(outbox.subscribe, outbox.all);
  return useMemo(() => all.filter((message) => message.chat === chat), [all, chat]);
}

/** Whether something is written there. It changes with the first letter and not with each. */
export function useWriting(chat: string): boolean {
  const store = drafts();
  return useSyncExternalStore(store.subscribe, () => store.get(chat).text.trim() !== "");
}
