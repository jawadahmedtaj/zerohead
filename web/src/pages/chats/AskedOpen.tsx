import { useMemo, useState } from "react";
import { useHandoff } from "../../api/handoffs";
import { useConnectors, useProjects, useRunLogs, useTask, useTaskAttachments } from "../../api/hooks";
import type { Agent, AgentId, BotRun, CompanyId, HandoffView, Run, TaskId } from "../../api/types";
import { AttachmentGallery } from "../../components/attachments/AttachmentGallery";
import type { AskedView } from "../../components/bots/handoffs/handoffTypes";
import { WorkDetail } from "../../components/bots/handoffs/WorkDetail";
import { FileWords } from "../../components/bots/handoffs/Words";
import type { Go } from "../../components/bots/types";
import { chatPath } from "../../lib/botChats/address";
import { failureWords } from "../../lib/botChats/entries";
import { askedAbove, askedView, askIsOver, nameIn, type Names } from "../../lib/botChats/handoffs";
import { useNow } from "../../lib/useNow";
import { useRunMemory } from "../../lib/useRunMemory";
import { describeRun, runStory, type Passage } from "../../lib/whatHappened";
import { NeedOf, useNeeds } from "./AskedRequest";
import { linkOver, linkTo, outsidePath, type GoTo } from "./places";
import { ApproveIn } from "./sheets";
import { useAsked } from "./useAsked";

/** More runs than these are in Workspace. A hand-off has at most twelve before the owner is asked. */
const RUNS_READ = 20;

export interface AskedOpenProps {
  companyId: CompanyId;
  /** The bot and the thread whose chat is under it. */
  agentId: AgentId;
  threadId?: TaskId;
  handoffId: string;
  /** Every agent, archived and deleted ones too. */
  agents: readonly Agent[];
  names: Names;
  /** Where Back leads. */
  from: string;
  /** The chat is hidden by it, so a card in it has the main button. */
  covers: boolean;
  search?: string;
  go: GoTo;
  onBack: () => void;
}

/**
 * **Open**: everything about one piece of work a bot asked another for (`plan/51` §5), beside the
 * chat, or over it on a narrow screen. Its runs and their logs are read only while it is shown.
 */
export function AskedOpen(props: AskedOpenProps) {
  const { companyId, agentId, threadId, handoffId, agents, names, from, covers, search, go, onBack } = props;
  const query = useHandoff(companyId, handoffId);
  const view = query.data;
  const now = useNow(true, 15_000);
  const [approving, setApproving] = useState<string | null>(null);
  const [said, setSaid] = useState<string | null>(null);
  const asked = useAsked({ companyId, names, go });
  const agentsById = useMemo(() => new Map(agents.map((agent) => [agent.id, agent])), [agents]);
  const { story, base } = useStory(companyId, view, agentsById.get(view?.handoff.bot ?? ""), names);
  const handoff = view?.handoff;
  const over = handoff ? askIsOver(handoff) : false;
  const open = useMemo(() => (handoff ? [handoff] : []), [handoff]);
  const needs = useNeeds(companyId, open, names, true);
  const media = useTaskAttachments(companyId, handoff?.task?.id).data;
  const sent = view?.files ?? [];
  const cameBack = over ? (media ?? []).filter((file) => file.run_id && !sent.some(({ id }) => id === file.id)) : [];

  const openPath = (work: string) => chatPath({ agentId, ...(threadId ? { taskId: threadId } : {}), work, search });
  const above = askedAbove(view?.above ?? [], names, (step): Go => {
    if (step.handoff_id) return linkOver(go, openPath(step.handoff_id));
    if (!step.task) return {};
    return step.task.kind === "chat"
      ? linkTo(go, chatPath({ agentId: step.bot, taskId: step.task.id, search }))
      : linkTo(go, `/tasks/${step.task.id}`);
  });
  const shown: AskedView | "loading" | "failed" = view
    ? askedView(view, { names, now, why: failureWords, story, above })
    : query.isError && !query.isFetching
      ? "failed"
      : "loading";

  const request = {
    companyId, names, agentsById, now, go, main: covers,
    onApprove: (id: string) => {
      setSaid(null);
      setApproving(id);
    },
  };
  return (
    <div className="chats-work">
      <WorkDetail
        // Another piece of work starts at its top, with the focus in it.
        key={handoffId}
        view={shown}
        now={now}
        from={from}
        onBack={onBack}
        onRetry={() => void query.refetch()}
        onAct={(act) => asked.onAct(act, handoff)}
        link={(place) => {
          const path = outsidePath(place);
          return path ? linkTo(go, path) : {};
        }}
        needs={
          needs.length > 0
            ? needs.map(({ item, bot }) => <NeedOf key={item.id} {...request} item={item} bot={bot} />)
            : undefined
        }
        sentFiles={
          sent.length > 0 ? (
            <>
              <AttachmentGallery attachments={sent} scope={{ companyId }} />
              {/* The gallery names only the site of a link, and all of the address was sent. */}
              {sent.map(({ id, url }) => (url ? <FileWords key={id} file={{ url }} /> : null))}
            </>
          ) : undefined
        }
        resultFiles={cameBack.length > 0 ? <AttachmentGallery attachments={cameBack} scope={{ companyId }} /> : undefined}
        task={handoff?.task ? linkTo(go, `/tasks/${handoff.task.id}`) : undefined}
        base={base}
      />
      {said ? <p className="chats-said" role="status">{said}</p> : null}
      {asked.sheet}
      {approving ? (
        <ApproveIn
          key={approving}
          companyId={companyId}
          id={approving}
          agentName={handoff ? nameIn(names, handoff.bot) : "The bot"}
          names={names}
          now={now}
          onClose={() => setApproving(null)}
          onDecided={(words) => {
            setApproving(null);
            setSaid(words);
          }}
        />
      ) : null}
    </div>
  );
}

