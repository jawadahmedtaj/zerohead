import type { ComponentProps } from "react";
import { Button } from "../ui";
import "./conversation.css";

/**
 * The scrolling messages of a conversation in one centred column. It owns no state: the page holds
 * the ref, the scroll handlers and the messages. The column stays the pane's only child, because
 * `useReadingMode` measures it to keep the text still.
 */
export function Transcript({ className = "", children, ...pane }: ComponentProps<"div">) {
  return (
    <div {...pane} className={`chat-transcript ${className}`.trimEnd()}>
      <div className="chat-transcript-column">{children}</div>
    </div>
  );
}

/** Asks for the page of messages before the first one. The page owns the loading and the place. */
export function OlderMessages({ loading, onLoad }: { loading: boolean; onLoad: () => void }) {
  return (
    <div className="flex justify-center">
      <Button size="sm" variant="ghost" className="min-h-11 md:min-h-8" disabled={loading} onClick={onLoad}>
        {loading ? "Loading…" : "Load earlier messages"}
      </Button>
    </div>
  );
}
