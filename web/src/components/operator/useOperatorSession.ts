import { useCallback, useEffect, useRef, useState } from "react";
import { useOperatorApplyPlan, useOperatorPromote } from "../../api/hooks";
import { useApi } from "../../api/provider";
import { hasChatParity, hasOperator } from "../../api/serverInfo";
import {
  isApiError,
  type CompanyId,
  type OperatorCompletedEvent,
  type OperatorDeltaEvent,
  type OperatorFailedEvent,
  type UiBlockId,
  type UiBlockRecord,
  type UiBlocksResolveResult,
} from "../../api/types";
import { chatPath } from "../../lib/botChats/address";
import { formatErrorMessage } from "../../lib/errors";
import { MAX_OPERATOR_TURNS } from "../../lib/operator";
import type { ActionProposalDraftState } from "../ui-blocks";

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
  abortController: AbortController;
}

const UNCERTAIN_APPLY_WARNING =
  "Connection lost or timed out while applying this plan. Selected changes may have been saved — check your company state before proceeding.";

function isUnsentCancelError(err: unknown): boolean {
  const msg = isApiError(err) ? err.message : err instanceof Error ? err.message : "";
  return /request cancelled before it was sent/i.test(msg);
}

function isUnsentRequestError(err: unknown): boolean {
  const msg = isApiError(err) ? err.message : err instanceof Error ? err.message : "";
  return (
    /request cancelled before it was sent/i.test(msg) ||
    /your request was not sent/i.test(msg)
  );
}

function isUncertainApplyError(err: unknown): boolean {
  if (isUnsentRequestError(err)) return false;
  if (isApiError(err)) {
    if (err.code !== "internal") return false;
    return (
      /your change may have been saved/i.test(err.message) ||
      /connection lost/i.test(err.message) ||
      /timed out/i.test(err.message) ||
      /disconnected from server/i.test(err.message)
    );
  }
  if (err instanceof Error) {
    return (
      /your change may have been saved/i.test(err.message) ||
      /connection lost/i.test(err.message) ||
      /timed out/i.test(err.message)
    );
  }
  return false;
}

function isSessionUnavailableError(err: unknown): boolean {
  if (isApiError(err)) {
    return (
      err.code === "conflict" &&
      /operator session or plan unavailable/i.test(err.message)
    );
  }
  if (err instanceof Error) {
    return /operator session or plan unavailable/i.test(err.message);
  }
  return false;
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
  getPlanState: (blockId: UiBlockId) => ActionProposalDraftState | undefined;
  setPlanSelection: (blockId: UiBlockId, selectedOpIndices: number[]) => void;
  /** From API level 77 it goes on in a thread with a bot, below that in Chat. */
  promotesToBot: boolean;
  /** Where it goes on. */
  promote: () => Promise<{ path: string } | null>;
}

