//! Editor I/O plumbing (R1 P2b) — **HARDWARE-UNVERIFIED**, default-off `editor` feature.
//!
//! The impure half of the non-destructive editor. Every *decision* lives in the
//! unit-tested core:
//!   - cut/keep planning + filter-graph + codec + output-path + metadata →
//!     [`sundayrec_core::editor`],
//!   - the mastering presets, dither table and preview argv →
//!     [`sundayrec_core::mastering`]; EBU R128 loudness measure/gain/limiter →
//!     [`sundayrec_core::loudness`] / [`sundayrec_core::pcm_stream`],
//!   - the ffprobe/decode/peaks argv + peak down-sampling →
//!     [`sundayrec_core::editor`] (R1 additions).
//!
//! This module performs the side effects the Electron `src/main/editor.ts`,
//! `mastering.ts` and `audio-analysis.ts` did: spawn the bundled ffmpeg/ffprobe
//! sidecar with the core's argv, stream/collect its output, parse it with the
//! core, and (for export) atomically render the cut-plan + mastering gain to a
//! chosen format.
//!
//! ## What this seam does NOT do: feed playback
//!
//! The playback engine ([`crate::playback`], B5a–c) plays the recording itself: it decodes the
//! ORIGINAL with ffmpeg and hands it to the sound card, with the cuts. The renderer has no media
//! element for it. Nothing here decodes audio *for playback*; [`peaks`] gives the
//! waveform at 100 buckets/second — cached in a sidecar, so a reopen re-reads a
//! small JSON instead of the media.
//!
//! ## One read when a recording is opened (B4a)
//!
//! The waveform and «Tale»'s analysis
//! ([`tale_said`], and the preview and export behind it) used to decode the file once
//! each. They are now four views of ONE ffmpeg read, in the recording's own
//! sample rate and channels: [`open`] runs it and fans the blocks out to
//! `sundayrec_core::open_read`, where the resampling to 16 kHz and 8 kHz is done
//! in Rust. The first of them to ask starts the read; the rest find it done or
//! wait for it ([`open::OPEN_BOOK`]). The sidecars are unchanged and keyed as
//! before. The `astats` round that used to measure the channels is gone (B4b);
//! the meter that replaced it is part of the read.
//!
//! [`analysis_decodes_of`] counts every whole-file read that measures, by kind
//! ([`Decode`]), and the tests say one for everything above. What does NOT share
//! the read is the programme measure ([`program_plan`]) and the export's
//! measuring pass: they measure the signal after the cuts and the chain, which
//! do not exist yet when a file is opened. The counter shows them as their own
//! kinds, so that they are visible rather than assumed.
//!
//! The export is the other side of that: it always runs on the untouched
//! original, never on a proxy or an extract, so what the user hears while
//! editing and what lands in the file are the same signal.
//!
//! ## A video that is only cut is copied (B6)
//!
//! A video export with no other picture work copies the picture packets instead of
//! encoding them ([`sundayrec_core::video_copy`]): the cuts snap to the keyframes the copy
//! can start at, and those snapped intervals REPLACE the user's keeps for the whole export.
//! The picture reaches ffmpeg as a concat list ([`plan_video_copy`]); the sound is decoded,
//! cut, chained and levelled in Rust over exactly the same intervals and arrives as raw PCM.
//! One list feeds both, which is what keeps them together at every cut. When a copy is not
//! possible (old keyframes, a cut shorter than the snap, a non-mp4 source) or does not come
//! out right (ffmpeg fails, picture and sound differ in length), the export is the re-encode
//! it always was ([`COPY_FALLBACK`]).
//!
//! ## Feature flag
//!
//! Behind the **default-off `editor`** cargo feature. NO new native dep — ffmpeg
//! is a sidecar and the raw PCM it pipes out is folded into peaks by hand — so
//! the gate only compiles the I/O seam in or out. The public entry points
//! compile either way; when the
//! feature is OFF they return a clear `feature_disabled` error so the renderer
//! can surface "editing isn't built into this build". Enable with
//! `--features editor` for the smoke test.
//!
//! ## ⚠️ HARDWARE-UNVERIFIED
//!
//! Under `--features editor` the ffprobe load, the peaks/analysis decode, the
//! loudness two-pass measure, and the export render are wired but unproven on
//! real media. Only the `sundayrec-core` decisions are unit-tested. The seam's
//! argv-building is delegated to the (tested) core; only the spawn + the
//! mechanical output→core handoff live here. See docs/SMOKE-TEST.md §9.

