import * as DropdownMenu from "@radix-ui/react-dropdown-menu";
import { Ellipsis } from "lucide-react";
import { useState } from "react";
import { GoTo } from "./GoTo";
import type { MenuChoice } from "./types";

/** The ⋯ button with the items the screen gives. They are asked for each time it opens. */
export function ChatMenu({
  label,
  items,
  className = "bot-square",
  defaultOpen,
}: {
  label: string;
  items: () => readonly MenuChoice[];
  className?: string;
  defaultOpen?: boolean;
}) {
  return (
    <DropdownMenu.Root modal={false} defaultOpen={defaultOpen}>
      <DropdownMenu.Trigger asChild>
        <button type="button" className={className} aria-label={label}>
          <Ellipsis className="icon" aria-hidden="true" />
        </button>
      </DropdownMenu.Trigger>
      <DropdownMenu.Portal>
        <DropdownMenu.Content
          className="menu bot-menu"
          align="end"
          sideOffset={6}
          collisionPadding={8}
          onCloseAutoFocus={(event) => {
            // An item such as Reply put the focus in the message box, so it stays there.
            if (document.activeElement && document.activeElement !== document.body) event.preventDefault();
          }}
        >
          <Items items={items} />
        </DropdownMenu.Content>
      </DropdownMenu.Portal>
    </DropdownMenu.Root>
  );
}

function Items({ items }: { items: () => readonly MenuChoice[] }) {
  return items().map(({ id, label, note, ...go }) => (
    <DropdownMenu.Item key={id} asChild>
      <GoTo go={go} className="menu-item">
        <span className="chat-menu-text">
          <span dir="auto">{label}</span>
          {note ? <small>{note}</small> : null}
        </span>
      </GoTo>
    </DropdownMenu.Item>
  ));
}

/**
 * The same for a message. A chat has hundreds of them and most menus are never opened, so until
 * the first press it is only a button.
 */
export function MessageMenu({ label, items }: { label: string; items: () => readonly MenuChoice[] }) {
  const [used, setUsed] = useState(false);
  if (used) return <ChatMenu label={label} items={items} className="bot-square chat-more" defaultOpen />;
  return (
    <button
      type="button"
      className="bot-square chat-more"
      aria-label={label}
      aria-haspopup="menu"
      aria-expanded={false}
      onClick={() => setUsed(true)}
    >
      <Ellipsis className="icon" aria-hidden="true" />
    </button>
  );
}
