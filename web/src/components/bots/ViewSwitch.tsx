import { countWords } from "./botList";
import "./bots.css";

export type View = "chats" | "workspace";

const VIEWS: { view: View; label: string }[] = [
  { view: "chats", label: "Chats" },
  { view: "workspace", label: "Workspace" },
];

/** Chats or Workspace: two views of the same company. Also for the top of Workspace. */
export function ViewSwitch({
  view,
  onView,
  unread = 0,
}: {
  view: View;
  onView: (view: View) => void;
  /** Chats with something new. Said in Workspace, where the list of them is not on the screen. */
  unread?: number;
}) {
  return (
    <div className="view-switch" role="group" aria-label="View">
      {VIEWS.map((item) => (
        <button
          key={item.view}
          type="button"
          aria-pressed={item.view === view}
          onClick={() => {
            if (item.view !== view) onView(item.view);
          }}
        >
          {item.label}
          {item.view === "chats" && unread > 0 ? (
            <>
              <span className="view-unread" aria-hidden="true">{countWords(unread)}</span>
              <span className="sr-only">{`, ${unread} with something new`}</span>
            </>
          ) : null}
        </button>
      ))}
    </div>
  );
}
