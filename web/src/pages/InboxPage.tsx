import { useEffect, useMemo, useRef, useState } from "react";
import { Link, useNavigate } from "react-router";
import {
  useAnswerInbox,
  useApproval,
  useAgentsMemoryProposals,
  useApprovals,
  useApproveMemoryProposal,
  useBrowserSessions,
  useConnectors,
  useInbox,
  useKnownAgents,
  useMarkAllInboxRead,
  useMarkInboxRead,
  useRejectMemoryProposal,
  useUiBlocks,
} from "../api/hooks";
import { useApi } from "../api/provider";
import { hasAppSignIn, hasBotChats, hasBotFiles, hasInbox, hasManagedBrowser, hasRunLimits, hasSkills, hasTrackers } from "../api/serverInfo";
import type {
  Agent,
  AgentId,
  Approval,
  CompanyId,
  InboxItem,
  InboxItemKind,
  UiBlockRecord,
} from "../api/types";
import { SafeMarkdown } from "../components/memory/SafeMarkdown";
import { RunFeedbackBar } from "../components/skills/RunFeedbackBar";
import { TrackerWriteCard, TrackerWriteSummary } from "../components/TrackerWriteCard";
import { AskedOutsideDetails, askedLine } from "../components/handoffs/AskedOutside";
import { AskQuestion } from "../components/handoffs/AskQuestion";
import { ErrorState, InlineAlert, OfflineState } from "../components/ui";
import { UiBlockStream } from "../components/ui-blocks";
import { VoiceDictateButton } from "../components/voice/VoiceDictateButton";
import { isAskedOutside } from "../lib/botChats/handoffs";
import { useChatPaths } from "../lib/botChats/links";
import { useSignInAgain } from "../components/connectors/signIn/SignInAgain";
import { formatErrorMessage } from "../lib/errors";
import { formatRelativeTime } from "../lib/format";
import { useNow } from "../lib/useNow";
import {
  TRACKER_WRITE_KIND,
  looksLikeSerializedTrackerWrite,
  trackerWriteActorName,
  trackerWriteFromApproval,
} from "../lib/trackers";
import {
  INBOX_KIND_LABEL,
  INBOX_KIND_FILTER_OPTIONS,
  cleanInboxText,
  inboxBodyPreview,
  inboxSubtitle,
  inboxTargetLink,
  normalizeInboxSearchTerm,
  normalizeInboxSearchText,
  needsAnswer,
  partitionInbox,
} from "../lib/inbox";
import { agentNameOf } from "./RoutinesPage";

/**
 * The owner's Inbox (`plan/29`): one list of everything that wants the owner's eyes,
 * split into Needs you (open until answered), To read (unread informational items), and
 * Earlier (read/done items kept for 30 days).
 */