/** A run as the story reads it. What each one cost is part of the cost of the whole. */
const asRun = (run: BotRun, view: HandoffView): Run => ({
  id: run.id,
  agent_id: view.handoff.bot,
  task_id: view.handoff.task?.id ?? null,
  status: run.status,
  started_at: run.started_at ?? null,
  finished_at: run.finished_at ?? null,
  exit_code: null,
  error: run.error ?? null,
  session_id: null,
  result_text: null,
  input_tokens: null,
  output_tokens: null,
  cost_e7: null,
  ...(run.adapter ? { effective_adapter: run.adapter } : {}),
  ...(run.fallback_reason ? { fallback_reason: run.fallback_reason } : {}),
  created_at: run.created_at,
  updated_at: run.finished_at ?? run.started_at ?? run.created_at,
});

/** What was done, as the task's page tells it: one story of all runs of this try, the oldest first. */
function useStory(companyId: CompanyId, view: HandoffView | undefined, agent: Agent | undefined, names: Names) {
  const runs = useMemo(() => (view?.runs ?? []).slice(-RUNS_READ), [view?.runs]);
  const logs = useRunLogs(companyId, runs.map((run) => run.id));
  const { pages, base } = useRunMemory(companyId, agent);
  const connectors = useConnectors(companyId).data;
  const task = useTask(companyId, view?.handoff.task?.id ?? null).data;
  const projects = useProjects(companyId).data;
  const projectPath = task?.project_id ? (projects?.find((one) => one.id === task.project_id)?.path ?? null) : null;
  const stamp = logs.map((log) => log.dataUpdatedAt).join(",");
  const failed = logs.some((log) => log.isError && !log.data);
  const loading = logs.some((log) => !log.data && !log.isError);
  const story = useMemo<AskedView["story"]>(() => {
    if (!view) return "loading";
    if (failed) return "failed";
    if (loading) return "loading";
    const titles = new Map((pages ?? []).map((page) => [page.path, page.title]));
    const agentName = nameIn(names, view.handoff.bot);
    return runs.flatMap((run, i): Passage[] => {
      const input = {
        run: asRun(run, view),
        agentName,
        adapter: run.adapter ?? agent?.adapter ?? null,
        primaryAdapter: agent?.adapter ?? null,
        entries: logs[i]?.data,
      };
      const context = {
        adapter: input.adapter,
        connectors: (connectors ?? []).map(({ slug, name }) => ({ slug, name })),
        pageTitle: (path: string) => titles.get(path),
        projectPath,
      };
      const steps = describeRun(input.entries, context, { live: run.status === "running", keyPrefix: `${run.id}:` });
      // The result stands on its own under it.
      return runStory(input, steps, { answerIsLead: Boolean(view.result) && i === runs.length - 1 });
    });
    // The logs themselves are read through `stamp`.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [agent?.adapter, connectors, failed, loading, names, pages, projectPath, runs, stamp, view]);
  return { story, base };
}
