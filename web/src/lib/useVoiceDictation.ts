import { useCallback, useState } from "react";
import type { CaptureAudioFinishResult, CompanyId } from "../api/types";
import { useVoiceRecorder } from "./useVoiceRecorder";
import { useSharedVoiceStatus } from "./useVoiceStatus";

export type VoiceDictationState = "idle" | "recording" | "transcribing" | "error";

export interface UseVoiceDictationOptions {
  /** Optional company context. Omit for zero-company install-wide dictation (e.g. Standalone Chat). */
  companyId?: CompanyId | null;
  /** Called with the trimmed transcript text once transcription succeeds. */
  onTranscript: (transcript: string, result: CaptureAudioFinishResult) => void;
  /** Maximum recording length in seconds (defaults to 300s / 5 minutes). */
  maxSeconds?: number;
}

export function formatDictationElapsed(seconds: number): string {
  const clamped = Math.max(0, Math.floor(seconds));
  const mins = Math.floor(clamped / 60);
  const secs = clamped % 60;
  return `${mins}:${String(secs).padStart(2, "0")}`;
}

/**
 * High-level app-wide dictation hook layered over `useVoiceRecorder` and `useSharedVoiceStatus`.
 * Exposes `idle`, `recording`, `transcribing`, and `error` states with clean abort/cleanup on
 * cancel or unmount.
 */
export function useVoiceDictation({
  companyId,
  onTranscript,
  maxSeconds = 300,
}: UseVoiceDictationOptions) {
  const voice = useSharedVoiceStatus();
  const [localError, setLocalError] = useState<string | null>(null);

  const handleTranscript = useCallback(
    (result: CaptureAudioFinishResult) => {
      setLocalError(null);
      onTranscript(result.transcript, result);
    },
    [onTranscript],
  );

  const recorder = useVoiceRecorder(
    companyId,
    voice.ready ? voice.mode : "off",
    handleTranscript,
    maxSeconds,
  );

  const error = localError || recorder.error || null;

  const state: VoiceDictationState =
    recorder.phase === "recording"
      ? "recording"
      : recorder.phase === "processing"
        ? "transcribing"
        : error
          ? "error"
          : "idle";

  const start = useCallback(() => {
    setLocalError(null);
    recorder.clearError();
    if (!voice.connected) {
      setLocalError("Not connected to zerohead. Reconnect and try again.");
      return;
    }
    if (!companyId && !voice.supportsZeroCompany) {
      setLocalError("Update zerohead on your computer to dictate outside a company.");
      return;
    }
    if (!voice.ready) {
      setLocalError(voice.summary.detail);
      return;
    }
    void recorder.start();
  }, [companyId, recorder, voice]);

  const stop = useCallback(() => {
    recorder.stop();
  }, [recorder]);

  const cancel = useCallback(() => {
    setLocalError(null);
    recorder.clearError();
    recorder.cancel();
  }, [recorder]);

  const clearError = useCallback(() => {
    setLocalError(null);
    recorder.clearError();
  }, [recorder]);

  return {
    state,
    elapsed: recorder.elapsed,
    elapsedText: formatDictationElapsed(recorder.elapsed),
    label: recorder.label,
    progress: recorder.progress,
    error,
    voice,
    start,
    stop,
    cancel,
    clearError,
  };
}
