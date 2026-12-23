import { classifyUploadFile } from "./attachmentUpload";

/** The server keeps at most 16 upload sessions open at a time. */
export const MAX_STAGED_FILES_PER_BATCH = 16;

const extensions: Record<string, string> = {
  "image/jpeg": "jpg", "video/quicktime": "mov", "audio/mpeg": "mp3",
  "audio/x-wav": "wav", "audio/mp4": "m4a", "audio/x-m4a": "m4a", "audio/x-flac": "flac",
};
let pasteSequence = 0;

function clipboardName(file: File): File {
  if (file.name && !/^(image|blob|audio|video|pasted[ -]image)(\.\w+)?$/i.test(file.name)) return file;
  // Never rename an invalid file into something that could pass validation (especially SVG).
  const result = classifyUploadFile(file);
  if (!result.ok) return file;
  const mime = file.type.split(";")[0]!.trim().toLowerCase();
  const extension = !mime || mime === "application/octet-stream"
    ? file.name.split(".").pop()!.toLowerCase()
    : extensions[mime] ?? mime.split("/")[1];
  const name = `${result.kind}-${Date.now()}-${++pasteSequence}.${extension}`;
  return new File([file], name, { type: file.type, lastModified: file.lastModified });
}

export function clipboardMedia(data: DataTransfer): File[] {
  const items = Array.from(data.items ?? [])
    .map((item) => item.kind === "file" ? item.getAsFile() : null)
    .filter((file): file is File => file !== null);
  // Browsers commonly expose the same file through both collections.
  const files = items.length ? items : Array.from(data.files ?? []);
  return files.filter((file) => /^(image|audio|video)\//i.test(file.type) ||
    /\.(png|jpe?g|gif|webp|svgz?|mov|mp4|webm|mp3|wav|ogg|opus|m4a|flac)$/i.test(file.name))
    .map(clipboardName);
}

/** The picker, drop target and paste handler share the same remaining capacity and errors. */
export function validateMediaBatch(files: FileList | File[], queued: number, allowAudio: boolean) {
  const accepted: File[] = [];
  const rejected: string[] = [];
  let overflow = 0;
  for (const file of Array.from(files)) {
    const result = classifyUploadFile(file, allowAudio);
    if (!result.ok) rejected.push(file.name ? file.name + " — " + result.error : result.error);
    else if (queued + accepted.length >= MAX_STAGED_FILES_PER_BATCH) overflow++;
    else accepted.push(file);
  }
  if (overflow) {
    rejected.push(`At most ${MAX_STAGED_FILES_PER_BATCH} files can be attached to one submission (${overflow} skipped).`);
  }
  return { accepted, rejected };
}
