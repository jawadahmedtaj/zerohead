import * as DropdownMenu from "@radix-ui/react-dropdown-menu";
import {
  BellOff,
  BookOpen,
  Check,
  Ellipsis,
  History,
  Inbox,
  Pin,
  Plus,
  Repeat,
  Search,
  Settings,
  Wallet,
  X,
} from "lucide-react";
import { useId, useRef, type ReactNode } from "react";
import { AgentFace } from "../AgentFace";
import { botLine, botName, moodOfRow, countWords, findNames, orderBots, whenWords } from "./botList";
import { GoTo } from "./GoTo";
import { ThreadLines } from "./ThreadLines";
import type { BotRow, CompanyChoice, Go, RailPlace, ThreadRow } from "./types";
import { ViewSwitch, type View } from "./ViewSwitch";
import "./bots.css";

const MENU = [
  { to: "company_memory", label: "Company memory", icon: BookOpen },
  { to: "old_chats", label: "Old chats", icon: History },
  { to: "routines", label: "Routines", icon: Repeat },
  { to: "spending", label: "Spending", icon: Wallet },
  { to: "settings", label: "Settings", icon: Settings },
] as const;

export interface BotRailProps {
  bots: readonly BotRow[];
  /** Unset: the bots are there. */
  state?: "loading" | "failed";
  onRetry?: () => void;
  /** Said in place of the bots, when there is a reason why none can be shown. */
  notice?: ReactNode;
  /** Now, in epoch milliseconds: decides between a time, a day and a date. */
  now: number;
  /** What is open beside the list. */
  current?: RailPlace;
  link: (place: RailPlace) => Go;
  onView: (view: View) => void;
  search: string;
  onSearch: (search: string) => void;
  /** The messages found, drawn under the names found here. It says itself when it found none. */
  searchResults?: ReactNode;
  onNewBot: () => void;
  /** Starts a thread with a bot from its row. Unset: no row has the button. */
  onNewThread?: (agentId: string) => void;
  /** Everything in the Inbox that waits for the owner, not only what bots ask. */
  needsYou: number;
  /** The running line as Workspace draws it, which also knows work and holds outside the chats. */
  line?: { needsYou: boolean; running: boolean };
  companies: readonly CompanyChoice[];
  companyId: string;
  onCompany: (id: string) => void;
  /** The bots whose list of threads is open. */
  openThreads: readonly string[];
  onToggleThreads: (agentId: string) => void;
}

/**
 * The left side of Chats, and the whole list on a phone (plan 51 §3): the switch, search, New bot,
 * the menu, Needs you, then the bots with their threads. It owns no state.
 */
