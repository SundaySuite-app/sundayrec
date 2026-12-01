import { BOOT_FIXTURES, fn, type Fixtures } from "./harness";
import type { EditorMediaInfo } from "../legacy/bindings/EditorMediaInfo";
import type { EditorExportResult } from "../legacy/bindings/EditorExportResult";
import type { OpenedRecording } from "../legacy/bindings/OpenedRecording";
import type { ClipScan } from "../legacy/bindings/ClipScan";
import type { LevelPlan } from "../legacy/bindings/LevelPlan";

// The editor's fixtured recording — ONE recipe, read by both shells.
//
// It lived inside `e2e/editor.spec.ts` until P4a needed the same recording in
// `e2e/editor.spec.ts`. A second copy would have been a second thing to
// drift: the whole point of these fixtures is that they stand in for what the
// BACKEND puts on the wire, so the two shells must be fed the same wire.

export const FILE = "/Users/test/Opptak/2026-08-02 Gudstjeneste.mp3";
export const DURATION = 600;

/** The history row `FILE` belongs to — the id `recordingRow()` gives every row.
 *  The editor opens a library recording BY this (`editor_open_known`, A2). */
export const RECORDING_ID = "rec-1";

/** What Rust answers when the editor opens `FILE`: the File token every later
 *  `editor_*` command is called with, the name and the canonical path. */
export const OPENED: OpenedRecording = {
  token: "00000000-0000-4000-8000-0000000000e1",
  name: "2026-08-02 Gudstjeneste.mp3",
  path: FILE,
};

/** A SECOND recording, for the specs that open another file mid-session. */
export const OTHER_RECORDING_ID = "rec-other";
export const OTHER_OPENED: OpenedRecording = {
  token: "00000000-0000-4000-8000-0000000000e2",
  name: "2026-07-05 Kveldsmøte.mp3",
  path: "/Users/test/Opptak/2026-07-05 Kveldsmøte.mp3",
};

export function editorFixtures(over: Fixtures = {}): Fixtures {
  return {
    ...BOOT_FIXTURES,
    // Typed as the GENERATED `EditorMediaInfo` binding — same reasoning as
    // `EXPORT_RESULT` below: a Rust rename here must fail `npm run typecheck`
    // rather than leave `editorLoadRecording` answering `undefined` in prod.
    editor_load_recording: {
      durationSec: DURATION,
      hasVideo: false,
      hasAudio: true,
      channels: 2,
      sampleFmt: "s16",
      sampleRate: 48_000,
    } satisfies EditorMediaInfo,
    // A2: a recording opens by its row id, and Rust answers with the token the
    // rest of the `editor_*` commands are called with.
    editor_open_known:
      fn(`(args) => args.recordingId === ${JSON.stringify(OTHER_RECORDING_ID)}
      ? ${JSON.stringify(OTHER_OPENED)}
      : ${JSON.stringify(OPENED)}`),
    // ~100 buckets/sec. Generated in the page rather than shipped as a 60 000
    // element literal across the init-script boundary.
    editor_peaks: fn(`() => {
      (window.__E2E_CALLS__ ||= {}).editor_peaks = ((window.__E2E_CALLS__.editor_peaks || 0) + 1);
      return { peaks: Array.from({ length: ${DURATION} * 100 }, (_, i) => Math.abs(Math.sin(i / 137))), sampleRate: 8000 };
    }`),
    editor_read_sidecar: null,
    editor_write_sidecar: true,
    editor_delete_sidecar: fn(`(args) => {
      (window.__E2E_DELETED_SIDECARS__ ||= []).push(args.sidecar);
      return true;
    }`),
    // (V1/PR3 tok `editor_probe_streams`, `editor_probe_peak` og
    // `editor_cleanup_temp_files` ut herfra: kommandoene finnes ikke lenger,
    // og en fixture for en kommando ingen kaller er en stubb som later som
    // den styrer noe. V1-halen tok `editor_detect_chapters` — samme sort, død
    // siden R2 — og med den er hele denne klassen ute av e2e/: et sveip mot
    // kommando-registeret fant ingen flere.)
    // Balansert som standard: en fikstur som «fant» en død side i hver spec ville satt et
    // varsel i hver skjermflate.
    editor_channel_check: { deadSide: null },
    editor_prepare_listen: fn(`(args) => {
      (window.__E2E_PREPARES__ ||= []).push(args.request);
      return true;
    }`),
    // B5b/B5c: lyttingen og Klipp-avspillingen på avspillingsmotoren. Fixturene logger hva som ble bedt om i
    // `window.__E2E_LISTEN__`; motoren selv (lydkortet) finnes ikke i en nettleser.
    editor_listen_open: fn(`(args) => {
      (window.__E2E_LISTEN__ ||= []).push({ cmd: "open", request: args.request });
      return { programSecs: ${DURATION} };
    }`),
    editor_listen_chain: fn(`(args) => {
      (window.__E2E_LISTEN__ ||= []).push({ cmd: "chain", request: args.request });
      return true;
    }`),
    editor_listen_transport: fn(`(args) => {
      (window.__E2E_LISTEN__ ||= []).push({ cmd: "transport", action: args.action });
      return null;
    }`),
    editor_listen_close: fn(`() => {
      (window.__E2E_LISTEN__ ||= []).push({ cmd: "close" });
      return null;
    }`),
    // Auto-nivå: målingen og live-gevinsten. Standardplanen løfter 9,5 dB mot −16 LUFS; en spec som
    // vil se «bakenden kan ikke» overstyrer med `null`.
    editor_level_plan: LEVEL_PLAN,
    // Klippmerker: tre steder opptaket selv klipper (sekunder). En spec uten merker overstyrer med
    // `{ runs: [] }`.
    editor_clip_scan: CLIP_SCAN,
    editor_playback_set_gain: fn(`(args) => {
      (window.__E2E_GAINS__ ||= []).push(args.db);
      return null;
    }`),
    editor_export: EXPORT_OK,
    editor_cancel_export: fn(`() => {
      (window.__E2E_CANCELS__ ||= []).push(1);
      window.__E2E_FINISH_EXPORT__?.("recording error: cancelled");
      return true;
    }`),
    ...over,
  };
}

