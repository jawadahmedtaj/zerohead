import { useCallback, useEffect, useRef, useState } from "react";
import { useOperatorApplyPlan, useOperatorPromote } from "../../api/hooks";
import { useApi } from "../../api/provider";
import { hasOperator } from "../../api/serverInfo";
import type {
  CompanyId,
  OperatorCompletedEvent,
  OperatorDeltaEvent,
  OperatorFailedEvent,
  StandaloneChatSummary,
  UiBlockId,
  UiBlockRecord,
  UiBlocksResolveResult,
} from "../../api/types";
import { formatErrorMessage } from "../../lib/errors";
import { MAX_OPERATOR_TURNS } from "../../lib/operator";

export type OperatorTurnStatus = "streaming" | "completed" | "failed" | "cancelled";

export interface OperatorTurn {
  localId: string;
  turnId: string | null;
  prompt: string;
  text: string;
  blocks: UiBlockRecord[];
  status: OperatorTurnStatus;
  error: string | null;
}

type BufferedOperatorEvent =
  | { kind: "delta"; data: OperatorDeltaEvent }
  | { kind: "completed"; data: OperatorCompletedEvent }
  | { kind: "failed"; data: OperatorFailedEvent };

interface ActiveTurnRef {
  sessionId: string;
  turnId: string;
  companyId: CompanyId;
  localId: string;
}

interface PendingAskRef {
  companyId: CompanyId;
  expectedSessionId: string | null;
  localId: string;
  cancelRequested: boolean;
}

export interface OperatorSessionState {
  sessionId: string | null;
  turns: OperatorTurn[];
  turnsUsed: number;
  maxTurns: number;
  isStreaming: boolean;
  isCancelling: boolean;
  isPromoting: boolean;
  promotedChatId: string | null;
  promoteError: string | null;
  sessionExpiredNotice: string | null;
  canAskMore: boolean;
  canPromote: boolean;
  ask: (prompt: string) => Promise<void>;
  cancel: () => Promise<void>;
  reset: () => void;
  applyPlan: (params: {
    blockId: UiBlockId;
    selectedOpIndices: number[];
    forceOnDrift: boolean;
  }) => Promise<UiBlocksResolveResult>;
  dismissPlan: (blockId: UiBlockId) => void;
  promote: () => Promise<StandaloneChatSummary | null>;
}

/**
 * Manages a single connection-scoped, company-scoped ephemeral Operator drawer session.
 * Handles out-of-order early events, strict session/turn/company filtering, cancellation,
 * up to 6 turns, plan application with local state updates, promotion, and safe resets
 * across company or connection changes.
 */
