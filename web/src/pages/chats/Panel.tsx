import { useMemo, useState } from "react";
import { useBotResults, useBotSettings } from "../../api/botChats";
import { useBotFiles } from "../../api/botFiles";
import { useBudgets, useCostsSummary, useRoutines, useTasks } from "../../api/hooks";
import type { Agent, BotResultItem, CompanyId, Task, TaskId } from "../../api/types";
import { useApi } from "../../api/provider";
import { hasBotCharacter } from "../../api/serverInfo";
import { CharacterSheet } from "../../components/bots/CharacterSheet";
import { toneLabel } from "../../components/bots/CharacterFields";
import { lookOf } from "../../components/character/look";
import { BotFileSheet } from "../../components/agent/BotFileSheet";
import { BotPanel, type PanelFold } from "../../components/bots/BotPanel";
import { whenWords } from "../../components/bots/botList";
import type { Loadable, PanelFile, PanelRow, PanelSetting, PanelWork } from "../../components/bots/types";
import { fileLineWords, fileQuestions, NOTES_FILE, SOUL_FILE, type FileQuestion } from "../../lib/botFiles";
import { chatPath } from "../../lib/botChats/address";
import { isListed, threadRow, type WireBot } from "../../lib/botChats/rows";
import { formatErrorMessage } from "../../lib/errors";
import { agentMemoryBase } from "../../lib/memoryScope";
import { nextWords } from "../../lib/routines";
import { agentBudget } from "../../lib/team";
import { useThisMonth } from "../../lib/useNow";
import { linkOver, linkTo, type GoTo } from "./places";
import { LineSheet, ModelSheet } from "./sheets";
import type { BotModel } from "./useBotModel";

const WORK_STATE: Record<Task["status"], PanelWork["state"]> = {
  blocked: "needs",
  in_review: "needs",
  in_progress: "working",
  todo: "planned",
  backlog: "planned",
  done: "closed",
  cancelled: "closed",
};

/** What the bot works on, without its chats and the owner's own notes. Newest first in each part. */
export function panelWork(tasks: readonly Task[], agentId: string, now: number, go: GoTo): PanelWork[] {
  return tasks
    .filter((task) => task.assignee_agent_id === agentId && (task.kind === "work" || task.kind === "routine_run"))
    .sort((a, b) => b.updated_at - a.updated_at)
    .map((task) => ({
      id: task.id,
      title: task.title,
      state: WORK_STATE[task.status],
      ...(WORK_STATE[task.status] === "closed" ? { note: `${task.status === "done" ? "Done" : "Cancelled"} · ${whenWords(task.updated_at, now)}` } : {}),
      ...linkTo(go, `/tasks/${task.id}`),
    }));
}

export const resultPlace = (item: BotResultItem, agentId: string, mainId: TaskId | undefined, search?: string) =>
  chatPath({ agentId, ...(item.task_id === mainId ? {} : { taskId: item.task_id }), ...(item.seq ? { at: item.seq } : {}), search });

/** What a query says to a list that can be shown: old rows stay while they are asked for again. */
export function loadable<T, R>(query: { data?: T; isError: boolean }, rows: (data: T) => readonly R[]): Loadable<R> {
  if (query.data !== undefined) return rows(query.data);
  return query.isError ? "failed" : "loading";
}

