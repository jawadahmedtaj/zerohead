import { useRef } from "react";
import type { Agent, BotFileInfo, BotFilesView } from "../../api/types";
import { useApi } from "../../api/provider";
import {
  fileOf,
  fileQuestions,
  fileStateWords,
  longWords,
  lookalikeWords,
  NOTES_FILE,
  questionWords,
  untilDecided,
  type FileQuestion,
} from "../../lib/botFiles";
import { VoiceDictateButton } from "../voice/VoiceDictateButton";

/** What an agent's page knows and does about its files. Left out below `BOT_FILES_API_LEVEL`. */
export interface AgentFiles {
  /** Undefined while they load, or when they could not be loaded. */
  view: BotFilesView | undefined;
  failed: boolean;
  onRetry: () => void;
  onSaveNotes: (text: string, shown: string) => Promise<unknown>;
  onAccess: (allow: boolean, revision: number) => Promise<unknown>;
  onLook: (question: FileQuestion) => void;
}

/** The questions about an agent's files, at the top of its page. */
export function FileQuestions({
  name,
  questions,
  main,
  onLook,
}: {
  name: string;
  questions: readonly FileQuestion[];
  /** The first one has the screen's main button. */
  main: boolean;
  onLook: (question: FileQuestion) => void;
}) {
  if (questions.length === 0) return null;
  return (
    <ul className="slips" aria-label="Files that wait for you">
      {questions.map((question, i) => (
        <li key={`${question.path}:${question.kind}`} className="slip">
          <div className="slip-body">
            <p className="slip-say">
              <b>{name}</b>
              {questionWords([question])}
            </p>
            <p className="slip-meta">{untilDecided(name, [question])}</p>
          </div>
          <div className="slip-acts">
            <button
              type="button"
              className={main && i === 0 ? "btn btn-main" : "btn"}
              onClick={() => onLook(question)}
            >
              Look at it
            </button>
          </div>
        </li>
      ))}
    </ul>
  );
}

/** Under a text: which file it is, how that file is, and what about it needs the owner. */
export function FileState({
  agent,
  file,
  onLook,
}: {
  agent: Agent;
  file: BotFileInfo;
  onLook: (question: FileQuestion) => void;
}) {
  const archived = agent.archived_at != null;
  const questions = fileQuestions({ agent_id: agent.id, revision: 0, company_read: false, files: [file] });
  const notes = [longWords(file.path, file.approved), lookalikeWords(file)].filter(Boolean);
  return (
    <div className="file-state" data-testid={`file-${file.path}`}>
      <p>
        <span className="path">{file.path}</span> {fileStateWords(file, { name: agent.name, archived })}
      </p>
      {notes.map((note) => (
        <p key={note}>{note}</p>
      ))}
      {questions.map((question) => (
        <p key={question.kind} className="file-ask">
          {question.kind === "suggested" ? `${agent.name} suggests a change to it. ` : ""}
          <button type="button" className="line-link" onClick={() => onLook(question)}>
            {question.kind === "suggested" ? "Look at the suggestion" : "Decide about the file"}
          </button>
        </p>
      ))}
    </div>
  );
}

/** A long text while its line is open: the instructions or the notes. */
export function LongTextField({
  id,
  draft,
  set,
  busy,
  dictate,
  placeholder,
}: {
  id: string;
  draft: string;
  set: (value: string) => void;
  busy: boolean;
  dictate: string;
  placeholder: string;
}) {
  const { activeCompanyId } = useApi();
  const ref = useRef<HTMLTextAreaElement>(null);
  return (
    <div className="space-y-1.5">
      <div className="flex justify-end">
        <VoiceDictateButton
          variant="field"
          inputRef={ref}
          value={draft}
          onChange={set}
          companyId={activeCompanyId}
          disabled={busy}
          label={dictate}
        />
      </div>
      <textarea
        ref={ref}
        id={id}
        className="line-input line-long"
        rows={8}
        placeholder={placeholder}
        value={draft}
        onChange={(e) => set(e.target.value)}
        disabled={busy}
      />
    </div>
  );
}

export const notesOf = (files: AgentFiles | undefined) => fileOf(files?.view, NOTES_FILE);