#[cfg(any(feature = "editor", test))]
use crate::error::AppError;
use crate::error::AppResult;
use serde::{Deserialize, Serialize};
use std::path::Path;
use ts_rs::TS;

mod analysis;
mod engine;
mod export;
mod export_journal;
pub mod listen;
mod load;
#[cfg(feature = "editor")]
mod open;
#[cfg(feature = "editor")]
mod pcm;
#[cfg(feature = "editor")]
mod program;
mod sidecar;
mod sweep;

pub use analysis::*;
pub use engine::*;
pub use export::*;
pub use load::*;
pub use sidecar::*;
pub use sweep::*;

// ── IPC DTOs (compile regardless of the feature) ────────────────────────────────

/// What a load-probe resolved about a recording, for the editor's first paint.
/// The renderer-facing mirror of [`sundayrec_core::editor::ProbeResult`].
#[derive(Debug, Clone, Serialize, Deserialize, TS, PartialEq)]
#[ts(export, export_to = "EditorMediaInfo.ts")]
#[serde(rename_all = "camelCase")]
pub struct EditorMediaInfo {
    pub duration_sec: f64,
    pub has_video: bool,
    pub has_audio: bool,
    pub channels: Option<u32>,
    pub sample_fmt: Option<String>,
    /// The first audio stream's sample rate (Hz), when ffprobe reported one.
    /// Additive + optional, so callers that predate it are unaffected.
    pub sample_rate: Option<u32>,
}

/// The waveform peaks the renderer draws. Duration is NOT carried here: the
/// loader takes ffprobe's (via [`EditorMediaInfo`], authoritative — the
/// renderer's `<audio>.duration` can lie on VBR) and only falls back to
/// `peaks.len() / 100` when the probe came up empty.
#[derive(Debug, Clone, Serialize, Deserialize, TS, PartialEq)]
#[ts(export, export_to = "EditorPeaks.ts")]
#[serde(rename_all = "camelCase")]
pub struct EditorPeaks {
    /// Max-abs amplitude per bucket, 0..1, at 100 buckets per second
    /// (`sundayrec_core::editor::PEAKS_PER_SEC`) — the rate the renderer's
    /// waveform indexes against.
    pub peaks: Vec<f32>,
    /// The sample rate the peaks were decoded at (8 kHz — see core).
    pub sample_rate: u32,
}

/// A cut region (seconds) the renderer marked to remove. Mirrors the Electron
/// `CutRegion`; converted to [`sundayrec_core::editor::CutRegion`] in the seam.
#[derive(Debug, Clone, Serialize, Deserialize, TS, PartialEq)]
#[ts(export, export_to = "EditorCutRegion.ts")]
#[serde(rename_all = "camelCase")]
pub struct EditorCutRegion {
    pub start: f64,
    pub end: f64,
}

