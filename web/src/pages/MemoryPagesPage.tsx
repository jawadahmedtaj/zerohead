import { useEffect, useMemo, useRef, useState } from "react";
import { Link } from "react-router";
import { useKnownAgents, useMemoryPages, useMemoryProposals, useMemorySearch, useTeams } from "../api/hooks";
import { useApi } from "../api/provider";
import { hasBotFiles, hasSkills, hasTeamMemory } from "../api/serverInfo";
import type { Agent, AgentId, CompanyId, MemoryAuthor, MemoryPageInfo, Team } from "../api/types";
import { ErrorState, OfflineState } from "../components/ui";
import { agoWords, asSentence, proposalTitle } from "../lib/agentsState";
import { PRIVATE_FILES_WARNING } from "../lib/botFiles";
import { formatErrorMessage } from "../lib/errors";
import {
  MEMORY_FOLDERS,
  PAGES_SHOWN,
  formatProposalAuthor,
  memoryPageHref,
  memorySentence,
  pagesByRecency,
} from "../lib/memory";
import { teamPath } from "../lib/teams";
import { useNow } from "../lib/useNow";
import { hitPlace, memoryName, memoryReaders, readOnlyNote, useMemoryScope } from "../lib/memoryScope";
import { SearchSnippet } from "../components/memory/SearchSnippet";
import { useMemoryPathWords } from "../lib/useMemoryPathWords";

const DEBOUNCE_MS = 250;
const SLIPS_SHOWN = 3;

const OTHER_FOLDER = "other";
const UNKNOWN_TEAM = "teams";
const UNKNOWN_EDITOR = "unknown";

type PageSort = "recent" | "title";

interface BrowseOption {
  /** What a page is matched on. It may hold an ID, so it never reaches the screen. */
  key: string;
  /** What the menu shows and uses as its value: unique among the options. */
  label: string;
}

/** The folder a page is browsed under: a known folder, a known team's, or a shared fallback. */
function folderOf(path: string, teams: readonly Team[]): BrowseOption {
  const [top, next, ...rest] = path.split("/");
  if (top === "teams" && next && rest.length > 0) {
    const team = teams.find((t) => t.id === next);
    return team
      ? { key: `teams/${team.id}`, label: `Team: ${teamPath(team, teams)}` }
      : { key: UNKNOWN_TEAM, label: "Unknown team" };
  }
  const folder = next === undefined ? undefined : MEMORY_FOLDERS.find((f) => f.id === top);
  return folder ? { key: folder.id, label: folder.title } : { key: OTHER_FOLDER, label: "Other" };
}

/** Who last changed a page. An editor with no readable name is unknown, never an ID. */
function editorOf(
  author: MemoryAuthor | null | undefined,
  agentsById: ReadonlyMap<AgentId, Agent>,
): BrowseOption {
  const unknown = { key: UNKNOWN_EDITOR, label: "Unknown editor" };
  if (!author) return unknown;
  if (author.id === "user") return { key: author.id, label: "You" };
  if (author.id === "system") return { key: author.id, label: "zerohead" };
  const id = author.id.replace(/^agent:/, "");
  const name = (agentsById.get(id)?.name ?? author.name).trim();
  const isId =
    (id !== "" && name.includes(id)) ||
    name.startsWith("agent:") ||
    /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-/i.test(name);
  return !name || isId ? unknown : { key: author.id, label: name };
}

/** One option per key, in label order; a second option with the same name gets a number. */
function browseOptions(found: readonly BrowseOption[]): BrowseOption[] {
  const byKey = new Map<string, string>();
  for (const { key, label } of found) if (!byKey.has(key)) byKey.set(key, label);
  const used = new Set<string>();
  return [...byKey]
    .map(([key, label]) => ({ key, label }))
    .sort((a, b) => a.label.localeCompare(b.label) || a.key.localeCompare(b.key))
    .map(({ key, label }) => {
      let unique = label;
      for (let n = 2; used.has(unique); n += 1) unique = `${label} (${n})`;
      used.add(unique);
      return { key, label: unique };
    });
}

function pagesByTitle(pages: readonly MemoryPageInfo[]): MemoryPageInfo[] {
  return [...pages].sort(
    (a, b) =>
      a.title.localeCompare(b.title, undefined, { numeric: true, sensitivity: "base" }) ||
      a.path.localeCompare(b.path),
  );
}

