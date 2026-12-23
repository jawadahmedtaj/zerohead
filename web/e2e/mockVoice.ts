import type { Page } from "@playwright/test";

/** Chromium's own fake microphone, so recording runs the real MediaRecorder. */
export const FAKE_MICROPHONE = [
  "--use-fake-device-for-media-stream",
  "--use-fake-ui-for-media-stream",
];

export interface MockVoice {
  transcript: string;
  /** Refuse the transcription with these words. */
  error: string | null;
  /** Hold the transcription until `release` is called. */
  hold: boolean;
  release: () => void;
}

/**
 * Answers `voice.status` and `capture.*` in the page's socket and passes everything else to the
 * test server, so no transcription service or program is needed. Call it before the page loads.
 */
export async function mockVoice(page: Page): Promise<MockVoice> {
  let waiting: (() => void)[] = [];
  const voice: MockVoice = {
    transcript: "spoken words",
    error: null,
    hold: false,
    release() {
      voice.hold = false;
      for (const go of waiting) go();
      waiting = [];
    },
  };
  await page.routeWebSocket(/\/ws$/, (socket) => {
    const server = socket.connectToServer();
    socket.onMessage((message) => {
      const { id, method, params } = JSON.parse(String(message)) as {
        id: string;
        method: string;
        params: { offset?: number; data_base64?: string };
      };
      const answer = (result: unknown) => socket.send(JSON.stringify({ id, ok: true, result }));
      if (method === "voice.status") {
        answer({ mode: "api", ready: true, api_key_set: true, checks: [] });
      } else if (method === "capture.audio_start") {
        answer({ upload_id: "synthetic", chunk_size: 65_536 });
      } else if (method === "capture.audio_chunk") {
        const sent = Buffer.from(params.data_base64 ?? "", "base64").length;
        answer({ received_bytes: (params.offset ?? 0) + sent });
      } else if (method === "capture.audio_abort") {
        answer({ aborted: true });
      } else if (method === "capture.audio_finish") {
        const finish = () => {
          if (voice.error) {
            socket.send(JSON.stringify({ id, ok: false, error: { code: "invalid", message: voice.error } }));
          } else answer({ transcript: voice.transcript, duration_s: 1, people_matches: [] });
        };
        if (voice.hold) waiting.push(finish);
        else finish();
      } else server.send(message);
    });
  });
  return voice;
}