/// Export request — the cut-plan + a chosen format + optional mastering preset,
/// intro/outro jingles, and title/speaker/description. Mirrors the non-video
/// subset of the Electron `EditorExportParams` the editor UI sent (mp4 video
/// re-encode aside).
#[derive(Debug, Clone, Serialize, Deserialize, TS, PartialEq)]
#[ts(export, export_to = "EditorExportRequest.ts")]
#[serde(rename_all = "camelCase")]
pub struct EditorExportRequest {
    /// The recording to export, as the webview may say it: the File token
    /// [`editor_open_recording`]/`editor_open_known` minted (or the drop
    /// handler did) for it — never a path. The command layer resolves it into
    /// [`ResolvedExport::source`] and hands the seam that, separately.
    ///
    /// Until finding A2 (PR-C) this was `input_path`, a string the webview
    /// chose: with no per-command ACL a compromised webview could point the
    /// render at any readable file. An old-shape payload's `inputPath` is now
    /// an unknown key serde ignores — and the missing token refuses it.
    pub source_token: String,
    pub cut_regions: Vec<EditorCutRegion>,
    pub duration: f64,
    /// Output container: `mp3|aac|wav|flac|mp4`.
    pub format: String,
    /// WHERE the export goes, as the webview may say it: `None` = «Samme mappe
    /// som opptaket» (next to the source, the default), or the session token
    /// `editor_pick_output_folder` minted when the operator picked a folder in
    /// a dialog RUST opened. Never a path — see `commands::chosen_paths`.
    ///
    /// Until finding A2 this was `output_folder: String`, the path the
    /// webview's own folder picker answered, and a compromised webview could
    /// put any folder there with no dialog at all. An old-shape payload's
    /// `outputFolder` is now an unknown key, which serde ignores: it lands
    /// nowhere, and that export goes next to its source.
    ///
    /// The command layer resolves the token into an [`ExportFolder`] and hands
    /// it to [`export`] separately, so the seam never sees the token either.
    #[serde(default)]
    pub output_folder_token: Option<String>,
    /// Output bitrate (kbps) for lossy formats; `None` uses the codec default.
    pub bitrate: Option<u32>,
    /// WAV bit depth (16/24); ignored for non-WAV.
    pub bit_depth: Option<u8>,
    /// «Podkastklar lyd» (F3): the one fixed recipe — the `speech-clear` chain, then one measured
    /// gain to −16 LUFS with the true-peak cap — or nothing. The editor's only audio choice;
    /// the preset names and the mixer chain an older renderer may still send are unknown keys,
    /// which serde ignores, and that export runs as `false` (the file as it was recorded).
    #[serde(default)]
    pub podcast_audio: bool,
    /// Prepend the stored intro clip (`settings.editorIntroPath`) to the audio
    /// on export (non-mp4 only). A switch, not a path: Rust reads the clip from
    /// the saved settings and re-validates it, so the webview cannot name a file
    /// to splice in. No stored clip means no intro, whatever this says.
    #[serde(default)]
    pub use_intro: bool,
    /// The same for the stored outro clip (`settings.editorOutroPath`).
    #[serde(default)]
    pub use_outro: bool,
    /// «Auto-nivå»: the ONE level stage. `true` (the default for a request that does not say) =
    /// one measured gain that lands the programme on −16 LUFS (plus `trim_db`), with a true-peak
    /// limiter at −1 dBTP where the peaks need it. `false` = `gain_db` as it is, with the limiter
    /// only where the peaks would pass −1 dBTP. Independent of `podcast_audio`, which only
    /// chooses the clean-up and the speech chain (EQ, compressor).
    #[serde(default = "default_auto_level")]
    pub auto_level: bool,
    /// The trim slider, dB (±6): moves the −16 LUFS target. Used when `auto_level`.
    #[serde(default, deserialize_with = "lenient_db")]
    pub trim_db: f64,
    /// The raw gain, dB (−12..+24). Used when `!auto_level`.
    #[serde(default, deserialize_with = "lenient_db")]
    pub gain_db: f64,
    // (v0.15: `chapters` left the request with the chapter UI — no source
    // produces them any more. The core's FFMETADATA/ID3 CHAP path is kept and
    // is simply handed an empty list, which makes it a no-op; see `export`.
    // serde ignores the key if an old renderer still sends it.)
    /// Optional file title (FFMETADATA `title`).
    #[serde(default)]
    pub title: Option<String>,
    /// Optional speaker (FFMETADATA `artist`).
    #[serde(default)]
    pub speaker: Option<String>,
    /// Optional description (FFMETADATA `comment`).
    #[serde(default)]
    pub description: Option<String>,
    /// Optional album tag (FFMETADATA `album`). The renderer sends none since F2
    /// (the church name it used to carry is gone).
    #[serde(default)]
    pub album: Option<String>,
    /// Optional service date as `YYYY-MM-DD` (FFMETADATA `date`). Also the
    /// prefix of a titled export's file name — see
    /// `sundayrec_core::editor::export_stem`.
    #[serde(default)]
    pub date: Option<String>,
    /// Video codec for a video-container export (`h264` default, or `h265`/`hevc`
    /// for ~half the size). Ignored for audio formats.
    #[serde(default)]
    pub video_codec: Option<String>,
}