function BrowseSelect({
  label,
  all,
  options,
  selected,
  onSelect,
  selectRef,
}: {
  label: string;
  all: string;
  options: readonly BrowseOption[];
  selected: BrowseOption | undefined;
  onSelect: (key: string | null) => void;
  selectRef?: React.Ref<HTMLSelectElement>;
}) {
  return (
    <label className="inbox-filter-item">
      <span className="inbox-filter-label">{label}</span>
      <select
        ref={selectRef}
        className="inbox-filter-select"
        value={selected?.label ?? ""}
        onChange={(e) => onSelect(options.find((o) => o.label === e.target.value)?.key ?? null)}
      >
        <option value="">{all}</option>
        {options.map((option) => (
          <option key={option.key} value={option.label}>
            {option.label}
          </option>
        ))}
      </select>
    </label>
  );
}

/**
 * Memory: one sentence that says its state, the proposals that wait for the owner (amber), the
 * pages newest first and a search. The change feed, search results page and the proposals'
 * review screen are one link away.
 */
export function MemoryPagesPage() {
  const { activeCompanyId } = useApi();
  const { agentId } = useMemoryScope();
  if (!activeCompanyId) return null;
  // A new key per company and memory, so no search, filter or open list carries over.
  return <MemoryPagesList key={`${activeCompanyId}/${agentId ?? ""}`} companyId={activeCompanyId} />;
}