/**
 * Manages a single connection-scoped, company-scoped ephemeral Operator drawer session.
 * Handles out-of-order early events, strict session/turn/company filtering, queued backpressure
 * withdrawal on Stop/Reset/company change/disconnect, up to 6 turns, persistent per-plan
 * selection/drift/pending state across drawer transitions, uncertain-apply warnings across every
 * expiry path, idle/config expiry conflicts, promotion, and safe resets across company/connection
 * changes.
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
  const [promotingToBot, setPromotingToBot] = useState(false);
  const [promoteError, setPromoteError] = useState<string | null>(null);
  const [sessionExpiredNotice, setSessionExpiredNotice] = useState<string | null>(null);
  const [planStates, setPlanStates] = useState<Record<UiBlockId, ActionProposalDraftState>>({});

  const sessionIdRef = useRef<string | null>(null);
  const turnsUsedRef = useRef(0);
  const promotedChatIdRef = useRef<string | null>(null);
  const promotingRef = useRef(false);
  const sessionExpiredRef = useRef(false);
  const companyIdRef = useRef<CompanyId | null>(companyId);
  const activeTurnRef = useRef<ActiveTurnRef | null>(null);
  const pendingAskRef = useRef<PendingAskRef | null>(null);
  const pendingApplyPlanIdsRef = useRef<Set<UiBlockId>>(new Set());
  const pendingApplyAbortsRef = useRef<Map<UiBlockId, AbortController>>(new Map());
  const pendingPromoteAbortRef = useRef<AbortController | null>(null);
  const uncertainApplyPlanIdsRef = useRef<Set<UiBlockId>>(new Set());
  const earlyEventsRef = useRef<Map<string, BufferedOperatorEvent[]>>(new Map());
  const genRef = useRef(0);
  const localSeqRef = useRef(0);
  const prevConnectedRef = useRef(connection.state === "connected");
  const connectedRef = useRef(connection.state === "connected");

  sessionIdRef.current = sessionId;
  turnsUsedRef.current = turnsUsed;
  promotedChatIdRef.current = promotedChatId;
  companyIdRef.current = companyId;
  connectedRef.current = connection.state === "connected";

  const promotesToBot = hasChatParity(connection.server);
  const isPromoting = promoteMutation.isPending || promotingToBot;
  const isStreaming = turns.some((t) => t.status === "streaming");

  const abortAllQueued = useCallback(() => {
    pendingAskRef.current?.abortController.abort();
    for (const controller of pendingApplyAbortsRef.current.values()) {
      controller.abort();
    }
    pendingApplyAbortsRef.current.clear();
    pendingPromoteAbortRef.current?.abort();
    pendingPromoteAbortRef.current = null;
  }, []);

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
        .rpc(
          "operator.cancel",
          {
            session_id: active.sessionId,
            turn_id: active.turnId,
          },
          { connectionScoped: true },
        )
        .catch(() => {});
    },
    [],
  );

  const expireSession = useCallback(
    (
      notice: string,
      options?: {
        failedLocalId?: string | null;
        failedMessage?: string;
        uncertainPlanIds?: ReadonlySet<UiBlockId>;
      },
    ) => {
      // Capture any active streaming turn before clearing refs so we can cancel it best-effort
      // on a live connection, and always preserve every previously-recorded uncertain apply warning
      // across any subsequent expiry path until explicit Reset or company/client change.
      const active = activeTurnRef.current;
      const preservedUncertain = new Set<UiBlockId>(uncertainApplyPlanIdsRef.current);
      if (options?.uncertainPlanIds) {
        for (const id of options.uncertainPlanIds) preservedUncertain.add(id);
      }

      genRef.current += 1;
      abortAllQueued();
      activeTurnRef.current = null;
      pendingAskRef.current = null;
      pendingApplyPlanIdsRef.current.clear();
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
      setSessionExpiredNotice(notice);

      if (preservedUncertain.size > 0) {
        uncertainApplyPlanIdsRef.current = preservedUncertain;
        setPlanStates((prev) => {
          const next: Record<UiBlockId, ActionProposalDraftState> = {};
          for (const planId of preservedUncertain) {
            next[planId] = {
              selectedIndices: prev[planId]?.selectedIndices,
              drift: null,
              pending: false,
              error: null,
              uncertainOutcome: prev[planId]?.uncertainOutcome ?? UNCERTAIN_APPLY_WARNING,
            };
          }
          return next;
        });
      } else {
        setPlanStates({});
      }

      const expiredAt = Date.now();
      const streamingError = options?.failedMessage ?? notice;
      setTurns((prev) =>
        prev.map((t) => ({
          ...t,
          blocks: t.blocks.map((block) => {
            if (block.status !== "active") return block;
            if (preservedUncertain.has(block.id)) return block;
            return { ...block, status: "expired", resolved_at: expiredAt };
          }),
          ...(t.status === "streaming"
            ? {
                status: "failed" as const,
                error: streamingError,
              }
            : {}),
        })),
      );

      if (active && connectedRef.current) {
        cancelBestEffort(client, active);
      }
    },
    [abortAllQueued, cancelBestEffort, client],
  );

  const reset = useCallback(() => {
    const active = activeTurnRef.current;
    genRef.current += 1;
    abortAllQueued();
    activeTurnRef.current = null;
    pendingAskRef.current = null;
    pendingApplyPlanIdsRef.current.clear();
    uncertainApplyPlanIdsRef.current.clear();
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
    setPlanStates({});
    cancelBestEffort(client, active);
  }, [client, cancelBestEffort, abortAllQueued]);

  // Reset completely when switching companies or computers/clients, withdrawing any unsent queued RPCs.
  useEffect(() => {
    const boundClient = client;
    return () => {
      const active = activeTurnRef.current;
      genRef.current += 1;
      abortAllQueued();
      activeTurnRef.current = null;
      pendingAskRef.current = null;
      pendingApplyPlanIdsRef.current.clear();
      uncertainApplyPlanIdsRef.current.clear();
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
      setPlanStates({});
      cancelBestEffort(boundClient, active);
    };
  }, [companyId, client, cancelBestEffort, abortAllQueued]);

  // Connection-scoped sessions and unapplied plans expire immediately if the WebSocket drops.
  // Any plan whose Apply RPC was sent and in flight (or rejected due to socket loss) retains an
  // explicit uncertain-outcome warning (regardless of whether ws.ts rejected before React's effect
  // ran), instead of collapsing to "Proposal expired", and is never auto-replayed.
  useEffect(() => {
    const isNowConnected = connection.state === "connected";
    if (prevConnectedRef.current && !isNowConnected) {
      const active = activeTurnRef.current;
      const pending = pendingAskRef.current;
      const allUncertain = new Set<UiBlockId>([
        ...pendingApplyPlanIdsRef.current,
        ...uncertainApplyPlanIdsRef.current,
      ]);
      const hadSession =
        Boolean(active) ||
        Boolean(pending) ||
        allUncertain.size > 0 ||
        sessionIdRef.current !== null ||
        turnsUsedRef.current > 0;
      if (hadSession) {
        const failedLocalId = active?.localId ?? pending?.localId ?? null;
        const notice =
          allUncertain.size > 0
            ? "Connection lost while applying a plan. Changes may have been saved — check your company state before proceeding. Other unapplied plans expired."
            : "Connection lost. The previous operator session and any unapplied plans expired. Reconnect to start a fresh conversation.";
        expireSession(notice, {
          failedLocalId,
          failedMessage:
            "Connection lost. This session expired; reconnect to start a fresh conversation.",
          uncertainPlanIds: allUncertain,
        });
      }
    }
    prevConnectedRef.current = isNowConnected;
  }, [connection.state, expireSession]);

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

      // Starting a question after a disconnect or server expiry begins a clean fresh conversation.
      const startingFreshAfterExpiry = sessionExpiredRef.current;
      if (!startingFreshAfterExpiry) {
        if (turnsUsedRef.current >= MAX_OPERATOR_TURNS || promotedChatIdRef.current) return;
      }

      const gen = genRef.current;
      const expectedSessionId = startingFreshAfterExpiry ? null : sessionIdRef.current;
      localSeqRef.current += 1;
      const localId = `op-local-${localSeqRef.current}`;
      const abortController = new AbortController();

      sessionExpiredRef.current = false;
      setSessionExpiredNotice(null);
      setPromoteError(null);
      setIsCancelling(false);
      if (startingFreshAfterExpiry) {
        uncertainApplyPlanIdsRef.current.clear();
        setPlanStates({});
      }
      earlyEventsRef.current.clear();
      pendingAskRef.current = {
        companyId,
        expectedSessionId,
        localId,
        cancelRequested: false,
        abortController,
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
        const res = await client.rpc(
          "operator.ask",
          {
            ...(expectedSessionId ? { session_id: expectedSessionId } : {}),
            company_id: companyId,
            prompt,
          },
          { signal: abortController.signal, connectionScoped: true },
        );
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

        // Honor a Stop click that happened after `operator.ask` was already sent on the wire.
        if (pending?.cancelRequested && activeTurnRef.current?.localId === localId) {
          setIsCancelling(true);
          void client
            .rpc(
              "operator.cancel",
              {
                session_id: res.session_id,
                turn_id: res.turn_id,
              },
              { connectionScoped: true },
            )
            .catch(() => {
              if (gen === genRef.current) setIsCancelling(false);
            });
        }
      } catch (err) {
        if (gen !== genRef.current) return;
        const wasCancelRequested = pendingAskRef.current?.cancelRequested ?? false;
        pendingAskRef.current = null;
        earlyEventsRef.current.clear();
        setIsCancelling(false);
        if (wasCancelRequested && isUnsentCancelError(err)) {
          setTurns((prev) =>
            prev.map((t) =>
              t.localId === localId ? { ...t, status: "cancelled", error: null } : t,
            ),
          );
          return;
        }
        if (expectedSessionId && isSessionUnavailableError(err)) {
          expireSession(
            "This operator session expired or was reset after a configuration change. Unapplied plans expired. Ask a new question to start a fresh conversation.",
            {
              failedLocalId: localId,
              failedMessage:
                "Previous operator session expired. Ask a new question to start fresh.",
            },
          );
          return;
        }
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
      expireSession,
    ],
  );

  const cancel = useCallback(async () => {
    if (isCancelling) return;
    if (pendingAskRef.current) {
      pendingAskRef.current.cancelRequested = true;
      setIsCancelling(true);
      // If still unsent in ws.ts's backpressure queue, this withdraws it immediately without
      // burning a server turn; if already sent on the wire, ws.ts detached the abort listener
      // and post-dispatch `operator.cancel` runs when `operator.ask` responds.
      pendingAskRef.current.abortController.abort();
      return;
    }
    const active = activeTurnRef.current;
    if (!active) return;
    setIsCancelling(true);
    try {
      await client.rpc(
        "operator.cancel",
        {
          session_id: active.sessionId,
          turn_id: active.turnId,
        },
        { connectionScoped: true },
      );
    } catch {
      setIsCancelling(false);
    }
  }, [client, isCancelling]);

  const getPlanState = useCallback(
    (blockId: UiBlockId): ActionProposalDraftState | undefined => planStates[blockId],
    [planStates],
  );

  const setPlanSelection = useCallback((blockId: UiBlockId, selectedOpIndices: number[]) => {
    if (pendingApplyPlanIdsRef.current.has(blockId) || uncertainApplyPlanIdsRef.current.has(blockId)) {
      return;
    }
    setPlanStates((prev) => ({
      ...prev,
      [blockId]: {
        ...prev[blockId],
        selectedIndices: selectedOpIndices,
        drift: null,
        error: null,
      },
    }));
  }, []);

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
      if (
        pendingApplyPlanIdsRef.current.has(blockId) ||
        uncertainApplyPlanIdsRef.current.has(blockId)
      ) {
        throw new Error("This proposal is already being applied.");
      }

      const gen = genRef.current;
      const abortController = new AbortController();
      pendingApplyPlanIdsRef.current.add(blockId);
      pendingApplyAbortsRef.current.set(blockId, abortController);
      setPlanStates((prev) => ({
        ...prev,
        [blockId]: {
          ...prev[blockId],
          selectedIndices: selectedOpIndices,
          pending: true,
          error: null,
        },
      }));

      try {
        const res = await applyPlanMutation.mutateAsync({
          company_id: companyId,
          plan_id: blockId,
          selected_op_indices: selectedOpIndices,
          ...(forceOnDrift ? { force_on_drift: true } : {}),
          rpcOptions: { signal: abortController.signal, connectionScoped: true },
        });
        pendingApplyPlanIdsRef.current.delete(blockId);
        pendingApplyAbortsRef.current.delete(blockId);
        if (gen !== genRef.current) return res;

        if (res.drifted) {
          setPlanStates((prev) => ({
            ...prev,
            [blockId]: {
              ...prev[blockId],
              selectedIndices: selectedOpIndices,
              drift: res.drift ?? { entries: [] },
              pending: false,
              error: null,
            },
          }));
        } else {
          setPlanStates((prev) => {
            const next = { ...prev };
            delete next[blockId];
            return next;
          });
          setTurns((prev) =>
            prev.map((turn) => ({
              ...turn,
              blocks: turn.blocks.map((block) => (block.id === blockId ? res.block : block)),
            })),
          );
        }
        return res;
      } catch (err) {
        pendingApplyAbortsRef.current.delete(blockId);
        if (isUnsentRequestError(err)) {
          // Withdrawn while still unsent in the client queue — zero write reached the server.
          pendingApplyPlanIdsRef.current.delete(blockId);
          if (gen === genRef.current) {
            setPlanStates((prev) => ({
              ...prev,
              [blockId]: {
                ...prev[blockId],
                selectedIndices: selectedOpIndices,
                pending: false,
                error: formatErrorMessage(err, "Request was not sent."),
              },
            }));
          }
          throw err;
        }
        const uncertain =
          uncertainApplyPlanIdsRef.current.has(blockId) ||
          !connectedRef.current ||
          isUncertainApplyError(err);
        if (uncertain) {
          // Record uncertainty BEFORE removing from pendingApplyPlanIdsRef so that even when
          // ws.ts rejectPendingOnLoss fires ahead of React's disconnect effect (or on timeout
          // while connected), the card stays visibly uncertain, disabled, and never replays.
          uncertainApplyPlanIdsRef.current.add(blockId);
          pendingApplyPlanIdsRef.current.delete(blockId);
          setPlanStates((prev) => ({
            ...prev,
            [blockId]: {
              selectedIndices: prev[blockId]?.selectedIndices ?? selectedOpIndices,
              drift: null,
              pending: false,
              error: null,
              uncertainOutcome: UNCERTAIN_APPLY_WARNING,
            },
          }));
          throw err;
        }
        pendingApplyPlanIdsRef.current.delete(blockId);
        if (gen !== genRef.current) {
          throw err;
        }
        if (isSessionUnavailableError(err)) {
          expireSession(
            "This operator session expired or was reset after a configuration change. Unapplied plans expired. Ask a new question to start a fresh conversation.",
            {
              failedMessage:
                "Previous operator session expired. Ask a new question to start fresh.",
            },
          );
          throw err;
        }
        const message = formatErrorMessage(err, "Could not apply the proposed changes.");
        setPlanStates((prev) => ({
          ...prev,
          [blockId]: {
            ...prev[blockId],
            selectedIndices: selectedOpIndices,
            pending: false,
            error: message,
          },
        }));
        throw err;
      }
    },
    [companyId, applyPlanMutation, expireSession],
  );

  const dismissPlan = useCallback((blockId: UiBlockId) => {
    if (
      pendingApplyPlanIdsRef.current.has(blockId) ||
      uncertainApplyPlanIdsRef.current.has(blockId)
    ) {
      return;
    }
    const resolvedAt = Date.now();
    setPlanStates((prev) => {
      const next = { ...prev };
      delete next[blockId];
      return next;
    });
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

  const promote = useCallback(async (): Promise<{ path: string } | null> => {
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
    const abortController = new AbortController();
    pendingPromoteAbortRef.current = abortController;
    try {
      const rpcOptions = { signal: abortController.signal, connectionScoped: true };
      const params = { session_id: sid, company_id: companyId };
      let made: { id: string; path: string };
      if (promotesToBot) {
        setPromotingToBot(true);
        const result = await client.rpc("operator.promote", { ...params, with_bot: true }, rpcOptions);
        if (!("chat" in result)) throw new Error("The thread could not be opened. Look for it in Chat.");
        const { task_id, agent_id, is_main } = result.chat;
        made = { id: task_id, path: chatPath({ agentId: agent_id, ...(is_main ? {} : { taskId: task_id }) }) };
      } else {
        const chat = await promoteMutation.mutateAsync({ ...params, rpcOptions });
        made = { id: chat.id, path: `/chat/${chat.id}` };
      }
      pendingPromoteAbortRef.current = null;
      if (gen !== genRef.current) return null;
      promotedChatIdRef.current = made.id;
      setPromotedChatId(made.id);
      return { path: made.path };
    } catch (err) {
      pendingPromoteAbortRef.current = null;
      if (gen === genRef.current) {
        if (isSessionUnavailableError(err)) {
          expireSession(
            "This operator session expired or was reset after a configuration change. Unapplied plans expired. Ask a new question to start a fresh conversation.",
          );
          return null;
        }
        if (!isUnsentRequestError(err)) {
          setPromoteError(formatErrorMessage(err, promotesToBot ? "Could not continue in Chats." : "Could not continue in Chat."));
        }
      }
      return null;
    } finally {
      promotingRef.current = false;
      setPromotingToBot(false);
    }
  }, [client, companyId, isStreaming, promoteMutation, promotesToBot, expireSession]);

  const hasCompletedTurn = turns.some((t) => t.status === "completed");
  const canAskMore =
    Boolean(companyId) &&
    connection.state === "connected" &&
    !isStreaming &&
    !isPromoting &&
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
    isPromoting,
    promotesToBot,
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
    getPlanState,
    setPlanSelection,
    promote,
  };
}
