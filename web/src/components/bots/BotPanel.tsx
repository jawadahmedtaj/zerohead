import { ArrowLeft, ChevronRight, FileText, Folder, FolderArchive, Plus, Repeat, X } from "lucide-react";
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
  { state: "planned", title: "Planned", tone: "still", limit: 3 },
];

/** The parts that are one line until they are pressed. */
export type PanelFold = "closed" | "files" | "routines" | "settings";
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
  /** Its look and voice. Left out where the computer cannot keep them. */
  character?: Go & { value: string };
  /** The agent's page in Workspace. */
  workspace?: Go;
  openFolds: readonly PanelFold[];
  onToggleFold: (fold: PanelFold) => void;
  onRetry?: (section: PanelSection) => void;
}

/**
 * The right side of Chats (plan 51 §3): what the bot does now, its threads and its newest results.
 * Finished work, files, routines and settings are one line each until they are pressed. On a phone it
 * is a full screen with Back. It shows what it is given, and owns only whether a long list is shown
 * whole.
 */
export function BotPanel(props: BotPanelProps) {
  const { botName, work, threads, onNewThread, archivedThreads, threadNotes, spending } = props;
  const closed = typeof work === "string" ? [] : work.filter((item) => item.state === "closed");
  const fold = (id: PanelFold) => ({ open: props.openFolds.includes(id), onToggle: () => props.onToggleFold(id) });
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
              <Rows rows={rows} limit={limit} short mark={() => <Dot tone={tone} />} />
            </Section>
          ) : null;
        })
      )}

      <Section
        title="Threads"
        act={
          onNewThread ? (
            <button type="button" className="bot-square" aria-label="New thread" title="New thread" onClick={onNewThread}>
              <Plus className="icon" aria-hidden="true" />
            </button>
          ) : undefined
        }
      >
        {typeof threads === "string" ? (
          <Waiting list={threads} onRetry={retry("threads")} />
        ) : threads.length > 0 ? (
          <Cut rows={orderThreads(threads)} limit={5}>
            {(thread) => (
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
            )}
          </Cut>
        ) : onNewThread ? null : (
          <p className="panel-say">None.</p>
        )}
        {archivedThreads && archivedThreads.count > 0 ? (
          <GoTo go={archivedThreads} className="panel-row">
            <FolderArchive className="icon" aria-hidden="true" />
            <span className="panel-text">Archived threads</span>
            <span className="panel-value">{archivedThreads.count}</span>
          </GoTo>
        ) : null}
      </Section>

      {typeof props.results === "string" || props.results.length > 0 ? (
        <Section title="Results">
          <Rows rows={props.results} limit={3} short mark={page} onRetry={retry("results")} />
        </Section>
      ) : null}

      <div className="panel-folds">
        {closed.length > 0 ? (
          <Fold title="Finished work" value={closed.length} {...fold("closed")}>
            <Rows rows={closed} limit={10} short mark={() => <Dot tone="still" />} />
          </Fold>
        ) : null}

        <Fold
          title="Files and memory"
          value={typeof props.files === "string" ? state(props.files) : props.files.some((file) => file.note) ? "Needs you" : undefined}
          {...fold("files")}
        >
          {threadNotes ? <Rows rows={[{ id: "notes", title: "Notes of this thread", ...threadNotes }]} mark={page} /> : null}
          <Rows rows={props.files} mark={(file) => (file.folder ? folder() : page())} onRetry={retry("files")} />
          {props.companyMemory ? (
            <Rows
              rows={[{ id: "company", title: "Company memory", note: "Shared with every bot in a team", ...props.companyMemory }]}
              mark={folder}
            />
          ) : null}
          <p className="panel-say">
            A bot that can run commands on this computer could open another bot’s files. Undo puts a page
            back, but cannot take back what a bot has already read.
          </p>
        </Fold>

        {typeof props.routines === "string" || props.routines.length > 0 ? (
          <Fold
            title="Routines"
            value={typeof props.routines === "string" ? state(props.routines) : props.routines.length}
            {...fold("routines")}
          >
            <Rows
              rows={props.routines}
              mark={() => <Repeat className="icon" aria-hidden="true" />}
              onRetry={retry("routines")}
            />
          </Fold>
        ) : null}

        {props.settings.length > 0 ? (
          <Fold title="Settings" value={props.settings.find((setting) => setting.id === "model")?.value} {...fold("settings")}>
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
          </Fold>
        ) : null}

        {props.character ? (
          <GoTo go={props.character} className="panel-row panel-plain">
            <span className="panel-text">Look and voice</span>
            <span className="panel-value">{props.character.value}</span>
          </GoTo>
        ) : null}

        {spending ? (
          <GoTo go={spending} className="panel-row panel-plain">
            <span className="panel-text">Spending</span>
            <span className="panel-value">{spendingWords(spending)}</span>
          </GoTo>
        ) : null}

        {props.workspace ? (
          <GoTo go={props.workspace} className="panel-row panel-plain">Open in Workspace</GoTo>
        ) : null}
      </div>
    </aside>
  );
}

