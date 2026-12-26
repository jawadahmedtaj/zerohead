import * as Menu from "@radix-ui/react-dropdown-menu";
import { AlertTriangle, ChevronDown, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { Link } from "react-router";
import { useCreateTask, useUpdateTask } from "../../api/hooks";
import { useApi } from "../../api/provider";
import { hasPersonalTodos, hasTaskCascadeDone } from "../../api/serverInfo";
import type { CompanyId, Task, TaskStatus } from "../../api/types";
import { formatErrorMessage } from "../../lib/errors";
import { TASK_PRIORITY_LABELS, TASK_STATUS_LABELS, TASK_STATUS_ORDER } from "../../lib/format";
import { NO_PROJECT, isOpenTask, taskSubtree, type ExtraFilters, type TaskFilter } from "../../lib/tasks";
import { TodoToggle, PersonalOwner } from "./TodoToggle";
import { TrackerLinkBadges } from "./TrackerLinkBadge";
import { AgentFace } from "../AgentFace";
import { Sheet, SheetStub } from "../Sheet";
import { taskPresentation, type TaskRowFacts } from "../TaskRow";
import { Button, InlineAlert } from "../ui";

const TASK_DRAG_TYPE = "application/x-zerohead-task";
const COLUMNS: TaskStatus[] = ["backlog", "todo", "in_progress", "in_review", "blocked", "done"];

interface BoardProps {
  companyId: CompanyId;
  moves: ReturnType<typeof useTaskMoves>;
  facts: TaskRowFacts;
  shown: Task[];
  filter: TaskFilter;
  extra: ExtraFilters;
}

function columnsFor(filter: TaskFilter, status: TaskStatus | "", shown: Task[]): TaskStatus[] {
  if (status) return (filter === "open" || filter === "personal") && isOpenTask({ status }) ? [status, "done"] : [status];
  if (filter === "finished") return ["done", "cancelled"];
  // A failed run may still need attention after its task was cancelled.
  if (filter === "all" || shown.some((t) => t.status === "cancelled")) return [...COLUMNS, "cancelled"];
  return COLUMNS;
}

export function useTaskMoves(companyId: CompanyId | null, facts: TaskRowFacts, shown: Task[], filter: TaskFilter, extra: ExtraFilters) {
  const allTasks = facts.tasksQuery.data ?? [];
  const { connection } = useApi();
  const cascade = hasTaskCascadeDone(connection.server);
  const update = useUpdateTask();
  const pendingId = update.isPending ? update.variables.task_id : null;
  const [confirmId, setConfirmId] = useState<string | null>(null);
  const [error, setError] = useState<{ id: number; text: string } | null>(null);
  const errorId = useRef(0);
  const board = useRef<HTMLDivElement>(null);
  const focusAfterMove = useRef<string | null>(null);
  const confirming = confirmId ? allTasks.find((task) => task.id === confirmId) : null;
  const count = confirming ? taskSubtree(allTasks, confirming.id).openSubtaskCount : 0;
  function showError(text: string) {
    setError({ id: ++errorId.current, text });
  }

  useEffect(() => {
    setError(null);
  }, [companyId, filter, extra.status, extra.agent, extra.project]);

  // Moving across columns remounts the control. A filter may also hide the moved card.
  useEffect(() => {
    const id = focusAfterMove.current;
    if (!id || confirming || update.isPending || facts.tasksQuery.isFetching) return;
    focusAfterMove.current = null;
    const active = document.activeElement;
    if (!active || active === document.body || active === document.documentElement) {
      (document.getElementById(`move-${id}`) ?? document.getElementById(`toggle-${id}`) ?? board.current)?.focus();
    }
  }, [shown, confirming, update.isPending, facts.tasksQuery.isFetching]);

  function move(
    task: Task,
    next: TaskStatus,
    { restoreFocus, includeSubtasks }: { restoreFocus: boolean; includeSubtasks?: boolean },
  ) {
    setConfirmId(null);
    if (!companyId || update.isPending || task.status === next) return;
    setError(null);
    if (next === "done") {
      // Before the choice, only an external blocker of the parent rules out both options.
      // Recheck the chosen set against live data when the owner confirms.
      const { openSubtasks } = taskSubtree(allTasks, task.id);
      const canCascade = cascade && openSubtasks.length > 0 && includeSubtasks !== false;
      const closingIds = new Set(canCascade ? openSubtasks.map((t) => t.id) : []);
      closingIds.add(task.id);
      const completing = canCascade && includeSubtasks ? [task, ...openSubtasks] : [task];
      const byId = new Map(allTasks.map((t) => [t.id, t]));
      for (const blocked of completing) {
        for (const id of blocked.blocked_by) {
          const blocker = byId.get(id);
          if (closingIds.has(id) || !blocker || !isOpenTask(blocker)) continue;
          showError(`Task #${blocked.number} is blocked by #${blocker.number} “${blocker.title}”. Finish it first.`);
          return;
        }
      }
      if (includeSubtasks === undefined && openSubtasks.length > 0) {
        focusAfterMove.current = task.id;
        setConfirmId(task.id);
        return;
      }
    }
    focusAfterMove.current = restoreFocus ? task.id : null;
    // Keep the original card in place until the shared tasks query refreshes.
    update.mutate(
      {
        company_id: companyId,
        task_id: task.id,
        status: next,
        ...(cascade && includeSubtasks !== undefined ? { include_subtasks: includeSubtasks } : {}),
      },
      { onError: (err) => showError(formatErrorMessage(err, "Could not move this task.")) },
    );
  }

  const feedback = (
    <>
      {error ? (
        <InlineAlert key={error.id} className="board-error">
          <span>{error.text}</span>
          <button type="button" className="icon-btn" aria-label="Dismiss error" onClick={() => setError(null)}>
            <X className="icon" aria-hidden="true" />
          </button>
        </InlineAlert>
      ) : null}
      {update.isSuccess && update.data && (
        <span role="status" className="sr-only">Moved {update.data.title} to {TASK_STATUS_LABELS[update.data.status]}.</span>
      )}
      {confirming ? (
        <Sheet
          open
          title="Mark as done?"
          description={`Task #${confirming.number} has ${count} open ${count === 1 ? "subtask" : "subtasks"}.`}
          onOpenChange={() => setConfirmId(null)}
        >
          <p className="tk-say font-semibold">{confirming.title}</p>
          {count > 0 && !cascade ? (
            <p className="tk-note">Update zerohead to complete subtasks together.</p>
          ) : null}
          <SheetStub
            stacked
            out={
              <Button variant="ghost" autoFocus onClick={() => setConfirmId(null)}>
                Cancel
              </Button>
            }
          >
            <Button onClick={() => move(confirming, "done", { restoreFocus: true, includeSubtasks: false })}>
              Complete this task only
            </Button>
            {count > 0 && cascade ? (
              <Button onClick={() => move(confirming, "done", { restoreFocus: true, includeSubtasks: true })}>
                Complete this task and open subtasks
              </Button>
            ) : null}
          </SheetStub>
        </Sheet>
      ) : null}
    </>
  );
  return { move, feedback, pendingId, update, board };
}

export function TasksBoard({ companyId, facts, moves, shown, filter, extra }: BoardProps) {
  const { move, pendingId, update, board } = moves;
  const canAdd = hasPersonalTodos(useApi().connection.server) && filter !== "waiting";
  const [drag, setDrag] = useState<Pick<Task, "id" | "status"> | null>(null);
  const [target, setTarget] = useState<TaskStatus | null>(null);
  // Native dragstart targets the draggable card even when a button was pressed.
  const pressedControl = useRef(false);
  const dragging = drag ? shown.find((task) => task.id === drag.id && task.status === drag.status) : null;

  // A live update can unmount the source before dragend reaches the board.
  useEffect(() => {
    if (!drag) return;
    if (!dragging) {
      endDrag();
      return;
    }
    window.addEventListener("dragend", endDrag);
    window.addEventListener("drop", endDrag);
    return () => {
      window.removeEventListener("dragend", endDrag);
      window.removeEventListener("drop", endDrag);
    };
  }, [drag, dragging]);

  function endDrag() {
    setDrag(null);
    setTarget(null);
  }

  return (
    <div className="tasks-board" role="region" aria-label="Task board" tabIndex={0} ref={board}>
      {columnsFor(filter, extra.status, shown).map((column) => {
        const cards = shown.filter((task) => task.status === column);
        const canDrop = dragging && !update.isPending && dragging.status !== column;
        return (
          <section
            key={column}
            className="board-column"
            aria-labelledby={`column-${column}`}
            data-target={canDrop && target === column ? "true" : undefined}
            onDragOver={(event) => {
              if (!canDrop || !Array.from(event.dataTransfer.types).includes(TASK_DRAG_TYPE)) return;
              event.preventDefault();
              event.dataTransfer.dropEffect = "move";
              setTarget(column);
            }}
            onDragLeave={(event) => {
              if (!event.currentTarget.contains(event.relatedTarget as Node | null)) {
                setTarget((prev) => prev === column ? null : prev);
              }
            }}
            onDrop={(event) => {
              if (!canDrop || event.dataTransfer.getData(TASK_DRAG_TYPE) !== dragging.id) return;
              event.preventDefault();
              move(dragging, column, { restoreFocus: false });
            }}
          >
            <h2 id={`column-${column}`}>
              {TASK_STATUS_LABELS[column]} <span>{cards.length}</span>
            </h2>
            {canAdd && isOpenTask({ status: column }) && (
              <InlineTodo companyId={companyId} status={column} project={extra.project} />
            )}
            {cards.length === 0 ? (
              <p className="board-empty">
                {column === "done" && (filter === "open" || filter === "personal") ? "Drop here to finish a task." : "No tasks here."}
              </p>
            ) : (
              <ul>
                {cards.map((task) => {
                  const trackerLinks =
                    task.kind === "personal" ? [] : (facts.trackerLinksByTask.get(task.id) ?? []);
                  return (
                  <li
                    className="board-card"
                    data-kind={task.kind}
                    key={task.id}
                    draggable={!update.isPending}
                    aria-busy={pendingId === task.id}
                    onPointerDownCapture={(event) => {
                      pressedControl.current = Boolean(
                        (event.target as Element).closest("button, [data-tracker-link]"),
                      );
                    }}
                    onDragStart={(event) => {
                      if (
                        pressedControl.current ||
                        update.isPending ||
                        (event.target as HTMLElement).closest("button, [data-tracker-link]")
                      ) {
                        event.preventDefault();
                        return;
                      }
                      event.dataTransfer.effectAllowed = "move";
                      event.dataTransfer.setData(TASK_DRAG_TYPE, task.id);
                      setDrag({ id: task.id, status: task.status });
                    }}
                  >
                    {task.kind === "personal" && (
                      <TodoToggle task={task} disabled={update.isPending} onMove={(next) => move(task, next, { restoreFocus: true })} />
                    )}
                    <CardLink task={task} facts={facts} />
                    {trackerLinks.length > 0 ? (
                      <TrackerLinkBadges links={trackerLinks} className="board-tracker-badges" />
                    ) : null}
                    <MoveMenu task={task} pendingId={pendingId} onMove={(next) => move(task, next, { restoreFocus: true })} />
                  </li>
                  );
                })}
              </ul>
            )}
          </section>
        );
      })}
    </div>
  );
}

function CardLink({ task, facts }: { task: Task; facts: TaskRowFacts }) {
  const { agent, teamName, project, stateOf } = taskPresentation(task, facts);
  return (
    <Link to={`/tasks/${task.id}`} draggable={false} className="board-link">
      <span className="board-context">
        #{task.number} · {TASK_PRIORITY_LABELS[task.priority]} priority{project ? ` · ${project.name}` : ""}
      </span>
      <span className="task-title">{task.title}</span>
      {stateOf.tone !== "plain" || stateOf.alert ? (
        <span className="board-live">
          {stateOf.alert ? (
            <AlertTriangle className="alert-icon" aria-hidden="true" />
          ) : (
            <span className="dot" data-tone={stateOf.tone} aria-hidden="true" />
          )}
          {stateOf.text}
        </span>
      ) : null}
      <span className="board-owner">
        {task.kind === "personal" ? <PersonalOwner /> : (
          <>
            <AgentFace small id={agent?.id} name={agent?.name ?? teamName ?? "?"} ring={stateOf.ring} />
            {agent?.name ?? teamName ?? "Nobody yet"}
          </>
        )}
      </span>
    </Link>
  );
}

function MoveMenu({ task, pendingId, onMove }: {
  task: Task;
  pendingId: string | null;
  onMove: (next: TaskStatus) => void;
}) {
  return (
    <Menu.Root modal={false}>
      <Menu.Trigger
        id={`move-${task.id}`}
        className="board-move"
        aria-label={`Move ${task.title}`}
        disabled={Boolean(pendingId)}
      >
        {pendingId === task.id ? "Moving…" : "Move"}
        <ChevronDown size={14} aria-hidden="true" />
      </Menu.Trigger>
      <Menu.Portal>
        <Menu.Content className="menu board-menu" align="end" collisionPadding={8} sideOffset={4}>
          {TASK_STATUS_ORDER.filter((s) => s !== task.status).map((s) => (
            <Menu.Item key={s} className="menu-item" onSelect={() => onMove(s)}>
              {TASK_STATUS_LABELS[s]}
            </Menu.Item>
          ))}
        </Menu.Content>
      </Menu.Portal>
    </Menu.Root>
  );
}

function InlineTodo({ companyId, status, project }: { companyId: CompanyId; status: TaskStatus; project: string }) {
  const create = useCreateTask();
  const [title, setTitle] = useState<string | null>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  function close() {
    setTitle(null);
    create.reset();
    requestAnimationFrame(() => trigger.current?.focus());
  }
  if (title === null) {
    return <button ref={trigger} type="button" className="todo-add" onClick={() => setTitle("")}>+ Add todo</button>;
  }
  return (
    <form className="todo-inline" onSubmit={(e) => {
      e.preventDefault();
      if (!title.trim() || create.isPending) return;
      create.mutate({
        company_id: companyId, title: title.trim(), kind: "personal", status,
        ...(project && project !== NO_PROJECT ? { project_id: project } : {}),
      }, { onSuccess: close });
    }}>
      <input autoFocus placeholder="Todo title" aria-label={`Todo title in ${TASK_STATUS_LABELS[status]}`}
        value={title} onChange={(e) => setTitle(e.target.value)} readOnly={create.isPending}
        onKeyDown={(e) => {
          if (e.key === "Escape" && !e.nativeEvent.isComposing && !create.isPending) {
            e.preventDefault();
            close();
          }
        }} />
      <button type="submit" disabled={!title.trim() || create.isPending}>Add</button>
      <button type="button" aria-label="Cancel todo" disabled={create.isPending} onClick={close}><X className="icon" /></button>
      {create.error && <p role="alert">{formatErrorMessage(create.error, "Could not add todo.")}</p>}
    </form>
  );
}
