import { useId, useState } from "react";
import { charCount, grouped } from "../chatWords";
import { FileCard } from "../Entry";
import type { SentFile } from "./handoffTypes";

/** Longer than this, the rest is one press away. That it is not all is said. */
const SHOWN_CHARS = 700;

/** Exactly the words that go to somebody else, as they were written and never as Markdown. */
export function ExactWords({
  text,
  label,
  whole = false,
  part = false,
}: {
  text: string;
  label?: string;
  whole?: boolean;
  /** The text goes on after what is here, so its length is not all of it. */
  part?: boolean;
}) {
  const [all, setAll] = useState(false);
  const id = useId();
  const letters = [...text];
  const cut = !whole && letters.length > SHOWN_CHARS * 1.2;
  return (
    <div className="handoff-words">
      {label ? <p className="chat-small">{label}</p> : null}
      <p id={id} className="chat-as-typed" dir="auto">
        {cut && !all ? `${letters.slice(0, SHOWN_CHARS).join("").trimEnd()}…` : text}
      </p>
      {cut ? (
        <button type="button" className="btn btn-plain" aria-expanded={all} aria-controls={id} onClick={() => setAll(!all)}>
          {all ? "Show less" : part ? "Show more" : `Show all ${grouped(charCount(text))} characters`}
        </button>
      ) : null}
    </div>
  );
}

/** What is sent with a file besides itself. */
export function FileWords({ file }: { file: Pick<SentFile, "caption" | "url"> }) {
  return (
    <>
      {file.caption ? <p className="chat-small chat-as-typed" dir="auto">{file.caption}</p> : null}
      {file.url ? <p className="chat-small chat-as-typed" dir="ltr">{file.url}</p> : null}
    </>
  );
}

export function SentFiles({ files }: { files: readonly SentFile[] }) {
  if (files.length === 0) return null;
  return (
    <ul className="handoff-files" aria-label="Files that go along">
      {files.map((file) => (
        <li key={file.id}>
          <FileCard title={file.title} go={file.go ?? {}} />
          <FileWords file={file} />
        </li>
      ))}
    </ul>
  );
}
