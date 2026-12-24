import { ArrowLeft, FileText, Folder, FolderArchive, Plus, Repeat, X } from "lucide-react";
import { useId, useState, type ReactNode } from "react";
import { formatMoneyE7 } from "../../lib/money";
import { orderThreads, threadTone, threadWord, type LineTone } from "./botList";
import { GoTo } from "./GoTo";
import type {
  Go,
  Loadable,
  PanelFile,
  PanelRow,
  PanelSetting,
  PanelSpending,
  PanelWork,
  ThreadRow,
} from "./types";
import "./bots.css";

const WORK: { state: PanelWork["state"]; title: string; tone: LineTone; limit?: number }[] = [
  { state: "needs", title: "Needs you", tone: "needs" },
  { state: "working", title: "In progress", tone: "working" },
  { state: "planned", title: "Planned", tone: "still" },
  { state: "closed", title: "Closed", tone: "still", limit: 3 },
];

export type PanelSection = "work" | "threads" | "results" | "files" | "routines";

export interface BotPanelProps {
  botName: string;
  onClose: () => void;
  /** Without work that belongs to a thread: that is listed once, under Threads. */
  work: Loadable<PanelWork>;
  threads: Loadable<ThreadRow>;
  threadLink: (thread: ThreadRow) => Go;
  currentThreadId?: string;
  /** Left out when no thread can be started, as with an archived bot. */
  onNewThread?: () => void;
  archivedThreads?: Go & { count: number };
  /** The notes of the thread being read. */
  threadNotes?: Go;
  results: Loadable<PanelRow>;
  /** `soul.md`, `memory.md`, then the other pages. */
  files: Loadable<PanelFile>;
  /** Only for a bot that may read it. */
  companyMemory?: Go;
  routines: Loadable<PanelRow>;
  spending?: PanelSpending;
  settings: readonly PanelSetting[];
  /** The agent's page in Workspace. */
  workspace?: Go;
  onRetry?: (section: PanelSection) => void;
}

/**
 * The right side of Chats: a bot's work, threads, results, files, routines, spending and settings
 * (plan 51 §3). On a phone it is a full screen with Back. It shows what it is given, and owns only
 * whether a long list is shown whole.
 */
export function BotPanel(props: BotPanelProps) {
  const { botName, work, threads, onNewThread, archivedThreads, threadNotes, spending } = props;
  const retry = (section: PanelSection) => props.onRetry && (() => props.onRetry?.(section));
  return (
    <aside className="bot-panel" aria-label={`${botName}’s work and files`}>
      <div className="panel-top">
        <button type="button" className="bot-square panel-back" aria-label="Back to the chat" onClick={props.onClose}>
          <ArrowLeft className="icon" aria-hidden="true" />
        </button>
        <h2 className="bots-cut" dir="auto">{botName}</h2>
        <button type="button" className="bot-square panel-close" aria-label="Close" onClick={props.onClose}>
          <X className="icon" aria-hidden="true" />
        </button>
      </div>

      {typeof work === "string" ? (
        <Section title="Work">
          <Waiting list={work} onRetry={retry("work")} />
        </Section>
      ) : (
        WORK.map(({ state, title, tone, limit }) => {
          const rows = work.filter((item) => item.state === state);
          return rows.length > 0 ? (
            <Section key={state} title={title}>
              <Rows rows={rows} limit={limit} mark={() => <Dot tone={tone} />} />
            </Section>
          ) : null;
        })
      )}

      <Section title="Threads">
        {typeof threads === "string" ? (
          <Waiting list={threads} onRetry={retry("threads")} />
        ) : threads.length > 0 ? (
          <ul>
            {orderThreads(threads).map((thread) => (
              <li key={thread.task_id}>
                <GoTo
                  go={props.threadLink(thread)}
                  className="panel-row panel-thread"
                  aria-current={thread.task_id === props.currentThreadId ? "page" : undefined}
                >
                  <Dot tone={threadTone(thread.state)} />
                  <span className="bots-cut" dir="auto">{thread.title}</span>
                  <span className="panel-value">{threadWord(thread)}</span>
                </GoTo>
              </li>
            ))}
          </ul>
        ) : onNewThread ? null : (
          <p className="panel-say">None.</p>
        )}
        {onNewThread ? (
          <button type="button" className="panel-row" onClick={onNewThread}>
            <Plus className="icon" aria-hidden="true" />
            New thread
          </button>
        ) : null}
        {archivedThreads && archivedThreads.count > 0 ? (
          <GoTo go={archivedThreads} className="panel-row">
            <FolderArchive className="icon" aria-hidden="true" />
            <span className="panel-text">Archived threads</span>
            <span className="panel-value">{archivedThreads.count}</span>
          </GoTo>
        ) : null}
      </Section>

      <Section title="Results">
        <Rows rows={props.results} limit={5} mark={page} empty="Nothing yet." onRetry={retry("results")} />
      </Section>

      {threadNotes ? (
        <Section title="This thread">
          <Rows rows={[{ id: "notes", title: "Notes", ...threadNotes }]} mark={page} />
        </Section>
      ) : null}

      <Section title={`${botName}’s files`}>
        <Rows rows={props.files} mark={(file) => (file.folder ? folder() : page())} onRetry={retry("files")} />
        <p className="panel-say">
          A bot that can run commands on this computer could open another bot’s files. Undo puts a page
          back, but cannot take back what a bot has already read.
        </p>
      </Section>

      {props.companyMemory ? (
        <Section title="Shared with every bot in a team">
          <Rows rows={[{ id: "company", title: "Company memory", ...props.companyMemory }]} mark={folder} />
        </Section>
      ) : null}

      {typeof props.routines === "string" || props.routines.length > 0 ? (
        <Section title="Routines">
          <Rows
            rows={props.routines}
            limit={3}
            mark={() => <Repeat className="icon" aria-hidden="true" />}
            onRetry={retry("routines")}
          />
        </Section>
      ) : null}

      {spending ? (
        <Section title="Spending this month">
          <GoTo go={spending} className="panel-row">
            <span className="panel-text">{spendingWords(spending)}</span>
          </GoTo>
        </Section>
      ) : null}

      {props.settings.length > 0 ? (
        <Section title="Settings">
          <ul>
            {props.settings.map((setting) => (
              <li key={setting.id}>
                <GoTo go={setting} className="panel-row">
                  <span className="panel-text">
                    {setting.title}
                    {setting.note ? <small>{setting.note}</small> : null}
                  </span>
                  <span className="panel-value">{setting.value}</span>
                </GoTo>
              </li>
            ))}
          </ul>
        </Section>
      ) : null}

      {props.workspace ? (
        <GoTo go={props.workspace} className="btn panel-workspace">Open in Workspace</GoTo>
      ) : null}
    </aside>
  );
}

