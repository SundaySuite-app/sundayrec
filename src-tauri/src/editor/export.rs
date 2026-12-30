//! Rendering the edited recording to a file.

use super::*;

/// What the export command passes for `hw_first` (v0.15): always try the
/// hardware encoder where the platform has one. A toggle for this was a setting
/// nobody could reason about ("is my Mac's VideoToolbox good?") guarding a
/// path that can only make an export faster — a failed hardware render is
/// retried once in software. The parameter itself stays so the real-ffmpeg
/// smoke tests can pin the software path on any machine.
pub const HW_ENCODE_FIRST: bool = true;

/// Render the cut-plan (+ optional mastering gain) to the requested format.
#[cfg(not(feature = "editor"))]
pub async fn export<F>(
    _engine: &ExportEngine,
    _req: &EditorExportRequest,
    _inputs: &ResolvedExport,
    _hw_first: bool,
    _on_progress: F,
) -> AppResult<EditorExportResult>
where
    F: Fn(f32, &str),
{
    disabled("export")
}

/// Render the cut-plan + optional mastering gain to the requested format. The
/// keep-segments, filter graph, codec args, output directory, output path and
/// timeout are ALL the core's tested decisions; the seam spawns ffmpeg, streams
/// its `-progress` to `on_progress`, enforces the kill-timer, and picks the
/// collision-free path on disk.
///
/// `on_progress(pct, phase)` is called with a monotonically non-decreasing
/// percentage; the command layer adapts it to the `editor://export-progress`
/// Tauri event. The in-flight child is parked in `engine` so
/// [`cancel_export`] can kill it. HARDWARE-UNVERIFIED.
///
/// `hw_first` ([`HW_ENCODE_FIRST`] in production): on a VIDEO export on macOS
/// it swaps x264/x265 for VideoToolbox. It is a pure speed-up — a hardware
/// render that fails is retried once in software (see
/// [`should_retry_with_software`](sundayrec_core::editor::should_retry_with_software)),
/// so it can never cost the user their export.
///
/// SINGLE-FLIGHT (F2-A-B): a second call while one is running is refused with
/// `export_already_running` before it can touch a thing. The claim is taken
/// HERE and not in [`editor_export`](crate::commands::editor::editor_export) so
/// that no caller — command, test, or a future seam — can reach the engine
/// around it; the very first line of the body it guards, `reset_cancel()`,
/// already belongs to the export that is running.
///
/// ATOMIC (F2-4): ffmpeg renders into
/// [`editor_tmp_path`](sundayrec_core::editor::editor_tmp_path) and the file is
/// renamed onto its collision-free FINAL name only after the render exits zero.
/// Every other way out takes the half-written file with it ([`TempRender`]), so
/// a cancel, the kill-timer or a failed encode can no longer leave a truncated
/// `<navn>_redigert.<ext>` that looks finished in Finder — and the delivered
/// name is picked after the render, not twenty minutes before it.
///
/// JOURNALLED (F2-4b): the temp's path is written to the app database before
/// ffmpeg starts, and the row is dropped here once the body has returned —
/// delivered or cleaned up, either way the file it names is gone. A crash in
/// between leaves the row, and the startup sweep reaps the temp it names in
/// whatever folder it is in (see `export_journal`). The body runs in
/// [`export_claimed`] so that this one line cannot be skipped by any of its
/// `?` returns.
#[cfg(feature = "editor")]
pub async fn export<F>(
    engine: &ExportEngine,
    req: &EditorExportRequest,
    inputs: &ResolvedExport,
    hw_first: bool,
    on_progress: F,
) -> AppResult<EditorExportResult>
where
    F: Fn(f32, &str),
{
    // One export at a time. `_slot` is BOUND, not `let _ = …`: a wildcard drops
    // the token on the spot and the guard would be a no-op that still compiles.
    // It is held across the journal clean-up below too, so the next export
    // cannot start until this one's row is dealt with.
    export_inner(engine, req, inputs, hw_first, true, on_progress).await
}

/// [`export`] with the B6 copy path switchable: `allow_copy == false` is the re-encode the
/// export always had (the speed benchmark's «before», and the fallback below).
#[cfg(feature = "editor")]
pub(super) async fn export_inner<F>(
    engine: &ExportEngine,
    req: &EditorExportRequest,
    inputs: &ResolvedExport,
    hw_first: bool,
    allow_copy: bool,
    on_progress: F,
) -> AppResult<EditorExportResult>
where
    F: Fn(f32, &str),
{
    let _slot = engine
        .try_begin()
        .ok_or_else(|| AppError::Validation("export_already_running".into()))?;
    // The export gets the CPU: a listen preparation still measuring in the background ends.
    cancel_listen_prepare();

    // A cancel of the PREVIOUS export must not abort this one — the engine is
    // long-lived managed state, the flag is per-export.
    engine.reset_cancel();

    let mut result = export_claimed(engine, req, inputs, hw_first, allow_copy, &on_progress).await;
    // B6: a copy that did not come out right (ffmpeg refused it, or the picture and the sound
    // disagree in length) is thrown away and the export runs again as a re-encode. The user
    // only asked to keep the sermon; they must not lose the export over a speed-up.
    if allow_copy && matches!(&result, Err(AppError::Recording(m)) if m == COPY_FALLBACK) {
        result = export_claimed(engine, req, inputs, hw_first, false, &on_progress).await;
    }
    engine.forget_render_temp().await;
    result
}

/// The internal «this copy must be redone as a re-encode» marker `export_claimed` returns;
/// [`export_inner`] consumes it and it never reaches the renderer.
#[cfg(feature = "editor")]
const COPY_FALLBACK: &str = "copy_export_fallback";

/// The cut-only video export's plan and its concat list on disk (B6). The list is removed
/// when this is dropped, on every way out of the export.
#[cfg(feature = "editor")]
pub(super) struct CopyExport {
    pub(super) plan: sundayrec_core::video_copy::CopyPlan,
    list: std::path::PathBuf,
}

#[cfg(feature = "editor")]
impl Drop for CopyExport {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.list);
    }
}

