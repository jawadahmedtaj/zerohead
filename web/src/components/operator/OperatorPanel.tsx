import { useEffect, useMemo, useRef, useState } from "react";
import { Link, useNavigate } from "react-router";
import { ArrowLeft, CornerDownLeft, MessagesSquare, RotateCcw, Square } from "lucide-react";
import { useApi } from "../../api/provider";
import type { CompanyId, OperatorConfigView } from "../../api/types";
import { UiBlockStream, type ActionProposalHandlers } from "../ui-blocks";
import {
  isOperatorConfigured,
  OPERATOR_DISABLED_COPY,
  summarizeOperatorConversation,
} from "../../lib/operator";
import { OPERATOR_SETTINGS_PATH } from "../../lib/settings";
import type { OperatorSessionState } from "./useOperatorSession";

export interface OperatorPanelProps {
  companyId: CompanyId | null;
  companyName: string | undefined;
  configView: OperatorConfigView | undefined;
  configLoading: boolean;
  session: OperatorSessionState;
  initialPrompt?: string;
  onInitialPromptConsumed?: () => void;
  onBackToSearch: () => void;
  onDismiss: () => void;
  onNavigateAway: () => void;
}

export function OperatorPanel({
  companyId,
  companyName,
  configView,
  configLoading,
  session,
  initialPrompt,
  onInitialPromptConsumed,
  onBackToSearch,
  onDismiss,
  onNavigateAway,
}: OperatorPanelProps) {
  const { connection } = useApi();
  const navigate = useNavigate();
  const [draft, setDraft] = useState(initialPrompt ?? "");
  const [liveAnnouncement, setLiveAnnouncement] = useState("");
  const inputRef = useRef<HTMLInputElement | null>(null);
  const transcriptRef = useRef<HTMLDivElement | null>(null);
  const transcriptEndRef = useRef<HTMLDivElement | null>(null);
  const pinnedToBottomRef = useRef(true);
  const prevTurnStatusesRef = useRef<Map<string, string>>(new Map());

  useEffect(() => {
    if (initialPrompt !== undefined) {
      setDraft(initialPrompt);
      onInitialPromptConsumed?.();
    }
  }, [initialPrompt, onInitialPromptConsumed]);

  useEffect(() => {
    inputRef.current?.focus({ preventScroll: true });
  }, []);

  // Auto-scroll only while pinned near the bottom; respect manual scroll-up during long streams.
  useEffect(() => {
    if (!pinnedToBottomRef.current) return;
    transcriptEndRef.current?.scrollIntoView?.({ block: "nearest" });
  }, [session.turns]);

  // Announce turn completion, stop, or failure accessibly via a polite live region.
  useEffect(() => {
    const prevMap = prevTurnStatusesRef.current;
    for (const turn of session.turns) {
      const prevStatus = prevMap.get(turn.localId);
      if (prevStatus === "streaming" && turn.status !== "streaming") {
        if (turn.status === "completed") {
          const cards = turn.blocks.length;
          setLiveAnnouncement(
            cards > 0
              ? `Operator response complete with ${cards} ${cards === 1 ? "card" : "cards"}.`
              : "Operator response complete.",
          );
        } else if (turn.status === "cancelled") {
          setLiveAnnouncement("Operator response stopped.");
        } else if (turn.status === "failed") {
          setLiveAnnouncement(turn.error ? `Operator error: ${turn.error}` : "Operator response failed.");
        }
      }
    }
    const nextMap = new Map<string, string>();
    for (const turn of session.turns) {
      nextMap.set(turn.localId, turn.status);
    }
    prevTurnStatusesRef.current = nextMap;
  }, [session.turns]);

  function handleTranscriptScroll() {
    const el = transcriptRef.current;
    if (!el) return;
    const distanceFromBottom = el.scrollHeight - el.scrollTop - el.clientHeight;
    pinnedToBottomRef.current = distanceFromBottom <= 32;
  }

  const configured = isOperatorConfigured(configView?.config);
  const offline = connection.state !== "connected";
  const proposalHandlers = useMemo<ActionProposalHandlers>(
    () => ({
      apply: session.applyPlan,
      dismiss: session.dismissPlan,
      getPlanState: session.getPlanState,
      setPlanSelection: session.setPlanSelection,
    }),
    [session.applyPlan, session.dismissPlan, session.getPlanState, session.setPlanSelection],
  );

  const summary = useMemo(
    () =>
      summarizeOperatorConversation(
        session.turns
          .filter((t) => t.status === "completed")
          .map((t) => ({ prompt: t.prompt, text: t.text, blockCount: t.blocks.length })),
      ),
    [session.turns],
  );

  async function handleSubmit(event: React.FormEvent) {
    event.preventDefault();
    const trimmed = draft.trim();
    if (!trimmed || !configured || !session.canAskMore) return;
    pinnedToBottomRef.current = true;
    setDraft("");
    await session.ask(trimmed);
  }

  async function handlePromote() {
    const made = await session.promote();
    if (!made) return;
    session.reset();
    onNavigateAway();
    void navigate(made.path);
  }

  const chatName = session.promotesToBot ? "Chats" : "Chat";
  const limitReached = session.turnsUsed >= session.maxTurns && !session.isStreaming;

  return (
    <div
      className="operator-panel"
      data-testid="operator-panel"
      onClick={(e) => {
        if ((e.target as HTMLElement).closest("a[href]")) {
          onNavigateAway();
        }
      }}
    >
      <div className="operator-toolbar">
        <button type="button" className="btn btn-plain" onClick={onBackToSearch}>
          <ArrowLeft className="icon" aria-hidden="true" />
          <span>Search</span>
        </button>
        <span className="operator-meta" data-testid="operator-turn-counter">
          {companyName ? `${companyName} · ` : ""}
          {session.turnsUsed} / {session.maxTurns} turns
        </span>
        <div className="operator-toolbar-actions">
          {session.turns.length > 0 ? (
            <button
              type="button"
              className="btn btn-plain"
              onClick={() => {
                session.reset();
                setDraft("");
                inputRef.current?.focus({ preventScroll: true });
              }}
            >
              <RotateCcw className="icon" aria-hidden="true" />
              <span>Reset</span>
            </button>
          ) : null}
          <button
            type="button"
            className="btn btn-plain"
            onClick={() => {
              session.reset();
              onDismiss();
            }}
          >
            Dismiss
          </button>
        </div>
      </div>

      {!configLoading && !configured ? (
        <div className="operator-notice-box" data-testid="operator-disabled-notice">
          <p className="operator-notice-text">
            <Link to={OPERATOR_SETTINGS_PATH} onClick={onNavigateAway}>
              {OPERATOR_DISABLED_COPY}
            </Link>
          </p>
        </div>
      ) : null}

      {!companyId ? (
        <p className="operator-status-note" role="status">
          Create or select a company before asking the operator.
        </p>
      ) : null}

      {offline ? (
        <p className="operator-status-note" role="status">
          Offline. Reconnect to ask the operator.
        </p>
      ) : null}

      {session.sessionExpiredNotice ? (
        <p
          className="operator-status-note"
          role="status"
          data-testid="operator-session-expired"
        >
          {session.sessionExpiredNotice}
        </p>
      ) : null}

      {session.turns.length > 0 ? (
        <div
          ref={transcriptRef}
          className="operator-transcript"
          aria-label="Operator conversation"
          data-testid="operator-transcript"
          onScroll={handleTranscriptScroll}
        >
          {session.turns.map((turn) => (
            <section
              key={turn.localId}
              className="operator-turn"
              data-testid={`operator-turn-${turn.status}`}
            >
              <p className="operator-question">{turn.prompt}</p>

              <div className="operator-answer">
                {turn.text ? (
                  <pre className="operator-answer-text" data-testid="operator-answer-text">
                    {turn.text}
                  </pre>
                ) : null}

                {turn.status === "cancelled" ? (
                  <p className="operator-turn-note" role="status">
                    Stopped.
                  </p>
                ) : null}

                {turn.status === "failed" && turn.error ? (
                  <p className="operator-turn-error" role="alert">
                    {turn.error}
                  </p>
                ) : null}

                {turn.status === "completed" && turn.blocks.length > 0 && companyId ? (
                  <UiBlockStream
                    blocks={turn.blocks}
                    scope={{ kind: "company", companyId }}
                    proposalHandlers={proposalHandlers}
                  />
                ) : null}
              </div>
            </section>
          ))}
          <div ref={transcriptEndRef} />
        </div>
      ) : configured && companyId && !offline ? (
        <p className="operator-empty-hint">
          Ask about paused agents, spend, tasks, or draft a reviewable multi-step plan. Every change
          waits for your confirmation.
        </p>
      ) : null}

      {session.isStreaming ? (
        <div className="operator-stream-header operator-stream-bar" data-testid="operator-stream-bar">
          <span className="operator-stream-indicator">
            <span className="operator-stream-dot" aria-hidden="true" />
            <span className="operator-stream-label">Inspecting company…</span>
          </span>
          <button
            type="button"
            className="btn"
            disabled={session.isCancelling}
            onClick={() => void session.cancel()}
          >
            <Square className="icon" aria-hidden="true" />
            <span>{session.isCancelling ? "Stopping…" : "Stop"}</span>
          </button>
        </div>
      ) : null}

      <p
        className="sr-only"
        role="status"
        aria-live="polite"
        data-testid="operator-live-announcement"
      >
        {liveAnnouncement}
      </p>

      {session.canPromote ? (
        <div className="operator-promote-bar" data-testid="operator-promote-bar">
          {summary ? <p className="operator-summary-line">{summary}</p> : null}
          <button
            type="button"
            className="btn"
            disabled={session.isPromoting}
            onClick={() => void handlePromote()}
          >
            <MessagesSquare className="icon" aria-hidden="true" />
            <span>{session.isPromoting ? `Opening ${chatName}…` : `Continue in ${chatName}`}</span>
          </button>
        </div>
      ) : null}

      {session.promoteError ? (
        <p className="operator-turn-error" role="alert">
          {session.promoteError}
        </p>
      ) : null}

      {limitReached ? (
        <p className="operator-status-note" role="status">
          Reached the 6-turn limit for this drawer conversation. Reset to start a fresh question or
          continue in {chatName}.
        </p>
      ) : null}

      <form className="operator-composer" onSubmit={(e) => void handleSubmit(e)}>
        <input
          ref={inputRef}
          type="text"
          className="operator-input"
          aria-label={
            session.turns.length > 0 && !session.sessionExpiredNotice
              ? "Refine or ask a follow-up"
              : "Ask or plan with operator"
          }
          placeholder={
            session.turns.length > 0 && !session.sessionExpiredNotice
              ? "Refine the plan or ask a follow-up…"
              : "Ask about your company or describe a plan…"
          }
          value={draft}
          disabled={!configured || !session.canAskMore}
          onChange={(e) => setDraft(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && (e.nativeEvent.isComposing || e.keyCode === 229 || e.repeat)) {
              e.preventDefault();
            }
          }}
        />
        <button
          type="submit"
          className="btn btn-main"
          disabled={!configured || !session.canAskMore || !draft.trim()}
        >
          <CornerDownLeft className="icon" aria-hidden="true" />
          <span>{session.turns.length > 0 ? "Send" : "Ask"}</span>
        </button>
      </form>
    </div>
  );
}