export function InboxPage() {
  const { activeCompanyId, connection, reconnectNow, client } = useApi();
  const canContinue = hasRunLimits(connection.server);
  const [continuing, setContinuing] = useState<string | null>(null);
  const [continued, setContinued] = useState<CompanyId | null>(null);
  const now = useNow(true, 30_000);
  const inbox = useInbox(activeCompanyId);
  const uiBlocksQuery = useUiBlocks(activeCompanyId);
  const uiBlocksByInboxId = useMemo(() => {
    const map = new Map<string, UiBlockRecord[]>();
    for (const block of uiBlocksQuery.data ?? []) {
      if (!block.inbox_item_id) continue;
      const list = map.get(block.inbox_item_id);
      if (list) list.push(block);
      else map.set(block.inbox_item_id, [block]);
    }
    return map;
  }, [uiBlocksQuery.data]);
  const browserSessions = useBrowserSessions(
    activeCompanyId,
    hasManagedBrowser(connection.server) && activeCompanyId !== null,
  );
  const activeBrowserSession = useMemo(
    () => (browserSessions.data ?? []).find((s) => s.company_id === activeCompanyId) ?? null,
    [browserSessions.data, activeCompanyId],
  );
  const known = useKnownAgents(activeCompanyId);
  const canTrackers = hasTrackers(connection.server);
  const hasApprovalInboxItems = Boolean(
    inbox.data?.items.some((i) => i.kind === "approval" && Boolean(i.approval_id)),
  );
  const approvalsCompanyId = canTrackers && hasApprovalInboxItems ? activeCompanyId : null;
  const pendingApprovals = useApprovals(approvalsCompanyId, "pending");
  const allApprovals = useApprovals(approvalsCompanyId, "all");
  const approvalsById = useMemo(() => {
    const map = new Map<string, Approval>();
    for (const approval of allApprovals.data ?? []) map.set(approval.id, approval);
    for (const approval of pendingApprovals.data ?? []) map.set(approval.id, approval);
    return map;
  }, [allApprovals.data, pendingApprovals.data]);
  const agentsById = useMemo(
    () => new Map((known.data ?? []).map((a) => [a.id, a])),
    [known.data],
  );
  const chatPath = useChatPaths(activeCompanyId);
  const signInAgain = useSignInAgain(activeCompanyId);
  const connectors = useConnectors(hasAppSignIn(connection.server) ? activeCompanyId : null).data;
  const markRead = useMarkInboxRead();
  const markAllRead = useMarkAllInboxRead();
  const answer = useAnswerInbox();
  const approveProposal = useApproveMemoryProposal();
  const rejectProposal = useRejectMemoryProposal();
  const navigate = useNavigate();

  const [error, setError] = useState<string | null>(null);
  const [drafts, setDrafts] = useState<Record<string, string>>({});
  const [expanded, setExpanded] = useState<Record<string, boolean>>({});
  const [searchText, setSearchText] = useState("");
  const [kindFilter, setKindFilter] = useState<"all" | InboxItemKind>("all");
  const busyAll = useRef(false);
  const busyItems = useRef<Set<string>>(new Set());
  const filtersCompany = useRef<CompanyId | null>(null);

  const entityNames = useMemo(() => {
    const map = new Map<string, string>();
    for (const agent of known.data ?? []) {
      map.set(agent.id.toLowerCase(), agent.name);
    }
    return map;
  }, [known.data]);

  const independentAgentIds = useMemo(
    () => new Set((known.data ?? []).filter((a) => a.independent).map((a) => a.id)),
    [known.data],
  );

  // A skill that an agent in the team proposes may wait in company memory or in its own (level 72),
  // and the item does not say which: the few agents it is about are asked.
  const proposers = useMemo(
    () =>
      hasBotFiles(connection.server)
        ? [
            ...new Set(
              (inbox.data?.items ?? []).flatMap((i) =>
                i.kind === "skill_proposal" && i.done_at == null && i.agent_id && !independentAgentIds.has(i.agent_id)
                  ? [i.agent_id]
                  : [],
              ),
            ),
          ]
        : [],
    [connection.server, inbox.data, independentAgentIds],
  );
  const ownProposals = useAgentsMemoryProposals(activeCompanyId, proposers);
  const inOwnMemory = new Set(ownProposals.byAgent.flatMap((list) => list ?? []).map((p) => p.id));

  useEffect(() => {
    if (filtersCompany.current === activeCompanyId) return;
    filtersCompany.current = activeCompanyId;
    setSearchText("");
    setKindFilter("all");
  }, [activeCompanyId]);

  if (connection.server && !hasInbox(connection.server)) {
    return (
      <div className="home">
        <div className="home-body">
          <div className="col">
            <h1 className="say">Inbox</h1>
            <p className="sub">Update zerohead on this computer to use the Inbox.</p>
          </div>
        </div>
      </div>
    );
  }

  if (!activeCompanyId || !inbox.data) {
    const offline = inbox.data === undefined && connection.state !== "connected";
    return (
      <div className="home">
        <div className="home-body">
          <div className="col">
            <h1 className="say">{inbox.isError ? "Inbox" : "One moment."}</h1>
            {offline ? (
              <OfflineState resource="the Inbox" onReconnect={reconnectNow} />
            ) : inbox.isError ? (
              <ErrorState message="Could not load the Inbox." onRetry={() => void inbox.refetch()} />
            ) : (
              <p className="sub">Loading your Inbox.</p>
            )}
          </div>
        </div>
      </div>
    );
  }

  const companyId = activeCompanyId;
  const query = normalizeInboxSearchTerm(searchText);
  const filtering = query.length > 0 || kindFilter !== "all";
  const searchableText = (item: InboxItem): string => {
    const matchedApproval =
      item.kind === "approval" && item.approval_id ? approvalsById.get(item.approval_id) : undefined;
    const trackerWrite =
      matchedApproval?.kind === TRACKER_WRITE_KIND ? trackerWriteFromApproval(matchedApproval) : null;
    const who = item.agent_id
      ? agentNameOf(known.data, item.agent_id)
      : trackerWrite
        ? trackerWriteActorName(trackerWrite, agentsById)
        : "";
    const plainBody = item.kind === "approval" ? "" : cleanInboxText(item.body, entityNames);
    const title = cleanInboxText(item.title, entityNames, { fallbackIfEmpty: true });
    return normalizeInboxSearchText([title, who, plainBody].filter(Boolean).join(" "));
  };
  const items = inbox.data.items.filter((i) => i.kind !== "run_limit" || (canContinue && i.done_at == null));
  const allSections = partitionInbox(items);
  const filteredItems = filtering
    ? items.filter((item) => {
        if (kindFilter !== "all" && item.kind !== kindFilter) return false;
        if (!query) return true;
        return searchableText(item).includes(query);
      })
    : items;
  const { needsYou, toRead, earlier } = partitionInbox(filteredItems);
  const visibleItemIds = new Set(filteredItems.map((item) => item.id));
  const visibleNeedsCount = allSections.needsYou.filter((item) => visibleItemIds.has(item.id)).length;
  const visibleToReadCount = allSections.toRead.filter((item) => visibleItemIds.has(item.id)).length;
  const visibleEarlierCount = allSections.earlier.filter((item) => visibleItemIds.has(item.id)).length;
  const totalItems = items.length;
  const shownItems = filteredItems.length;
  const noMatches = filtering && shownItems === 0;
  const subtitle = filtering
    ? `Showing ${shownItems} of ${totalItems} items.`
    : inboxSubtitle(allSections.needsYou.length, allSections.toRead.length);
  const unreadCount = inbox.data.unread_count;
  const firstSkillProposalId = needsYou.find((i) => i.kind === "skill_proposal" && i.proposal_id)?.id;

  async function onContinue(item: InboxItem) {
    if (!canContinue || !item.root_id || item.root_revision == null || busyItems.current.has(item.id)) return;
    busyItems.current.add(item.id);
    setContinuing(item.id);
    setContinued(null);
    setError(null);
    try {
      await client.rpc("roots.continue", {
        company_id: companyId,
        root_id: item.root_id,
        expected_revision: item.root_revision,
        request_id: `continue:${item.root_revision}`,
      });
      setContinued(companyId);
    } catch (err) {
      setError(formatErrorMessage(err, "Could not continue. Check the Inbox and try again."));
    } finally {
      await inbox.refetch();
      busyItems.current.delete(item.id);
      setContinuing(null);
    }
  }

  async function onMarkAllRead() {
    if (busyAll.current || unreadCount === 0) return;
    busyAll.current = true;
    setError(null);
    try {
      await markAllRead.mutateAsync({ company_id: companyId });
    } catch (err) {
      setError(formatErrorMessage(err, "Could not mark all read."));
    } finally {
      busyAll.current = false;
    }
  }

  async function onMarkOneRead(item: InboxItem, goTo?: string) {
    if (busyItems.current.has(item.id)) return;
    busyItems.current.add(item.id);
    setError(null);
    try {
      if (item.read_at == null || (!needsAnswer(item.kind) && item.done_at == null)) {
        await markRead.mutateAsync({ company_id: companyId, item_id: item.id });
      }
      if (goTo) void navigate(goTo);
    } catch (err) {
      setError(formatErrorMessage(err, "Could not mark this item read."));
    } finally {
      busyItems.current.delete(item.id);
    }
  }

  async function onAnswer(item: InboxItem, choice?: string) {
    if (busyItems.current.has(item.id)) return;
    const text = (drafts[item.id] ?? "").trim();
    if (!choice && !text) {
      setError("Write an answer first.");
      return;
    }
    busyItems.current.add(item.id);
    setError(null);
    try {
      await answer.mutateAsync({
        company_id: companyId,
        item_id: item.id,
        ...(choice ? { choice } : {}),
        ...(text ? { body: text } : {}),
      });
      setDrafts((prev) => {
        const next = { ...prev };
        delete next[item.id];
        return next;
      });
    } catch (err) {
      setError(formatErrorMessage(err, "Could not send your answer."));
    } finally {
      busyItems.current.delete(item.id);
    }
  }

  function renderItem(item: InboxItem, mode: "needs" | "to_read" | "earlier", visible = true) {
    const isNeeds = mode === "needs";
    const isOwnProposal = Boolean(
      item.agent_id &&
        (independentAgentIds.has(item.agent_id) || (item.proposal_id && inOwnMemory.has(item.proposal_id))),
    );
    const isUnread = item.read_at == null && item.done_at == null;
    const signedOut =
      item.done_at == null && item.kind === "expired_account"
        ? connectors?.find((one) => one.id === item.connector_id && one.sign_in?.needs_sign_in)
        : undefined;
    const target = inboxTargetLink(
      item,
      chatPath,
      isOwnProposal,
      activeBrowserSession,
    );
    // An approval opens its own page, and one from a chat can also be answered there.
    const chat = item.approval_id && hasBotChats(connection.server) ? chatPath(item.task_id, item) : null;
    const matchedApproval =
      canTrackers && item.kind === "approval" && item.approval_id
        ? approvalsById.get(item.approval_id)
        : undefined;
    const isVerifiedTrackerApproval = matchedApproval?.kind === TRACKER_WRITE_KIND;
    const asked = matchedApproval?.ask ? matchedApproval : undefined;
    const outside = matchedApproval && isAskedOutside(matchedApproval) ? matchedApproval : undefined;
    const automatic = canContinue && matchedApproval?.kind === "automation_change";
    const limit = isNeeds && item.kind === "run_limit" && canContinue;
    const trackerWrite = isVerifiedTrackerApproval
      ? trackerWriteFromApproval(matchedApproval)
      : null;
    const malformedVerifiedTracker = isVerifiedTrackerApproval && !trackerWrite;
    // Hide raw, clipped (INBOX_BODY_CHARS=4000 + ellipsis), sanitized, or malformed serialized
    // tracker JSON when the authoritative approval record has not loaded yet, failed to load,
    // or fell past the list cap. Never parse `item.body` to identify a tracker write or render
    // links; resolve via `approvals.get` only when the owner deliberately expands this item.
    const unresolvedSerializedTracker =
      canTrackers &&
      item.kind === "approval" &&
      Boolean(item.approval_id) &&
      !matchedApproval &&
      looksLikeSerializedTrackerWrite(item.body);
    const approvalsStillLoading = pendingApprovals.isPending || allApprovals.isPending;
    const who = item.agent_id
      ? agentNameOf(known.data, item.agent_id)
      : trackerWrite
        ? trackerWriteActorName(trackerWrite, agentsById)
        : null;
    const inWork = matchedApproval ? askedLine(matchedApproval, who ?? "An agent") : null;
    const when = formatRelativeTime(item.updated_at);
    const canAnswerInline =
      isNeeds &&
      (item.kind === "question" || item.kind === "action_needed" || item.kind === "decision");
    const displayTitle = cleanInboxText(item.title, entityNames, { fallbackIfEmpty: true });
    const suppressRawBody =
      Boolean(trackerWrite) || malformedVerifiedTracker || unresolvedSerializedTracker;
    const plainBody = suppressRawBody ? "" : cleanInboxText(item.body, entityNames);
    const displayBody = cleanInboxText(item.body, entityNames, { escapeMarkdown: true });
    const { preview, truncated } = inboxBodyPreview(plainBody, {
      needsAnswer: isNeeds,
      title: displayTitle,
    });
    const itemUiBlocks = uiBlocksByInboxId.get(item.id) ?? [];
    const hasActiveDecisionCard =
      isNeeds &&
      itemUiBlocks.some((b) => b.status === "active" && b.kind === "decision_card");
    const hasFeedbackBar =
      hasSkills(connection.server) && Boolean(item.run_id && item.kind !== "skill_proposal");
    const hasDetails =
      Boolean(trackerWrite) ||
      unresolvedSerializedTracker ||
      Boolean(outside) ||
      truncated ||
      hasFeedbackBar ||
      itemUiBlocks.length > 0;
    const isExpanded = expanded[item.id] ?? hasActiveDecisionCard;

    return (
      <li
        key={item.id}
        hidden={!visible}
        className="inbox-item"
        data-needs={isNeeds ? "true" : undefined}
        data-unread={isUnread ? "true" : undefined}
        data-earlier={mode === "earlier" ? "true" : undefined}
        data-has-details={hasDetails ? "true" : undefined}
        data-expandable={hasDetails && !isExpanded ? "true" : undefined}
        onClick={(e) => {
          if (!hasDetails || isExpanded) return;
          const el = e.target as HTMLElement | null;
          if (el?.closest("a, button, textarea, input, summary, select, label")) return;
          if (window.getSelection()?.toString()) return;
          setExpanded((prev) => ({ ...prev, [item.id]: true }));
        }}
      >
        <div className="inbox-item-head">
          <div className="inbox-item-meta">
            {isUnread ? (
              <span
                className="inbox-unread-dot"
                data-needs={isNeeds ? "true" : "false"}
                aria-label="Unread"
              />
            ) : null}
            <span className="inbox-kind" data-needs={isNeeds ? "true" : undefined}>
              {INBOX_KIND_LABEL[item.kind]}
            </span>
            {who ? <span>· {who}</span> : null}
            {when ? <span>· {when}</span> : null}
          </div>
          {isUnread && !limit ? (
            <button
              type="button"
              className="btn btn-plain"
              disabled={markRead.isPending}
              onClick={() => void onMarkOneRead(item)}
            >
              Mark read
            </button>
          ) : null}
        </div>

        {asked && isNeeds ? null : <h3 className="inbox-item-title">{displayTitle}</h3>}

        {trackerWrite ? (
          <TrackerWriteSummary request={trackerWrite} agentsById={agentsById} />
        ) : null}

        {asked && isNeeds ? (
          <AskQuestion
            companyId={companyId}
            approval={asked}
            asker={who ?? "An agent"}
            agentsById={agentsById}
            main={needsYou[0]?.id === item.id}
          />
        ) : limit ? (
          <div className="inbox-limit">
            <p>{item.body}</p>
            <button type="button" className={needsYou[0]?.id === item.id ? "btn btn-main" : "btn"} disabled={continuing !== null || !item.root_id || item.root_revision == null} onClick={() => void onContinue(item)}>
              {continuing === item.id ? "Continuing…" : "Continue"}
            </button>
          </div>
        ) : !isExpanded ? (
          unresolvedSerializedTracker || malformedVerifiedTracker ? (
            <p
              className="inbox-item-preview"
              data-testid="inbox-approval-fallback"
              data-needs={isNeeds ? "true" : undefined}
            >
              {unresolvedSerializedTracker && approvalsStillLoading
                ? "Loading approval details…"
                : "Open the approval to review details."}
            </p>
          ) : inWork ? (
            <p className="inbox-item-preview" data-needs={isNeeds ? "true" : undefined}>
              {inWork}
            </p>
          ) : !trackerWrite && preview ? (
            <p className="inbox-item-preview" data-needs={isNeeds ? "true" : undefined}>
              {preview}
            </p>
          ) : null
        ) : hasDetails ? (
          <div id={`inbox-details-${item.id}`} className="inbox-item-expanded">
            {automatic ? (
              <p className="whitespace-pre-wrap [overflow-wrap:anywhere]">{matchedApproval.details}</p>
            ) : outside ? (
              <AskedOutsideDetails companyId={companyId} approval={outside} bot={who ?? "An agent"} />
            ) : trackerWrite && matchedApproval ? (
              <TrackerWriteCard
                request={trackerWrite}
                status={matchedApproval.status}
                agentsById={agentsById}
              />
            ) : unresolvedSerializedTracker && item.approval_id ? (
              <ExpandedUnresolvedApprovalDetails
                companyId={companyId}
                approvalId={item.approval_id}
                agentsById={agentsById}
                fallbackBody={displayBody}
              />
            ) : displayBody && (preview !== "" || truncated) ? (
              <div className="inbox-item-body">
                <SafeMarkdown content={displayBody} className="needs-md" />
              </div>
            ) : null}
            {itemUiBlocks.length > 0 ? (
              <UiBlockStream
                blocks={itemUiBlocks}
                scope={{ kind: "company", companyId }}
                now={now}
              />
            ) : null}
            {hasFeedbackBar && item.run_id ? (
              <RunFeedbackBar
                runId={item.run_id}
                agentId={item.agent_id}
                agentName={who}
                taskTitle={displayTitle}
                resultExcerpt={displayBody}
                inboxItemId={item.id}
              />
            ) : null}
          </div>
        ) : null}

        {canAnswerInline && !hasActiveDecisionCard && item.kind === "decision" && (item.options?.length ?? 0) > 0 ? (
          <div className="inbox-options" role="group" aria-label={`Options for ${displayTitle}`}>
            {item.options!.map((option) => (
              <button
                key={option}
                type="button"
                className="btn"
                disabled={answer.isPending}
                onClick={() => void onAnswer(item, option)}
              >
                {cleanInboxText(option, entityNames, { fallbackIfEmpty: true })}
              </button>
            ))}
          </div>
        ) : null}

        {canAnswerInline && !hasActiveDecisionCard && (item.kind === "question" || item.kind === "action_needed") ? (
          <InboxReplyForm
            companyId={activeCompanyId}
            item={item}
            displayTitle={displayTitle}
            value={drafts[item.id] ?? ""}
            onChange={(next) => setDrafts((prev) => ({ ...prev, [item.id]: next }))}
            disabled={answer.isPending}
            onSubmit={() => void onAnswer(item)}
          />
        ) : null}

        {isNeeds && item.kind === "skill_proposal" && item.proposal_id ? (
          <div className="inbox-options" role="group" aria-label={`Review ${displayTitle}`}>
            <button
              type="button"
              className={item.id === firstSkillProposalId ? "btn btn-main" : "btn"}
              disabled={approveProposal.isPending || rejectProposal.isPending}
              onClick={async () => {
                if (!activeCompanyId || !item.proposal_id) return;
                setError(null);
                try {
                  await approveProposal.mutateAsync({
                    company_id: activeCompanyId,
                    proposal_id: item.proposal_id,
                    ...(isOwnProposal && item.agent_id ? { agent_id: item.agent_id } : {}),
                  });
                } catch (err) {
                  setError(formatErrorMessage(err, "Could not approve skill proposal."));
                }
              }}
            >
              Approve
            </button>
            <button
              type="button"
              className="btn"
              disabled={approveProposal.isPending || rejectProposal.isPending}
              onClick={async () => {
                if (!activeCompanyId || !item.proposal_id) return;
                setError(null);
                try {
                  await rejectProposal.mutateAsync({
                    company_id: activeCompanyId,
                    proposal_id: item.proposal_id,
                    ...(isOwnProposal && item.agent_id ? { agent_id: item.agent_id } : {}),
                  });
                } catch (err) {
                  setError(formatErrorMessage(err, "Could not reject skill proposal."));
                }
              }}
            >
              Reject
            </button>
          </div>
        ) : null}

        {!limit && !(asked && isNeeds) && (hasDetails || target) ? (
          <div className="inbox-item-actions">
            {signedOut ? (
              <button type="button" className="btn" onClick={() => signInAgain.signIn(signedOut)}>
                Sign in
              </button>
            ) : null}
            {hasDetails ? (
              <button
                type="button"
                className="btn btn-plain"
                aria-expanded={isExpanded}
                aria-controls={`inbox-details-${item.id}`}
                onClick={() =>
                  setExpanded((prev) => ({
                    ...prev,
                    [item.id]: !(prev[item.id] ?? hasActiveDecisionCard),
                  }))
                }
              >
                {isExpanded ? "Hide details" : "Details"}
              </button>
            ) : null}
            {target ? (
              isUnread ? (
                <button
                  type="button"
                  className="btn btn-plain"
                  onClick={() => void onMarkOneRead(item, target.to)}
                >
                  {target.label}
                </button>
              ) : (
                <Link to={target.to} className="btn btn-plain">
                  {target.label}
                </Link>
              )
            ) : null}
            {chat ? (
              <Link to={chat} className="btn btn-plain">
                Open chat
              </Link>
            ) : null}
          </div>
        ) : null}
      </li>
    );
  }

  return (
    <div className="home inbox-page">
      {signInAgain.sheet}
      <div className="home-body">
        <div className="col">
          <header className="top" data-run-limit={needsYou.some((i) => i.kind === "run_limit") || undefined}>
            <div className="top-text">
              <h1 className="say">Inbox</h1>
              <p className="sub">{subtitle}</p>
              <div className="inbox-filters" role="group" aria-label="Filter inbox items">
                <label className="inbox-filter-item">
                  <span className="inbox-filter-label">Search</span>
                  <input
                    type="search"
                    className="inbox-filter-input"
                    value={searchText}
                    onChange={(e) => setSearchText(e.target.value)}
                    placeholder="Search inbox"
                    aria-label="Search inbox items"
                  />
                </label>
                <label className="inbox-filter-item">
                  <span className="inbox-filter-label">Kind</span>
                  <select
                    className="inbox-filter-select"
                    value={kindFilter}
                    onChange={(e) => {
                      const next = e.target.value;
                      setKindFilter(next === "all" ? "all" : (next as InboxItemKind));
                    }}
                    aria-label="Filter inbox by kind"
                  >
                    <option value="all">All kinds</option>
                    {INBOX_KIND_FILTER_OPTIONS.filter(
                      ([kind]) =>
                        (kind !== "run_limit" || canContinue) &&
                        (kind !== "bot_file" || hasBotFiles(connection.server)),
                    ).map(([kind, label]) => (
                      <option key={kind} value={kind}>
                        {label}
                      </option>
                    ))}
                  </select>
                </label>
                <button
                  type="button"
                  className="btn btn-plain"
                  disabled={!filtering}
                  onClick={() => {
                    setSearchText("");
                    setKindFilter("all");
                  }}
                >
                  Reset filters
                </button>
              </div>
            </div>
            <div className="top-acts">
              {filtering ? null : (
                <button
                  type="button"
                  className="btn btn-plain"
                  disabled={unreadCount === 0 || markAllRead.isPending}
                  onClick={() => void onMarkAllRead()}
                >
                  Mark all read
                </button>
              )}
            </div>
          </header>

          {error ? <InlineAlert className="mt-4">{error}</InlineAlert> : null}
          {continued === companyId ? <p role="status" className="mt-4">Allowed 12 more runs.</p> : null}

          {allSections.needsYou.length > 0 ? (
            <section
              className="inbox-section"
              aria-labelledby="inbox-needs-heading"
              hidden={visibleNeedsCount === 0}
            >
              <h2 className="label" id="inbox-needs-heading">
                Needs you
              </h2>
              <ul className="inbox-list" data-kind="needs" data-testid="inbox-needs-list">
                {allSections.needsYou.map((item) =>
                  renderItem(item, "needs", visibleItemIds.has(item.id)),
                )}
              </ul>
            </section>
          ) : null}

          {allSections.toRead.length > 0 ? (
            <section
              className="inbox-section"
              aria-labelledby="inbox-toread-heading"
              hidden={visibleToReadCount === 0}
            >
              <h2 className="label" id="inbox-toread-heading">
                To read
              </h2>
              <ul className="inbox-list" data-kind="rows" data-testid="inbox-toread-list">
                {allSections.toRead.map((item) =>
                  renderItem(item, "to_read", visibleItemIds.has(item.id)),
                )}
              </ul>
            </section>
          ) : null}

          {!filtering && needsYou.length === 0 && toRead.length === 0 && !noMatches ? (
            <p className="home-note" data-testid="inbox-empty">
              Nothing waiting for you right now.
            </p>
          ) : null}

          {noMatches ? (
            <p className="home-note" data-testid="inbox-no-matches">
              No items match your search and kind filters.
            </p>
          ) : null}

          {allSections.earlier.length > 0 ? (
            <details
              className="inbox-earlier"
              data-filtering={filtering ? "true" : undefined}
              data-testid={filtering ? "inbox-earlier-active" : "inbox-earlier"}
              open={filtering ? true : undefined}
              hidden={visibleEarlierCount === 0}
            >
              <summary>Earlier ({earlier.length})</summary>
              {filtering ? <h2 className="label">Earlier</h2> : null}
              <ul className="inbox-list" data-kind="rows">
                {allSections.earlier.map((item) =>
                  renderItem(item, "earlier", visibleItemIds.has(item.id)),
                )}
              </ul>
            </details>
          ) : null}
        </div>
      </div>
    </div>
  );
}