/** `editor_clip_scan` — typed as the generated `ClipScan` binding. */
export const CLIP_SCAN: ClipScan = {
  runs: [0.2, 0.5, 0.8].map((f) => ({
    startSec: f * DURATION,
    endSec: f * DURATION + 0.3,
  })),
};

/** `editor_level_plan` — typed as the generated `LevelPlan` binding. */
export const LEVEL_PLAN: LevelPlan = {
  integratedLufs: -25.5,
  plannedGainDb: 9.5,
  truePeakDb: -8,
  limiterNeeded: false,
  measurable: true,
};

/** The token `editor_export` puts in its result for the delivered file — what
 *  the receipt's «Vis i Finder» hands back to `recordings_reveal_export` (PR-D). */
export const REVEAL_TOKEN = "00000000-0000-4000-8000-0000000000e3";

/** Where a fixtured export lands. The backend picks the name; this is its
 *  answer, and the receipt shows THIS — never the renderer's prediction. */
export const EXPORTED =
  "/Users/test/Opptak/2026-08-02 Gudstjeneste_redigert.mp3";

/** The `editor_export` result, typed as the GENERATED `EditorExportResult`
 *  binding — `fn()` fixtures are opaque strings to `tsc`, so the DTO is built
 *  here (where it IS real TypeScript) and its JSON spliced into the fixture
 *  source below. A Rust rename of `outputPath` fails here. */
const EXPORT_RESULT: EditorExportResult = {
  outputPath: EXPORTED,
  revealToken: REVEAL_TOKEN,
};

/** An export that finishes at once. NO `loudness`: nothing mastered it, so
 *  there is no level claim to make — which is what the backend answers. */
export const EXPORT_OK = fn(`(args) => {
  (window.__E2E_EXPORTS__ ||= []).push(args.request);
  return ${JSON.stringify(EXPORT_RESULT)};
}`);

/**
 * A MASTERED export, as the backend reports it since F2-C-B: it says which
 * level it landed on, measured on the audio the encoder was handed.
 *
 * `peakLimited` is the interesting half — a recording whose transients leave no
 * room for the preset's target lands QUIETER, on purpose, instead of being
 * compressed until it fits. The receipt has to say so, and this is what it
 * says it from.
 */
export function exportOkMastered(
  loudness: NonNullable<EditorExportResult["loudness"]>,
): ReturnType<typeof fn> {
  const result: EditorExportResult = {
    outputPath: EXPORTED,
    revealToken: REVEAL_TOKEN,
    loudness,
  };
  return fn(`(args) => {
    (window.__E2E_EXPORTS__ ||= []).push(args.request);
    return ${JSON.stringify(result)};
  }`);
}

/**
 * An export that HANGS until the spec says otherwise.
 *
 * `window.__E2E_FINISH_EXPORT__(err?)` settles it — the cancel fixture calls it
 * with the backend's own `cancelled` code, which is what a real
 * `editor_cancel_export` causes: the render's ffmpeg is killed and the export
 * rejects. Without a held export there is nothing to cancel, and a "cancel"
 * test would only prove that a button can be clicked.
 */
export const EXPORT_HELD = fn(`(args) => {
  (window.__E2E_EXPORTS__ ||= []).push(args.request);
  return new Promise((resolve, reject) => {
    window.__E2E_FINISH_EXPORT__ = (err) =>
      err ? reject(new Error(err)) : resolve(${JSON.stringify(EXPORT_RESULT)});
  });
}`);
