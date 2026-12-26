import { AgentFace } from "../AgentFace";
import { whenWords } from "./botList";
import type { More } from "./BotTranscript";
import type { SearchHit } from "./chatTypes";
import { markWords } from "./chatWords";
import { GoTo } from "./GoTo";
import type { Go, Loadable } from "./types";
import "./bots.css";
import "./botChat.css";

export interface ChatSearchProps {
  search: string;
  hits: Loadable<SearchHit>;
  now: number;
  /** Opens the chat at that message. */
  link: (hit: SearchHit) => Go;
  onRetry?: () => void;
  /** Set while there are more. */
  more?: More;
}

/** The messages the search found, for `searchResults` of `BotRail`: all chats and threads, also archived ones. */
export function ChatSearch({ search, hits, now, link, onRetry, more }: ChatSearchProps) {
  if (hits === "loading") return <p className="bot-say" role="status">Searching messages…</p>;
  if (hits === "failed") {
    return (
      <div className="bot-say" role="alert">
        <p>The messages could not be searched.</p>
        {onRetry ? <button type="button" className="btn" onClick={onRetry}>Try again</button> : null}
      </div>
    );
  }
  if (hits.length === 0) {
    return <p className="bot-say" role="status">No message found for “<bdi>{search.trim()}</bdi>”.</p>;
  }
  return (
    <section className="chat-hits" aria-label="Messages found">
      <ul>
        {hits.map((hit) => (
          <li key={`${hit.task_id}-${hit.seq}`}>
            <Hit hit={hit} search={search} now={now} go={link(hit)} />
          </li>
        ))}
      </ul>
      {more ? <LoadMore more={more} words="Show more messages" /> : null}
    </section>
  );
}

function Hit({ hit, search, now, go }: { hit: SearchHit; search: string; now: number; go: Go }) {
  return (
    <GoTo go={go} className="bot-row">
      <AgentFace id={hit.agent_id} name={hit.bot} />
      <span className="bot-text">
        <span className="bot-head">
          <b className="bots-cut" dir="auto">{hit.bot}</b>
          {hit.thread || hit.archived ? (
            <span className="bot-tag chat-hit-thread bots-cut">
              {hit.archived ? (hit.thread ? "Archived: " : "Archived") : ""}
              <bdi>{hit.thread}</bdi>
            </span>
          ) : null}
        </span>
        <span className="bot-line bots-cut" dir="auto">
          {hit.from === "owner" ? "You: " : ""}
          {markWords(hit.text, search).map((piece, i) =>
            piece.found ? <mark key={i}>{piece.text}</mark> : <span key={i}>{piece.text}</span>,
          )}
        </span>
      </span>
      <span className="bot-when">{whenWords(hit.at, now)}</span>
    </GoTo>
  );
}

/** The next page of a list, with its failure in the same place. */
export function LoadMore({ more, words }: { more: More; words: string }) {
  return (
    <div className="chat-load">
      {more.failed ? <p role="alert">The rest could not be loaded.</p> : null}
      <button type="button" className="btn btn-plain" disabled={more.loading} onClick={more.onLoad}>
        {more.loading ? "Loading…" : more.failed ? "Try again" : words}
      </button>
    </div>
  );
}