function InboxReplyForm({
  companyId,
  item,
  displayTitle,
  value,
  onChange,
  disabled,
  onSubmit,
}: {
  companyId: CompanyId | null;
  item: InboxItem;
  displayTitle: string;
  value: string;
  onChange: (next: string) => void;
  disabled: boolean;
  onSubmit: () => void;
}) {
  const textareaRef = useRef<HTMLTextAreaElement>(null);
  return (
    <form
      className="inbox-reply"
      onSubmit={(e) => {
        e.preventDefault();
        onSubmit();
      }}
    >
      <textarea
        ref={textareaRef}
        className="inbox-reply-input"
        rows={2}
        aria-label={
          item.kind === "action_needed"
            ? `Reply to ${displayTitle}`
            : `Answer ${displayTitle}`
        }
        placeholder={
          item.kind === "action_needed"
            ? "Confirm what you did or reply…"
            : "Write your answer…"
        }
        value={value}
        onChange={(e) => onChange(e.target.value)}
        disabled={disabled}
      />
      <VoiceDictateButton
        inputRef={textareaRef}
        value={value}
        onChange={onChange}
        companyId={companyId}
        disabled={disabled}
        label={item.kind === "action_needed" ? "Dictate reply" : "Dictate answer"}
      />
      <button type="submit" className="btn" disabled={disabled}>
        Send
      </button>
    </form>
  );
}

