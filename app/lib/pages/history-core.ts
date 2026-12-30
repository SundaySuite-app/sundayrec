/**
 * Pairing the audio and video files of one session. No DOM, no IPC.
 *
 * The separate-audio sidecar is written as `{stem}.{audio_ext}` next to
 * `{stem}.{video_ext}` in the same directory (`extract_separate_audio`), so the
 * pair share a base path, and that is the key. Dates do not work: the two rows
 * are inserted separately and their stamps differ.
 */

/** A recording as the renderer consumes it (adapted from the Rust RecordingRow
 *  in the api-shim). */
export interface RecordingEntry {
  date?: string;
  startTime?: string;
  duration?: string;
  filename?: string;
  path?: string;
  status: string;
  timestamp?: number;
  note?: string;
  fileSizeBytes?: number;
  durationSec?: number;
  loudnessLufs?: number | null;
}

/** One rendered row: the primary recording plus the video file of the same
 *  session, when there is one.
 *
 *  Generic over the row so a caller with a WIDER entry type gets it back
 *  (P3: `app/pages/library` needs `startedAt`, which the shim adds on top of
 *  this module's structural minimum). Type-only; the default keeps every
 *  existing call site reading exactly as before. */
export interface PairedRecording<T extends RecordingEntry = RecordingEntry> {
  r: T;
  videoEntry: T | null;
}

/** Container extensions that mean "this row is the video half of a session".
 *  Mirrors the api-shim's VIDEO_EXT list. */
const VIDEO_EXTS = new Set([
  "mp4",
  "mov",
  "mkv",
  "m4v",
  "webm",
  "avi",
  "wmv",
  "ts",
  "mts",
  "m2ts",
  "flv",
  "3gp",
  "asf",
  "f4v",
]);

/** A recording's base path without its extension — the join key for the
 *  audio/video pair. */
export function baseNoExt(p: string | undefined): string {
  if (!p) return "";
  return p.replace(/\.[^./\\]+$/, "");
}

function extOf(p: string | undefined): string {
  if (!p) return "";
  const m = /\.([^./\\]+)$/.exec(p);
  return m ? m[1].toLowerCase() : "";
}

/** Is this row the video file of a session? Decided by container extension —
 *  `note === 'Video'` is the legacy Electron marker and is kept as a fallback
 *  for rows imported from that history (a user-typed note never reaches here
 *  as an exact match by accident, and if it did the row is still shown). */
export function isVideoRow(r: RecordingEntry): boolean {
  const ext = extOf(r.path);
  if (ext) return VIDEO_EXTS.has(ext);
  return r.note === "Video";
}

/**
 * Collapse the audio + video files of one recording session into a single row.
 *
 * Rows are keyed by base path (directory + stem, no extension). A group that
 * holds both a non-video and a video row becomes one paired row, anchored at
 * whichever of the two comes first in the incoming order — so the result keeps
 * the caller's sort. A group of video files only stays as ordinary rows, and a
 * group with more than one audio or more than one video pairs the first of
 * each and leaves the rest as their own rows: a recording is never swallowed.
 *
 * Rows without a path get a unique key and therefore never pair — there is
 * nothing to match them on, and guessing from a shared minute would merge two
 * genuinely different recordings.
 */
export function pairRecordings<T extends RecordingEntry>(
  rows: T[],
): PairedRecording<T>[] {
  const groups = new Map<string, number[]>();
  rows.forEach((r, i) => {
    const key = r.path ? `p:${baseNoExt(r.path)}` : `i:${i}`;
    const g = groups.get(key);
    if (g) g.push(i);
    else groups.set(key, [i]);
  });

  /** anchor row index → the pair rendered there. */
  const pairAt = new Map<number, { audio: number; video: number }>();
  /** rows folded into a pair rendered elsewhere. */
  const folded = new Set<number>();
  for (const idxs of groups.values()) {
    if (idxs.length < 2) continue;
    const audio = idxs.find((i) => !isVideoRow(rows[i]));
    const video = idxs.find((i) => isVideoRow(rows[i]));
    if (audio === undefined || video === undefined) continue;
    pairAt.set(Math.min(audio, video), { audio, video });
    folded.add(Math.max(audio, video));
  }

  const out: PairedRecording<T>[] = [];
  rows.forEach((r, i) => {
    if (folded.has(i)) return;
    const p = pairAt.get(i);
    out.push(
      p
        ? { r: rows[p.audio], videoEntry: rows[p.video] }
        : { r, videoEntry: null },
    );
  });
  return out;
}
