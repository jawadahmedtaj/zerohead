import { useId, useRef, useState, type FormEvent } from "react";
import { useSetChatModel } from "../../api/botChats";
import {
  useApproval,
  useProjects,
  usePromoteAssistantThread,
  useTeams,
  useUpdateAgent,
} from "../../api/hooks";
import type { Agent, Approval, BotChatModel, BotOpenWork, CompanyId, EffortLevel, JsonValue, Task, TaskId } from "../../api/types";
import { ApproveSheet } from "../../components/ApproveSheet";
import { savedSettings } from "../../components/agent/AgentLines";
import { UnifiedModelSelector } from "../../components/model/UnifiedModelSelector";
import { Sheet, SheetStub } from "../../components/Sheet";
import { ControlRow, PickRow } from "../../components/ticket";
import { Button, Field, Input, Textarea } from "../../components/ui";
import { formatErrorMessage } from "../../lib/errors";
import { effortLabel, validEffortLevels } from "../../lib/models";
import { agentExplicitProvider, configForOpenRouter, serializeOpenRouterModelId } from "../../lib/openrouter";
import { linkTo, type GoTo } from "./places";
import type { BotModel } from "./useBotModel";
import { GoTo as Go } from "../../components/bots/GoTo";

/* The questions and small forms of a chat. Each is mounted only while it is open. */

