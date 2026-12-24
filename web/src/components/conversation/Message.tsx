import type { ReactNode } from "react";
import type { SlashInvocation } from "../../api/types";
import { SafeMarkdown } from "../memory/SafeMarkdown";
import { InvocationText } from "../slash/SlashInvocationChip";
import "./conversation.css";

/**
 * One message: the owner's words exactly as typed, or a reply as safe Markdown, then its cards and
 * its files. It owns no state. Cards and files load and change data themselves, so the page passes
 * them ready made, with whatever it shows above (`head`) and below (`children`).
 */
export function Message({
  from,
  text,
  invocation,
  head,
  cards,
  files,
  children,
  className = "",
  textClassName,
}: {
  from: "owner" | "reply";
  text: string;
  /** The command the owner's words were sent as. */
  invocation?: SlashInvocation;
  head?: ReactNode;
  cards?: ReactNode;
  files?: ReactNode;
  children?: ReactNode;
  className?: string;
  /** Puts the text in an element of its own. Without it the text stands in the message itself. */
  textClassName?: string;
}) {
  const words =
    from === "owner" ? <InvocationText invocation={invocation} text={text} /> : <SafeMarkdown content={text} />;
  return (
    <div className={`chat-message ${className}`.trimEnd()} data-from={from}>
      {head}
      {text ? textClassName ? <div className={textClassName}>{words}</div> : words : null}
      {cards}
      {files}
      {children}
    </div>
  );
}