function MemoryPagesList({ companyId }: { companyId: CompanyId }) {
  const { connection, reconnectNow } = useApi();
  const pathWords = useMemoryPathWords();
  const scope = useMemoryScope();
  const teamMemory = hasTeamMemory(connection.server);
  // The same query `useMemoryPathWords` reads, so it asks nothing more.
  const teamsData = useTeams(teamMemory ? companyId : null).data;
  const pagesQuery = useMemoryPages(companyId, undefined, scope.agentId);
  const proposalsQuery = useMemoryProposals(companyId, scope.agentId);
  const agentsQuery = useKnownAgents(companyId);
  const now = useNow(true, 30_000);

  const [input, setInput] = useState("");
  const [query, setQuery] = useState("");
  const [showAll, setShowAll] = useState(false);
  const [showAllSlips, setShowAllSlips] = useState(false);
  const [folderKey, setFolderKey] = useState<string | null>(null);
  const [editorKey, setEditorKey] = useState<string | null>(null);
  const [sort, setSort] = useState<PageSort>("recent");
  const folderSelect = useRef<HTMLSelectElement>(null);
  useEffect(() => {
    const trimmed = input.trim();
    if (!trimmed) {
      setQuery("");
      return;
    }
    const timer = window.setTimeout(() => setQuery(trimmed), DEBOUNCE_MS);
    return () => window.clearTimeout(timer);
  }, [input]);
  const agentFiles = scope.agentId !== null && hasBotFiles(connection.server);
  const search = useMemorySearch(companyId, query, { agentId: scope.agentId, both: agentFiles });

  const pages = useMemo(() => pagesByRecency(pagesQuery.data ?? []), [pagesQuery.data]);
  const proposals = useMemo(
    () => [...(proposalsQuery.data ?? [])].sort((a, b) => a.created_at - b.created_at),
    [proposalsQuery.data],
  );
  const agentsById = useMemo(() => new Map((agentsQuery.data ?? []).map((a) => [a.id, a])), [agentsQuery.data]);
  const existing = useMemo(() => new Set(pages.map((p) => p.path)), [pages]);
  const waitingPaths = useMemo(() => new Set(proposals.map((p) => p.path)), [proposals]);

  const browse = useMemo(
    () =>
      pages.map((page) => ({
        page,
        folder: folderOf(page.path, teamsData ?? []),
        editor: editorOf(page.changed_by, agentsById),
      })),
    [pages, teamsData, agentsById],
  );
  const folders = useMemo(() => browseOptions(browse.map((b) => b.folder)), [browse]);
  const editors = useMemo(() => browseOptions(browse.map((b) => b.editor)), [browse]);
  // A choice whose last page is gone is no choice any more.
  const folder = folders.find((o) => o.key === folderKey);
  const editor = editors.find((o) => o.key === editorKey);
  const filtering = Boolean(folder || editor);
  const matching = useMemo(() => {
    const kept = browse
      .filter((b) => (!folder || b.folder.key === folder.key) && (!editor || b.editor.key === editor.key))
      .map((b) => b.page);
    return sort === "title" ? pagesByTitle(kept) : kept;
  }, [browse, folder, editor, sort]);
  const pathLabel = (path: string) =>
    teamMemory && folderOf(path, teamsData ?? []).key === UNKNOWN_TEAM
      ? path.replace(/^teams\/[^/]+/, "teams/Unknown team")
      : pathWords(path);
  const resetBrowse = () => {
    setFolderKey(null);
    setEditorKey(null);
    setSort("recent");
    // The button turns off, so the focus goes to the first control rather than nowhere.
    folderSelect.current?.focus();
  };

  const loaded = pagesQuery.data !== undefined;
  const offline = !loaded && !pagesQuery.isError && connection.state !== "connected";
  const loading = !loaded && !pagesQuery.isError && !offline;
  const sentence = loaded ? memorySentence(pages.length, proposals.length, scope.agentName) : null;
  let sub: string | undefined = sentence?.sub;
  if (loading) sub = "Loading your memory.";
  if (offline) sub = "Not connected to zerohead yet, so there is nothing to show.";

  const searching = query.length > 0;
  const hits = search.data ?? [];
  const shownPages = showAll ? matching : matching.slice(0, PAGES_SHOWN);
  const shownSlips = showAllSlips ? proposals : proposals.slice(0, SLIPS_SHOWN);

  return (
    <div className="home memory-page">
      <div className="home-body">
        <div className="col">
          <header className="top">
            <div className="top-text">
              {scope.agentId ? (
                <p className="crumb">
                  <Link to="/agents">Team</Link> /{" "}
                  <Link to={`/agents/${encodeURIComponent(scope.agentId)}`}>{scope.agentName ?? "Agent"}</Link> /
                  Memory
                </p>
              ) : null}
              <h1 className="say">
                {sentence ? (
                  <>
                    {sentence.before}
                    {sentence.underlined ? <u>{sentence.underlined}</u> : null}
                    {sentence.after}
                  </>
                ) : loading ? (
                  "One moment."
                ) : (
                  "Memory"
                )}
              </h1>
              {sub ? <p className="sub">{sub}</p> : null}
            </div>
            {scope.readOnly ? null : (
              <div className="top-acts">
                {hasSkills(connection.server) ? (
                  <Link to={`${scope.base}/skills`} className="btn btn-plain">
                    Skills
                  </Link>
                ) : null}
                <Link to={`${scope.base}/new`} className="btn">
                  New page
                </Link>
              </div>
            )}
          </header>
          {readOnlyNote(scope) ? (
            <p className="home-note" role="note">
              {readOnlyNote(scope)}
            </p>
          ) : null}

          {agentFiles && scope.agentId ? (
            <div className="own-memory-about">
              <p>
                {scope.independent ? (
                  `This is kept apart from company memory. `
                ) : (
                  <>
                    What others should know goes in <Link to="/memory">company memory</Link>.{" "}
                  </>
                )}
                {scope.agentName ?? "The agent"}'s instructions and notes are on{" "}
                <Link to={`/agents/${encodeURIComponent(scope.agentId)}`}>its page</Link>.
              </p>
              <p>{PRIVATE_FILES_WARNING}</p>
            </div>
          ) : null}

          {shownSlips.length > 0 && !scope.readOnly ? (
            <ul className="slips" aria-label="Memory pages waiting for your review">
              {shownSlips.map((proposal) => {
                const author = formatProposalAuthor(proposal.author, agentsById);
                const title = proposalTitle(proposal);
                const isUpdate = existing.has(proposal.path);
                return (
                  <li key={proposal.id} className="slip">
                    <div className="slip-body">
                      <p className="slip-say">
                        <b>{author}</b>{" "}
                        {isUpdate
                          ? `proposes a change to the memory page ${title}.`
                          : `wrote a memory page, ${title}.`}
                      </p>
                      <p className="slip-meta">
                        {isUpdate
                          ? `${scope.agentId ? `${memoryReaders(scope)} reads` : "Agents read"} the old page until you approve the change.`
                          : `It waits for your review before ${memoryReaders(scope)} can read it.`}{" "}
                        {asSentence(`Proposed ${agoWords(proposal.created_at, now)}`)}
                      </p>
                    </div>
                    <div className="slip-acts">
                      <Link to={`${scope.base}/proposals`} className="btn btn-main">
                        Read it
                      </Link>
                    </div>
                  </li>
                );
              })}
              {proposals.length > SLIPS_SHOWN && !showAllSlips ? (
                <li>
                  <button type="button" className="link-btn" onClick={() => setShowAllSlips(true)}>
                    Show all {proposals.length}
                  </button>
                </li>
              ) : null}
            </ul>
          ) : null}

          <nav className="filters" aria-label="Memory">
            <Link to={scope.base} className="filter" aria-current="true">
              Pages
              {loaded ? <span className="filter-count">{pages.length}</span> : null}
            </Link>
            <Link to={`${scope.base}/changes`} className="filter">
              Changes
            </Link>
            <Link to={`${scope.base}/proposals`} className="filter">
              Waiting for review
              {proposalsQuery.data ? (
                <span className="filter-count" data-you={proposals.length > 0 ? "true" : undefined}>
                  {proposals.length}
                </span>
              ) : null}
            </Link>
            <input
              className="search-in"
              type="search"
              placeholder="Search memory"
              aria-label="Search memory"
              autoComplete="off"
              value={input}
              onChange={(e) => setInput(e.target.value)}
            />
          </nav>

          {offline ? (
            <OfflineState resource="memory pages" onReconnect={reconnectNow} />
          ) : pagesQuery.isError ? (
            <ErrorState
              title="Could not load memory pages"
              message={formatErrorMessage(pagesQuery.error, `Could not load ${memoryName(scope)}.`)}
              onRetry={() => void pagesQuery.refetch()}
            />
          ) : searching ? (
            search.isLoading ? (
              <p className="home-note" role="status">
                Searching memory.
              </p>
            ) : search.isError ? (
              <ErrorState
                title="Search failed"
                message={formatErrorMessage(search.error, "Could not search memory.")}
                onRetry={() => void search.refetch()}
              />
            ) : hits.length === 0 ? (
              <p className="home-note" role="status">
                No page matches “{query}”.
              </p>
            ) : (
              <ul className="task-list" aria-label={`Pages matching ${query}`}>
                {hits.map((hit) => {
                  const place = hitPlace(scope, hit);
                  return (
                    <li key={`${hit.scope ?? ""}:${hit.path}`}>
                      <Link to={memoryPageHref(hit.path, place.base)} className="task-row">
                        <span className="task-main">
                          <span className="task-title">{hit.title}</span>
                          <span className="path">{pathLabel(hit.path)}</span>
                          {hit.snippet.length > 0 ? <SearchSnippet parts={hit.snippet} /> : null}
                        </span>
                        {place.label ? <span className="task-state">{place.label}</span> : null}
                      </Link>
                    </li>
                  );
                })}
              </ul>
            )
          ) : loading || pages.length === 0 ? null : (
            <>
              <div className="inbox-filters" role="group" aria-label="Browse memory pages">
                <BrowseSelect
                  label="Folder"
                  all="All folders"
                  options={folders}
                  selected={folder}
                  onSelect={setFolderKey}
                  selectRef={folderSelect}
                />
                <BrowseSelect
                  label="Last editor"
                  all="All editors"
                  options={editors}
                  selected={editor}
                  onSelect={setEditorKey}
                />
                <label className="inbox-filter-item">
                  <span className="inbox-filter-label">Sort by</span>
                  <select
                    className="inbox-filter-select"
                    value={sort}
                    onChange={(e) => setSort(e.target.value === "title" ? "title" : "recent")}
                  >
                    <option value="recent">Newest change</option>
                    <option value="title">Title, A to Z</option>
                  </select>
                </label>
                <button
                  type="button"
                  className="btn"
                  disabled={!filtering && sort === "recent"}
                  onClick={resetBrowse}
                >
                  Reset
                </button>
              </div>
              <p className={filtering ? "home-note" : undefined} role="status">
                {!filtering
                  ? null
                  : matching.length === 0
                    ? "No pages match this folder and editor."
                    : `${matching.length} of ${pages.length} ${pages.length === 1 ? "page" : "pages"}`}
              </p>
              {matching.length > 0 ? (
                <ul className="task-list" aria-label="Memory pages">
                  {shownPages.map((page) => {
                    const author = page.changed_by ? editorOf(page.changed_by, agentsById).label : null;
                    const waiting = waitingPaths.has(page.path);
                    return (
                      <li key={page.path}>
                        <Link to={memoryPageHref(page.path, scope.base)} className="task-row">
                          <span className="task-main">
                            <span className="task-title">{page.title}</span>
                            <span className="path">{pathLabel(page.path)}</span>
                          </span>
                          <span className="task-state" data-tone={waiting ? "you" : undefined}>
                            {waiting ? (
                              <>
                                <span className="dot" data-tone="you" aria-hidden="true" />
                                A change waits for review
                              </>
                            ) : page.changed_at ? (
                              `${author ? `${author}, ` : ""}${agoWords(page.changed_at, now)}`
                            ) : null}
                          </span>
                        </Link>
                      </li>
                    );
                  })}
                </ul>
              ) : null}
              {matching.length > PAGES_SHOWN && !showAll ? (
                <p className="raw">
                  <button type="button" onClick={() => setShowAll(true)}>
                    Show all {matching.length}
                  </button>
                </p>
              ) : null}
            </>
          )}
        </div>
      </div>
    </div>
  );
}