export function useOperatorSession(companyId: CompanyId | null): OperatorSessionState {
  const { client, connection } = useApi();
  const applyPlanMutation = useOperatorApplyPlan();
  const promoteMutation = useOperatorPromote();

  const [sessionId, setSessionId] = useState<string | null>(null);
  const [turns, setTurns] = useState<OperatorTurn[]>([]);
  const [turnsUsed, setTurnsUsed] = useState(0);
  const [isCancelling, setIsCancelling] = useState(false);
  const [promotedChatId, setPromotedChatId] = useState<string | null>(null);
  const [promoteError, setPromoteError] = useState<string | null>(null);
  const [sessionExpiredNotice, setSessionExpiredNotice] = useState<string | null>(null);

  const sessionIdRef = useRef<string | null>(null);
  const turnsUsedRef = useRef(0);
  const promotedChatIdRef = useRef<string | null>(null);
  const promotingRef = useRef(false);
  const sessionExpiredRef = useRef(false);
  const companyIdRef = useRef<CompanyId | null>(companyId);
  const activeTurnRef = useRef<ActiveTurnRef | null>(null);
  const pendingAskRef = useRef<PendingAskRef | null>(null);
  const earlyEventsRef = useRef<Map<string, BufferedOperatorEvent[]>>(new Map());
  const genRef = useRef(0);
  const localSeqRef = useRef(0);
  const prevConnectedRef = useRef(connection.state === "connected");

  sessionIdRef.current = sessionId;
  turnsUsedRef.current = turnsUsed;
  promotedChatIdRef.current = promotedChatId;
  companyIdRef.current = companyId;

  const isStreaming = turns.some((t) => t.status === "streaming");

  const applyEventToTurn = useCallback(
    (localId: string, event: BufferedOperatorEvent) => {
      if (event.kind === "delta") {
        setTurns((prev) =>
          prev.map((t) =>
            t.localId === localId && t.status === "streaming"
              ? { ...t, text: t.text + event.data.text }
              : t,
          ),
        );
        return;
      }
      if (event.kind === "completed") {
        if (activeTurnRef.current?.localId === localId) {
          activeTurnRef.current = null;
        }
        setIsCancelling(false);
        setTurns((prev) =>
          prev.map((t) =>
            t.localId === localId
              ? {
                  ...t,
                  turnId: event.data.turn_id,
                  text: event.data.text,
                  blocks: event.data.blocks,
                  status: "completed",
                  error: null,
                }
              : t,
          ),
        );
        return;
      }
      if (activeTurnRef.current?.localId === localId) {
        activeTurnRef.current = null;
      }
      setIsCancelling(false);
      const cancelled = event.data.message.trim().toLowerCase() === "cancelled.";
      setTurns((prev) =>
        prev.map((t) =>
          t.localId === localId
            ? {
                ...t,
                turnId: event.data.turn_id,
                status: cancelled ? "cancelled" : "failed",
                error: cancelled ? null : event.data.message,
              }
            : t,
        ),
      );
    },
    [],
  );

  // Subscribe directly to the active WebSocket client's install events.
  useEffect(() => {
    const off = client.onInstallEvent((frame) => {
      if (
        frame.event !== "operator.delta" &&
        frame.event !== "operator.completed" &&
        frame.event !== "operator.failed"
      ) {
        return;
      }
      const currentCompany = companyIdRef.current;
      if (!currentCompany || frame.data.company_id !== currentCompany) return;

      const wrapped: BufferedOperatorEvent =
        frame.event === "operator.delta"
          ? { kind: "delta", data: frame.data }
          : frame.event === "operator.completed"
            ? { kind: "completed", data: frame.data }
            : { kind: "failed", data: frame.data };

      const active = activeTurnRef.current;
      if (active) {
        if (
          active.companyId === frame.data.company_id &&
          active.sessionId === frame.data.session_id &&
          active.turnId === frame.data.turn_id
        ) {
          applyEventToTurn(active.localId, wrapped);
        }
        return;
      }

      // Buffer early events that arrive before the `operator.ask` RPC response resolves.
      const pending = pendingAskRef.current;
      if (
        pending &&
        pending.companyId === frame.data.company_id &&
        (pending.expectedSessionId === null ||
          pending.expectedSessionId === frame.data.session_id)
      ) {
        const key = `${frame.data.session_id}:${frame.data.turn_id}`;
        const list = earlyEventsRef.current.get(key) ?? [];
        list.push(wrapped);
        earlyEventsRef.current.set(key, list);
      }
    });
    return off;
  }, [client, applyEventToTurn]);

  const cancelBestEffort = useCallback(
    (targetClient: typeof client, active: ActiveTurnRef | null) => {
      if (!active) return;
      void targetClient
        .rpc("operator.cancel", {
          session_id: active.sessionId,
          turn_id: active.turnId,
        })
        .catch(() => {});
    },
    [],
  );

  const reset = useCallback(() => {
    const active = activeTurnRef.current;
    genRef.current += 1;
    activeTurnRef.current = null;
    pendingAskRef.current = null;
    earlyEventsRef.current.clear();
    sessionIdRef.current = null;
    turnsUsedRef.current = 0;
    promotedChatIdRef.current = null;
    promotingRef.current = false;
    sessionExpiredRef.current = false;
    setSessionId(null);
    setTurns([]);
    setTurnsUsed(0);
    setIsCancelling(false);
    setPromotedChatId(null);
    setPromoteError(null);
    setSessionExpiredNotice(null);
    cancelBestEffort(client, active);
  }, [client, cancelBestEffort]);

  // Reset completely when switching companies or computers/clients.
  useEffect(() => {
    const boundClient = client;
    return () => {
      const active = activeTurnRef.current;
      genRef.current += 1;
      activeTurnRef.current = null;
      pendingAskRef.current = null;
      earlyEventsRef.current.clear();
      sessionIdRef.current = null;
      turnsUsedRef.current = 0;
      promotedChatIdRef.current = null;
      promotingRef.current = false;
      sessionExpiredRef.current = false;
      setSessionId(null);
      setTurns([]);
      setTurnsUsed(0);
      setIsCancelling(false);
      setPromotedChatId(null);
      setPromoteError(null);
      setSessionExpiredNotice(null);
      cancelBestEffort(boundClient, active);
    };
  }, [companyId, client, cancelBestEffort]);

  // Connection-scoped sessions and active plans expire immediately if the WebSocket drops.
  useEffect(() => {
    const isNowConnected = connection.state === "connected";
    if (prevConnectedRef.current && !isNowConnected) {
      const active = activeTurnRef.current;
      const pending = pendingAskRef.current;
      const hadSession =
        Boolean(active) ||
        Boolean(pending) ||
        sessionIdRef.current !== null ||
        turnsUsedRef.current > 0;
      if (hadSession) {
        genRef.current += 1;
        const failedLocalId = active?.localId ?? pending?.localId ?? null;
        activeTurnRef.current = null;
        pendingAskRef.current = null;
        earlyEventsRef.current.clear();
        sessionIdRef.current = null;
        turnsUsedRef.current = 0;
        promotedChatIdRef.current = null;
        promotingRef.current = false;
        sessionExpiredRef.current = true;
        setSessionId(null);
        setTurnsUsed(0);
        setIsCancelling(false);
        setPromotedChatId(null);
        setPromoteError(null);
        setSessionExpiredNotice(
          "Connection lost. The previous operator session and any unapplied plans expired. Reconnect to start a fresh conversation.",
        );
        const expiredAt = Date.now();
        setTurns((prev) =>
          prev.map((t) => ({
            ...t,
            blocks: t.blocks.map((block) =>
              block.status === "active"
                ? { ...block, status: "expired", resolved_at: expiredAt }
                : block,
            ),
            ...(t.localId === failedLocalId && t.status === "streaming"
              ? {
                  status: "failed" as const,
                  error:
                    "Connection lost. This session expired; reconnect to start a fresh conversation.",
                }
              : {}),
          })),
        );
      }
    }
    prevConnectedRef.current = isNowConnected;
  }, [connection.state]);

  const ask = useCallback(
    async (rawPrompt: string) => {
      const prompt = rawPrompt.trim();
      if (!prompt || !companyId) return;
      if (!hasOperator(connection.server)) return;
      if (connection.state !== "connected") return;
      if (
        activeTurnRef.current ||
        pendingAskRef.current ||
        promotingRef.current ||
        promoteMutation.isPending
      ) {
        return;
      }

      // Starting a question after a disconnect/expiry begins a clean fresh conversation.
      const startingFreshAfterExpiry = sessionExpiredRef.current;
      if (!startingFreshAfterExpiry) {
        if (turnsUsedRef.current >= MAX_OPERATOR_TURNS || promotedChatIdRef.current) return;
      }

      const gen = genRef.current;
      const expectedSessionId = startingFreshAfterExpiry ? null : sessionIdRef.current;
      localSeqRef.current += 1;
      const localId = `op-local-${localSeqRef.current}`;

      sessionExpiredRef.current = false;
      setSessionExpiredNotice(null);
      setPromoteError(null);
      setIsCancelling(false);
      earlyEventsRef.current.clear();
      pendingAskRef.current = {
        companyId,
        expectedSessionId,
        localId,
        cancelRequested: false,
      };
      const nextTurn: OperatorTurn = {
        localId,
        turnId: null,
        prompt,
        text: "",
        blocks: [],
        status: "streaming",
        error: null,
      };
      setTurns((prev) => (startingFreshAfterExpiry ? [nextTurn] : [...prev, nextTurn]));

      try {
        const res = await client.rpc("operator.ask", {
          ...(expectedSessionId ? { session_id: expectedSessionId } : {}),
          company_id: companyId,
          prompt,
        });
        if (gen !== genRef.current) {
          cancelBestEffort(client, {
            sessionId: res.session_id,
            turnId: res.turn_id,
            companyId,
            localId,
          });
          return;
        }
        const pending = pendingAskRef.current;
        pendingAskRef.current = null;

        sessionIdRef.current = res.session_id;
        setSessionId(res.session_id);
        turnsUsedRef.current += 1;
        setTurnsUsed(turnsUsedRef.current);

        const active: ActiveTurnRef = {
          sessionId: res.session_id,
          turnId: res.turn_id,
          companyId,
          localId,
        };
        activeTurnRef.current = active;
        setTurns((prev) =>
          prev.map((t) => (t.localId === localId ? { ...t, turnId: res.turn_id } : t)),
        );

        // Replay any early events that arrived before `operator.ask` resolved.
        const key = `${res.session_id}:${res.turn_id}`;
        const buffered = earlyEventsRef.current.get(key) ?? [];
        earlyEventsRef.current.clear();
        for (const ev of buffered) {
          applyEventToTurn(localId, ev);
        }

        // Honor a Stop click that happened while `operator.ask` was still in flight.
        if (pending?.cancelRequested && activeTurnRef.current?.localId === localId) {
          setIsCancelling(true);
          void client
            .rpc("operator.cancel", {
              session_id: res.session_id,
              turn_id: res.turn_id,
            })
            .catch(() => {
              if (gen === genRef.current) setIsCancelling(false);
            });
        }
      } catch (err) {
        if (gen !== genRef.current) return;
        pendingAskRef.current = null;
        earlyEventsRef.current.clear();
        setIsCancelling(false);
        const message = formatErrorMessage(err, "Could not start the operator turn.");
        setTurns((prev) =>
          prev.map((t) =>
            t.localId === localId ? { ...t, status: "failed", error: message } : t,
          ),
        );
      }
    },
    [
      companyId,
      connection.server,
      connection.state,
      client,
      promoteMutation.isPending,
      applyEventToTurn,
      cancelBestEffort,
    ],
  );

  const cancel = useCallback(async () => {
    if (isCancelling) return;
    if (pendingAskRef.current) {
      pendingAskRef.current.cancelRequested = true;
      setIsCancelling(true);
      return;
    }
    const active = activeTurnRef.current;
    if (!active) return;
    setIsCancelling(true);
    try {
      await client.rpc("operator.cancel", {
        session_id: active.sessionId,
        turn_id: active.turnId,
      });
    } catch {
      setIsCancelling(false);
    }
  }, [client, isCancelling]);

  const applyPlan = useCallback(
    async ({
      blockId,
      selectedOpIndices,
      forceOnDrift,
    }: {
      blockId: UiBlockId;
      selectedOpIndices: number[];
      forceOnDrift: boolean;
    }): Promise<UiBlocksResolveResult> => {
      if (!companyId) {
        throw new Error("Choose a company before applying a plan.");
      }
      const res = await applyPlanMutation.mutateAsync({
        company_id: companyId,
        plan_id: blockId,
        selected_op_indices: selectedOpIndices,
        ...(forceOnDrift ? { force_on_drift: true } : {}),
      });
      if (!res.drifted) {
        setTurns((prev) =>
          prev.map((turn) => ({
            ...turn,
            blocks: turn.blocks.map((block) => (block.id === blockId ? res.block : block)),
          })),
        );
      }
      return res;
    },
    [companyId, applyPlanMutation],
  );

  const dismissPlan = useCallback((blockId: UiBlockId) => {
    const resolvedAt = Date.now();
    setTurns((prev) =>
      prev.map((turn) => ({
        ...turn,
        blocks: turn.blocks.map((block) =>
          block.id === blockId && block.status === "active"
            ? {
                ...block,
                status: "dismissed",
                resolution: { action: "dismiss" },
                resolved_at: resolvedAt,
              }
            : block,
        ),
      })),
    );
  }, []);

  const promote = useCallback(async (): Promise<StandaloneChatSummary | null> => {
    const sid = sessionIdRef.current;
    if (
      !sid ||
      !companyId ||
      isStreaming ||
      promotingRef.current ||
      promoteMutation.isPending ||
      activeTurnRef.current ||
      pendingAskRef.current
    ) {
      return null;
    }
    promotingRef.current = true;
    setPromoteError(null);
    const gen = genRef.current;
    try {
      const chat = await promoteMutation.mutateAsync({
        session_id: sid,
        company_id: companyId,
      });
      if (gen !== genRef.current) return null;
      promotedChatIdRef.current = chat.id;
      setPromotedChatId(chat.id);
      return chat;
    } catch (err) {
      if (gen === genRef.current) {
        setPromoteError(formatErrorMessage(err, "Could not continue in Chat."));
      }
      return null;
    } finally {
      promotingRef.current = false;
    }
  }, [companyId, isStreaming, promoteMutation]);

  const hasCompletedTurn = turns.some((t) => t.status === "completed");
  const canAskMore =
    Boolean(companyId) &&
    connection.state === "connected" &&
    !isStreaming &&
    !promoteMutation.isPending &&
    (sessionExpiredNotice !== null || (turnsUsed < MAX_OPERATOR_TURNS && !promotedChatId));
  const canPromote =
    Boolean(companyId) &&
    Boolean(sessionId) &&
    connection.state === "connected" &&
    hasCompletedTurn &&
    !isStreaming &&
    !sessionExpiredNotice;

  return {
    sessionId,
    turns,
    turnsUsed,
    maxTurns: MAX_OPERATOR_TURNS,
    isStreaming,
    isCancelling,
    isPromoting: promoteMutation.isPending,
    promotedChatId,
    promoteError,
    sessionExpiredNotice,
    canAskMore,
    canPromote,
    ask,
    cancel,
    reset,
    applyPlan,
    dismissPlan,
    promote,
  };
}
