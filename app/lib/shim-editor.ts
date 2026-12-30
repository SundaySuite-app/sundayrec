// The editor: opening, cuts and metadata, export, and listening.

import { listen } from "@tauri-apps/api/event";
import type { EditorListenAction } from "../../legacy/bindings/EditorListenAction";
import type { EditorCutRegion } from "../../legacy/bindings/EditorCutRegion";
import type { ClipScan } from "../../legacy/bindings/ClipScan";
import type { LevelPlan } from "../../legacy/bindings/LevelPlan";
import type { Settings } from "../../legacy/bindings/Settings";
import type { EditorMediaInfo } from "../../legacy/bindings/EditorMediaInfo";
import type { ChosenPlace } from "../../legacy/bindings/ChosenPlace";
import type { OpenedRecording } from "../../legacy/bindings/OpenedRecording";
import type { DroppedRecording } from "../../legacy/bindings/DroppedRecording";
import {
  toEditorExportRequest,
  type MasterPreviewParams,
} from "./pages/editor/export-params";
import { toAssetUrl, invoke, call, ipcErrText, editorCall } from "./shim-ipc";
import { warnListenFailedOnce } from "./shim-events";

/** This file's part of `window.api`. */
export const editorApi: Record<string, unknown> = {
  // ── Editor ──────────────────────────────────────────────────────────────
  // Local path → asset:// URL for <audio>/<video> playback (WKWebView blocks
  // file://). Sync — convertFileSrc returns a string.
  toAssetUrl: (path: string) => toAssetUrl(path),
  // «Åpne fil …» (A2): RUST opens the native file picker over every audio and
  // video format — the filter names are its own, in the UI language — and
  // answers with the File token for the picked recording, its name and its
  // canonical path. No argument, no path in: every command that reads or
  // renders the recording takes the token (`sourceToken`), so the webview can
  // no longer point ffmpeg at a file the operator never picked
  // (src-tauri/src/commands/editor.rs). Never throws: a refusal travels as
  // `{ ok: false, error }` so the loader can say which one it was.
  editorOpenRecording: async () => {
    try {
      const opened = await invoke<OpenedRecording | null>(
        "editor_open_recording",
      );
      return { ok: true, opened: opened ?? null };
    } catch (e) {
      console.warn("[api-shim] editor_open_recording failed", e);
      return { ok: false, error: ipcErrText(e) };
    }
  },
  // A library/history row opens by its id: the database holds the path. `call`,
  // so a failure lands in the ring the loader reads (`source_missing` is «Fant
  // ikke fila»).
  editorOpenKnown: async (recordingId: string) =>
    call<OpenedRecording | null>("editor_open_known", { recordingId }, null),
  // A drop on the window is caught by the PROCESS, which opens the first file
  // like a picked one and tells us here (`editor://file-dropped`) — the page is
  // never handed the dropped path. The drag-drop bridge below turns it into the
  // synthetic `drop` the library's drop zone listens for.
  onFileDropped: (fn: (dropped: DroppedRecording) => void) => {
    let off: (() => void) | undefined;
    let gone = false;
    void listen<DroppedRecording>("editor://file-dropped", (e) => fn(e.payload))
      .then((unlisten) => {
        if (gone) unlisten();
        else off = unlisten;
      })
      .catch((e) => warnListenFailedOnce("editor://file-dropped", e));
    return () => {
      gone = true;
      off?.();
    };
  },
  // The editor's intro/outro clips — Rust's own dialog, and the stored settings
  // back (`settings: null` = cancelled). Used by the export sheet's «Intro» and
  // «Outro» rows; `settings_save` keeps whatever clip is stored (A2). Never
  // throws: a refusal travels as `{ ok: false, error }` so the sheet can say
  // which rule (`clip_refused`, `clip_missing`).
  settingsPickEditorClip: async (which: "intro" | "outro") => {
    const command =
      which === "intro"
        ? "settings_pick_editor_intro"
        : "settings_pick_editor_outro";
    try {
      const settings = await invoke<Settings | null>(command);
      return { ok: true, settings: settings ?? null };
    } catch (e) {
      console.warn(`[api-shim] ${command} failed`, e);
      return { ok: false, error: ipcErrText(e) };
    }
  },
  settingsClearEditorClip: (which: "intro" | "outro") =>
    invoke<Settings>(
      which === "intro"
        ? "settings_clear_editor_intro"
        : "settings_clear_editor_outro",
    ),
  // Map the old export params to EditorExportRequest (outputFormat→format,
  // outputBitrate→bitrate, …; drops mode/metadata besides title/speaker/
  // description) via `toEditorExportRequest` — the ONE typed place this
  // mapping happens, shared with `editorExportVideo` below.
  editorExportFile: async (params: unknown) => {
    const o = (params ?? {}) as Record<string, unknown>;
    return editorCall("editor_export", {
      request: toEditorExportRequest("audio", o),
    });
  },
  // B3b: hva «Podkastklar lyd» gjorde med opptaket (koder, ikke tekst).
  editorTaleSaid: async (sourceToken: string) =>
    call("editor_tale_said", { sourceToken }, null),
  // Er den ene siden av opptaket død? Kode (`left`/`right`), ikke tekst.
  editorChannelCheck: async (sourceToken: string) =>
    call("editor_channel_check", { sourceToken }, null),
  // Kill the in-flight export's ffmpeg. Returns whether one was running; the
  // export itself then rejects with `cancelled`, which the editor maps to a
  // calm "Eksport avbrutt." (This was a stub returning `true` — the Avbryt
  // button did nothing and a 90-minute render was unkillable.)
  editorCancelExport: async () =>
    call("editor_cancel_export", undefined, false),
  // «Velg mappe …» (A2): RUST opens the native folder picker — no argument,
  // no path back. The answer is an opaque session token for the picked folder
  // plus its name to show; `editor_export` takes the token
  // (`outputFolderToken`) and resolves it in Rust, so the webview can no
  // longer name a destination the operator never picked
  // (src-tauri/src/commands/chosen_paths.rs). Never throws: a refusal travels
  // as `{ ok: false, error }` so the export page can say which one it was.
  editorPickOutputFolder: async () => {
    try {
      const folder = await invoke<ChosenPlace | null>(
        "editor_pick_output_folder",
      );
      return { ok: true, folder: folder ?? null };
    } catch (e) {
      console.warn("[api-shim] editor_pick_output_folder failed", e);
      return { ok: false, error: ipcErrText(e) };
    }
  },
  // «Innhold» lives in the recording's `.meta.json` — the sidecar kind the
  // Electron editor kept title/speaker/description in, and one that already
  // travels with the recording through the papirkurv.
  //
  // Every sidecar call names the recording by its File token (A3), never its
  // path: Rust resolves the token and derives `<stem>.meta.json` & co. itself,
  // so a sidecar can only land beside a recording Rust opened.
  editorReadContent: async (sourceToken: string) =>
    call("editor_read_sidecar", { sourceToken, sidecar: "meta" }, null),
  editorSaveContent: async (
    sourceToken: string,
    content: { title: string; speaker: string; description: string },
  ) =>
    call(
      "editor_write_sidecar",
      { sourceToken, sidecar: "meta", value: content },
      false,
    ),
  editorDeleteContent: async (sourceToken: string) =>
    call("editor_delete_sidecar", { sourceToken, sidecar: "meta" }, false),
  editorReadCutsDraft: async (sourceToken: string) =>
    call("editor_read_sidecar", { sourceToken, sidecar: "cutsDraft" }, null),
  // The old main wrapped the cut array as { cuts, ts }; preserve that so the
  // loader's `draft.cuts` / age check still work.
  editorSaveCutsDraft: async (sourceToken: string, cuts: unknown) =>
    call(
      "editor_write_sidecar",
      {
        sourceToken,
        sidecar: "cutsDraft",
        value: { cuts, ts: Date.now() },
      },
      false,
    ).then(() => true),
  editorDeleteCutsDraft: async (sourceToken: string) =>
    call(
      "editor_delete_sidecar",
      { sourceToken, sidecar: "cutsDraft" },
      false,
    ).then(() => true),
  // editor_load_recording → EditorMediaInfo { durationSec, hasVideo, hasAudio, … }.
  // An ffprobe-only probe: it gives the audio loader the authoritative duration
  // WITHOUT reading a byte of media, which is what lets the editor paint a
  // timeline for a multi-GB recording instantly. `null` on any failure.
  //
  // Typed against the GENERATED binding (not a hand-typed twin) — a Rust
  // rename of any field now fails `npm run typecheck` here instead of this
  // command quietly answering `undefined` to every field the loader reads,
  // which is exactly what a `kind`/`type` split once did to a wire struct.
  editorLoadRecording: async (sourceToken: string) =>
    call<EditorMediaInfo | null>(
      "editor_load_recording",
      { sourceToken },
      null,
    ),
  // editor_peaks → { peaks, sampleRate } — the waveform for BOTH the audio and
  // the video loader (playback is the engine in Rust). Streamed
  // out of ffmpeg 100 peaks/s and cached in a `<stem>.peaks.json` sidecar, so a
  // reopen costs a JSON read instead of a full decode.
  editorExtractAudioPeaks: async (sourceToken: string) =>
    call("editor_peaks", { sourceToken }, null),
  // Video export → editor_export with a video container (mp4/mov/mkv) + codec
  // (h264/h265). Maps the renderer params to EditorExportRequest via
  // `toEditorExportRequest`, same as `editorExportFile` — including `gainDb`,
  // which used to be hard-coded `null` here, so "Normaliser" was silently a
  // no-op for video; the shared mapping can no longer regress the two paths
  // apart.
  editorExportVideo: async (params: unknown) => {
    const o = (params ?? {}) as Record<string, unknown>;
    return editorCall("editor_export", {
      request: toEditorExportRequest("video", o),
    });
  },
  // ── Mastering (editor_master_*) ──────────────
  // The request `editorListenChain` takes; Rust measures the programme in the background so the
  // «Etter» that follows finds the plan ready. `true` = ready, `false` = not started/ended.
  // A failure is silent on purpose (no notifier, no counter): nobody asked for this work, and
  // «Etter» meets the same failure itself, with its own sentence.
  prepareListen: async (sourceToken: string, listen: MasterPreviewParams) => {
    try {
      return (
        (await invoke<boolean>("editor_prepare_listen", {
          request: { sourceToken, ...listen },
        })) === true
      );
    } catch {
      return false;
    }
  },

  // ── Listening on the playback engine (B5b) ───────────────────────────────
  // The sound step's Før/Etter AND (B5c) the cut step's playback: Rust plays the recording with
  // its cuts and tells the window where it is (`editor-listen`). Nothing is rendered to a file.
  /** Open the session, paused, «Før» chosen, no chain. `{ ok: true, programSecs }`. */
  editorListenOpen: async (sourceToken: string, listen: MasterPreviewParams) =>
    editorCall("editor_listen_open", {
      request: { sourceToken, ...listen },
    }),
  /** Install the chain of this choice in the open session. Measures the programme first if
   *  that has not been done. `true` = it went in. */
  editorListenChain: async (
    sourceToken: string,
    listen: MasterPreviewParams,
  ) => {
    try {
      return (
        (await invoke<boolean>("editor_listen_chain", {
          request: { sourceToken, ...listen },
        })) === true
      );
    } catch {
      return false;
    }
  },
  /** Play, pause, jump or choose Før/Etter. Never rejects: the step may be left as it lands. */
  editorListenTransport: async (action: EditorListenAction) => {
    try {
      await invoke("editor_listen_transport", { action });
    } catch {
      /* a transport click with nothing to act on */
    }
  },
  /** Stop the listening and let go of the sound card. Never rejects. */
  editorListenClose: async () => {
    try {
      await invoke("editor_listen_close");
    } catch {
      /* already closed */
    }
  },
  /** What the one level stage would do to this recording («Auto-nivå»): integrated loudness
   *  after the clean-up chain (`podcastAudio`), the gain to −16 LUFS (trim 0), the true peak,
   *  and whether the −1 dBTP limiter is needed. One streamed pass, cached per recording + chain
   *  choice + cuts. `cuts`/`fullLengthSec` are optional (default: the whole recording).
   *  Resolves to `"busy"` while a recording or export runs (`level_plan_busy`: try again later) and
   *  to `null` when it cannot be measured (older backend without the command, gone, failed) —
   *  both QUIETLY, no toast. */
  editorLevelPlan: async (
    sourceToken: string,
    podcastAudio: boolean,
    cuts?: { cutRegions: EditorCutRegion[]; fullLengthSec: number },
  ): Promise<LevelPlan | "busy" | null> => {
    try {
      const plan = await invoke<LevelPlan>("editor_level_plan", {
        sourceToken,
        podcastAudio,
        cutRegions: cuts?.cutRegions ?? null,
        fullLengthSec: cuts?.fullLengthSec ?? null,
      });
      return plan && Number.isFinite(plan.plannedGainDb) ? plan : null;
    } catch (e) {
      // «Superseded»: et nyere spørsmål, en eksport eller et opptak tok over — som «busy».
      const text = ipcErrText(e);
      return text.includes("level_plan_busy") ||
        text.includes("level_plan_superseded")
        ? "busy"
        : null;
    }
  },
  /** Where the recording itself clips: runs (first to last hit, seconds from the start of the
   *  file), hits within half a second merged (one streamed pass, no cuts). `"busy"` while a recording or export runs
   *  (`clip_scan_busy` / `clip_scan_superseded`: try again later), `null` when it cannot be
   *  scanned — both QUIETLY, no toast. */
  editorClipScan: async (
    sourceToken: string,
  ): Promise<ClipScan | "busy" | null> => {
    try {
      const scan = await invoke<ClipScan>("editor_clip_scan", { sourceToken });
      return scan && Array.isArray(scan.runs) ? scan : null;
    } catch (e) {
      const text = ipcErrText(e);
      return text.includes("clip_scan_busy") ||
        text.includes("clip_scan_superseded")
        ? "busy"
        : null;
    }
  },
  /** The live level OFFSET in dB on «Etter» of the open listening session, relative to the
   *  chain's baked neutral point: the trim slider with «Auto-nivå» on, the raw gain with it off
   *  (never the absolute gain). Audible at once (smoothed, nothing re-rendered). Never rejects. */
  editorPlaybackSetGain: async (db: number) => {
    try {
      await invoke("editor_playback_set_gain", { db });
    } catch {
      /* nothing open */
    }
  },
};
