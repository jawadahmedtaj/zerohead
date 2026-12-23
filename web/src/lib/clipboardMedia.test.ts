import { expect, it, vi } from "vitest";
import { MAX_AUDIO_ATTACHMENT_BYTES } from "./attachmentUpload";
import { clipboardMedia, MAX_STAGED_FILES_PER_BATCH, validateMediaBatch } from "./clipboardMedia";

const image = new File(["x"], "image.png", { type: "image/png" });
const item = (file: File | null) => ({ kind: "file", getAsFile: () => file });

it("consumes a clipboard file once and assigns distinct names even within the same millisecond", () => {
  const now = vi.spyOn(Date, "now").mockReturnValue(123);
  try {
    const data = { items: [item(image), { kind: "string" }], files: [image] } as unknown as DataTransfer;
    const pasted = [...clipboardMedia(data), ...clipboardMedia(data)];
    expect(pasted).toHaveLength(2);
    expect(new Set(pasted.map((f) => f.name)).size).toBe(2);
    for (const f of pasted) {
      expect(f.name).toMatch(/^image-123-\d+\.png$/);
      expect(f.type).toBe(image.type);
      expect(f.size).toBe(image.size);
    }
  } finally {
    now.mockRestore();
  }
});

it("falls back to files, preserves meaningful names and handles nameless media", () => {
  const files = [["", "audio/mpeg"], ["blob", "audio/x-m4a"], ["audio.wav", "audio/wav"],
    ["video.mp4", "video/mp4"], ["Meeting.ogg", ""]].map(([name, type]) => new File(["a"], name!, { type }));
  const result = clipboardMedia({ items: [item(null)], files } as unknown as DataTransfer);
  expect(result.map((f) => f.name)).toEqual([
    expect.stringMatching(/^audio-.*\.mp3$/), expect.stringMatching(/^audio-.*\.m4a$/),
    expect.stringMatching(/^audio-.*\.wav$/), expect.stringMatching(/^video-.*\.mp4$/), "Meeting.ogg",
  ]);
});

it("leaves text and non-media alone", () => {
  expect(clipboardMedia({ items: [{ kind: "string" }], files: [new File(["a"], "file.txt")] } as unknown as DataTransfer))
    .toEqual([]);
});

it("reports blocked and oversized files without consuming batch slots", () => {
  const big = new File(["a"], "voice.wav");
  Object.defineProperty(big, "size", { value: MAX_AUDIO_ATTACHMENT_BYTES + 1 });
  const files = [new File(["a"], "image.svg", { type: "image/png" }), big, image, image];
  const batch = validateMediaBatch(clipboardMedia({ files } as unknown as DataTransfer), MAX_STAGED_FILES_PER_BATCH - 1, true);
  expect(batch.accepted).toHaveLength(1);
  expect(batch.rejected).toEqual([expect.stringContaining("SVG"), expect.stringContaining("25 MiB"),
    expect.stringContaining("16 files")]);
});