/// The folder an export is written into, as the command layer resolved it.
///
/// Not deserialisable, on purpose: no command can take one from the webview.
/// `commands::editor::editor_export` builds it from the request's
/// `output_folder_token` — `None` becomes [`ExportFolder::BesideSource`], a
/// token becomes [`ExportFolder::Picked`] only after
/// `commands::chosen_paths` has looked it up and re-validated the folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExportFolder {
    /// «Samme mappe som opptaket» — the source file's own folder, derived from
    /// `input_path` exactly as it always was ([`export_target`]).
    BesideSource,
    /// A folder the operator picked in a dialog Rust opened: canonical,
    /// existing, guarded, as a plain string (no Windows verbatim prefix).
    Picked(String),
}

/// Everything an export reads or writes that is a PLACE, as the command layer
/// resolved it — and the only thing [`export`] gets those from.
///
/// Not deserialisable, on purpose: no command can take one from the webview.
/// `commands::editor::editor_export` builds it from the request's tokens —
/// the source from `source_token` (a File token), the folder from
/// `output_folder_token`, the jingles from the SAVED settings after
/// `use_intro`/`use_outro` — every one re-validated at the moment of use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedExport {
    /// The recording: canonical, a plain string (no Windows verbatim prefix).
    pub(crate) source: String,
    /// The intro clip to prepend, when asked for and stored.
    pub(crate) intro: Option<String>,
    /// The outro clip to append, when asked for and stored.
    pub(crate) outro: Option<String>,
    pub(crate) folder: ExportFolder,
}

/// Where an export of `req` into `inputs.folder` lands: the directory, and the
/// file-name stem it gets there. Every path [`export`] writes is built from
/// these two — the render temp now (`editor_tmp_path`), the collision-free
/// final name once the render succeeded (`collision_free_path`).
///
/// Extracted from `export_claimed` when the folder stopped being a request
/// field (finding A2), so the one thing that change must NOT move — where a
/// «Samme mappe» export lands — is a golden test rather than a promise:
/// [`ExportFolder::BesideSource`] goes through `resolve_output_dir` with the
/// empty folder, exactly the call the seam made when the webview sent `""`.
///
/// A picked folder is used as given. The old path went through
/// `resolve_output_dir` too, which TRIMS it — harmless for every name but one
/// ending in a space, which it silently turned into a different folder. A
/// canonical path from a dialog has no stray blanks to trim; its last
/// character is part of the folder's name.
#[cfg_attr(not(feature = "editor"), allow(dead_code))]
pub(crate) fn export_target(
    req: &EditorExportRequest,
    inputs: &ResolvedExport,
) -> (String, String) {
    use sundayrec_core::editor::{export_stem, resolve_output_dir};

    let base = Path::new(&inputs.source)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "redigert".into());
    let out_dir = match &inputs.folder {
        ExportFolder::BesideSource => resolve_output_dir("", &inputs.source),
        ExportFolder::Picked(dir) => dir.clone(),
    };
    // `<base>_redigert` without a title, `<YYYY-MM-DD> <title>` with one — the
    // name an upload form offers as the episode's title. The renderer's
    // preview (`predictedOutputName`) reads the same fixture as the core.
    let out_stem = export_stem(&base, req.title.as_deref(), req.date.as_deref());
    (out_dir, out_stem)
}

