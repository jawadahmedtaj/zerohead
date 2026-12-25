import { Mic, Square } from "lucide-react";
import { useState } from "react";
import { Link } from "react-router";
import { useCreateCapture, useVoiceStatus } from "../../api/hooks";
import { useApi } from "../../api/provider";
import { hasBotChats, hasPersonalTodos } from "../../api/serverInfo";
import { conversationPath } from "../../lib/botChats/links";
import { PERSONAL } from "../../lib/tasks";
import type { Agent, CompanyId } from "../../api/types";
import { formatErrorMessage } from "../../lib/errors";
import { memoryPageHref } from "../../lib/memory";
import { VOICE_SETTINGS_PATH } from "../../lib/settings";
import { useVoiceRecorder } from "../../lib/useVoiceRecorder";
import { isVoiceReady } from "../../lib/useVoiceStatus";
import { Sheet, SheetStub } from "../Sheet";
import { PickRow } from "../ticket";
import { Button, Input, Textarea } from "../ui";
import { PeopleDisambiguation, useCapturePeople } from "./PeopleDisambiguation";
import "./capture.css";

function clock(seconds: number) {
  return [Math.floor(seconds / 60), seconds % 60].map((n) => String(n).padStart(2, "0")).join(":");
}

interface Props {
  companyId: CompanyId;
  agents: Agent[];
  close: (navigating?: boolean) => void;
}

