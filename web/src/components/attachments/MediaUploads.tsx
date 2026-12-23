import { useQueryClient } from "@tanstack/react-query";
import { Paperclip, X } from "lucide-react";
import { useLayoutEffect, useRef, useState, type ClipboardEvent, type DragEvent } from "react";
import { applyTaskAttachmentCreated } from "../../api/events";
import { useApi } from "../../api/provider";
import { hasAudioAttachments, hasMediaLibrary, hasStandaloneChatUploads } from "../../api/serverInfo";
import {
  abortAttachmentUpload, MEDIA_ACCEPT, VISUAL_MEDIA_ACCEPT, stageStandaloneChatAttachment,
  stageTaskAttachment, uploadTaskAttachment,
} from "../../lib/attachmentUpload";
import { clipboardMedia, validateMediaBatch } from "../../lib/clipboardMedia";
import { formatErrorMessage } from "../../lib/errors";
import { formatAttachmentBytes } from "../../lib/useAttachmentMedia";
import "../../styles/media.css";

interface Progress {
  file: File;
  percent: number;
}

type UploadScope = { companyId?: string | null; taskId?: string } | { chatId: string | undefined };

/** Queue locally until submission, except for files added directly to an existing task. */
export function useMediaUploads(scope: UploadScope) {
  const chat = "chatId" in scope;
  const companyId = chat ? undefined : scope.companyId;
  const taskId = chat ? undefined : scope.taskId;
  const chatId = chat ? scope.chatId : undefined;
  const { client, connection, getSwitchGen } = useApi();
  const generation = getSwitchGen();
  const cache = useQueryClient();
  const audio = hasAudioAttachments(connection.server);
  const enabled = chat ? hasStandaloneChatUploads(connection.server)
    : Boolean(companyId) && hasMediaLibrary(connection.server);
  const [files, setFiles] = useState<File[]>([]);
  const [progress, setProgress] = useState<Progress | null>(null);
  const [errors, setErrors] = useState<string[]>([]);
  const active = useRef<AbortController | null>(null);

  useLayoutEffect(() => {
    setFiles([]);
    setProgress(null);
    setErrors([]);
    return () => {
      active.current?.abort();
      active.current = null;
    };
  }, [companyId, taskId, chatId, client, generation]);

  async function upload(id: string, batch: File[]): Promise<boolean> {
    if (!batch.length) return true;
    if (!enabled || !companyId || active.current || generation !== getSwitchGen()) return false;
    const controller = new AbortController();
    active.current = controller;
    setFiles([]);
    const failures: string[] = [];
    for (const file of batch) {
      if (controller.signal.aborted) break;
      setProgress({ file, percent: 0 });
      try {
        const attachment = await uploadTaskAttachment({
          client, companyId, taskId: id, file, signal: controller.signal,
          onProgress: (sent, total) => {
            if (!controller.signal.aborted) setProgress({ file, percent: Math.floor(100 * sent / total) });
          },
        });
        if (generation === getSwitchGen()) applyTaskAttachmentCreated(cache, companyId, attachment);
      } catch (error) {
        if (!controller.signal.aborted) {
          failures.push(file.name + " — " + formatErrorMessage(error, "Upload failed."));
        }
      }
    }
    if (controller.signal.aborted) failures.push("Upload cancelled.");
    if (active.current === controller) {
      active.current = null;
      setProgress(null);
      setErrors((previous) => [...previous, ...failures]);
    }
    return failures.length === 0;
  }

  async function submitStaged<T>(submit: (ids?: string[]) => Promise<T>, targetChatId = chatId): Promise<T> {
    if (!files.length) return submit();
    if (!enabled || active.current || generation !== getSwitchGen()) {
      throw new Error("Could not start the queued uploads.");
    }
    const controller = new AbortController();
    active.current = controller;
    const ids: string[] = [];
    try {
      for (const file of files) {
        setProgress({ file, percent: 0 });
        const options = {
          client, file, signal: controller.signal,
          onProgress: (sent: number, total: number) => {
            if (!controller.signal.aborted) setProgress({ file, percent: Math.floor(100 * sent / total) });
          },
        };
        if (chat && targetChatId) {
          ids.push(await stageStandaloneChatAttachment({ ...options, chatId: targetChatId }));
        } else if (companyId) {
          ids.push(await stageTaskAttachment({ ...options, companyId }));
        } else {
          throw new Error("Choose a chat before attaching files.");
        }
      }
      if (controller.signal.aborted || generation !== getSwitchGen()) throw new Error("Upload cancelled.");
      setProgress(null);
      const result = await submit(ids);
      if (active.current === controller) setFiles([]);
      return result;
    } catch (error) {
      // Upload IDs are single-use. Roll back every staged file if the batch is cancelled or rejected.
      if (generation === getSwitchGen()) {
        await Promise.all(ids.map((id) => abortAttachmentUpload(client, id)));
      }
      if (controller.signal.aborted) throw new Error("Upload cancelled.");
      throw error;
    } finally {
      if (active.current === controller) {
        active.current = null;
        setProgress(null);
      }
    }
  }

  function add(selection: FileList | File[], immediate = false) {
    if (!enabled || active.current) return;
    const { accepted, rejected } = validateMediaBatch(selection, files.length, audio);
    setErrors(rejected);
    if (immediate && taskId) void upload(taskId, accepted);
    else if (accepted.length) setFiles((prev) => [...prev, ...accepted]);
  }

  function mediaTarget(disabled: boolean, immediate = false) {
    if (!enabled) return {};
    return {
      onPaste(event: ClipboardEvent) {
        if (event.defaultPrevented) return;
        const files = clipboardMedia(event.clipboardData);
        if (!files.length) return;
        event.stopPropagation();
        if (disabled || active.current) return;
        event.preventDefault();
        add(files, immediate);
      },
      onDragOver(event: DragEvent) {
        if (event.dataTransfer.types.includes("Files")) event.preventDefault();
      },
      onDrop(event: DragEvent) {
        if (!event.dataTransfer.files.length) return;
        event.preventDefault();
        event.stopPropagation();
        if (!disabled && !active.current) add(event.dataTransfer.files, immediate);
      },
    };
  }

  return {
    enabled, audio, files, errors, progress, add, submitStaged, mediaTarget,
    cancel: () => active.current?.abort(),
    remove: (index: number) => setFiles((prev) => prev.filter((_, i) => i !== index)),
  };
}

