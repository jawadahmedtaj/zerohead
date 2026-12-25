import { useEffect, useMemo, useRef, useState } from "react";
import { useLiveReply } from "../../api/botChats";
import type { BotEntry, BotRun, CompanyId, RunId, RunLogEntry, TaskId } from "../../api/types";
import { liveReply, newestWords, type LiveReply } from "../../lib/botChats/live";

/** How long the words stay when the computer sends no finished entry for them. */
const HOLD_MS = 5_000;

/** The whole reply is drawn again each time, so a long one is drawn less often. */
export const paceOf = (chars: number) => Math.min(600, 90 + Math.floor(chars / 80));

/**
 * Listens to the reply being written and hands its words over a few times a second. They come much
 * faster, and this is a component of its own so that each piece draws nothing else.
 */
export function LiveWords({ companyId, taskId, runId, onWords }: {
  companyId: CompanyId;
  taskId: TaskId;
  runId: RunId;
  onWords: (words: { run: RunId; text: string }) => void;
}) {
  const text = useLiveReply(companyId, taskId, runId);
  const latest = useRef({ text, onWords });
  latest.current = { text, onWords };
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  const started = useRef(false);
  useEffect(() => {
    if (!text || timer.current !== undefined) return;
    timer.current = setTimeout(() => {
      timer.current = undefined;
      latest.current.onWords({ run: runId, text: latest.current.text });
    }, started.current ? paceOf(text.length) : 0);
    started.current = true;
  }, [runId, text]);
  useEffect(
    () => () => {
      clearTimeout(timer.current);
      timer.current = undefined;
    },
    [],
  );
  return null;
}

export type Live = LiveReply & { run: RunId; at: number };

/**
 * The reply being written, from its run's log and, where the computer sends them, its words as they
 * come. They stay for a moment after the end, until the finished entry takes their place.
 */
export function useLive(on: boolean, { reply, log, wire, generation }: {
  reply?: BotRun;
  log?: readonly RunLogEntry[];
  wire?: readonly BotEntry[];
  generation?: number;
}) {
  const [streamed, onWords] = useState<{ run: RunId; text: string }>();
  const going = useMemo((): Live | null => {
    if (!reply) return null;
    const logged = liveReply(log, reply.adapter);
    const text = streamed?.run === reply.id ? newestWords(streamed.text, logged.text) : logged.text;
    return { ...logged, text, run: reply.id, at: reply.started_at ?? reply.created_at };
  }, [log, reply, streamed]);

  const last = useRef<{ live: Live; generation?: number } | null>(null);
  if (going) last.current = { live: going, generation };
  const [given, setGiven] = useState<RunId>();
  const kept = ((): Live | null => {
    const before = last.current;
    if (!on || going || !before?.live.text || before.generation !== generation) return null;
    const { live } = before;
    return live.run === given || wire?.some((entry) => entry.run?.id === live.run) ? null : live;
  })();
  useEffect(() => {
    if (!kept) return;
    const timer = setTimeout(() => setGiven(kept.run), HOLD_MS);
    return () => clearTimeout(timer);
  }, [kept]);
  return { live: going ?? kept, onWords };
}