/** "$3.20 of $20.00". A price that is not known is said and never shown as $0. */
export function spendingWords({ spent_e7, unpriced, budget_e7 }: PanelSpending): string {
  const budget = budget_e7 == null ? "" : ` of ${formatMoneyE7(budget_e7)}`;
  if (spent_e7 > 0) return `${unpriced ? "at least " : ""}${formatMoneyE7(spent_e7)}${budget}`;
  return unpriced ? "Price not known" : budget ? `Nothing${budget}` : "Nothing yet";
}

/** What a folded part says of a list that is not there. */
const state = (list: "loading" | "failed") => (list === "failed" ? "Not loaded" : undefined);

const page = () => <FileText className="icon" aria-hidden="true" />;
const folder = () => <Folder className="icon" aria-hidden="true" />;

function Section({ title, act, children }: { title: string; act?: ReactNode; children: ReactNode }) {
  const id = useId();
  return (
    <section aria-labelledby={id}>
      <div className="panel-head">
        <h3 id={id}>{title}</h3>
        {act}
      </div>
      {children}
    </section>
  );
}

/** One line until it is pressed. */
function Fold({
  title,
  value,
  open,
  onToggle,
  children,
}: {
  title: string;
  value?: ReactNode;
  open: boolean;
  onToggle: () => void;
  children: ReactNode;
}) {
  const id = useId();
  return (
    <section aria-labelledby={id}>
      <h3>
        <button type="button" className="panel-row panel-fold" aria-expanded={open} onClick={onToggle}>
          <ChevronRight className="icon" aria-hidden="true" />
          <span className="panel-fold-title" id={id}>{title}</span>
          {value !== undefined ? <span className="panel-value bots-cut">{value}</span> : null}
        </button>
      </h3>
      {open ? <div className="panel-inside">{children}</div> : null}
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

/** A list that is cut at `limit`, with a button for the rest. */
function Cut<R>({ rows, limit, children }: { rows: readonly R[]; limit?: number; children: (row: R) => ReactNode }) {
  const [all, setAll] = useState(false);
  const cut = limit !== undefined && rows.length > limit;
  return (
    <>
      <ul>{(cut && !all ? rows.slice(0, limit) : rows).map(children)}</ul>
      {cut ? (
        <button type="button" className="panel-row panel-more" aria-expanded={all} onClick={() => setAll(!all)}>
          {all ? "Show less" : `Show all ${rows.length}`}
        </button>
      ) : null}
    </>
  );
}

function Rows<R extends PanelRow>({
  rows,
  limit,
  short,
  mark,
  onRetry,
}: {
  rows: Loadable<R>;
  limit?: number;
  /** One line for each: a long title is cut, and the note stands at its end. */
  short?: boolean;
  mark: (row: R) => ReactNode;
  onRetry?: () => void;
}) {
  if (typeof rows === "string") return <Waiting list={rows} onRetry={onRetry} />;
  return (
    <Cut rows={rows} limit={limit}>
      {(row) => (
        <li key={row.id}>
          <GoTo go={row} className="panel-row">
            {mark(row)}
            {short ? (
              <>
                <span className="bots-cut" dir="auto" title={row.title}>{row.title}</span>
                {row.note ? <span className="panel-value panel-note">{row.note}</span> : null}
              </>
            ) : (
              <span className="panel-text" dir="auto">
                {row.title}
                {row.note ? <small>{row.note}</small> : null}
              </span>
            )}
          </GoTo>
        </li>
      )}
    </Cut>
  );
}
