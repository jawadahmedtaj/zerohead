import { useQuery } from "@tanstack/react-query";
import { queryKeys } from "../api/events";
import { useApi } from "../api/provider";
import { hasQuickCapture, hasVoiceSetup } from "../api/serverInfo";
import type { VoiceMode, VoiceStatus } from "../api/types";

export type VoiceReadinessReason =
  | "loading"
  | "error"
  | "off"
  | "local_binary_missing"
  | "local_model_missing"
  | "local_not_ready"
  | "api_key_missing"
  | "ready";

export interface VoiceReadinessSummary {
  ready: boolean;
  reason: VoiceReadinessReason;
  title: string;
  detail: string;
}

/**
 * Returns whether voice transcription is ready to record and transcribe.
 * Compatible with API level 61 (`status.ready`) and older daemons (API 53-60) where `ready`
 * is omitted.
 */
export function isVoiceReady(status: Partial<VoiceStatus> | null | undefined): boolean {
  if (!status) return false;
  if (typeof status.ready === "boolean") return status.ready;
  if (status.mode === "local") return Boolean(status.whisper_detected);
  if (status.mode === "api") return Boolean(status.api_key_set);
  return false;
}

/**
 * Summarizes the current voice configuration into concise, plain-English guidance for
 * dictation popovers and capture surfaces.
 */
export function describeVoiceReadiness(
  status: Partial<VoiceStatus> | null | undefined,
  options?: {
    isLoading?: boolean;
    isError?: boolean;
    readOnly?: boolean;
    supportsSetup?: boolean;
  },
): VoiceReadinessSummary {
  if (options?.isError) {
    return {
      ready: false,
      reason: "error",
      title: "Could not check voice settings",
      detail: "Voice transcription status could not be loaded right now. Open Settings to check it.",
    };
  }
  if (!status || options?.isLoading) {
    return {
      ready: false,
      reason: "loading",
      title: "Checking voice settings…",
      detail: "Checking whether voice transcription is ready on this computer.",
    };
  }
  if (isVoiceReady(status)) {
    return {
      ready: true,
      reason: "ready",
      title: status.mode === "local" ? "Local transcription ready" : "API transcription ready",
      detail:
        status.mode === "local"
          ? "Audio is transcribed locally with whisper-cli and deleted right away."
          : "Audio is sent to your configured OpenAI-compatible HTTPS endpoint and deleted locally.",
    };
  }

  const remoteNote = options?.readOnly
    ? " Configure it in Settings on this computer."
    : "";

  if (status.mode === "off" || !status.mode) {
    const localHint = options?.supportsSetup
      ? "Local (whisper-cli, with in-app install on this computer)"
      : "Local (whisper-cli)";
    return {
      ready: false,
      reason: "off",
      title: "Voice dictation is off",
      detail: `Turn on ${localHint} or an OpenAI-compatible HTTPS API in Settings to dictate into any field.${remoteNote}`,
    };
  }

  if (status.mode === "api") {
    return {
      ready: false,
      reason: "api_key_missing",
      title: "Voice API key is missing",
      detail: `Save an API key for your OpenAI-compatible endpoint in Settings to use voice dictation.${remoteNote}`,
    };
  }

  // Local mode not ready: inspect structured checks when present (API level 61+).
  const checks = status.checks ?? [];
  const binaryCheck = checks.find((check) => check.id === "binary");
  const modelCheck = checks.find((check) => check.id === "model");

  if (binaryCheck && binaryCheck.status !== "ok") {
    return {
      ready: false,
      reason: "local_binary_missing",
      title: "whisper-cli needs setup",
      detail: options?.readOnly
        ? "Local voice mode is on, but whisper-cli is not ready yet. Install or configure it in Settings on this computer."
        : "Local voice mode is on, but whisper-cli is not ready yet. Install it in Settings or switch to an OpenAI-compatible API.",
    };
  }

  if (modelCheck && modelCheck.status !== "ok") {
    return {
      ready: false,
      reason: "local_model_missing",
      title: "Whisper model needs setup",
      detail: options?.readOnly
        ? "whisper-cli is installed, but a GGML model is still needed. Download one in Settings on this computer."
        : "whisper-cli is installed, but a GGML model is still needed. Download a model in Settings or point to an existing .bin file.",
    };
  }

  return {
    ready: false,
    reason: "local_not_ready",
    title: "Local voice setup is incomplete",
    detail: options?.readOnly
      ? "Check whisper-cli and its model in Settings on this computer before dictating."
      : "Open Settings to finish setting up whisper-cli and its model, or switch to an OpenAI-compatible API.",
  };
}

/**
 * Shared install-wide voice status hook backed by React Query (`queryKeys.voiceStatus()`).
 * Multiple mounted `VoiceDictateButton` instances share a single cached `voice.status` RPC
 * and stay live via `voice.changed` WebSocket events handled in `ApiProvider`.
 */
export function useSharedVoiceStatus() {
  const { client, connection, hosted, isRemote } = useApi();
  const connected = connection.state === "connected";
  const supported = hasQuickCapture(connection.server);
  const supportsSetup = hasVoiceSetup(connection.server);

  const query = useQuery({
    queryKey: queryKeys.voiceStatus(),
    queryFn: () => client.rpc("voice.status"),
    enabled: connected && supported,
    staleTime: 60_000,
    retry: false,
  });

  const status = query.data;
  const ready = isVoiceReady(status);
  const mode: VoiceMode = status?.mode ?? "off";
  const summary = describeVoiceReadiness(status, {
    isLoading: supported && connected && query.isPending && !status,
    isError: query.isError,
    readOnly: hosted || isRemote,
    supportsSetup,
  });

  return {
    ...query,
    status,
    mode,
    ready,
    supported,
    supportsSetup,
    supportsZeroCompany: supportsSetup,
    connected,
    readOnly: hosted || isRemote,
    summary,
  };
}