/** "$3.20 of $20.00 · Claude Code". A price that is not known is said and never shown as $0. */
export function spendingWords({ spent_e7, unpriced, budget_e7, tool }: PanelSpending): string {
  const budget = budget_e7 == null ? null : formatMoneyE7(budget_e7);
  const spent = formatMoneyE7(spent_e7);
  const parts =
    spent_e7 > 0
      ? [budget ? `${spent} of ${budget}` : spent, unpriced && "some replies have no known price"]
      : [unpriced ? "Price not known" : "Nothing yet", budget && `budget ${budget}`];
  return [...parts, tool].filter(Boolean).join(" · ");
}

const page = () => <FileText className="icon" aria-hidden="true" />;
const folder = () => <Folder className="icon" aria-hidden="true" />;

function Section({ title, children }: { title: string; children: ReactNode }) {
  const id = useId();
  return (
    <section aria-labelledby={id}>
      <h3 id={id}>{title}</h3>
      {children}
    </section>
  );
}

function Dot({ tone }: { tone: LineTone }) {
  return <span className="panel-dot" data-tone={tone} aria-hidden="true" />;
}

function Waiting({ list, onRetry }: { list: "loading" | "failed"; onRetry?: () => void }) {
  if (list === "loading") return <p className="panel-say" role="status">Loading…</p>;
  return (
    <div className="panel-say" role="alert">
      Could not be loaded.
      {onRetry ? (
        <button type="button" className="btn btn-plain" onClick={onRetry}>Try again</button>
      ) : null}
    </div>
  );
}

function Rows<R extends PanelRow>({
  rows,
  limit,
  mark,
  empty,
  onRetry,
}: {
  rows: Loadable<R>;
  /** A longer list is cut here, with a button for the rest. */
  limit?: number;
  mark: (row: R) => ReactNode;
  empty?: string;
  onRetry?: () => void;
}) {
  const [all, setAll] = useState(false);
  if (typeof rows === "string") return <Waiting list={rows} onRetry={onRetry} />;
  if (rows.length === 0) return empty ? <p className="panel-say">{empty}</p> : null;
  const cut = limit !== undefined && rows.length > limit;
  return (
    <>
      <ul>
        {(cut && !all ? rows.slice(0, limit) : rows).map((row) => (
          <li key={row.id}>
            <GoTo go={row} className="panel-row">
              {mark(row)}
              <span className="panel-text" dir="auto">
                {row.title}
                {row.note ? <small>{row.note}</small> : null}
              </span>
            </GoTo>
          </li>
        ))}
      </ul>
      {cut ? (
        <button type="button" className="panel-row panel-more" aria-expanded={all} onClick={() => setAll(!all)}>
          {all ? "Show less" : `Show all ${rows.length}`}
        </button>
      ) : null}
    </>
  );
}