/** The right side of Chats with what the computer knows of the bot. */
export function Panel({
  companyId,
  bot,
  agent,
  model,
  threadId,
  now,
  search,
  go,
  onClose,
  onNewThread,
  openFolds,
  onToggleFold,
}: {
  companyId: CompanyId;
  bot: WireBot;
  agent?: Agent;
  model: BotModel;
  /** The thread that is open. */
  threadId?: TaskId;
  now: number;
  search?: string;
  go: GoTo;
  onClose: () => void;
  onNewThread?: () => void;
  openFolds: readonly PanelFold[];
  onToggleFold: (fold: PanelFold) => void;
}) {
  const { name, agent_id: agentId } = bot;
  const server = useApi().connection.server;
  const tasks = useTasks(companyId);
  const results = useBotResults(companyId, agentId);
  const files = useBotFiles(companyId, agentId);
  const routines = useRoutines(companyId);
  const month = useThisMonth();
  const costs = useCostsSummary(companyId, month, "agent");
  const budgets = useBudgets(companyId).data?.budgets ?? [];
  const settings = useBotSettings();
  const [sheet, setSheet] = useState<{ what: "model" | "per_hour" | "character" } | { what: "file"; question: FileQuestion } | null>(null);
  const [trouble, setTrouble] = useState<string | null>(null);

  const change = (what: Parameters<typeof settings.mutateAsync>[0] extends infer P ? Omit<P, "company_id" | "agent_id"> : never) => {
    setTrouble(null);
    settings
      .mutateAsync({ company_id: companyId, agent_id: agentId, ...what })
      .catch((error: unknown) => setTrouble(formatErrorMessage(error, "The setting could not be saved.")));
  };

  const work = useMemo(() => loadable(tasks, (data) => panelWork(data, agentId, now, go)), [agentId, go, now, tasks]);

  const view = files.data ?? undefined;
  const questions = fileQuestions(view);
  const fileRow = (path: string): PanelFile => {
    const own = questions.filter((question) => question.path === path);
    const first = own[0];
    // With a question open, the press answers it. Else it opens the file where it is edited.
    return first
      ? { id: path, title: path, note: fileLineWords(own), onPress: () => setSheet({ what: "file", question: first }) }
      : { id: path, title: path, ...linkTo(go, `/agents/${agentId}`) };
  };
  const fileRows: Loadable<PanelFile> = loadable(files, () => [
    fileRow(SOUL_FILE),
    fileRow(NOTES_FILE),
    { id: "pages", title: "Notes, people, skills", folder: true, ...linkTo(go, agentMemoryBase(agentId)) },
  ]);

  const spent = useMemo(() => {
    if (!costs.data || !agent) return undefined;
    const own = costs.data.filter((row) => row.agent_id === agentId);
    return {
      spent_e7: own.reduce((sum, row) => sum + row.cost_e7 + row.estimated_cost_e7, 0),
      unpriced: own.some((row) => row.unpriced_input_tokens + row.unpriced_output_tokens > 0),
    };
  }, [agent, agentId, costs.data]);

  const onOff = (id: string, title: string, on: boolean, note: string, press: () => void): PanelSetting => ({
    id, title, note, value: on ? "On" : "Off", onPress: press,
  });
  const rows: PanelSetting[] = [
    ...(agent
      ? [{ id: "model", title: "Model", value: [model.name, model.effort].filter(Boolean).join(" · "), onPress: () => setSheet({ what: "model" }) }]
      : []),
    onOff("lead", "Lead", bot.lead, "First in the list. Only one bot has it.", () => change({ lead: !bot.lead })),
    onOff("pinned", "Pinned", bot.pinned, "Stays at the top", () => change({ pinned: !bot.pinned })),
    onOff("muted", "Muted", bot.muted, `You still hear when ${name} needs you`, () => change({ muted: !bot.muted })),
    {
      id: "per_hour",
      title: "Your messages an hour",
      note: `The most ${name} answers`,
      value: String(bot.owner_per_hour),
      onPress: () => setSheet({ what: "per_hour" }),
    },
  ];

  return (
    <div className="chats-panel">
      {trouble ? <p className="chat-problem" role="alert">{trouble}</p> : null}
      <BotPanel
        botName={name}
        onClose={onClose}
        work={work}
        threads={bot.threads.filter((thread) => isListed(thread, new Set(), threadId)).map(threadRow)}
        threadLink={(thread) => linkTo(go, chatPath({ agentId, taskId: thread.task_id, search }))}
        currentThreadId={threadId}
        onNewThread={onNewThread}
        archivedThreads={{ count: bot.archived_threads, ...linkOver(go, chatPath({ agentId, ...(threadId ? { taskId: threadId } : {}), view: "archived", search })) }}
        results={loadable(results, (data) =>
          data.pages.flatMap((page) => page.items).map((item, i): PanelRow => ({
            id: `${item.kind}-${item.task_id}-${item.seq ?? i}-${item.at}`,
            title: item.title,
            note: whenWords(item.at, now),
            ...linkTo(go, item.kind === "work" && item.task ? `/tasks/${item.task.id}` : resultPlace(item, agentId, bot.task_id, search)),
          })),
        )}
        files={fileRows}
        companyMemory={agent && (!agent.independent || view?.company_read) ? linkTo(go, "/memory") : undefined}
        routines={loadable(routines, (data) =>
          data
            .filter((routine) => routine.agent_id === agentId)
            .map((routine) => ({ id: routine.id, title: routine.title, note: nextWords(routine, now), ...linkTo(go, `/routines/${routine.id}`) })),
        )}
        spending={spent ? { ...spent, budget_e7: agentBudget(agentId, budgets)?.limit_e7 ?? null, ...linkTo(go, "/budgets") } : undefined}
        settings={rows}
        character={
          hasBotCharacter(server) && !bot.closed
            ? { value: toneLabel(bot.voice?.tone) ?? (bot.voice ? "Your own" : ""), onPress: () => setSheet({ what: "character" }) }
            : undefined
        }
        openFolds={openFolds}
        onToggleFold={onToggleFold}
        workspace={linkTo(go, `/agents/${agentId}`)}
        onRetry={(section) => {
          const query = { work: tasks, results, files, routines, threads: null }[section];
          void query?.refetch();
        }}
      />
      {sheet?.what === "model" && agent ? (
        <ModelSheet companyId={companyId} agent={agent} own={model} go={go} onClose={() => setSheet(null)} />
      ) : null}
      {sheet?.what === "file" && view ? (
        <BotFileSheet companyId={companyId} agentName={name} view={view} question={sheet.question} onClose={() => setSheet(null)} onDecided={() => setSheet(null)} />
      ) : null}
      {sheet?.what === "character" ? (
        <CharacterSheet
          bot={name}
          look={bot.look ?? lookOf(agentId)}
          voice={bot.voice}
          onSave={(change) => settings.mutateAsync({ company_id: companyId, agent_id: agentId, ...change })}
          onClose={() => setSheet(null)}
        />
      ) : null}
      {sheet?.what === "per_hour" ? (
        <LineSheet
          title={`Your messages to ${name}`}
          label="Answered in one hour"
          note={`All chats of ${name} share this. With 0 it answers none, and your messages are kept.`}
          value={String(bot.owner_per_hour)}
          numeric
          check={(text) => (/^\d+$/.test(text) && Number(text) <= 600 ? null : "Use a number from 0 to 600.")}
          onSave={(text) => settings.mutateAsync({ company_id: companyId, agent_id: agentId, owner_per_hour: Number(text) })}
          onClose={() => setSheet(null)}
        />
      ) : null}
    </div>
  );
}