export function QuickCaptureSheet({ companyId, agents, close }: Props) {
  const { connection } = useApi();
  const canPersonal = hasPersonalTodos(connection.server);
  const voice = useVoiceStatus();
  const mode = voice.data?.mode ?? "off";
  const voiceReady = isVoiceReady(voice.data);
  const create = useCreateCapture();
  const [title, setTitle] = useState("");
  const [text, setText] = useState("");
  const [duration, setDuration] = useState<number>();
  const [handoff, setHandoff] = useState("");
  const people = useCapturePeople(companyId, create.isSuccess ? "" : text);
  const recorder = useVoiceRecorder(companyId, voiceReady ? mode : "off", (result, seconds) => {
    setText((current) => [current.trimEnd(), result.transcript.trim()].filter(Boolean).join("\n\n"));
    setDuration((previous) => Math.min(300, (previous ?? 0) + seconds));
    people.addVoice(result.people_matches);
  }, Math.max(0, 300 - (duration ?? 0)));
  const recording = recorder.phase === "recording";
  const processing = recorder.phase === "processing";
  const active = agents.filter((a) => a.status === "active" && !a.archived_at && !a.deleted_at);
  const agent = active.find((a) => a.id === handoff);
  const canSave = !people.limitError && !!text.trim() && !create.isPending && recorder.phase === "idle" &&
    people.params.create_people.every((person) => person.name.trim());
  const saved = create.data;
  const assistant = create.variables?.handoff_mode === "assistant_thread";
  const navigate = () => close(true);

  function save() {
    if (!canSave) return;
    create.mutate({
      company_id: companyId,
      text: text.trim(),
      ...(title.trim() && { title: title.trim() }),
      source: duration === undefined ? "web_text" : "web_voice",
      audio_duration_s: duration,
      ...people.params,
      ...(canPersonal && handoff === PERSONAL && { handoff_mode: "personal_todo" as const }),
      ...(agent && {
        handoff_agent_id: agent.id,
        handoff_mode: agent.independent ? "assistant_thread" : "task",
      }),
    });
  }

  return (
    <Sheet open title="Quick Capture" busy={create.isPending} onOpenChange={() => close()}>
      {saved ? (
        <div className="capture-sheet" role="status">
          <strong>Note saved</strong>
          <Link autoFocus to={memoryPageHref(saved.note_path)} onClick={navigate}>Open note</Link>
          {saved.task_id && (
            <Link onClick={navigate} to={assistant
              ? conversationPath(connection.server, create.variables?.handoff_agent_id ?? "", saved.task_id)
              : `/tasks/${saved.task_id}`}>
              {create.variables?.handoff_mode === "personal_todo" ? "Open personal todo" : assistant ? (hasBotChats(connection.server) ? "Open chat" : "Open assistant thread") : "Open task"}
            </Link>
          )}
          {saved.handoff_error && <p role="alert">Handoff failed. {saved.handoff_error}</p>}
          <SheetStub><Button onClick={() => close()}>Done</Button></SheetStub>
        </div>
      ) : (
        <form id="quick-capture" className="capture-sheet" onSubmit={(e) => { e.preventDefault(); save(); }}
          onKeyDown={(e) => {
            if ((e.ctrlKey || e.metaKey) && e.key === "Enter" && !e.nativeEvent.isComposing) {
              e.preventDefault();
              if (!e.repeat && canSave) e.currentTarget.requestSubmit();
            }
          }}>
          <fieldset disabled={create.isPending} className="capture-fields">
            <div className="capture-row">
              {voice.isError ? <p role="alert">Couldn’t check voice settings. You can still type.</p>
                : !voice.data ? <span>Checking voice settings…</span>
                : mode === "off" ? (
                  <Link className="capture-pill" to={VOICE_SETTINGS_PATH} onClick={navigate}>
                    Voice off — enable in Settings
                  </Link>
                ) : !voiceReady ? (
                  <Link className="capture-pill" to={VOICE_SETTINGS_PATH} onClick={navigate}>
                    {mode === "local"
                      ? "Local whisper setup incomplete — open Settings"
                      : "Voice API key needed — open Settings"}
                  </Link>
                ) : (
                  <span className="capture-pill">{mode === "local" ? "Local" : "API"} transcription</span>
                )}
              <Button className="capture-record" onClick={recording ? recorder.stop : recorder.start}
                disabled={!voiceReady || processing || (duration ?? 0) >= 300}
                title={
                  mode === "off"
                    ? "Enable voice in Settings to record"
                    : !voiceReady
                      ? "Finish Voice setup in Settings to record"
                      : processing
                        ? recorder.label
                        : undefined
                }>
                {recording ? <Square aria-hidden="true" size={16} /> : <Mic aria-hidden="true" size={16} />}
                {recording ? "Stop" : "Record"}
              </Button>
            </div>
            {recorder.phase !== "idle" && (
              <div className="capture-row">
                {recording ? (
                  <span className="capture-timer" role="timer">
                    {clock((duration ?? 0) + recorder.elapsed)} / 05:00
                  </span>
                ) : (
                  <div role="status">
                    {recorder.label}
                    <progress aria-label="Voice upload" max={1} value={recorder.progress || undefined} />
                  </div>
                )}
                <Button variant="ghost" onClick={recorder.cancel}>{recording ? "Discard" : "Cancel"}</Button>
              </div>
            )}
            {(duration ?? 0) >= 300 && <p>Five-minute recording limit reached.</p>}
            {recorder.error && <p role="alert">{recorder.error}</p>}
            <Textarea aria-label="Note" autoFocus required placeholder="Write a note or record your thoughts…"
              rows={Math.min(12, Math.max(4, text.split("\n").length))}
              value={text} onChange={(e) => setText(e.target.value)} />
            <Input aria-label="Title" maxLength={200} placeholder="Title (optional)"
              value={title} onChange={(e) => setTitle(e.target.value)} />
            <PeopleDisambiguation people={people} onNavigate={navigate} />
            {people.limitError && <p role="alert">{people.limitError}</p>}
            <PickRow label="Hand off to" id="capture-handoff"
              hint={handoff === PERSONAL ? "Only you see the todo. The note stays in company memory." : undefined}
              value={canPersonal && handoff === PERSONAL ? PERSONAL : agent?.id ?? ""}
              onChange={(e) => setHandoff(e.target.value)}>
              <option value="">None — save note only</option>
              {canPersonal && <option value={PERSONAL}>Personal todo (for me)</option>}
              {active.map((a) => (
                <option key={a.id} value={a.id}>{a.name}{a.independent ? " (assistant)" : ""}</option>
              ))}
            </PickRow>
          </fieldset>
          <p className="tk-hint">
            {people.params.disambiguation_pending ? "You can confirm names later." : "Saves to Memory / Notes"}
          </p>
          <SheetStub
            error={create.error ? formatErrorMessage(create.error, "Could not save this note.") : null}
            out={<Button variant="ghost" disabled={create.isPending} onClick={() => close()}>Close</Button>}
          >
            <Button type="submit" form="quick-capture" variant="primary" disabled={!canSave}
              aria-keyshortcuts="Control+Enter Meta+Enter">
              {create.isPending ? "Saving…" : "Save"}
            </Button>
          </SheetStub>
        </form>
      )}
    </Sheet>
  );
}