/** One press, one call: `busy` arrives a render late. */
function useOnce(fallback: string) {
  const going = useRef(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  async function run(action: () => Promise<unknown>) {
    if (going.current) return;
    going.current = true;
    setBusy(true);
    setError(null);
    try {
      await action();
    } catch (err) {
      setError(formatErrorMessage(err, fallback));
    } finally {
      going.current = false;
      setBusy(false);
    }
  }
  return { busy, error, setError, run };
}

/** Today's confirmation. An approval that is too long for the chat is asked for first. */
export function ApproveIn({
  companyId,
  id,
  approval,
  agentName,
  names,
  now,
  onClose,
  onDecided,
}: {
  companyId: CompanyId;
  id: string;
  approval?: Approval;
  agentName: string;
  /** The bot that asks can be another one than the one of this chat. */
  names?: ReadonlyMap<string, string>;
  now: number;
  onClose: () => void;
  onDecided: (words: string) => void;
}) {
  const query = useApproval(approval ? null : companyId, approval ? null : id);
  const found = approval ?? query.data;
  if (found) {
    return (
      <ApproveSheet
        companyId={companyId}
        approval={found}
        agentName={names?.get(found.agent_id) ?? agentName}
        task={undefined}
        now={now}
        onClose={onClose}
        onDecided={onDecided}
      />
    );
  }
  return (
    <Sheet open onOpenChange={(open) => !open && onClose()} title="Approve this request?">
      <p className="tk-say" role="status">{query.isError ? "The request could not be loaded." : "Loading the request…"}</p>
      <SheetStub out={<Button variant="ghost" autoFocus onClick={onClose}>Close</Button>}>
        {query.isError ? <Button onClick={() => void query.refetch()}>Try again</Button> : null}
      </SheetStub>
    </Sheet>
  );
}

/** What Stop stops: the reply alone, or everything this conversation started. */
export function StopSheet({
  bot,
  main,
  replying,
  onReply,
  onAll,
  onClose,
}: {
  bot: string;
  /** The main chat. Its threads are stopped each on its own. */
  main: boolean;
  /** A reply is being written. Else only what it started is left to stop. */
  replying: boolean;
  onReply: () => Promise<unknown>;
  onAll: () => Promise<unknown>;
  onClose: () => void;
}) {
  const { busy, error, run } = useOnce("It could not be stopped.");
  const press = (action: () => Promise<unknown>) =>
    void run(async () => {
      await action();
      onClose();
    });
  const all = (
    <Button variant={replying ? "ghost" : "danger"} disabled={busy} onClick={() => press(onAll)}>
      Stop everything
    </Button>
  );
  return (
    <Sheet
      open
      busy={busy}
      tone="calm"
      onOpenChange={(open) => !open && onClose()}
      title={replying ? "Stop this reply?" : `Stop what ${bot} does for this chat?`}
    >
      <p className="tk-say">
        {replying ? `${bot} keeps what it has written so far. ` : ""}
        Stop everything also ends the work and the hand-offs that this chat started, and answers no message that still waits.
        {main ? " Its threads go on." : ""}
      </p>
      <SheetStub
        error={error}
        out={<Button variant="ghost" autoFocus disabled={busy} onClick={onClose}>Go back</Button>}
        more={replying ? all : undefined}
      >
        {replying ? <Button variant="danger" disabled={busy} onClick={() => press(onReply)}>Stop the reply</Button> : all}
      </SheetStub>
    </Sheet>
  );
}

/** What is still open in a thread, as the end of "It still has ...". */
export function openWords({ running, waiting, asks }: BotOpenWork): string {
  const parts = [
    running && `${running} ${running === 1 ? "answer or piece of work" : "answers or pieces of work"} going`,
    waiting && `${waiting} ${waiting === 1 ? "message" : "messages"} waiting for an answer`,
    asks && `${asks} ${asks === 1 ? "question" : "questions"} for you`,
  ].filter(Boolean) as string[];
  return parts.length > 1 ? `${parts.slice(0, -1).join(", ")} and ${parts.at(-1)}` : (parts[0] ?? "something open");
}

/** One line of text with Save: the name of a thread, or the messages an hour. */
export function LineSheet({
  title,
  label,
  note,
  value,
  check,
  numeric,
  onSave,
  onClose,
}: {
  title: string;
  label: string;
  note?: string;
  value: string;
  /** Why it cannot be saved. */
  check: (value: string) => string | null;
  numeric?: boolean;
  onSave: (value: string) => Promise<unknown>;
  onClose: () => void;
}) {
  const id = useId();
  const [text, setText] = useState(value);
  const { busy, error, setError, run } = useOnce("It could not be saved.");
  function save(event: FormEvent) {
    event.preventDefault();
    const problem = check(text.trim());
    if (problem) return setError(problem);
    void run(async () => {
      if (text.trim() !== value) await onSave(text.trim());
      onClose();
    });
  }
  return (
    <Sheet open busy={busy} onOpenChange={(open) => !open && onClose()} title={title}>
      <form id={id} onSubmit={save} noValidate>
        <Field label={label} htmlFor={`${id}-text`}>
          <Input
            id={`${id}-text`}
            autoFocus
            autoComplete="off"
            dir="auto"
            {...(numeric ? { inputMode: "numeric" as const } : {})}
            value={text}
            onChange={(event) => setText(event.target.value)}
            disabled={busy}
          />
        </Field>
        {note ? <p className="tk-note">{note}</p> : null}
        <SheetStub error={error} out={<Button variant="ghost" onClick={onClose} disabled={busy}>Cancel</Button>}>
          <Button type="submit" form={id} variant="primary" disabled={busy}>{busy ? "Saving…" : "Save"}</Button>
        </SheetStub>
      </form>
    </Sheet>
  );
}

/**
 * Model and thinking level: of one chat, or the bot's own, which its tasks and its other chats use.
 * What is left on the bot's own in a chat follows the bot when that changes.
 */
export function ModelSheet({
  companyId,
  agent,
  own,
  chat,
  go,
  onClose,
}: {
  companyId: CompanyId;
  agent: Agent;
  /** What the bot itself is set to. */
  own: BotModel;
  chat?: { id: TaskId; model: BotModel; chosen: BotChatModel };
  go: GoTo;
  onClose: () => void;
}) {
  const id = useId();
  const update = useUpdateAgent();
  const setChat = useSetChatModel();
  const saved = chat
    ? {
        id: chat.chosen.model_from === "chat" ? chat.model.id : "",
        level: chat.chosen.effort_from === "chat" ? chat.model.level : "",
      }
    : { id: own.id, level: own.level };
  const [choice, setChoice] = useState(saved);
  const { busy, error, run } = useOnce("The model could not be saved.");
  const levels = validEffortLevels(choice.id || (chat ? own.id : ""), own.models);
  const level = levels.includes(choice.level as EffortLevel) ? choice.level : "";

  const saveChat = (chatId: TaskId) =>
    setChat.mutateAsync({
      company_id: companyId,
      task_id: chatId,
      model:
        serializeOpenRouterModelId({
          adapter: agent.adapter,
          slug: choice.id,
          openrouter: own.openrouter,
          hasExplicitProvider: agentExplicitProvider(agent.adapter, agent.adapter_config) === "openrouter",
        }) || null,
      effort: level || null,
    });
  const saveOwn = () => {
    let settings: Record<string, JsonValue> = savedSettings(agent);
    if (own.openrouter) settings = configForOpenRouter(agent.adapter, choice.id, settings);
    else if (choice.id) settings.model = choice.id;
    else delete settings.model;
    delete settings.thinking;
    if (level) settings.effort = level;
    else delete settings.effort;
    return update.mutateAsync({ company_id: companyId, agent_id: agent.id, adapter_config: settings });
  };
  const save = () =>
    void run(async () => {
      if (choice.id !== saved.id || level !== saved.level) await (chat ? saveChat(chat.id) : saveOwn());
      onClose();
    });

  return (
    <Sheet
      open
      busy={busy}
      onOpenChange={(open) => !open && onClose()}
      title={chat ? `How ${agent.name} answers in this chat` : `How ${agent.name} answers`}
    >
      <div className="tk-choice">
        <ControlRow label="Model" htmlFor={`${id}-model`}>
          <UnifiedModelSelector
            id={`${id}-model`}
            label="Model"
            harness={agent.adapter}
            models={own.models}
            openrouter={own.openrouter}
            allowDefault={Boolean(chat) || !own.openrouter}
            {...(chat ? { defaultLabel: `As ${agent.name} is set`, defaultDescription: own.name } : {})}
            value={choice.id}
            align="end"
            disabled={busy}
            onSelect={(picked) => setChoice((old) => ({ ...old, id: picked.modelId }))}
          />
        </ControlRow>
      </div>
      {levels.length > 0 ? (
        <PickRow
          label="Thinking"
          value={level}
          onChange={(event) => setChoice((old) => ({ ...old, level: event.target.value }))}
          disabled={busy}
        >
          <option value="">{chat ? `As ${agent.name} is set (${own.effort ?? "Default"})` : "Default"}</option>
          {levels.map((one) => (
            <option key={one} value={one}>{effortLabel(one)}</option>
          ))}
        </PickRow>
      ) : null}
      <p className="tk-note">
        {chat
          ? `This counts from the next answer, and only here. Its tasks and other chats stay as they are. `
          : `This counts from the next answer, in every task of ${agent.name} and every chat without a choice of its own. `}
        <Go go={linkTo(go, `/agents/${agent.id}`)} className="tk-link">Change its tool in Workspace</Go>
      </p>
      <SheetStub error={error} out={<Button variant="ghost" onClick={onClose} disabled={busy}>Cancel</Button>}>
        <Button variant="primary" disabled={busy} onClick={save}>{busy ? "Saving…" : "Save"}</Button>
      </SheetStub>
    </Sheet>
  );
}

/** The first line of a message, as the name of the task made from it. */
export function taskTitle(text: string): string {
  const line = text.split(/\r?\n/).map((l) => l.trim().replace(/^[#>*\-\s]+/, "")).find(Boolean) ?? "Follow up from the chat";
  return line.length > 80 ? `${line.slice(0, 79)}…` : line;
}

export function TaskSheet({
  companyId,
  chatId,
  text,
  agents,
  onMade,
  onClose,
}: {
  companyId: CompanyId;
  chatId: TaskId;
  text: string;
  agents: readonly Agent[];
  onMade: (task: Task) => void;
  onClose: () => void;
}) {
  const id = useId();
  const [title, setTitle] = useState(() => taskTitle(text));
  const [description, setDescription] = useState(text);
  const [who, setWho] = useState("");
  const [project, setProject] = useState("");
  const teams = useTeams(companyId).data ?? [];
  const projects = useProjects(companyId).data ?? [];
  const promote = usePromoteAssistantThread();
  const { busy, error, setError, run } = useOnce("The task could not be made.");
  function make(event: FormEvent) {
    event.preventDefault();
    if (!title.trim()) return setError("Give the task a title.");
    const [kind, whoId] = who.split(":");
    void run(async () => {
      const { task } = await promote.mutateAsync({
        company_id: companyId,
        thread_id: chatId,
        title: title.trim(),
        ...(description.trim() ? { description: description.trim() } : {}),
        ...(kind === "agent" ? { assignee_agent_id: whoId! } : {}),
        ...(kind === "team" ? { assignee_team_id: whoId! } : {}),
        ...(project ? { project_id: project } : {}),
      });
      onMade(task);
    });
  }
  return (
    <Sheet open busy={busy} onOpenChange={(open) => !open && onClose()} title="Turn into a task">
      <form id={id} onSubmit={make} noValidate>
        <Field label="Title" htmlFor={`${id}-title`}>
          <Input id={`${id}-title`} autoFocus dir="auto" value={title} onChange={(e) => setTitle(e.target.value)} disabled={busy} />
        </Field>
        <Field label="What to do" htmlFor={`${id}-what`}>
          <Textarea id={`${id}-what`} rows={4} dir="auto" value={description} onChange={(e) => setDescription(e.target.value)} disabled={busy} />
        </Field>
        <PickRow label="Who does it" value={who} onChange={(e) => setWho(e.target.value)} disabled={busy}>
          <option value="">Nobody yet</option>
          {agents.map((agent) => <option key={agent.id} value={`agent:${agent.id}`}>{agent.name}</option>)}
          {teams.map((team) => <option key={team.id} value={`team:${team.id}`}>Team: {team.name}</option>)}
        </PickRow>
        {projects.length > 0 ? (
          <PickRow label="Project" value={project} onChange={(e) => setProject(e.target.value)} disabled={busy}>
            <option value="">No project</option>
            {projects.map((one) => <option key={one.id} value={one.id}>{one.name}</option>)}
          </PickRow>
        ) : null}
        <p className="tk-note">{who ? "It starts as soon as the task is made." : "Nothing starts until somebody does it."}</p>
        <SheetStub error={error} out={<Button variant="ghost" onClick={onClose} disabled={busy}>Cancel</Button>}>
          <Button type="submit" form={id} variant="primary" disabled={busy}>{busy ? "Making it…" : "Make the task"}</Button>
        </SheetStub>
      </form>
    </Sheet>
  );
}
