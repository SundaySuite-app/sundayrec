// The library and the trash.

import type { PruneSummary } from "../../legacy/bindings/PruneSummary";
import type { TrashEntry } from "../../legacy/bindings/TrashEntry";
import type { RecordingRow } from "../../legacy/bindings/RecordingRow";
import { invoke, call } from "./shim-ipc";

// ── History adapter: Rust RecordingRow → the old renderer's RecordingEntry ───
// `RecordingRow` is the GENERATED binding (imported above), not a hand-typed
// mirror — a Rust rename of any field now fails `npm run typecheck` in
// `rowToEntry` below instead of leaving a stale local copy looking green
// while `recordings_list` answers a shape this file no longer reads right.

const basename = (p: string): string => p.split(/[\\/]/).pop() || p;

/** Seconds → the old "Xt Ym" / "Ym" duration string the history table parses. */
function fmtDurXtYm(sec: number): string {
  const totalMin = Math.round(sec / 60);
  const h = Math.floor(totalMin / 60);
  const m = totalMin % 60;
  return h > 0 ? `${h}t ${m}m` : `${m}m`;
}

function rowToEntry(r: RecordingRow): Record<string, unknown> {
  const path = r.file_path ?? "";
  const filename = basename(path);
  const durationSec =
    r.duration_ms != null ? Math.round(r.duration_ms / 1000) : 0;
  const ts = r.created_at ?? r.started_at ?? 0;
  return {
    // The row's id — what the editor opens a library/history recording by
    // (`editor_open_known`): the webview names the ROW, the database holds the
    // path (A2).
    id: r.id,
    timestamp: ts,
    // `started_at` UNTOUCHED alongside `timestamp`, which is `created_at ??
    // started_at` — the moment the ROW was written, i.e. when a finished
    // service ENDED. The old table only showed a date, so the difference never
    // showed; the new Bibliotek puts the clock in the row's title, where an
    // hour's drift is the difference between «11:00» and «12:05». Additive:
    // every existing consumer reads the fields it always did.
    startedAt: r.started_at,
    date: new Date(ts).toISOString(),
    startTime: "",
    path,
    filename,
    name: filename,
    status: "ok", // recordings_list only holds completed recordings
    durationSec,
    duration: fmtDurXtYm(durationSec),
    sizeBytes: r.byte_size ?? null,
    fileSizeBytes: r.byte_size ?? null,
    note: r.note ?? undefined,
    // D3: integrated loudness measured while recording; null = not measured.
    loudnessLufs: r.integrated_lufs ?? null,
  };
}

/** This file's part of `window.api`. */
export const libraryApi: Record<string, unknown> = {
  // ── History (recordings_list → RecordingEntry[]) ─────────────────────────
  //
  // A trashed recording keeps its history row on purpose (see
  // `src-tauri/src/trash/mod.rs`: the row is what makes a restore give back the
  // note and duration). Filtering it out HERE — rather than in
  // one of the three renderer consumers — is what keeps Historikk, the unified
  // search and the home page's «Siste 5» from disagreeing about whether a
  // recording exists.
  getHistory: async () => {
    const rows = await call<RecordingRow[]>("recordings_list", undefined, []);
    const entries = await call<TrashEntry[]>("trash_list", undefined, []);
    // By ROW id: date-only file names let a new recording reuse the path of a
    // trashed take, and a path match would hide it. Only entries trashed before
    // the id was journalled (`recordingId` null) fall back to the path.
    const trashedIds = new Set(
      entries.flatMap((e) => (e.recordingId ? [e.recordingId] : [])),
    );
    const legacyPaths = new Set(
      entries.filter((e) => !e.recordingId).map((e) => e.originalPath),
    );
    return rows
      .filter((r) => !trashedIds.has(r.id) && !legacyPaths.has(r.file_path))
      .map(rowToEntry);
  },

  // ── Papirkurv ────────────────────────────────────────────────────────────
  // These deliberately do NOT swallow their errors into a fallback: a delete
  // that reports success while the file is still there, or an «Angre» that
  // quietly does nothing, is worse than an error message.
  // Retensjonspasset (owner decision 2026-08-31): move recordings older than
  // `autoDeleteDays` into the papirkurv. `call`, not `invoke`: the pass runs
  // unasked at boot and on a timer, so a failure must degrade to "nothing
  // moved" (the next tick tries again) rather than toast an error at a
  // volunteer who did nothing. `disabled: true` is the honest fallback — a
  // pass that did not run must not read as "retention ran, nothing was due".
  recordingsPrune: async () =>
    call<PruneSummary>("recordings_prune", undefined, {
      moved: 0,
      disabled: true,
    }),
  // Recordings are named by their history rows' ids (B1): Rust looks the files
  // up, and refuses an id the history does not hold.
  trashMove: async (recordingIds: string[]) =>
    invoke<TrashEntry[]>("trash_move", { recordingIds }),
  trashList: async () => call<TrashEntry[]>("trash_list", undefined, []),
  trashRestore: async (id: string) =>
    invoke<TrashEntry>("trash_restore", { id }),
  trashPurge: async (ids: string[]) => invoke<number>("trash_purge", { ids }),
  // By the row's id, not the timestamp: an audio+video pair finished in the
  // same second shares one, and a timestamp lookup deleted whichever row
  // answered last. `invoke`, not `call` — a failed delete must reject instead
  // of reporting success.
  deleteHistoryEntry: async (id: string) => {
    await invoke("recordings_delete", { id });
  },
};