/// The dead-channel warning's answer: which side of the recording is silent while the other
/// carries signal, as the stable code the editor turns into «Venstre/høyre side er stille — sjekk
/// kabelen». No repair follows: the warning is the whole feature.
#[derive(Debug, Clone, Serialize, Deserialize, TS, PartialEq)]
#[ts(export, export_to = "EditorChannelCheck.ts")]
#[serde(rename_all = "camelCase")]
pub struct EditorChannelCheck {
    /// `left` or `right`; `None` for a healthy, mono, silent or unreadable recording.
    pub dead_side: Option<String>,
}

/// B3b: what «Tale» did to this recording, as the stable codes the sound step turns into
/// three words each (`app.editor.said.*`). The DATA is the contract; no prose crosses.
#[derive(Debug, Clone, Serialize, Deserialize, TS, PartialEq)]
#[ts(export, export_to = "EditorTaleSaid.ts")]
#[serde(rename_all = "camelCase")]
pub struct EditorTaleSaid {
    /// The analysis ran. `false` when the file could not be read: the profile then runs without
    /// it, and the screen says nothing (not «the recording was clean»).
    pub analysed: bool,
    /// `hum`, `clicks`, `noise`, `reverb` — in the order of the chain
    /// ([`sundayrec_core::tale::SpeechClean::said`]). Empty: nothing was done.
    pub said: Vec<String>,
}

/// What the mastering actually did to the delivery level (F2-C-B, B1b).
///
/// Present only when a mastering preset ran on a recording that has a level to set. The numbers
/// are measured on the PCM the encoder was handed, not promised by the plan.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, TS, PartialEq)]
#[ts(export, export_to = "EditorExportLoudness.ts")]
#[serde(rename_all = "camelCase")]
pub struct EditorExportLoudness {
    /// The integrated loudness the exported audio measures, LUFS.
    pub achieved_lufs: f64,
    /// The preset's own target, so the receipt can say what was asked for.
    pub target_lufs: f64,
    /// True when the export landed noticeably under the target because the recording's peaks
    /// left no room (a hot recording the limiter could not lift without eating the programme),
    /// i.e. `achieved < target` for a reason the user can act on.
    pub peak_limited: bool,
}

/// The outcome of an export: where the file landed, and — with a mastering
/// preset — what happened to the level.
#[derive(Debug, Clone, Serialize, Deserialize, TS, PartialEq)]
#[ts(export, export_to = "EditorExportResult.ts")]
#[serde(rename_all = "camelCase")]
pub struct EditorExportResult {
    /// Where the finished file landed — the name AFTER the atomic rename
    /// (F2-4), never the temp it was rendered through. The receipt shows this,
    /// and the renderer's `predictedOutputName` is only a preview of it.
    pub output_path: String,
    /// `None` for an unmastered export, and for a mastered one whose pass-2
    /// report we could not read. OPTIONAL on the TS side on purpose: every
    /// caller that only wants the path keeps compiling.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    #[ts(optional)]
    pub loudness: Option<EditorExportLoudness>,
    /// What the receipt hands back to `recordings_reveal_export` to show this
    /// file in Finder/Explorer — an opaque session token (`ChosenKind::Export`),
    /// minted by the `editor_export` COMMAND once the file is delivered, never
    /// by the seam. `None` straight out of [`export`], and for a file the token
    /// store could not vet (the receipt then has nothing to reveal).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    #[ts(optional)]
    pub reveal_token: Option<String>,
}

impl From<EditorSidecar> for sundayrec_core::editor::Sidecar {
    fn from(s: EditorSidecar) -> Self {
        match s {
            EditorSidecar::Meta => sundayrec_core::editor::Sidecar::Meta,
            EditorSidecar::CutsDraft => sundayrec_core::editor::Sidecar::CutsDraft,
            EditorSidecar::Peaks => sundayrec_core::editor::Sidecar::Peaks,
        }
    }
}

