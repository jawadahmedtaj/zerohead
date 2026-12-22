import { Square, SquareCheck, User } from "lucide-react";
import type { Task, TaskStatus } from "../../api/types";

export function PersonalOwner() {
  return <span className="personal-owner"><User className="icon" aria-hidden="true" /> You <span>Personal</span></span>;
}

export function TodoToggle({ task, disabled, onMove }: {
  task: Task;
  disabled: boolean;
  onMove: (next: TaskStatus) => void;
}) {
  const done = task.status === "done";
  const Icon = done ? SquareCheck : Square;
  return (
    <button type="button" id={`toggle-${task.id}`} className="todo-toggle" disabled={disabled}
      aria-label={done ? `Reopen ${task.title}` : `Mark ${task.title} done`}
      onClick={() => onMove(done ? "todo" : "done")}>
      <Icon size={17} strokeWidth={1.75} aria-hidden="true" />
    </button>
  );
}