/// Ask whether the picture of `source` can be copied for these `keeps`, and plan it (B6). Two
/// header-only ffprobe runs; the answer is a plan or the reason there is none (a string for
/// the log, since the caller only re-encodes).
#[cfg(feature = "editor")]
pub(super) async fn plan_video_copy(
    source: &str,
    keeps: &[sundayrec_core::editor::KeepSegment],
    container: &str,
    want_hevc: bool,
) -> Result<CopyExport, String> {
    use sundayrec_core::video_copy as vc;

    // A packet list of a 90-minute file is ~160 000 lines out of the container's own index;
    // it is capped all the same, because a stalled volume must not hang the export here.
    const PROBE_CAP: std::time::Duration = std::time::Duration::from_secs(60);
    async fn run(args: Vec<String>) -> Result<String, String> {
        let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let out = tokio::time::timeout(
            PROBE_CAP,
            crate::util::hidden_command(crate::media::ffmpeg::ffprobe_path())
                .args(&arg_refs)
                .output(),
        )
        .await
        .map_err(|_| "ffprobe timed out".to_string())?
        .map_err(|e| format!("ffprobe spawn: {e}"))?;
        if !out.status.success() {
            return Err("ffprobe failed".into());
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    if !vc::path_fits_concat_list(source) {
        return Err("the path cannot be written into a concat list".into());
    }
    let probe = vc::parse_copy_probe(&run(vc::copy_probe_args(source)).await?);
    vc::copy_is_possible(&probe, container, want_hevc).map_err(|r| r.to_string())?;
    let packets = vc::parse_packets(&run(vc::packet_args(source)).await?);
    let plan = vc::plan_copy_cut(&packets, probe.start_time, keeps).map_err(|r| r.to_string())?;

    let list = std::env::temp_dir().join(format!(
        "sundayrec-concat-{}.ffconcat",
        uuid::Uuid::now_v7().simple()
    ));
    std::fs::write(&list, vc::concat_list(source, &plan, cfg!(windows)))
        .map_err(|e| format!("write concat list: {e}"))?;
    Ok(CopyExport { plan, list })
}

/// The video and audio stream lengths of a finished file, seconds: `(video, audio)`.
#[cfg(feature = "editor")]
pub(super) async fn stream_durations(path: &str) -> Option<(f64, f64)> {
    let out = tokio::time::timeout(
        std::time::Duration::from_secs(30),
        crate::util::hidden_command(crate::media::ffmpeg::ffprobe_path())
            .args([
                "-v",
                "error",
                "-show_entries",
                "stream=codec_type,duration",
                "-of",
                "csv=p=0",
                path,
            ])
            .output(),
    )
    .await
    .ok()?
    .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let pick = |kind: &str| -> Option<f64> {
        text.lines().find_map(|l| {
            let (k, d) = l.split_once(',')?;
            (k.trim() == kind).then(|| d.trim().parse::<f64>().ok())?
        })
    };
    Some((pick("video")?, pick("audio")?))
}

/// How far the copied picture's length may differ from the sound's before the copy is thrown
/// away (B6). The two are cut to the same intervals, so they agree to a few milliseconds; two
/// frames is the room for a muxer's rounding and no more.
#[cfg(feature = "editor")]
const COPY_LENGTH_TOLERANCE_SECS: f64 = 0.07;

/// The body of [`export`], run with the engine already claimed and the cancel
/// flag cleared. Every `?` in here returns to [`export`], which drops the
/// render temp's journal row on the way out.
#[cfg(feature = "editor")]
async fn export_claimed<F>(
    engine: &ExportEngine,
    req: &EditorExportRequest,
    inputs: &ResolvedExport,
    hw_first: bool,
    allow_copy: bool,
    on_progress: &F,
) -> AppResult<EditorExportResult>
where
    F: Fn(f32, &str),
{
    use std::path::Path;
    use sundayrec_core::editor::{
        CutRegion, RecordingMetadata, audio_export_filter_complex, audio_simple_export_args,
        build_keeps, codec_args, collision_free_path, editor_tmp_path, export_disk_is_low,
        export_estimated_bytes, ffmetadata, is_simple_audio_export, metadata_args,
        video_export_estimated_bytes, video_filter_complex, video_only_filter_complex,
    };
    use sundayrec_core::mastering::dither_filter_for;

    if !Path::new(&inputs.source).exists() {
        return Err(AppError::Validation("file_not_found".into()));
    }
    if !(req.duration.is_finite() && req.duration > 0.0) {
        return Err(AppError::Validation("invalid_duration".into()));
    }
    // Accept any format the core knows how to encode (broad, VLC-like) — audio
    // formats via `codec_args`, video containers (mp4/mov/mkv/m4v) via the video
    // path. The bundled ffmpeg has the encoders; only this gate used to be narrow.
    if !sundayrec_core::editor::is_supported_export_format(&req.format) {
        return Err(AppError::Validation(format!(
            "invalid_format: {}",
            req.format
        )));
    }
    let fmt = req.format.as_str();
    let is_video = sundayrec_core::editor::is_video_container(fmt);

    // 1. Core plans the keep-segments from the cuts.
    let cuts: Vec<CutRegion> = req
        .cut_regions
        .iter()
        .map(|c| CutRegion {
            start: c.start,
            end: c.end,
        })
        .collect();
    let keeps = build_keeps(&cuts, req.duration);
    if keeps.is_empty() {
        return Err(AppError::Validation("no_audio_remaining".into()));
    }

    // 1b. One probe, two answers: the source's sample rate (so the encoder can
    //     be pinned to it — the old level filter ran at 192 kHz, and a
    //     mastered lossless export landed there) and its channel count (so a stereo-only
    //     channel repair can be refused before the graph is built).
    //     Best-effort: a failed probe (no ffprobe sidecar, exotic container)
    //     means "emit no -ar" and "channel count unknown", i.e. the pre-Phase-4
    //     behaviour. The video path now probes too — one ffprobe against a
    //     multi-minute render — so the repair guard covers it as well.
    //
    //     F2-8: this used to answer `None` for VIDEO, on the reasoning that the
    //     video path encodes AAC through `video_codec_args` and there is no -ar
    //     there. That was the bug, not the justification for it: with a
    //     mastering preset the graph ran through a 192 kHz internal rate,
    //     and an AAC encoder handed a 192 kHz pad picks the nearest rate it can
    //     stand — so the sermon a church uploads carried a resampled audio
    //     track nobody asked for. The rate is probed for video too now, and
    //     both video codec-arg builders pin `-ar` from it under exactly the
    //     rule `output_sample_rate` already states for lossy targets:
    //     min(source, 48 kHz), snapped to a rate AAC accepts.
    bail_if_cancelled(engine)?;
    let probed = load_recording(&inputs.source).await.ok();
    let source_rate: Option<u32> = probed.as_ref().and_then(|i| i.sample_rate);
    // The jingle concat is pinned to the source's rate/layout (audit: a mono
    // 44.1 kHz intro used to drag the whole export down to mono 44.1 kHz).
    let concat_format = sundayrec_core::editor::ConcatFormat {
        sample_rate: source_rate,
        channels: probed.as_ref().and_then(|i| i.channels),
    };

    // 1b2. B6: a VIDEO export that only cuts copies the picture instead of encoding it. The
    //      cuts then snap to the keyframes the copy can start at, and those snapped intervals
    //      REPLACE `keeps` from here on: the sound is rendered over exactly them, so the
    //      picture and the sound are cut at the same instants. The plan refuses (and the
    //      export re-encodes, as it always did) whenever the copy could not be exact.
    let want_hevc = matches!(req.video_codec.as_deref(), Some("h265") | Some("hevc"));
    let mut copy: Option<CopyExport> = None;
    if allow_copy && is_video && probed.as_ref().is_some_and(|i| i.has_video && i.has_audio) {
        bail_if_cancelled(engine)?;
        match plan_video_copy(&inputs.source, &keeps, fmt, want_hevc).await {
            Ok(c) => {
                tracing::info!(
                    segments = c.plan.segments.len(),
                    max_shift_back_secs = c.plan.max_shift_back,
                    "cut-only video export: the picture is copied"
                );
                copy = Some(c);
            }
            Err(why) => {
                tracing::info!(%why, "video export re-encodes: the picture cannot be copied");
            }
        }
    }
    let keeps: Vec<sundayrec_core::editor::KeepSegment> = match &copy {
        Some(c) => c.plan.keeps.clone(),
        None => keeps,
    };
    // How much media the render actually produces — the denominator for the
    // progress percentage AND the basis of the kill-timer (an export of the
    // KEPT part of a 3-hour recording must not be timed as if it were 3 hours).
    let kept_duration: f64 = keeps.iter().map(|k| k.end - k.start).sum();

    // 1c. WHERE it lands, and whether there is room for it.
    //
    //     The paths are resolved here rather than after the mastering measure
    //     pass because the disk guard has to run BEFORE anything expensive: a
    //     full-file loudness measure on a 90-minute service takes minutes, and
    //     spending them to then discover the volume was full is the whole
    //     complaint. The file inside the folder is picked twice — a temp name
    //     now (for ffmpeg to render into) and the collision-free FINAL name only
    //     once the render exits zero, in step 7. See `editor_tmp_path`.
    //
    //     The folder is the command layer's resolved `ExportFolder` — next to
    //     the source, or a folder a dialog Rust opened answered (A2); see
    //     `export_target`, which also names the file.
    let (out_dir, out_stem) = export_target(req, inputs);
    let tmp_path = editor_tmp_path(&out_dir, &out_stem, fmt);

    //     F2-11: the recorder has had a low-disk guard since day one; the
    //     EXPORT had none. A volunteer whose disk was nearly full got a full
    //     progress bar, twenty minutes of waiting, and then ffmpeg's
    //     `disk_full` — a true sentence, arriving as late as it possibly could.
    //     `estimated_bytes` answers the same question the export modal's
    //     `estimatedBytes` does, but it does NOT share its arithmetic and must
    //     not be read as a second copy of it: the modal's `exportKbps` is
    //     rate-blind (a flat 600 kbps for flac, whatever the master's rate),
    //     which is honest enough for a number a user eyeballs and not honest
    //     enough to refuse an export on. This one reads the bitrate out of
    //     `codec_args`' own argv and falls back to real sample arithmetic; video,
    //     which the modal declines to guess at, is estimated from the source's
    //     own size. Deliberately the more pessimistic of the two — over-
    //     estimating costs a false "no room", under-estimating costs the twenty
    //     minutes this guard exists to save.
    //     Best-effort in BOTH directions: a volume that will not report its
    //     free space is not a volume that is full, and an estimate that cannot
    //     be made is never invented in order to refuse (see
    //     `export_disk_is_low`).
    let estimated_bytes = if is_video {
        std::fs::metadata(&inputs.source)
            .ok()
            .and_then(|m| video_export_estimated_bytes(m.len(), kept_duration, req.duration))
    } else {
        export_estimated_bytes(
            fmt,
            kept_duration,
            req.bitrate,
            req.bit_depth,
            (source_rate, probed.as_ref().and_then(|i| i.channels)),
        )
    };
    if let Ok(free) = fs4::available_space(&out_dir)
        && export_disk_is_low(free, estimated_bytes)
    {
        tracing::warn!(
            free_bytes = free,
            estimated_bytes = ?estimated_bytes,
            "export refused: not enough free space on the destination volume"
        );
        let free_mb = free / 1_000_000;
        let need_mb = estimated_bytes.unwrap_or(0) / 1_000_000;
        return Err(AppError::Recording(format!(
            "disk_low_for_export: {free_mb} MB free, ~{need_mb} MB needed"
        )));
    }

    // 2. The pre-level graph G — everything that shapes the signal BEFORE
    //    delivery loudness is set:
    //      (normalize gain, only without a preset) → «Tale»'s clean-up → preset chain.
    //    T12: gain goes FIRST so the chain's limiter (its last stage) has the
    //    final say over the peak — see `build_pre_chain`.
    //
    //    M2R #3: the decisions (preset, mixer chain, channel repair, «Tale») are made by
    //    `resolve_audio_params`, the one function the windowed preview calls too — what the
    //    volunteer hears is what this builds.
    let params = req.audio_params();
    if params.tale {
        on_progress(0.0, EXPORT_PHASE_MEASURING);
    }
    let pre_chain = pre_chain_for(engine, &inputs.source, &params).await?;
    let level = params.level;

    // The stall budget for EACH ffmpeg pass: no progress for this long = wedged.
    // Deliberately NOT scaled by the media length — see `export_stall_ms`.
    let timeout_ms = export_stall_ms();

    // 2b. HONEST measure. The loudness that matters is the loudness of what we are about to
    //     ENCODE — the cut, vocal-chained, gain-shifted signal — not of the raw uncut original.
    //     Measuring the original systematically misses the target: trim the quiet 20-minute
    //     pre-service ambience off the front and the measured integrated loudness is several LU
    //     below what the export actually contains.
    //
    //     B1b: the level is set in Rust. ffmpeg decodes + cuts + runs graph G to raw f32 PCM,
    //     `sundayrec_core::pcm_stream` meters it and parks a copy in the OS temp dir (90
    //     minutes of stereo is 2 GB; the other choice, running the chain twice, was slower on
    //     the real 90-minute file, see docs/archive/LYDMOTOR.md). The plan is ONE linear gain to the
    //     preset's target plus, only where the peaks need it, a true-peak limiter; the limiter's
    //     cost in loudness is corrected by dry runs over the parked copy. Pass 2 then feeds the
    //     encoder from that copy. Intro/outro are deliberately absent from the measured signal,
    //     so a jingle cannot skew the sermon's target: each is levelled on its own to the same
    //     target (step 4a) and concatenated after.
    // B2b: ffmpeg gets no `-af`. Whenever there is anything to do to the tone or the level, the
    // audio is decoded + cut by ffmpeg, run through the Rust chain, and (with a preset)
    // levelled, all in the staged PCM the encoder is then fed from.
    // The levelled PCM the encoder will be fed, once processed. `None` for an export that
    // changes nothing (just the cut).
    let mut master: Option<pcm::MasteredPcm> = None;
    let pcm_fmt = pcm::pcm_format(source_rate, probed.as_ref().and_then(|i| i.channels));
    if !pre_chain.is_empty() || !level.is_identity() {
        // A full-file measure on a long service takes a while with NOTHING to show for it; say
        // so instead of leaving the bar at 0.
        on_progress(0.0, EXPORT_PHASE_MEASURING);
        let m = pcm::measure_and_plan(
            engine,
            &inputs.source,
            &pre_chain,
            &level,
            &keeps,
            req.duration,
            pcm_fmt,
            timeout_ms,
            on_progress,
        )
        .await?;
        if !level.is_identity() && !m.levelled {
            // Silence has no loudness to normalise: export the cut as it is (chain applied,
            // no gain), rather than fail the whole export with an error that blames the
            // measurement.
            tracing::warn!("the export measures as silence — skipping the level gain");
        }
        master = Some(m);
        on_progress(50.0, EXPORT_PHASE_ENCODING);
    }
    // M4R #6: an export that only cuts takes its sound from the same programme the engine
    // plays (`CutPlan`/`ProgramReader`, the crossfade included), straight into the encoder: no
    // measure, no staged copy. Only an export of the whole recording, with nothing to render
    // around, is left to ffmpeg's own demux. A copied picture takes its sound from here too,
    // over exactly the snapped intervals.
    let whole_file = keeps.len() == 1 && keeps[0].start == 0.0 && keeps[0].end == req.duration;
    let direct: Option<program::Program> = (master.is_none() && (copy.is_some() || !whole_file))
        .then(|| program::Program::new(&inputs.source, &keeps, req.duration, pcm_fmt));
    // The PCM the encoder is fed: its format and length.
    let pcm_in: Option<(sundayrec_core::pcm_stream::PcmFormat, f64)> = match (&master, &direct) {
        (Some(m), _) => Some((m.fmt, m.seconds())),
        (None, Some(d)) => Some((d.fmt(), d.seconds())),
        (None, None) => None,
    };
    // No filter string reaches ffmpeg any more (the cut, the join fades and the dither are the
    // only graph left; the chain is Rust).
    let proc_filters: Vec<String> = Vec::new();
    // The dither (16-bit PCM targets only) is a POST filter: it must see the
    // finished signal, jingles included, on its way into the encoder.
    let post_filters: Vec<String> = dither_filter_for(fmt, req.bit_depth)
        .filter(|_| !is_video)
        .into_iter()
        .collect();

    // (3. The output directory and the render's temp path were resolved back in
    //     step 1c, so the disk guard could run before the measure pass.)

    // 4. Intro/outro jingles (audio formats only — they wrap the audio track,
    //    so the mp4 video path ignores them). The intro is ffmpeg input 0, the
    //    main file the next input, the outro the one after that — the order the
    //    core's filter graph expects.
    let intro = inputs
        .intro
        .as_deref()
        .filter(|p| !is_video && Path::new(p).exists());
    let outro = inputs
        .outro
        .as_deref()
        .filter(|p| !is_video && Path::new(p).exists());
    let has_intro = intro.is_some();
    let has_outro = outro.is_some();
    let main_input_idx = if has_intro { 1 } else { 0 };
    // 4a. With «Auto-nivå» OR «Podkastklar lyd» the jingles are levelled on their own (own
    //     measure, own gain, own true-peak limiter; see [`jingle_level`]) and parked as raw PCM,
    //     so the finished file's intro, sermon and outro all sit at the target. With both off
    //     they go in exactly as they are on disk.
    let (intro_master, outro_master) = match jingle_level(&params).as_ref() {
        Some(p) => {
            let mut masters = [None, None];
            for (slot, clip) in masters.iter_mut().zip([intro, outro]) {
                if let Some(clip) = clip {
                    bail_if_cancelled(engine)?;
                    *slot = Some(pcm::master_clip(engine, clip, p, timeout_ms).await?);
                }
            }
            let [a, b] = masters;
            (a, b)
        }
        None => (None, None),
    };
    // The ffmpeg input a jingle is read from: its own file, or its levelled PCM.
    let clip_input = |clip: &str, master: &Option<pcm::MasteredClip>| -> Vec<String> {
        match master {
            Some(m) => {
                let mut a = sundayrec_core::pcm_stream::input_args(m.fmt);
                a.pop(); // `pipe:0`
                a.push(m.path().to_string_lossy().into_owned());
                a
            }
            None => vec!["-i".into(), clip.to_string()],
        }
    };

    // 4b. Title/speaker/description → tags, and chapters → FFMETADATA. Since
    //     v0.15 nothing in the app produces chapters (the transcript-driven
    //     detector left with the content cluster), so the list handed to the
    //     core is ALWAYS empty and `ffmetadata` returns `None`: no metadata
    //     input, no `-map_metadata`, and the tags go through `metadata_args`
    //     alone. The FFMETADATA/ID3 CHAP path itself is kept in the core,
    //     tested there, so a future chapter source only has to fill this list.
    let meta = RecordingMetadata {
        title: req.title.clone(),
        speaker: req.speaker.clone(),
        description: req.description.clone(),
        album: req.album.clone(),
        date: req.date.clone(),
        chapters: Vec::new(),
    };
    // Write the `;FFMETADATA1` sidecar to a temp file ffmpeg reads as an extra
    // input (`-map_metadata <idx>`). `None` when there are no chapters — i.e.
    // always, today.
    let meta_path: Option<String> = match ffmetadata(&meta, kept_duration) {
        Some(text) => {
            // UNIQUE per export: the old `<stem>_chapters.ffmeta` collided
            // whenever the same recording was exported twice at once (or two
            // recordings shared a stem across folders) — one export then read
            // the other's chapters, or read a half-written file. Same
            // uuid-v7-per-temp-file idiom as the playback proxy / master preview.
            let p = std::env::temp_dir().join(format!(
                "sundayrec-chapters-{}.ffmeta",
                uuid::Uuid::now_v7().simple()
            ));
            std::fs::write(&p, text)
                .map_err(|e| AppError::Recording(format!("write chapters metadata: {e}")))?;
            Some(p.to_string_lossy().into_owned())
        }
        None => None,
    };
    // The metadata file is appended after all real inputs (intro/main/outro, plus — on the
    // mastered VIDEO path, where the picture is input 0 — the levelled PCM that follows it).
    let mastered_video = is_video && pcm_in.is_some();
    let meta_input_idx = 1 + has_intro as usize + has_outro as usize + mastered_video as usize;

    // 4c. Video codec choice: H.264 (default) or H.265 when requested.
    let video_codec = match req.video_codec.as_deref() {
        Some("h265") | Some("hevc") => sundayrec_core::editor::VideoCodec::H265,
        _ => sundayrec_core::editor::VideoCodec::H264,
    };
    // Hardware (VideoToolbox) video encode is a macOS speed-up. It has no CRF,
    // so it needs a target bitrate, which depends on the source resolution —
    // probed ONLY when the hardware path is actually taken. An unreadable size
    // falls back to the 1080p rung rather than to a nonsense `0k`.
    bail_if_cancelled(engine)?;
    let want_hw = is_video && hw_first && cfg!(target_os = "macos") && copy.is_none();
    let hw_bitrate_kbps = if want_hw {
        let (w, h) = probe_video_size(&inputs.source)
            .await
            .unwrap_or((1920, 1080));
        sundayrec_core::editor::default_video_bitrate_kbps(w, h)
    } else {
        0
    };

    // The keeps the AUDIO graph trims. The PCM an export is fed arrives already cut: it is one
    // whole segment of its own length (the crossfades were part of the programme that produced
    // the PCM).
    let pcm_keeps: Vec<sundayrec_core::editor::KeepSegment> = pcm_in
        .map(|(_, seconds)| {
            vec![sundayrec_core::editor::KeepSegment {
                start: 0.0,
                end: seconds + 1.0,
            }]
        })
        .unwrap_or_default();
    let audio_keeps: &[sundayrec_core::editor::KeepSegment] =
        if pcm_in.is_some() { &pcm_keeps } else { &keeps };

    // 5. Build the ffmpeg args — all graph/codec decisions are the core's.
    //
    // The argv is a FUNCTION of the encoder choice, because a failed hardware
    // render is re-run with a command line that differs in nothing but the
    // encoder. `use_hw` is always false off the video path.
    let build_args = |use_hw: bool| -> Vec<String> {
        let mut args: Vec<String> = vec!["-nostdin".into(), "-hide_banner".into()];
        if let Some(p) = intro {
            args.extend(clip_input(p, &intro_master));
        }
        match pcm_in {
            // The audio of an AUDIO export is the programme's PCM on stdin, already cut (and
            // processed and levelled): it takes the main input's place.
            Some((fmt, _)) if !is_video => args.extend(sundayrec_core::pcm_stream::input_args(fmt)),
            // B6: the picture comes from the concat list. `-copyts` keeps the list's own
            // timestamps (otherwise the CLI re-bases the input on its container start, which
            // the concat demuxer reports 80 ms early because of the AAC priming, and the
            // picture lands that much late against the sound). `-itsoffset` gives back the
            // microseconds the inpoints are nudged past their keyframes: without it the
            // first picture sits a hair before zero and the player drops it.
            _ => match &copy {
                Some(c) => args.extend([
                    "-itsoffset".into(),
                    format!("{:.6}", sundayrec_core::video_copy::IN_NUDGE),
                    "-copyts".into(),
                    "-f".into(),
                    "concat".into(),
                    "-safe".into(),
                    "0".into(),
                    "-i".into(),
                    c.list.to_string_lossy().into_owned(),
                ]),
                None => args.extend(["-i".into(), inputs.source.clone()]),
            },
        }
        if let (Some((fmt, _)), true) = (pcm_in, is_video) {
            // …on a VIDEO export the source stays input 0 for its picture and the PCM is
            // input 1.
            args.extend(sundayrec_core::pcm_stream::input_args(fmt));
        }
        if let Some(p) = outro {
            args.extend(clip_input(p, &outro_master));
        }
        if let Some(p) = &meta_path {
            args.extend(["-i".into(), p.clone()]);
        }
        if is_video {
            if copy.is_some() {
                args.extend(["-map".into(), "0:v:0".into(), "-map".into(), "1:a".into()]);
                args.extend(sundayrec_core::editor::video_copy_codec_args(
                    fmt,
                    video_codec,
                    source_rate,
                ));
            } else if pcm_in.is_some() {
                let (fc, v_out) = video_only_filter_complex(0, &keeps);
                args.extend(["-filter_complex".into(), fc]);
                args.extend(["-map".into(), v_out, "-map".into(), "1:a".into()]);
            } else {
                let (fc, v_out, a_out) = video_filter_complex(0, &keeps, &proc_filters);
                args.extend(["-filter_complex".into(), fc]);
                args.extend(["-map".into(), v_out, "-map".into(), a_out]);
            }
            if copy.is_none() {
                args.extend(if use_hw {
                    sundayrec_core::editor::videotoolbox_codec_args(
                        fmt,
                        video_codec,
                        hw_bitrate_kbps,
                        source_rate,
                    )
                } else {
                    sundayrec_core::editor::video_codec_args(fmt, video_codec, None, source_rate)
                });
            }
        } else if is_simple_audio_export(audio_keeps, &proc_filters, has_intro, has_outro) {
            // `-vn -map 0:a:0 -af … -c:a …` — the explicit stream selection matters
            // for a video source exported to an audio format (see the core fn). The
            // simple path folds its own join fade + dither into the `-af`.
            args.extend(audio_simple_export_args(
                &audio_keeps[0],
                fmt,
                req.bitrate,
                req.bit_depth,
                source_rate,
            ));
        } else {
            let (fc, map) = audio_export_filter_complex(
                audio_keeps,
                main_input_idx,
                &proc_filters,
                &post_filters,
                has_intro,
                has_outro,
                concat_format,
            );
            args.extend(["-filter_complex".into(), fc]);
            args.extend(["-map".into(), map]);
            args.extend(codec_args(fmt, req.bitrate, req.bit_depth, source_rate));
        }
        // Pull chapters from the metadata input; title/speaker/description as tags.
        if meta_path.is_some() {
            args.extend(["-map_metadata".into(), meta_input_idx.to_string()]);
        }
        args.extend(metadata_args(&meta));
        // Machine-readable progress on stdout, and `-nostats` to silence the human
        // stats line we would otherwise have to drain from stderr for no gain.
        args.extend(["-progress".into(), "pipe:1".into(), "-nostats".into()]);
        // The TEMP path, never the delivered one: a half-written export must
        // not be able to wear the finished file's name (F2-4). `-y` overwrites
        // a leftover temp from a render that already died.
        args.extend(["-y".into(), tmp_path.clone()]);
        args
    };

    // 6. The render itself: the total the percentage is measured against is the
    //    kept media plus any jingles concatenated around it (they lengthen the
    //    output, so leaving them out would make the bar stall near 100 %).
    let mut total_sec = kept_duration;
    for (clip, master) in [(intro, &intro_master), (outro, &outro_master)] {
        let Some(clip) = clip else { continue };
        bail_if_cancelled(engine)?;
        total_sec += match master {
            Some(m) => m.seconds(),
            None => crate::media::ffmpeg::probe_duration_secs(clip)
                .await
                .unwrap_or(0.0),
        };
    }
    // With a processed programme the measure pass already spent the first half of
    // the bar; without one the render owns all of it.
    let span = if master.is_some() {
        (50.0, 99.0)
    } else {
        (0.0, 99.0)
    };
    // From HERE until the rename in step 7, the only file this export owns is
    // the temp — and every way out of this function that is not "the rename
    // succeeded" must take it with it. `export()` returns early through `?` a
    // dozen times, and a cleanup line at the bottom would be reached by none of
    // them; the same reason `ExportSlot` is RAII rather than an `end()` call.
    // The levelled PCM, fed to the encoder from the staged copy; what it measured on the way
    // out is the level the file really has.
    let measured_out: std::sync::Arc<std::sync::Mutex<Option<sundayrec_core::loudness::Loudness>>> =
        Default::default();
    let feed = match (&master, &direct) {
        (Some(m), _) => Some(m.feed(measured_out.clone())),
        (None, Some(d)) => Some(d.feed()),
        (None, None) => None,
    };
    let mut render = TempRender::armed(engine, &tmp_path);
    // …and the ways out no `Drop` can catch — a force quit, a crash, a power
    // cut — are covered by writing the path down FIRST (F2-4b). The startup
    // sweep's folder scan only reaches the save folder and the library's
    // folders; a hand-picked export folder, or the folder of a file opened
    // from outside the library, is reached through this row and nothing else.
    engine.journal_render_temp(&tmp_path).await;
    let mut result = run_export_ffmpeg(
        engine,
        &build_args(want_hw),
        total_sec,
        timeout_ms,
        on_progress,
        EXPORT_PHASE_ENCODING,
        span,
        feed.as_ref(),
    )
    .await;
    // A hardware render that ffmpeg refused (no VideoToolbox session free, an
    // unsupported pixel format, HEVC on an older media engine) is retried ONCE in
    // software. The user only asked for "faster"; they must not lose the export
    // over it. A user cancel or the kill-timer is NOT an encoder failure — a
    // retry would ignore the cancel, or spend the timeout budget twice.
    let hard_abort = is_hard_abort(&result);
    if !hard_abort && sundayrec_core::editor::should_retry_with_software(want_hw, result.is_ok()) {
        tracing::warn!(
            error = %result.as_ref().err().map(|e| e.to_string()).unwrap_or_default(),
            "VideoToolbox export failed — retrying with the software encoder"
        );
        result = run_export_ffmpeg(
            engine,
            &build_args(false),
            total_sec,
            timeout_ms,
            on_progress,
            EXPORT_PHASE_ENCODING,
            span,
            feed.as_ref(),
        )
        .await;
    }
    if let Some(p) = &meta_path {
        let _ = std::fs::remove_file(p); // best-effort temp cleanup
    }
    if copy.is_some() && !is_hard_abort(&result) {
        // A copy ffmpeg refused is redone as a re-encode (`export_inner`). So is one whose
        // picture and sound came out different lengths: the intervals are the same list, so
        // a difference means the copy did something this plan did not foresee.
        let mismatch = if result.is_ok() {
            match stream_durations(&tmp_path).await {
                Some((v, a)) if (v - a).abs() > COPY_LENGTH_TOLERANCE_SECS => Some((v, a)),
                _ => None,
            }
        } else {
            None
        };
        if result.is_err() || mismatch.is_some() {
            tracing::warn!(
                error = %result.as_ref().err().map(|e| e.to_string()).unwrap_or_default(),
                mismatch = ?mismatch,
                "the copied video export is not usable — redoing it as a re-encode"
            );
            return Err(AppError::Recording(COPY_FALLBACK.into()));
        }
    }
    result?;
    if !Path::new(&tmp_path).exists() {
        return Err(AppError::Recording("export produced no output file".into()));
    }

    // 7. THE FINISHING MOVE (F2-4). ffmpeg has exited zero and closed the
    //    container, so — and only now — the render is a file worth a name.
    //
    //    Picking the collision-free name HERE rather than before the spawn also
    //    closes the TOCTOU window the old code had: it chose `_redigert`,
    //    rendered for twenty minutes, and wrote over whatever had appeared at
    //    that path in the meantime. The gap between "this name is free" and
    //    "this name is taken by us" is now a single `rename`.
    let out_path = collision_free_path(&out_dir, &out_stem, fmt, |c| Path::new(c).exists());
    std::fs::rename(&tmp_path, &out_path).map_err(|e| {
        // The temp is still ours to clean up — `render` is still armed, and its
        // Drop runs on the way out of this `?`.
        tracing::warn!(error = %e, "export: could not put the finished render in place");
        AppError::Recording(format!("export rename: {e}"))
    })?;
    // Delivered. Nothing left for the guard to reap.
    render.delivered();
    // What actually happened to the level: the loudness of the PCM the encoder was handed,
    // metered on its way out. `None` without a preset, for a silent recording, and when the
    // feed did not report — "we did not measure it" must not render as "it hit the target".
    let loudness = master.as_ref().filter(|m| m.levelled).and_then(|m| {
        let achieved = measured_out
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .filter(|l| l.integrated_lufs.is_finite())?
            .integrated_lufs;
        let peak_limited = m.target_lufs - achieved > sundayrec_core::loudness::SHORTFALL_REPORT_LU;
        tracing::info!(
            achieved_lufs = achieved,
            target_lufs = m.target_lufs,
            peak_limited,
            limiter = m.plan.limiter.is_some(),
            "mastered export levelled"
        );
        Some(EditorExportLoudness {
            achieved_lufs: achieved,
            target_lufs: m.target_lufs,
            peak_limited,
        })
    });
    // The file is only real once ffmpeg has exited and the container is closed,
    // so 100 % is reported here rather than from the -progress stream.
    on_progress(100.0, EXPORT_PHASE_ENCODING);
    Ok(EditorExportResult {
        output_path: out_path,
        loudness,
        reveal_token: None,
    })
}

/// Stop the export here if the user has pressed Avbryt, with the SAME bare
/// `cancelled` code a killed child produces — the renderer's
/// `describeExportError` and the hardware-retry guard both match on it, so a
/// gap-cancel must be indistinguishable from a mid-render one.
#[cfg(feature = "editor")]
pub(super) fn bail_if_cancelled(engine: &ExportEngine) -> AppResult<()> {
    if engine.is_cancelled() {
        return Err(AppError::Recording("cancelled".into()));
    }
    Ok(())
}

/// Whether an export failure is the user's own cancel or the kill-timer —
/// either one MUST skip the software retry: retrying a cancelled render
/// ignores the cancel, and retrying after a timeout spends the whole time
/// budget twice. [`bail_if_cancelled`] (above) and `run_export_ffmpeg`'s own
/// two arms all produce ONE bare code, always, with nothing appended —
/// matching it EXACTLY, not a substring of the rendered `Display` string,
/// means the OTHER failure arm (up to 500 characters of raw ffmpeg stderr)
/// can never masquerade as a cancel/timeout just because those words happen
/// to appear in some unrelated ffmpeg complaint (a network hiccup that says
/// "timeout", a codec that says "operation cancelled").
#[cfg(feature = "editor")]
pub(super) fn is_hard_abort(result: &AppResult<String>) -> bool {
    matches!(result, Err(AppError::Recording(msg)) if {
        let m = msg.as_str();
        m == "cancelled" || m == "timeout"
    })
}

/// The export STALL budget in milliseconds: how long a pass may go without its
/// output time advancing before it is killed as wedged (see
/// [`pump_export_progress`]). Not a wall-clock cap on the render — that was
/// 0.6× the content length, which killed a slow machine's heavy video encode
/// half-way while it was making steady progress.
///
/// `SUNDAYREC_EXPORT_TIMEOUT_MS_OVERRIDE` names a different budget.
///
/// The override exists for the real-ffmpeg smoke test, which has to prove the
/// timeout path actually kills the child — waiting out the 10-minute budget to
/// learn that is not a test anyone runs. Never set in production.
#[cfg(feature = "editor")]
pub(super) fn export_stall_ms() -> u64 {
    std::env::var("SUNDAYREC_EXPORT_TIMEOUT_MS_OVERRIDE")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|ms| *ms > 0)
        .unwrap_or(sundayrec_core::editor::EXPORT_STALL_MS)
}

/// How a progress pump ended.
#[cfg(feature = "editor")]
#[derive(Debug, PartialEq, Eq)]
pub(super) enum PumpEnd {
    /// The stream closed (ffmpeg exited or closed stdout).
    Eof,
    /// No forward progress within the stall budget.
    Stalled,
}

/// Read ffmpeg's `-progress` stream, reporting percentages, until it closes or
/// stalls. "Stalled" means the OUTPUT TIME has not advanced for `stall` — not
/// that the pass has run long. A render that is slow but moving is never killed;
/// one that is wedged (or that keeps printing `N/A`) is.
#[cfg(feature = "editor")]
pub(super) async fn pump_export_progress<R, F>(
    out: &mut R,
    stall: std::time::Duration,
    total_sec: f64,
    span: (f32, f32),
    phase: &str,
    on_progress: &F,
) -> PumpEnd
where
    R: tokio::io::AsyncRead + Unpin,
    F: Fn(f32, &str),
{
    use sundayrec_core::mastering::parse_progress_time;
    use tokio::io::AsyncReadExt;

    let mut buf = String::new();
    let mut chunk = [0u8; 4096];
    let mut last_pct = 0.0f32;
    let mut best_time = f64::NEG_INFINITY;
    let mut last_advance = std::time::Instant::now();
    loop {
        let remaining = stall.saturating_sub(last_advance.elapsed());
        if remaining.is_zero() {
            return PumpEnd::Stalled;
        }
        match tokio::time::timeout(remaining, out.read(&mut chunk)).await {
            Err(_elapsed) => return PumpEnd::Stalled,
            Ok(Ok(0)) | Ok(Err(_)) => return PumpEnd::Eof,
            Ok(Ok(n)) => buf.push_str(&String::from_utf8_lossy(&chunk[..n])),
        }
        // Consume COMPLETE lines only, leaving any partial tail for the
        // next read. Re-scanning an accumulating buffer (what the
        // mastering loop does) always re-reports the FIRST out_time in
        // it, which freezes the bar for the first ~30 ticks.
        while let Some(nl) = buf.find('\n') {
            let line: String = buf.drain(..=nl).collect();
            let Some(cur) = parse_progress_time(&line) else {
                continue;
            };
            if cur > best_time {
                best_time = cur;
                last_advance = std::time::Instant::now();
            }
            if total_sec <= 0.0 {
                continue;
            }
            // This pass's fraction, mapped onto its slice of the bar.
            // The final slice stops at 99: the output isn't usable until
            // ffmpeg exits and the container is finalised, so 100
            // belongs to the caller.
            let frac = (cur / total_sec).clamp(0.0, 1.0) as f32;
            let pct = (span.0 + frac * (span.1 - span.0)).clamp(0.0, 99.0);
            if pct > last_pct {
                last_pct = pct;
                on_progress(pct, phase);
            }
        }
    }
}

/// Spawn one export ffmpeg pass, stream its `-progress` to `on_progress`, and
/// wait for it under the kill-timer. The live child is parked in `engine` so
/// [`cancel_export`] can reach it. Returns the tail of ffmpeg's stderr — which
/// is where a failure's message lives.
///
/// `phase` labels the ticks; `span` maps this pass's 0–100 % onto its slice of
/// the overall bar, so a two-pass mastered export reads 0→50 (measuring) then
/// 50→99 (encoding) instead of running 0→99 twice.
///
/// Errors carry the same bare codes the renderer's `describeExportError` maps:
/// `"timeout"` when the kill-timer fired, `"cancelled"` when the user aborted.
#[cfg(feature = "editor")]
#[allow(clippy::too_many_arguments)] // one spawn, every pass a different fact
async fn run_export_ffmpeg<F>(
    engine: &ExportEngine,
    args: &[String],
    total_sec: f64,
    timeout_ms: u64,
    on_progress: &F,
    phase: &str,
    span: (f32, f32),
    feed: Option<&pcm::Feed>,
) -> AppResult<String>
where
    F: Fn(f32, &str),
{
    // The one gate every export pass goes through: never spawn a render the
    // user has already cancelled (pass 2 after a cancel during the pass-1 parse,
    // or the software retry after a cancel during the hardware attempt).
    bail_if_cancelled(engine)?;

    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let mut child = crate::util::hidden_command(crate::media::ffmpeg::ffmpeg_path())
        .args(&arg_refs)
        // A mastered export pipes the levelled PCM in on stdin (`feed`); everything else
        // has no use for it.
        .stdin(if feed.is_some() {
            std::process::Stdio::piped()
        } else {
            std::process::Stdio::null()
        })
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| AppError::Recording(format!("export spawn: {e}")))?;

    let mut stdout = child.stdout.take();
    let stderr_task = spawn_stderr_tail(child.stderr.take());
    // The feeder: reads the staged PCM, applies gain + limiter and writes the encoder's stdin on
    // a blocking thread, concurrently with the progress pump below. Dropping the writer at the
    // end closes the pipe, which is how ffmpeg learns the audio has ended.
    let feed_abort = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let feeder = match (feed, child.stdin.take()) {
        (Some(feed), Some(stdin)) => {
            let (feed, abort) = (feed.clone(), feed_abort.clone());
            let rt = tokio::runtime::Handle::current();
            Some(tokio::task::spawn_blocking(move || {
                let mut w = std::io::BufWriter::with_capacity(
                    1 << 20,
                    pcm::PipeWriter { rt, inner: stdin },
                );
                let r = feed(&mut w, &abort);
                // A BufWriter's drop swallows a failed flush; say so.
                r.and_then(|()| std::io::Write::flush(&mut w))
            }))
        }
        _ => None,
    };
    engine.hold(child);
    // Lost-cancel guard: a cancel that landed between the check above and this
    // hold found an EMPTY slot, killed nothing, and would otherwise let the
    // render it was aimed at run to completion. The child is reachable now.
    if engine.is_cancelled()
        && let Some(mut c) = engine.take()
    {
        let _ = c.kill().await;
    }

    // Read-then-wait under the STALL timer: if ffmpeg wedges, the stdout read
    // never returns EOF, so timing only the `wait()` would hang. Progress resets
    // the timer; see [`pump_export_progress`].
    let stall = std::time::Duration::from_millis(timeout_ms);
    let waited: Result<AppResult<std::process::ExitStatus>, ()> = async {
        if let Some(mut out) = stdout.take()
            && pump_export_progress(&mut out, stall, total_sec, span, phase, on_progress).await
                == PumpEnd::Stalled
        {
            return Err(());
        }
        // Reclaim the child to await its exit. Gone = a cancel took it. After
        // EOF an exit is imminent; a child that holds on is wedged too.
        match engine.take() {
            Some(mut c) => match tokio::time::timeout(stall, c.wait()).await {
                Ok(r) => Ok(r.map_err(|e| AppError::Recording(format!("export wait: {e}")))),
                Err(_elapsed) => {
                    let _ = c.kill().await;
                    Err(())
                }
            },
            None => Ok(Err(AppError::Recording("cancelled".into()))),
        }
    }
    .await;

    // The pump is over (EOF or stall): whatever the feeder still holds is moot.
    feed_abort.store(true, std::sync::atomic::Ordering::Relaxed);
    let status = match waited {
        Ok(r) => r?,
        Err(()) => {
            // Kill the child ourselves so no ffmpeg outlives the abandoned
            // export (`kill()` also reaps it — no zombie).
            if let Some(mut c) = engine.take() {
                let _ = c.kill().await;
            }
            let tail = stderr_task.await.unwrap_or_default();
            tracing::warn!(stall_ms = timeout_ms, tail = %tail, "export made no progress within its stall budget");
            // The renderer maps the bare code to a friendly Norwegian sentence.
            return Err(AppError::Recording("timeout".into()));
        }
    };
    let tail = stderr_task.await.unwrap_or_default();
    if !status.success() {
        return Err(ffmpeg_exit_error(&tail));
    }
    // ffmpeg is happy; was the feeder? (A failed feeder next to a failed ffmpeg is the
    // ffmpeg error, above: it is the cause, the broken pipe the symptom.)
    if let Some(feeder) = feeder {
        match feeder.await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => return Err(AppError::Recording(format!("export feed: {e}"))),
            Err(e) => return Err(AppError::Recording(format!("export feed: {e}"))),
        }
    }
    Ok(tail)
}