// ── Mastering preview / apply DTOs + engine (P1 parity) ──────────────────────────

/// Serde default for `autoLevel`: a request that says nothing is normalised to −16 LUFS.
fn default_auto_level() -> bool {
    true
}

/// A dB field that may arrive as `null` (an older renderer sent `gainDb: null`): 0.
fn lenient_db<'de, D: serde::Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    Ok(Option::<f64>::deserialize(d)?.unwrap_or(0.0))
}

/// A windowed mastering-preview request — render `[startSec, startSec+durationSec]`
/// of the source through the preset's single-pass chain to a temp mp3 the
/// renderer can `<audio>`-play A/B against the original. Mirrors `master-preview`.
#[derive(Debug, Clone, Serialize, Deserialize, TS, PartialEq)]
#[ts(export, export_to = "EditorMasterPreviewRequest.ts")]
#[serde(rename_all = "camelCase")]
pub struct EditorMasterPreviewRequest {
    /// The recording to preview, as the File token that stands for it — never a
    /// path; the command resolves it and hands the seam the place.
    pub source_token: String,
    /// «Podkastklar lyd», exactly as the export request carries it. `false` previews the file
    /// as it is.
    #[serde(default)]
    pub podcast_audio: bool,
    /// The level stage, exactly as the export request carries it (see
    /// [`EditorExportRequest::auto_level`]): the listening is levelled by the same function.
    #[serde(default = "default_auto_level")]
    pub auto_level: bool,
    #[serde(default, deserialize_with = "lenient_db")]
    pub trim_db: f64,
    #[serde(default, deserialize_with = "lenient_db")]
    pub gain_db: f64,
    pub start_sec: f64,
    pub duration_sec: f64,
    /// The cuts and the length of the whole recording, as the export request carries them: the
    /// level the window is given is the level of the PROGRAMME that is left after the cuts
    /// (M2R #3c). No cuts and no length = the whole file.
    #[serde(default)]
    pub cut_regions: Vec<EditorCutRegion>,
    #[serde(default)]
    pub full_length_sec: Option<f64>,
}

/// An export progress tick, emitted on the `editor://export-progress` event
/// (the renderer subscribes through the shim channel `editor-export-progress`).
/// `pct` is 0–100 and monotonically non-decreasing within one export; `phase`
/// is a stable CODE the renderer localises — `measuring` (mastering pass 1,
/// which reports no percentage of its own) or `encoding` (the render).
#[derive(Debug, Clone, Serialize, Deserialize, TS, PartialEq)]
#[ts(export, export_to = "EditorExportProgress.ts")]
#[serde(rename_all = "camelCase")]
pub struct EditorExportProgress {
    pub pct: f32,
    pub phase: String,
}

/// A decode-progress tick for the whole-file passes that used to report
/// nothing at all: the waveform decode (`editor://peaks-progress`) and the content
/// analysis (`editor://analysis-progress`).
///
/// `fraction` is 0..1 and monotonically non-decreasing within one pass. It is a
/// measured quantity in every case, not a guess: the two decode passes divide
/// bytes-read by the byte count the probed duration implies (both pipes are a
/// fixed rate — 8 kHz and 16 kHz mono s16le).
///
/// One shape for both because the renderer treats them identically, and a
/// `phase` field would be inventing a distinction the UI does not draw: each of
/// these is a single pass, named by the surface that started it.
#[derive(Debug, Clone, Serialize, Deserialize, TS, PartialEq)]
#[ts(export, export_to = "EditorDecodeProgress.ts")]
#[serde(rename_all = "camelCase")]
pub struct EditorDecodeProgress {
    pub fraction: f32,
}

/// Progress phase: the mastering measure pass (no percentage available).
pub const EXPORT_PHASE_MEASURING: &str = "measuring";