export function BotRail(props: BotRailProps) {
  const { bots, now, current, link, search, needsYou } = props;
  const searching = search.trim() !== "";
  const running = bots.some(
    (bot) => bot.state === "working" || bot.threads.some((thread) => thread.state === "working"),
  );
  return (
    <nav className="bot-rail" aria-label="Chats">
      <div className="bot-rail-top">
        <ViewSwitch view="chats" onView={props.onView} />
        <div className="bot-find">
          <SearchBox search={search} onSearch={props.onSearch} />
          <button type="button" className="bot-square" aria-label="New bot" onClick={props.onNewBot}>
            <Plus className="icon" aria-hidden="true" />
          </button>
          <RailMenu {...props} />
        </div>
        <GoTo
          go={link({ to: "needs" })}
          className="bot-needs"
          aria-current={current?.to === "needs" ? "page" : undefined}
          aria-label={needsYou > 0 ? `Needs you, ${needsYou}` : "Needs you, nothing waits"}
        >
          <Inbox className="icon" aria-hidden="true" />
          Needs you
          {needsYou > 0 ? <span className="bot-needs-count">{countWords(needsYou)}</span> : null}
        </GoTo>
      </div>
      <div
        className="runline"
        aria-hidden="true"
        data-tone={(props.line?.needsYou ?? needsYou > 0) ? "amber" : "still"}
        data-running={(props.line?.running ?? running) || undefined}
      />
      <div className="bot-list">
        {props.state === "loading" ? (
          <p className="bot-say" role="status">Loading your bots…</p>
        ) : props.state === "failed" ? (
          <div className="bot-say" role="alert">
            <p>Your bots could not be loaded.</p>
            {props.onRetry ? (
              <button type="button" className="btn" onClick={props.onRetry}>Try again</button>
            ) : null}
          </div>
        ) : props.notice ? (
          <div className="bot-say">{props.notice}</div>
        ) : searching ? (
          <Found {...props} />
        ) : bots.length === 0 ? (
          <div className="bot-say">
            <p>No bots yet. A bot has its own chat, files and memory.</p>
            <button type="button" className="btn" onClick={props.onNewBot}>New bot</button>
          </div>
        ) : (
          <ul>
            {orderBots(bots).map((bot) => {
              const id = bot.agent_id;
              const here = current && "agent_id" in current && current.agent_id === id ? current : undefined;
              return (
                <li key={id} data-threads={bot.threads.length > 0 || undefined}>
                  <BotLink
                    bot={bot}
                    now={now}
                    go={link({ to: "bot", agent_id: id })}
                    current={here?.to === "bot"}
                    onNewThread={props.onNewThread}
                  />
                  <ThreadLines
                    botName={bot.name}
                    threads={bot.threads}
                    currentId={here?.to === "thread" ? here.task_id : undefined}
                    open={props.openThreads.includes(id)}
                    onToggle={() => props.onToggleThreads(id)}
                    link={(thread) => link({ to: "thread", agent_id: id, task_id: thread.task_id })}
                  />
                </li>
              );
            })}
          </ul>
        )}
      </div>
    </nav>
  );
}

function SearchBox({ search, onSearch }: Pick<BotRailProps, "search" | "onSearch">) {
  const id = useId();
  const input = useRef<HTMLInputElement>(null);
  return (
    <div className="bot-search">
      <label htmlFor={id}>
        <Search className="icon" aria-hidden="true" />
        <span className="sr-only">Search bots and messages</span>
      </label>
      <input
        id={id}
        ref={input}
        type="search"
        placeholder="Search"
        autoComplete="off"
        value={search}
        onChange={(event) => onSearch(event.target.value)}
      />
      {search ? (
        <button
          type="button"
          className="bot-search-clear"
          aria-label="Clear the search"
          onClick={() => {
            onSearch("");
            input.current?.focus();
          }}
        >
          <X className="icon" aria-hidden="true" />
        </button>
      ) : null}
    </div>
  );
}

function BotLink({
  bot,
  now,
  go,
  current,
  onNewThread,
}: {
  bot: BotRow;
  now: number;
  go: Go;
  current: boolean;
  onNewThread: BotRailProps["onNewThread"];
}) {
  const when = whenWords(bot.last_at, now);
  const row = (
    <GoTo
      go={go}
      className="bot-row"
      aria-current={current ? "page" : undefined}
      aria-label={botName(bot, when)}
    >
      <AgentFace id={bot.agent_id} name={bot.name} look={bot.look} mood={moodOfRow(bot)} />
      <span className="bot-text">
        <span className="bot-head">
          <b className="bots-cut" dir="auto">{bot.name}</b>
          {bot.lead ? <span className="bot-tag">Lead</span> : null}
          {bot.pinned && !bot.lead ? <Pin className="bot-mark" aria-hidden="true" /> : null}
          {bot.muted ? <BellOff className="bot-mark" aria-hidden="true" /> : null}
        </span>
        <span className="bot-line bots-cut" dir="auto">{botLine(bot)}</span>
      </span>
      <span className="bot-when">
        {when}
        {bot.unread > 0 ? <span className="bot-unread">{countWords(bot.unread)} new</span> : null}
      </span>
    </GoTo>
  );
  if (!onNewThread || bot.read_only || bot.state === "archived") return row;
  return (
    <div className="bot-item">
      {row}
      <button
        type="button"
        className="bot-add"
        aria-label={`New thread with ${bot.name}`}
        title="New thread"
        onClick={() => onNewThread(bot.agent_id)}
      >
        <Plus className="icon" aria-hidden="true" />
      </button>
    </div>
  );
}

