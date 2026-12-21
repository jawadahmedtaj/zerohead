import { describe, expect, it, vi } from "vitest";
import { MAX_CAPTURE_BYTES, transcribeVoiceAudio, uploadCaptureAudio } from "./captureUpload";

function makeClient(overrides: Record<string, (params: Record<string, unknown>) => unknown> = {}) {
  const calls: Array<{ method: string; params: Record<string, unknown> }> = [];
  const rpc = vi.fn(async (method: string, params: Record<string, unknown> = {}) => {
    calls.push({ method, params });
    if (overrides[method]) return overrides[method]!(params);
    if (method === "capture.audio_start") return { upload_id: "up-1", chunk_size: 4 };
    if (method === "capture.audio_chunk") {
      const offset = Number(params.offset ?? 0);
      const data = atob(String(params.data_base64 ?? ""));
      return { received_bytes: offset + data.length };
    }
    if (method === "capture.audio_finish") {
      return { transcript: "Ship it", duration_s: 2, people_matches: [] };
    }
    if (method === "capture.audio_abort") return { aborted: true };
    throw new Error(`unexpected ${method}`);
  });
  return { client: { rpc } as unknown as Parameters<typeof uploadCaptureAudio>[0]["client"], calls };
}

describe("uploadCaptureAudio / transcribeVoiceAudio", () => {
  it("includes company_id in start and finish when companyId is provided", async () => {
    const { client, calls } = makeClient();
    const progress: Array<[number, number]> = [];
    const blob = new Blob(["123456"], { type: "audio/wav" });

    const result = await uploadCaptureAudio({
      client,
      companyId: "comp-1",
      audio: blob,
      duration: 2,
      onProgress: (sent, total) => progress.push([sent, total]),
    });

    expect(result.transcript).toBe("Ship it");
    expect(progress).toEqual([
      [4, 6],
      [6, 6],
    ]);
    expect(calls[0]).toEqual({
      method: "capture.audio_start",
      params: { company_id: "comp-1", total_bytes: 6, duration_s: 2, mime_type: "audio/wav" },
    });
    expect(calls.at(-1)).toEqual({
      method: "capture.audio_finish",
      params: { company_id: "comp-1", upload_id: "up-1" },
    });
  });

  it("omits company_id completely in zero-company mode", async () => {
    const { client, calls } = makeClient();
    const blob = new Blob(["abcd"], { type: "audio/wav" });

    const result = await transcribeVoiceAudio({
      client,
      audio: blob,
      duration: 1,
    });

    expect(result.transcript).toBe("Ship it");
    const start = calls.find((c) => c.method === "capture.audio_start")!;
    const finish = calls.find((c) => c.method === "capture.audio_finish")!;
    expect(start.params).not.toHaveProperty("company_id");
    expect(finish.params).not.toHaveProperty("company_id");
    expect(finish.params).toEqual({ upload_id: "up-1" });
  });

  it("rejects empty and oversized blobs before making any RPC calls", async () => {
    const { client, calls } = makeClient();
    await expect(
      uploadCaptureAudio({ client, audio: new Blob([]), duration: 1 }),
    ).rejects.toThrow("The recording was empty");

    const huge = new Blob([new Uint8Array(MAX_CAPTURE_BYTES + 1)], { type: "audio/wav" });
    await expect(
      uploadCaptureAudio({ client, audio: huge, duration: 5 }),
    ).rejects.toThrow("10 MiB or smaller");

    expect(calls).toEqual([]);
  });

  it("sends capture.audio_abort when aborted mid-upload", async () => {
    const controller = new AbortController();
    const { client, calls } = makeClient({
      "capture.audio_chunk": () => {
        controller.abort();
        return { received_bytes: 4 };
      },
    });
    const blob = new Blob(["12345678"], { type: "audio/wav" });

    await expect(
      uploadCaptureAudio({
        client,
        audio: blob,
        duration: 2,
        signal: controller.signal,
      }),
    ).rejects.toThrow();

    expect(calls.some((c) => c.method === "capture.audio_abort")).toBe(true);
    expect(calls.some((c) => c.method === "capture.audio_finish")).toBe(false);
  });
});