/// Progress phase: the actual render (percentage against the kept duration).
pub const EXPORT_PHASE_ENCODING: &str = "encoding";

// ── Public entry points ─────────────────────────────────────────────────────────
//
// Each compiles in both feature states. OFF → a clear `feature_disabled` error.
// ON → the HARDWARE-UNVERIFIED ffmpeg/ffprobe glue below.

#[cfg(not(feature = "editor"))]
fn disabled<T>(verb: &str) -> AppResult<T> {
    Err(crate::error::AppError::Validation(format!(
        "feature_disabled: editor.{verb} requires a build with `--features editor`"
    )))
}

/// What `editor_level_plan` answers: what the one level stage would do to this recording.
/// Measured on the programme after the clean-up chain (when «Podkastklar lyd» is on), so the
/// numbers are the ones the export and the listening plan from.
#[derive(Debug, Clone, Serialize, Deserialize, TS, PartialEq)]
#[ts(export, export_to = "LevelPlan.ts")]
#[serde(rename_all = "camelCase")]
pub struct LevelPlan {
    /// The programme's integrated loudness after the clean-up chain, LUFS. `-inf` is sent as 0
    /// together with `measurable: false`; use `measurable` before showing it.
    pub integrated_lufs: f64,
    /// The gain «Auto-nivå» applies with trim 0 (to −16 LUFS), dB. 0 when not `measurable`.
    pub planned_gain_db: f64,
    /// The programme's true peak before the level gain, dBTP.
    pub true_peak_db: f64,
    /// The true-peak limiter (−1 dBTP) would be needed at `planned_gain_db`.
    pub limiter_needed: bool,
    /// False for silence / room tone: there is nothing to normalise and the numbers above are 0.
    pub measurable: bool,
}

/// What `editor_clip_scan` answers: where the RECORDING itself reached full scale.
#[derive(Debug, Clone, Serialize, Deserialize, TS, PartialEq)]
#[ts(export, export_to = "ClipScan.ts")]
#[serde(rename_all = "camelCase")]
pub struct ClipScan {
    /// Runs of clipping, ascending; hits closer than half a second are one run (so a long
    /// overload is one run from its first to its last hit). Capped
    /// (`sundayrec_core::clip_scan::MAX_MARKS`). The page clamps them to the kept ranges.
    pub runs: Vec<ClipRun>,
}

/// One run of clipping, seconds from the start of the source (`endSec == startSec` for a single
/// hit).
#[derive(Debug, Clone, Serialize, Deserialize, TS, PartialEq)]
#[ts(export, export_to = "ClipRun.ts")]
#[serde(rename_all = "camelCase")]
pub struct ClipRun {
    pub start_sec: f64,
    pub end_sec: f64,
}

#[cfg(feature = "editor")]
impl EditorExportRequest {
    /// The audio decisions this export carries — see [`resolve_audio_params`].
    fn audio_params(&self) -> AudioParams {
        resolve_audio_params(
            self.podcast_audio,
            self.auto_level,
            self.trim_db,
            self.gain_db,
        )
    }
}

#[cfg(feature = "editor")]
impl EditorMasterPreviewRequest {
    /// The request as the listening bakes it: the level stage at its NEUTRAL point (auto-level
    /// at trim 0, or a raw gain of 0), because the trim / the gain are applied live afterwards
    /// ([`listen::ListenEngine::set_gain`]) and moving the slider re-renders nothing.
    pub(crate) fn for_listening(&self) -> Self {
        Self {
            trim_db: 0.0,
            gain_db: 0.0,
            ..self.clone()
        }
    }

    /// The audio decisions the preview carries: the same fields as the export, which the editor
    /// sends from the same state.
    fn audio_params(&self) -> AudioParams {
        resolve_audio_params(
            self.podcast_audio,
            self.auto_level,
            self.trim_db,
            self.gain_db,
        )
    }
}

#[cfg(test)]
mod tests;
