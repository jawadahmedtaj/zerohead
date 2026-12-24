import "./bots.css";

export type View = "chats" | "workspace";

const VIEWS: { view: View; label: string }[] = [
  { view: "chats", label: "Chats" },
  { view: "workspace", label: "Workspace" },
];

/** Chats or Workspace: two views of the same company. Also for the top of Workspace. */
export function ViewSwitch({ view, onView }: { view: View; onView: (view: View) => void }) {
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
        </button>
      ))}
    </div>
  );
}