/**
 * Resolves an approval inbox item whose body looks like serialized tracker JSON ONLY when
 * the user deliberately expands that item (no per-row fanout). If the fetched approval is
 * verified as `tracker_write`, renders status-aware tracker details; if it is a non-tracker
 * approval, renders its normal markdown body; on failure, never dumps raw JSON.
 */
function ExpandedUnresolvedApprovalDetails({
  companyId,
  approvalId,
  agentsById,
  fallbackBody,
}: {
  companyId: CompanyId;
  approvalId: string;
  agentsById: ReadonlyMap<AgentId, Agent>;
  fallbackBody: string;
}) {
  const approvalQuery = useApproval(companyId, approvalId);

  if (approvalQuery.isPending) {
    return (
      <p className="inbox-item-preview" data-testid="inbox-approval-loading">
        Loading approval details…
      </p>
    );
  }

  if (approvalQuery.isError || !approvalQuery.data) {
    return (
      <p className="inbox-item-preview" data-testid="inbox-approval-error">
        Could not load approval details. Use Open approval to view it.
      </p>
    );
  }

  const approval = approvalQuery.data;
  if (approval.kind === TRACKER_WRITE_KIND) {
    const trackerWrite = trackerWriteFromApproval(approval);
    if (trackerWrite) {
      return (
        <div className="space-y-2">
          <TrackerWriteSummary request={trackerWrite} agentsById={agentsById} />
          <TrackerWriteCard
            request={trackerWrite}
            status={approval.status}
            agentsById={agentsById}
          />
        </div>
      );
    }
    return (
      <p className="inbox-item-preview" data-testid="inbox-approval-error">
        Could not read tracker update details. Use Open approval to view it.
      </p>
    );
  }

  return fallbackBody ? (
    <div className="inbox-item-body">
      <SafeMarkdown content={fallbackBody} className="needs-md" />
    </div>
  ) : null;
}
