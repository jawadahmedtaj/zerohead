import type { ComponentProps, MouseEvent } from "react";
import type { Go } from "./types";

/**
 * A row that leads somewhere: a link, a button, or plain text when it leads nowhere. Everything
 * else is handed on, so a menu can use it as its item.
 */
export function GoTo({ go, onClick, ...rest }: { go: Go } & ComponentProps<"button">) {
  const { href, onPress } = go;
  if (href) {
    return (
      <a
        {...(rest as ComponentProps<"a">)}
        href={href}
        onClick={(event) => {
          onClick?.(event as unknown as MouseEvent<HTMLButtonElement>);
          // A press that asks for a new tab or window stays the browser's own.
          if (!onPress || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
          event.preventDefault();
          onPress();
        }}
      />
    );
  }
  if (onPress) {
    return (
      <button
        {...rest}
        type="button"
        onClick={(event) => {
          onClick?.(event);
          onPress();
        }}
      />
    );
  }
  return <div className={rest.className}>{rest.children}</div>;
}
