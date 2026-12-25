import { ChevronRight } from "lucide-react";
import type { ReactNode } from "react";
import { Link } from "react-router";
import "./signIn.css";

/** An app's first letter. No app's own logo is shown. */
export function AppMark({ name, size }: { name: string; size?: "lg" }) {
  return (
    <span className="app-mark" data-size={size} aria-hidden="true">
      {Array.from(name.trim())[0]?.toUpperCase() ?? "?"}
    </span>
  );
}

/** One app, the same line for all of them. The whole line opens it, `act` is a button of its own. */
export function AppRow({
  name,
  to,
  onPress,
  act,
  children,
}: {
  name: string;
  to?: string;
  onPress?: () => void;
  act?: ReactNode;
  children?: ReactNode;
}) {
  return (
    <li className="app-row">
      <AppMark name={name} />
      <div className="app-text">
        {to ? (
          <Link to={to} className="app-open">
            {name}
          </Link>
        ) : (
          <button type="button" className="app-open" aria-haspopup="dialog" onClick={onPress}>
            {name}
          </button>
        )}
        {children}
      </div>
      {act ? <span className="app-act">{act}</span> : <ChevronRight aria-hidden="true" />}
    </li>
  );
}