/// Drain ffmpeg's stderr on its own task and keep only the tail. A piped stream nobody reads
/// fills the ~64 KB kernel buffer and then BLOCKS ffmpeg on write — the same self-throttling that
/// cost the recorder 15–56 % of its samples (2026-07-31). The tail is what an ffmpeg failure
/// message lives in.
#[cfg(feature = "editor")]
pub(super) fn spawn_stderr_tail(
    stderr: Option<tokio::process::ChildStderr>,
) -> tokio::task::JoinHandle<String> {
    use tokio::io::AsyncReadExt;
    tokio::spawn(async move {
        let mut tail = String::new();
        if let Some(mut err) = stderr {
            let mut chunk = [0u8; 4096];
            while let Ok(n) = err.read(&mut chunk).await {
                if n == 0 {
                    break;
                }
                tail.push_str(&String::from_utf8_lossy(&chunk[..n]));
                // Trim on CHARACTER boundaries — ffmpeg echoes the file path, and
                // a Norwegian folder name would panic a byte slice.
                let chars = tail.chars().count();
                if chars > 4000 {
                    tail = tail.chars().skip(chars - 2000).collect();
                }
            }
        }
        tail
    })
}

/// The error for an ffmpeg that exited non-zero, from the tail of its stderr.
#[cfg(feature = "editor")]
pub(super) fn ffmpeg_exit_error(tail: &str) -> AppError {
    let short: String = tail.chars().rev().take(500).collect::<String>();
    let short: String = short.chars().rev().collect();
    // A full disk is the one ffmpeg failure with an ACTIONABLE answer — classified from the SAME
    // pattern list the recorder already matches ffmpeg's stderr against
    // (`sundayrec_core::errors`), so "no space left"/"disk quota exceeded"/… map here exactly as
    // they do mid-recording. Anything else stays the plain "ffmpeg failed" the renderer's
    // `exportErrorKey` deliberately does not recognise — an unclassified failure gets the
    // shell's OWN general sentence, not a guess dressed up as a diagnosis.
    use sundayrec_core::errors::{RecordingErrorCode, classify_recording_error};
    let disk_full = classify_recording_error(&short) == RecordingErrorCode::DiskFull;
    tracing::warn!(disk_full, tail = %short, "export: ffmpeg exited non-zero");
    if disk_full {
        return AppError::Recording(format!("disk_full: {short}"));
    }
    AppError::Recording(format!("ffmpeg failed: {short}"))
}

/// The first video stream's pixel dimensions, or `None` when ffprobe can't say.
/// Only the hardware (VideoToolbox) export path calls this — it targets a
/// bitrate rather than a CRF, and the sensible bitrate follows the resolution.
#[cfg(feature = "editor")]
async fn probe_video_size(input_path: &str) -> Option<(u32, u32)> {
    use sundayrec_core::editor::{ffprobe_video_size_args, parse_video_size};

    let args = ffprobe_video_size_args(input_path);
    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let output = crate::util::hidden_command(crate::media::ffmpeg::ffprobe_path())
        .args(&arg_refs)
        .output()
        .await
        .ok()?;
    parse_video_size(&String::from_utf8_lossy(&output.stdout))
}