export function MediaUploads({
  queue, label, disabled = false, immediate = false,
}: {
  queue: ReturnType<typeof useMediaUploads>;
  label: string;
  disabled?: boolean;
  immediate?: boolean;
}) {
  const picker = useRef<HTMLInputElement>(null);
  const { enabled, files, errors, progress } = queue;
  if (!enabled) return null;
  return (
    <div className="media-uploads" {...queue.mediaTarget(disabled, immediate)}>
      <input
        hidden type="file" multiple accept={queue.audio ? MEDIA_ACCEPT : VISUAL_MEDIA_ACCEPT} ref={picker}
        aria-label={label} disabled={disabled || !!progress}
        onChange={(event) => {
          if (event.target.files) queue.add(event.target.files, immediate);
          event.target.value = "";
        }}
      />
      {progress ? (
        <div className="media-chip">
          <span role="status">{progress.file.name} · {progress.percent}%</span>
          <button type="button" className="btn btn-plain" onClick={queue.cancel}>Cancel upload</button>
        </div>
      ) : (
        <>
          <button type="button" className="btn" disabled={disabled} onClick={() => picker.current?.click()}>
            <Paperclip className="icon" aria-hidden="true" /><span className="media-attach-label">{label}</span>
          </button>
          {!files.length && <span className="media-hint">Paste or drop {queue.audio ? "images, video or audio" : "images or video"}</span>}
        </>
      )}
      {files.length > 0 || errors.length > 0 ? <div className="media-queue">
      {files.map((file, index) => (
        <div className="media-chip" key={index}>
          <span>{file.name} · {formatAttachmentBytes(file.size)}</span>
          <button type="button" className="icon-btn" disabled={disabled}
            aria-label={`Remove ${file.name}`} onClick={() => queue.remove(index)}>
            <X className="icon" aria-hidden="true" />
          </button>
        </div>
      ))}
      {errors.map((error, index) => <p key={index} role="alert">{error}</p>)}
      </div> : null}
    </div>
  );
}