/** What the search finds by name, and under it the messages the screen found. */
function Found({ bots, search, now, link, searchResults, onNewThread }: BotRailProps) {
  const hits = findNames(bots, search);
  if (hits.length === 0 && !searchResults) {
    return (
      <p className="bot-say" role="status">
        Nothing found for “{search.trim()}”.
      </p>
    );
  }
  return (
    <>
      {hits.length > 0 ? (
        <ul aria-label="Bots and threads found">
          {hits.map(({ bot, thread }) => (
            <li key={thread?.task_id ?? bot.agent_id}>
              {thread ? (
                <ThreadHit bot={bot} thread={thread} link={link} />
              ) : (
                <BotLink
                  bot={bot}
                  now={now}
                  go={link({ to: "bot", agent_id: bot.agent_id })}
                  current={false}
                  onNewThread={onNewThread}
                />
              )}
            </li>
          ))}
        </ul>
      ) : null}
      {searchResults}
    </>
  );
}

function ThreadHit({ bot, thread, link }: { bot: BotRow; thread: ThreadRow; link: BotRailProps["link"] }) {
  return (
    <GoTo go={link({ to: "thread", agent_id: bot.agent_id, task_id: thread.task_id })} className="bot-row">
      <AgentFace id={bot.agent_id} name={bot.name} look={bot.look} mood={moodOfRow(bot)} />
      <span className="bot-text">
        <b className="bots-cut" dir="auto">{thread.title}</b>
        <span className="bot-line bots-cut">Thread with {bot.name}</span>
      </span>
    </GoTo>
  );
}

function RailMenu({ link, companies, companyId, onCompany }: BotRailProps) {
  const company = companies.find((choice) => choice.id === companyId);
  return (
    <DropdownMenu.Root modal={false}>
      <DropdownMenu.Trigger asChild>
        <button type="button" className="bot-square" aria-label={company ? `Menu of ${company.name}` : "Menu"}>
          <Ellipsis className="icon" aria-hidden="true" />
        </button>
      </DropdownMenu.Trigger>
      <DropdownMenu.Portal>
        <DropdownMenu.Content className="menu bot-menu" align="end" sideOffset={6} collisionPadding={8}>
          {MENU.map(({ to, label, icon: Icon }) => {
            const go = link({ to });
            // A place the screen has no way to is left out.
            if (!go.href && !go.onPress) return null;
            return (
              <DropdownMenu.Item key={to} asChild>
                <GoTo go={go} className="menu-item">
                  <Icon className="icon" aria-hidden="true" />
                  {label}
                </GoTo>
              </DropdownMenu.Item>
            );
          })}
          {companies.length > 1 ? (
            <DropdownMenu.RadioGroup
              value={companyId}
              onValueChange={(id) => {
                if (id !== companyId) onCompany(id);
              }}
            >
              <DropdownMenu.Separator className="menu-sep" />
              <DropdownMenu.Label className="menu-label">Company</DropdownMenu.Label>
              {companies.map((choice) => (
                <DropdownMenu.RadioItem key={choice.id} value={choice.id} className="menu-item">
                  <span className="bots-cut" dir="auto">{choice.name}</span>
                  <DropdownMenu.ItemIndicator asChild>
                    <Check className="menu-check" aria-hidden="true" />
                  </DropdownMenu.ItemIndicator>
                </DropdownMenu.RadioItem>
              ))}
            </DropdownMenu.RadioGroup>
          ) : null}
        </DropdownMenu.Content>
      </DropdownMenu.Portal>
    </DropdownMenu.Root>
  );
}
