//! Per-deliverable finalisation — stitch a deliverable's fragments (and the
//! pre-roll clip, for the first deliverable) into ONE lossless file (Fase 3.3a).
//!
//! This is the I/O shell over the pure concat decisions in
//! [`sundayrec_core::recorder`] ([`concat_needed`], [`concat_inputs`],
//! [`build_concat_list`], [`build_concat_args`], [`escape_concat_path`]). It is a
//! faithful port of the Electron `mergeSegments` + pre-roll-concat path:
//!
//!   1. drop fragment paths that don't exist on disk
//!      ([`existing_concat_fragments`] — a failed respawn leaves a phantom `_rN`
//!      behind, and the demuxer would silently TRUNCATE the merge there),
//!   2. ask the core whether a concat is even needed (a single fragment with no
//!      pre-roll is already the finished file → return it untouched),
//!   3. write the concat-demuxer list to a temp `.txt` next to the primary file,
//!   4. run ffmpeg `-f concat -safe 0 -i list -c copy -y tmp` under a 15-minute
//!      watchdog (a concat-copy of even a very long service is fast; anything
//!      longer means ffmpeg is hung),
//!   5. atomically replace the deliverable's primary file with the muxed temp,
//!   6. delete the now-merged fragment files (`fragments[1..]`) + the list,
//!   7. DELIVER: encode/remux the merged capture into the user's chosen format
//!      ([`DeliverySpec`]), then drop the capture.
//!
//! A NATIVE video session (C3a, [`DeliveryMode::MuxAudioVideo`]) adds a step 0
//! and changes step 7: before the WAVs are merged, the MKV beside each WAV
//! fragment is joined into `<primary>.mkv`, each declared as long as its WAV
//! (`sundayrec_core::video_track::video_concat_plan` — a short or missing MKV
//! never pulls the later picture ahead of the sound); delivery then muxes the
//! WAV and the MKV into the mp4 (video `-c copy`, audio AAC).
//!
//! ## Codec matching — why the stitch is a lossless `-c copy`
//!
//! The capture format is decoupled from the delivery format: audio captures to
//! lossless PCM **WAV**, video to **Matroska** — every fragment of one
//! deliverable comes from the same capture spec (the engine pins the negotiated
//! sample rate across a deliverable's reconnects, and starts a NEW deliverable if
//! the device comes back at a different rate), so all fragments share one format
//! and the concat demuxer's `-c copy` is a true stream-copy. The pre-roll clip is
//! harvested in the same PCM WAV format and checked for copy-compatibility
//! ([`wav_prepend_compatible`]) before it is prepended. The user's actual codec
//! (mp3/m4a/flac/…, or the mp4/mov remux for video) is applied ONCE, in the final
//! delivery step — see [`DeliverySpec`] for why the encode is deferred to here.
//!
//! ## ⚠️ HARDWARE-UNVERIFIED (process side)
//!
//! Every argument/path decision is pure and unit-tested in core. The ffmpeg
//! concat run + the atomic file replace touch the filesystem and spawn a process;
//! they are NOT exercised by the test suite and must be smoke-tested on a rig.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use sundayrec_core::capture::audio_encode_args;
use sundayrec_core::recorder::{
    Deliverable, build_concat_args, build_concat_list, concat_inputs, concat_needed,
    existing_concat_fragments, is_plausible_output,
};
use sundayrec_core::recovery::DeliveryMode;

use crate::error::{AppError, AppResult};
use crate::media::ffmpeg::{ffmpeg_path, ffprobe_path};

/// How to DELIVER a finalised deliverable in the decoupled-capture path: after the
/// capture fragments are concat-stitched, turn the merged capture into the user's
/// chosen format at `delivery_path` — ENCODING a WAV audio capture
/// ([`DeliveryMode::AudioEncode`]) or STREAM-COPYING an MKV video capture into
/// mp4/mov ([`DeliveryMode::RemuxCopy`], `-c copy`, seconds even for hours).
///
/// WHY the two-step (capture → deliver): the capturing ffmpeg writes a
/// crash-tolerant, back-pressure-free format — lossless PCM for audio (a real-time
/// lossy encoder can never fall behind and push avfoundation into dropping samples:
/// the "hakkete" bug) and Matroska for video (playable even after a crash, unlike a
/// moov-less mp4; also removes the `+faststart` whole-file rewrite from capture
/// stop). The encode/remux is deferred here, where it can no longer harm the
/// capture. Passing `None` to [`finalize_deliverable`] keeps the LEGACY path — the
/// fragments already ARE the delivery file, so no transcode happens.
#[derive(Debug, Clone)]
pub(crate) struct DeliverySpec {
    /// Where the transcoded delivery file lands (the user-visible recording).
    pub delivery_path: String,
    /// Delivery container extension (`mp3`/`wav`/`flac`/`m4a`; `mp4`/`mov` for
    /// remux), driving the codec via [`audio_encode_args`] in AudioEncode mode.
    pub ext: String,
    /// Output channel count (1 mono / 2 stereo). Unused by RemuxCopy.
    pub channels: u8,
    /// Forced output sample rate, or `None` to keep the captured native rate.
    /// `AudioEncode` runs this through [`sundayrec_core::editor::output_sample_rate`]
    /// before it reaches `-ar`, so a lossy target (mp3/aac/…) is capped even when
    /// this is a raw 96 kHz+ capture rate; lossless targets are unaffected.
    /// Unused by RemuxCopy.
    pub sample_rate: Option<u32>,
    /// Output bitrate (kbps) for lossy codecs; ignored by PCM/FLAC and RemuxCopy.
    pub bitrate_kbps: u32,
    /// Encode (audio) or stream-copy (video).
    pub mode: DeliveryMode,
    /// RemuxCopy only: tag the video stream `hvc1` (HEVC in mp4/mov — Apple
    /// players reject the default `hev1`).
    pub hvc1_tag: bool,
    /// MuxAudioVideo only: leave the merged WAV on disk after the mp4 is
    /// delivered, for the caller to deliver as the separate audio file
    /// (`keep_separate_audio` — from the lossless capture, not re-extracted
    /// from the AAC) and then remove. Not persisted: a recovery delivers the
    /// mp4 only.
    pub keep_audio_capture: bool,
}

impl DeliverySpec {
    /// Build the spec for ONE capture primary from the session's persisted
    /// [`AudioEncodeManifest`] — the manifest's own fields plus the delivery path
    /// derived from the capture stem (which carries any `_partN` split suffix).
    ///
    /// The single place a manifest becomes a finalise spec. It has two callers —
    /// the live stop (`engine::finalize_one`) and the next-launch crash recovery
    /// (`recovery::recover_session`) — and they MUST agree: a recording finalised by one and a recording finalised by
    /// another are the same recording, one of them just went through a crash.
    pub(crate) fn from_manifest(
        enc: &sundayrec_core::recovery::AudioEncodeManifest,
        capture_primary: &str,
    ) -> Self {
        Self {
            delivery_path: sundayrec_core::recovery::delivery_path_for(
                capture_primary,
                &enc.delivery_dir,
                &enc.ext,
            ),
            ext: enc.ext.clone(),
            channels: enc.channels,
            sample_rate: enc.sample_rate,
            bitrate_kbps: enc.bitrate_kbps,
            mode: enc.mode,
            hvc1_tag: enc.hvc1_tag,
            keep_audio_capture: false,
        }
    }
}

/// Hard limit on the concat-copy ffmpeg run (and, reusing the same bound, on the
/// delivery encode/remux). A stream-copy of even a multi-hour service is fast and
/// a long service's WAV→mp3 encode is minutes at worst; anything past this means
/// ffmpeg is wedged. Ports the Electron `mergeSegments` 15-minute watchdog.
///
/// `pub(crate)` so [`sundayrec_core::timeouts::RecorderTimeouts::STOP_ABORT_BACKSTOP_MS`]
/// — the post-stop supervisor abort that must never fire mid-delivery — can be
/// asserted against the real value it is derived from.
pub(crate) const CONCAT_WATCHDOG: Duration = Duration::from_secs(15 * 60);

/// `true` on Windows — selects the concat-path escaping (`\` → `/`) and the
/// copy+unlink atomic replace (vs POSIX rename).
fn is_windows() -> bool {
    cfg!(target_os = "windows")
}

/// Finalise ONE deliverable: stitch its fragments (pre-roll first, when supplied)
/// into the deliverable's primary file and return the final path.
///
/// When [`concat_needed`] is false (a single fragment, no pre-roll) the primary
/// file is already the finished deliverable and is returned untouched — no ffmpeg
/// is spawned. Otherwise the fragments (and `preroll_clip_path`, if any) are
/// concatenated losslessly, the result atomically replaces `primary_path`, and
/// the merged fragment files + the temp list are deleted.
///
/// `preroll_clip_path` MUST be `Some` only for the FIRST deliverable of a session
/// (the engine owns that decision); it is prepended as the first concat input.
///
/// On a concat failure the original fragment files are LEFT ON DISK (so no audio
/// is lost) and an error is returned — the caller logs it and still keeps the
/// primary as the history file.
///
/// ⚠️ HARDWARE-UNVERIFIED — spawns ffmpeg + touches the filesystem.
#[cfg(test)]
pub(crate) async fn finalize_deliverable(
    deliverable: &Deliverable,
    preroll_clip_path: Option<&str>,
    delivery: Option<&DeliverySpec>,
) -> AppResult<String> {
    finalize_deliverable_noted(deliverable, preroll_clip_path, delivery)
        .await
        .map(|f| f.path)
}

/// What a finished deliverable is, and what the caller should say about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Finished {
    /// The file the recording ended up in (what the history row points at).
    pub path: String,
    /// The recording has SOUND but the picture could not be put in it: the video
    /// was not readable (M3R #11). The delivery is the mp4 with sound only, and
    /// the video file is kept beside it ([`park_unplayed_video`]). The caller
    /// tells the person; nothing here can.
    pub video_dropped: bool,
    /// How much pre-roll the file really begins with (ms). 0 when there was no
    /// clip, or when it had to be left out.
    pub preroll_ms: u64,
}

/// [`finalize_deliverable`] with the notes the caller says out loud.
pub(crate) async fn finalize_deliverable_noted(
    deliverable: &Deliverable,
    preroll_clip_path: Option<&str>,
    delivery: Option<&DeliverySpec>,
) -> AppResult<Finished> {
    let primary = deliverable.primary_path.clone();

    // M3R #10: a crash between the delivered mp4 and the removal of the WAV
    // leaves a capture whose delivery is already in the folder. Delivering it
    // again would make a second, sound-only mp4 and a second history row.
    if let Some(spec) = delivery.filter(|d| d.mode == DeliveryMode::MuxAudioVideo)
        && let Some(done) = already_delivered(&primary).await
    {
        tracing::info!(
            capture = %primary,
            delivery = %done,
            "recorder: this capture was already delivered — not delivering it again"
        );
        if !spec.keep_audio_capture {
            remove_capture(&primary).await;
        }
        return Ok(Finished {
            path: done,
            video_dropped: false,
            preroll_ms: 0,
        });
    }

    // A part whose FIRST file never got a byte (the device was gone when a split
    // opened it) but whose reconnect did: the oldest file with sound takes the
    // primary's place. The primary is the join's target and what the delivery is
    // named after, so without it the whole part would fail to deliver.
    adopt_first_fragment(&deliverable.fragments).await;

    // Pre-roll existence guard: a stale/missing/empty clip path must NOT take the
    // whole recording down with a failed concat. Drop it and fall back to no
    // pre-roll (the recording itself is untouched).
    let preroll = match preroll_clip_path {
        Some(p) if output_exists_nonempty(Path::new(p)).await => Some(p),
        Some(p) => {
            tracing::warn!(clip = %p, "concat: pre-roll clip missing/empty — finalising without it");
            None
        }
        None => None,
    };
    // Format guard: the pre-roll clip is `-c copy`-prepended, which is only
    // valid when clip and capture are the SAME s16 PCM WAV (rate + channels).
    // The native engine records at the device's negotiated rate, which can
    // differ from the clip's — a mismatched prepend would corrupt the WHOLE
    // deliverable, so the clip is dropped (warn) and the recording survives.
    let preroll = match preroll {
        Some(p) if wav_prepend_compatible(Path::new(p), Path::new(&primary)).await => Some(p),
        Some(p) => {
            tracing::warn!(
                clip = %p,
                "concat: pre-roll clip format differs from the capture — finalising without it"
            );
            None
        }
        None => None,
    };

    // Phantom-fragment guard: a `_rN` path joins the deliverable when a reconnect
    // is DECIDED, not when its respawn succeeds — so a failed respawn (or a
    // capture aborted before writing a byte) leaves a path with no file.
    //
    // This is SILENT DATA LOSS, not a loud failure: the concat demuxer logs
    // "Impossible to open", stops demuxing at that entry, and STILL EXITS 0. The
    // truncated merge then passes the validity gate, atomically replaces the
    // primary, and the real fragments after the phantom are deleted as "merged".
    // A 90-minute service can finish 2 minutes long and look successful.
    // Filter by existence, exactly like the crash-recovery twin does
    // (`recovery::recoverable_deliverables`).
    let fragments = {
        // Probe once (async), then hand the pure filter a plain set predicate.
        let mut present: std::collections::HashSet<&str> = std::collections::HashSet::new();
        for f in &deliverable.fragments {
            if tokio::fs::metadata(f).await.is_ok() {
                present.insert(f.as_str());
            }
        }
        for f in deliverable.fragments.iter().skip(1) {
            if !present.contains(f.as_str()) {
                tracing::warn!(
                    fragment = %f,
                    deliverable = %primary,
                    "concat: fragment file does not exist — dropped from the concat list"
                );
            }
        }
        existing_concat_fragments(&deliverable.fragments, |p| present.contains(p))
    };

    // Measured, not taken from the clip's own figure: this is what the file holds.
    let preroll_secs = match preroll {
        Some(p) => wav_secs(Path::new(p)).await.unwrap_or(0.0),
        None => 0.0,
    };
    let preroll_ms = (preroll_secs * 1000.0).round() as u64;

    // ── Step 0 (native video, C3a): join the video fragments ─────────────────────
    // Before the audio merge deletes the WAV fragments: their lengths are what
    // each MKV is declared as (see `video_concat_plan`), so a short or missing
    // MKV can never pull the later video ahead of the sound.
    //
    // A video that cannot be joined (an unreadable MKV, M3R #11) must not stop
    // the delivery: the sound is the recording. The video is left out of the mux
    // and its files are kept beside the delivery afterwards.
    let mut video_dropped = false;
    let mut use_video = false;
    // Video files the join left out because ffmpeg cannot read them.
    let mut unreadable: Vec<PathBuf> = Vec::new();
    // The whole picture is missing from the delivery (the join failed, or the mux
    // had to leave it out): every video file is kept.
    let mut picture_lost = false;
    let video_lead_secs = if delivery.is_some_and(|d| d.mode == DeliveryMode::MuxAudioVideo) {
        match merge_video_fragments(&fragments, &primary).await {
            Ok(join) => {
                use_video = true;
                if !join.unreadable.is_empty() {
                    tracing::error!(
                        capture = %primary,
                        files = join.unreadable.len(),
                        "recorder: video fragments could not be read — the picture is incomplete"
                    );
                    video_dropped = true;
                    unreadable = join.unreadable;
                }
                preroll_secs + join.lead_secs
            }
            Err(e) => {
                tracing::error!(
                    capture = %primary,
                    "recorder: the video could not be joined — delivering the sound alone: {e}"
                );
                video_dropped = true;
                picture_lost = true;
                0.0
            }
        }
    } else {
        0.0
    };

    // ── Step 1: produce the merged capture file at `primary` ─────────────────────
    // When a concat is needed (multiple fragments or a pre-roll to prepend) we
    // stitch them losslessly (`-c copy`) into `primary`; otherwise the single
    // fragment already IS `primary`. In the decoupled-audio path these are WAV
    // capture files; in the legacy/video path they are the delivery container.
    if concat_needed(&fragments, preroll.is_some()) {
        let inputs = concat_inputs(&fragments, preroll);
        let primary_path = PathBuf::from(&primary);
        let (list_path, tmp_path) = scratch_paths(&primary_path);

        // 1a. Write the concat-demuxer list.
        let list_body = build_concat_list(&inputs, is_windows());
        tokio::fs::write(&list_path, list_body.as_bytes())
            .await
            .map_err(|e| {
                AppError::Recording(format!(
                    "concat: failed to write list {}: {e}",
                    list_path.display()
                ))
            })?;

        // 1b. Run ffmpeg concat (-c copy) under the watchdog.
        let args = build_concat_args(&list_path.to_string_lossy(), &tmp_path.to_string_lossy());
        let run = run_concat(&args).await;
        if let Err(e) = run {
            // Leave the fragments on disk; only the (incomplete) temp + list are litter.
            let _ = tokio::fs::remove_file(&tmp_path).await;
            let _ = tokio::fs::remove_file(&list_path).await;
            return Err(e);
        }

        // 1c. VALIDATE the muxed temp BEFORE it can replace the primary. A 0-byte /
        //     header-only / silently-skipped concat must never overwrite a good
        //     recording — keep the primary + fragments on disk and surface the error.
        if !output_is_valid(&tmp_path).await {
            let _ = tokio::fs::remove_file(&tmp_path).await;
            let _ = tokio::fs::remove_file(&list_path).await;
            return Err(AppError::Recording(format!(
                "concat: produced an invalid/zero-byte output for {primary}; kept the primary + fragments"
            )));
        }

        // 1d. Make the muxed temp durable BEFORE the rename and before the
        //     fragments (the only other copy of the audio) are deleted: a power cut
        //     after the rename must not leave a delivery whose data blocks were
        //     never written back. A failed sync keeps the primary + fragments.
        if let Err(e) = sync_file_and_dir(&tmp_path).await {
            let _ = tokio::fs::remove_file(&tmp_path).await;
            let _ = tokio::fs::remove_file(&list_path).await;
            return Err(AppError::Recording(format!(
                "concat: could not flush the merged file to disk for {primary}: {e}; kept the primary + fragments"
            )));
        }
        atomic_replace(&tmp_path, &primary_path).await?;

        // 1e. Delete the now-merged fragment files (fragments[1..]) + the list.
        //     `fragments[0]` == primary_path, which now holds the merged result.
        for frag in fragments.iter().skip(1) {
            let _ = tokio::fs::remove_file(frag).await;
        }
        let _ = tokio::fs::remove_file(&list_path).await;

        tracing::info!(
            inputs = inputs.len(),
            output = %primary,
            "recorder: finalised deliverable (concat -c copy)"
        );
    }

    // ── Step 2: deliver ──────────────────────────────────────────────────────────
    // Legacy (`None`): `primary` IS the finished delivery file — return it.
    // Decoupled capture (`Some`): `primary` is a WAV (audio) or MKV (video)
    // capture; encode/remux it to the user's chosen format, validate it, and drop
    // the capture file.
    match delivery {
        None => Ok(Finished {
            path: primary,
            video_dropped: false,
            preroll_ms,
        }),
        Some(spec) => {
            // NEVER overwrite a file that is already there: an earlier recording
            // (or a still-finalising one) may own `spec.delivery_path` — the path
            // was picked at plan time, before that file existed. Deliver to a free
            // sibling instead and report THAT path (callers store the returned
            // path in the history row).
            let planned = free_delivery_path(&spec.delivery_path);
            let dropped_in_mux = Arc::new(AtomicBool::new(false));
            // Encode into a temp NEXT TO the delivery and rename on success: a
            // crash (or a failed encode) mid-transcode leaves only the temp, never
            // a half-written file under the delivery's real name that the library,
            // the editor or the next recovery pass could mistake for a recording.
            let delivered = deliver_via_temp(&planned, |tmp| {
                let tmp_spec = DeliverySpec {
                    delivery_path: tmp,
                    ..spec.clone()
                };
                let primary = primary.clone();
                let dropped_in_mux = Arc::clone(&dropped_in_mux);
                async move {
                    if tmp_spec.mode == DeliveryMode::MuxAudioVideo {
                        mux_capture_to_delivery(
                            &primary,
                            video_lead_secs,
                            &tmp_spec,
                            use_video,
                            &dropped_in_mux,
                        )
                        .await
                    } else {
                        transcode_capture_to_delivery(&primary, &tmp_spec).await
                    }
                }
            })
            .await;
            let mux_dropped = dropped_in_mux.load(Ordering::Relaxed);
            let picture_lost = picture_lost || mux_dropped;
            let video_dropped = video_dropped || mux_dropped;
            let spec = &DeliverySpec {
                delivery_path: match delivered {
                    Ok(path) => path,
                    Err(e) => {
                        // Keep the capture on disk so nothing is lost to a failed
                        // delivery — WAV and MKV are both fully playable recordings
                        // in their own right.
                        tracing::error!(
                            capture = %primary,
                            delivery = %planned,
                            "recorder: delivery failed, keeping the capture file: {e}"
                        );
                        return Err(e);
                    }
                },
                ..spec.clone()
            };
            // Native video: the joined MKV is inside the mp4 now. The WAV is
            // the lossless source of the separate audio file when the caller
            // asked to keep it (it removes it itself, after).
            if spec.mode == DeliveryMode::MuxAudioVideo {
                if sync_file_and_dir(Path::new(&spec.delivery_path))
                    .await
                    .is_ok()
                {
                    if video_dropped {
                        // What is not in the mp4 is the only copy of that picture.
                        // It goes beside the delivery, never into the bin.
                        let mut mkvs: Vec<PathBuf> = unreadable.clone();
                        if picture_lost {
                            for f in fragments.iter() {
                                let m = PathBuf::from(
                                    sundayrec_core::video_track::video_fragment_path(f),
                                );
                                if !mkvs.contains(&m) {
                                    mkvs.push(m);
                                }
                            }
                        }
                        park_unplayed_video(&mkvs, &spec.delivery_path).await;
                    }
                    // M3R #10: remember that this capture is delivered BEFORE
                    // the video is removed — a crash from here on must not
                    // deliver it a second time.
                    write_delivered_marker(&primary, &spec.delivery_path, !picture_lost).await;
                    if !picture_lost {
                        let _ = tokio::fs::remove_file(
                            sundayrec_core::video_track::video_fragment_path(&primary),
                        )
                        .await;
                    }
                    let _ = tokio::fs::remove_file(lead_marker_path(&primary)).await;
                }
                if spec.keep_audio_capture {
                    tracing::info!(
                        capture = %primary,
                        delivery = %spec.delivery_path,
                        "recorder: delivered (wav + mkv → {}); the wav is kept for the separate audio file",
                        spec.ext
                    );
                    return Ok(Finished {
                        path: spec.delivery_path.clone(),
                        video_dropped,
                        preroll_ms,
                    });
                }
            }
            // The delivery file is whole — the capture is now redundant litter,
            // but only once the delivery is durable on disk (a power cut right
            // after Stop must not leave a partial MP3 and no lossless source).
            if remove_capture_once_delivery_durable(&primary, &spec.delivery_path).await {
                let _ = tokio::fs::remove_file(delivered_marker_path(&primary)).await;
            } else {
                tracing::warn!(
                    capture = %primary,
                    delivery = %spec.delivery_path,
                    "recorder: could not fsync the delivery; keeping the capture file"
                );
            }
            tracing::info!(
                capture = %primary,
                delivery = %spec.delivery_path,
                "recorder: delivered (capture → {})",
                spec.ext
            );
            Ok(Finished {
                path: spec.delivery_path.clone(),
                video_dropped,
                preroll_ms,
            })
        }
    }
}

/// Move the oldest fragment that has sound (and its video file) onto the primary's
/// path when the primary itself is missing or empty. A no-op in every ordinary
/// recording.
async fn adopt_first_fragment(fragments: &[String]) {
    use sundayrec_core::video_track::video_fragment_path;

    let Some((primary, rest)) = fragments.split_first() else {
        return;
    };
    if output_exists_nonempty(Path::new(primary)).await {
        return;
    }
    for f in rest {
        if !output_exists_nonempty(Path::new(f)).await {
            continue;
        }
        let video = video_fragment_path(f);
        if tokio::fs::metadata(&video).await.is_ok()
            && let Err(e) = tokio::fs::rename(&video, video_fragment_path(primary)).await
        {
            tracing::warn!(file = %video, "concat: could not move the video of the first fragment: {e}");
        }
        match tokio::fs::rename(f, primary).await {
            Ok(()) => {
                tracing::info!(from = %f, to = %primary, "concat: the part's first file was never recorded — using the next one")
            }
            Err(e) => tracing::warn!(from = %f, "concat: could not move the first fragment: {e}"),
        }
        return;
    }
}

/// Scratch path for an in-progress delivery: `.<stem>_deliver_tmp.<ext>` beside
/// `delivery` (same extension, so ffmpeg still picks the right muxer).
///
/// The leading dot hides it in Finder (and from a Linux file manager) while it
/// is being written, and a leftover from a crash does not sit in the save folder
/// looking like a recording; it is still on the SAME volume as `delivery`, so the
/// final `rename` stays atomic. Windows has no dot rule, so there it is visible
/// for the minutes the encode takes — ffmpeg creates the file, not us.
/// Before this the name was `<stem>_deliver_tmp.<ext>`, visible; the startup
/// sweep ([`is_delivery_tmp_name`]) still recognises that spelling.
pub(crate) fn delivery_tmp_path(delivery: &str) -> String {
    let p = Path::new(delivery);
    let dir = p.parent().unwrap_or_else(|| Path::new(""));
    let stem = p
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "recording".to_string());
    let name = match p.extension() {
        Some(e) => format!(".{stem}{DELIVERY_TMP_MARK}.{}", e.to_string_lossy()),
        None => format!(".{stem}{DELIVERY_TMP_MARK}"),
    };
    dir.join(name).to_string_lossy().into_owned()
}

/// What [`delivery_tmp_path`] puts between the stem and the extension.
const DELIVERY_TMP_MARK: &str = "_deliver_tmp";

/// Is this file name a delivery scratch file — the hidden one, or the visible
/// one earlier versions made? What the startup sweep looks for. The caller must
/// also check that the file is old: a delivery that is running right now owns one.
pub(crate) fn is_delivery_tmp_name(name: &str) -> bool {
    name.ends_with(DELIVERY_TMP_MARK) || name.contains(&format!("{DELIVERY_TMP_MARK}."))
}

/// Run `transcode` against a temp path beside `delivery_path`, validate the
/// result, and only then move it into place. Returns the path it ended up at
/// (a free sibling if something claimed `delivery_path` meanwhile — never an
/// overwrite). On ANY failure the temp is removed and `delivery_path` is untouched.
/// A temp left by an earlier crash is cleared first (ffmpeg runs with `-n`).
async fn deliver_via_temp<F, Fut>(delivery_path: &str, transcode: F) -> AppResult<String>
where
    F: FnOnce(String) -> Fut,
    Fut: std::future::Future<Output = AppResult<()>>,
{
    let tmp = delivery_tmp_path(delivery_path);
    let _ = tokio::fs::remove_file(&tmp).await;
    if let Err(e) = transcode(tmp.clone()).await {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(e);
    }
    if !output_is_valid(Path::new(&tmp)).await {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(AppError::Recording(format!(
            "concat: delivery transcode produced an invalid/zero-byte file for {delivery_path}"
        )));
    }
    let target = free_delivery_path(delivery_path);
    if let Err(e) = tokio::fs::rename(&tmp, &target).await {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(AppError::Recording(format!(
            "concat: could not move the finished delivery into place at {target}: {e}"
        )));
    }
    Ok(target)
}

/// fsync `path` and (on unix) its parent directory, so both the file's data and
/// its directory entry survive a power cut. The directory sync is skipped on
/// Windows, where a directory cannot be opened as a plain file.
async fn sync_file_and_dir(path: &Path) -> std::io::Result<()> {
    // Opened for WRITE (without truncating): on Windows FlushFileBuffers needs a
    // handle with write access and fails with ACCESS_DENIED on a read-only one.
    let f = tokio::fs::OpenOptions::new().write(true).open(path).await?;
    f.sync_all().await?;
    drop(f);
    #[cfg(unix)]
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        tokio::fs::File::open(dir).await?.sync_all().await?;
    }
    Ok(())
}

/// Delete the lossless `capture` only after `delivery` has been fsynced.
/// Returns `false` (capture kept) when the delivery could not be made durable.
async fn remove_capture_once_delivery_durable(capture: &str, delivery: &str) -> bool {
    if sync_file_and_dir(Path::new(delivery)).await.is_err() {
        return false;
    }
    let _ = tokio::fs::remove_file(capture).await;
    true
}

/// `path` if nothing exists there, else the first free `_2`, `_3`, … sibling
/// (same rule as the plan-time [`make_unique_path`](sundayrec_core::filename::make_unique_path)).
fn free_delivery_path(path: &str) -> String {
    // A path the Papirkurv remembers as a trashed recording's origin is taken too
    // (same rule as the plan-time `build_opts_in`): a recording landing there
    // would be hidden in the library as «i papirkurven» and lose its row when
    // the trash is emptied. The trash lives in the delivery folder.
    let trashed = crate::recorder::opts::trashed_origins(
        Path::new(path).parent().unwrap_or_else(|| Path::new(".")),
    );
    let free = sundayrec_core::filename::make_unique_path(path, |p| {
        Path::new(p).exists() || trashed.contains(Path::new(p))
    });
    if free != path {
        tracing::warn!(
            wanted = %path,
            chosen = %free,
            "recorder: delivery path already taken — delivering to a free sibling instead of overwriting"
        );
    }
    free
}

/// Build the one-shot delivery ffmpeg arguments for a merged capture file. Pure so
/// the argument shape is unit-tested without a process.
///
/// - `AudioEncode`: `-i <wav> <audio_encode_args> -n <delivery>` — the SAME
///   [`audio_encode_args`] seam the recorder uses, so channels / sample-rate /
///   bitrate match the recording's settings.
/// - `RemuxCopy`: `-i <mkv> -map 0 -c copy [-tag:v hvc1] [-movflags +faststart]
///   -n <delivery>` — a lossless stream copy into the delivery container (seconds
///   even for a multi-hour service). `+faststart` (progressive playback) only for
///   the ISO/QuickTime containers, mirroring the capture-args gate.
fn delivery_transcode_args(capture: &str, spec: &DeliverySpec) -> Vec<String> {
    let mut args: Vec<String> = vec![
        "-nostdin".into(),
        "-hide_banner".into(),
        "-i".into(),
        capture.to_string(),
    ];
    match spec.mode {
        DeliveryMode::AudioEncode => {
            // `spec.sample_rate` reaches here verbatim (forced, or the captured
            // native rate when known) and `audio_encode_args` forwards whatever
            // `-ar` it is given with no ceiling. The editor's export path already
            // guards this exact case (`output_sample_rate`: lossy targets snap to
            // ≤48 kHz, lossless targets pass the rate through unchanged) — reuse
            // that rule here so a 96 kHz mixer cannot deliver a 96 kHz AAC/m4a
            // file (technically valid, but disliked by real players/platforms).
            let ar = sundayrec_core::editor::output_sample_rate(&spec.ext, spec.sample_rate);
            args.extend(audio_encode_args(
                &spec.ext,
                spec.channels,
                ar,
                spec.bitrate_kbps,
            ));
        }
        // Built by `mux_capture_to_delivery` (two inputs); never reaches here.
        DeliveryMode::MuxAudioVideo => {
            args.push("-map".into());
            args.push("0".into());
            args.push("-c".into());
            args.push("copy".into());
        }
        DeliveryMode::RemuxCopy => {
            // Take every stream (video + audio) untouched.
            args.push("-map".into());
            args.push("0".into());
            args.push("-c".into());
            args.push("copy".into());
            if spec.hvc1_tag {
                // HEVC into mp4/mov must be tagged hvc1 — QuickTime/Apple players
                // reject the default hev1.
                args.push("-tag:v".into());
                args.push("hvc1".into());
            }
            if matches!(spec.ext.as_str(), "mp4" | "mov" | "m4v") {
                args.push("-movflags".into());
                args.push("+faststart".into());
            }
        }
    }
    // `-n`, never `-y`: the caller has already picked a free path, so ffmpeg
    // refusing to overwrite only ever fires on a race — and then a failed
    // delivery (capture kept) beats a silently replaced recording.
    args.push("-n".into());
    args.push(spec.delivery_path.clone());
    args
}

/// Turn a merged capture file into the delivery file (encode or remux per
/// [`DeliverySpec::mode`]), under the concat watchdog.
///
/// ⚠️ HARDWARE-UNVERIFIED — spawns ffmpeg + touches the filesystem.
async fn transcode_capture_to_delivery(capture: &str, spec: &DeliverySpec) -> AppResult<()> {
    run_concat(&delivery_transcode_args(capture, spec)).await
}

/// Native video (C3a): the WAV capture and its joined MKV into the delivery
/// mp4/mov — video stream-copied, shifted by `video_lead_secs` (the pre-roll the
/// audio got, plus any fragments at the start without video), audio to AAC.
/// No MKV at all (the encoder never started) still delivers the sound.
///
/// An MKV that is there but that ffmpeg cannot read (M3R #11: a crash that left
/// a header and nothing else) must not take the delivery down with it: the mux
/// is tried again without the picture, `dropped` is set, and the caller keeps
/// the MKV beside the delivery. Sound in an mp4 is better than a raw WAV and a
/// retry at every start that fails the same way.
/// `allow_video` is false when the join of the fragments already failed.
///
/// ⚠️ HARDWARE-UNVERIFIED — spawns ffmpeg + touches the filesystem.
async fn mux_capture_to_delivery(
    wav: &str,
    video_lead_secs: f64,
    spec: &DeliverySpec,
    allow_video: bool,
    dropped: &AtomicBool,
) -> AppResult<()> {
    let mkv = sundayrec_core::video_track::video_fragment_path(wav);
    let video =
        (allow_video && tokio::fs::metadata(&mkv).await.is_ok_and(|m| m.len() > 0)).then_some(mkv);
    if video.is_none() && allow_video {
        tracing::warn!(capture = %wav, "recorder: no video was recorded — delivering the sound alone");
    }
    let rate = read_wav_info(Path::new(wav)).await.map(|i| i.sample_rate);
    let args_for = |video: Option<&str>| {
        sundayrec_core::video_track::mux_args(
            video,
            video_lead_secs,
            wav,
            rate,
            spec.bitrate_kbps,
            &spec.ext,
            spec.hvc1_tag,
            &spec.delivery_path,
        )
    };
    let Some(video) = video else {
        return run_concat(&args_for(None)).await;
    };
    match run_concat(&args_for(Some(&video))).await {
        Ok(()) => Ok(()),
        Err(e) => {
            tracing::error!(
                capture = %wav,
                video = %video,
                "recorder: the video could not be muxed — delivering the sound alone: {e}"
            );
            // ffmpeg runs with `-n`: a half-written output would stop the retry.
            let _ = tokio::fs::remove_file(&spec.delivery_path).await;
            run_concat(&args_for(None)).await?;
            dropped.store(true, Ordering::Relaxed);
            Ok(())
        }
    }
}

/// `<capture>.delivered`: written once a video capture's delivery is durable,
/// BEFORE its MKV is removed (M3R #10). Names the delivery and says whether the
/// picture is in it (`video` or `audio`) — first line the kind, then the path.
fn delivered_marker_path(wav: &str) -> PathBuf {
    Path::new(wav).with_extension("delivered")
}

/// `<joined>.lead`: the seconds of sound before the first picture of a joined
/// MKV, kept beside it so a second try knows the lead the first one worked out
/// (M3R #9) — the joined file alone does not say it.
fn lead_marker_path(wav: &str) -> PathBuf {
    Path::new(&sundayrec_core::video_track::video_fragment_path(wav)).with_extension("lead")
}

async fn write_delivered_marker(wav: &str, delivery: &str, with_video: bool) {
    let body = format!("{}\n{delivery}", if with_video { "video" } else { "audio" });
    let marker = delivered_marker_path(wav);
    if let Err(e) = crate::util::write_atomic_async(&marker, body.as_bytes()).await {
        tracing::warn!(marker = %marker.display(), "recorder: could not write the delivered marker: {e}");
    }
}

/// The delivery an earlier pass already made for this capture, if its marker is
/// there and the file it names is whole. A marker for a file that is gone or
/// broken counts for nothing: the capture is delivered again.
async fn already_delivered(wav: &str) -> Option<String> {
    let body = tokio::fs::read_to_string(delivered_marker_path(wav))
        .await
        .ok()?;
    let (kind, path) = body.split_once('\n')?;
    if !output_is_valid(Path::new(path)).await {
        return None;
    }
    if kind == "video" {
        // The picture is inside the mp4; a leftover MKV is a crash between the
        // marker and its removal.
        let _ = tokio::fs::remove_file(sundayrec_core::video_track::video_fragment_path(wav)).await;
        let _ = tokio::fs::remove_file(lead_marker_path(wav)).await;
    }
    Some(path.to_string())
}

/// Say that a recording was delivered without its picture (M3R #11). `app` is an
/// `Option` so the recovery loop can run in tests without a Tauri runtime.
pub(crate) fn warn_video_dropped(app: Option<&tauri::AppHandle>, delivery: &str) {
    let Some(app) = app else { return };
    let short = Path::new(delivery)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(delivery)
        .to_string();
    crate::notify::warn(
        app,
        sundayrec_core::notify::BackendWarning::warn(sundayrec_core::notify::code::VIDEO_DROPPED)
            .msg("Opptaket er lagret med lyd, men bildet er ufullstendig: en videofil var ikke lesbar. Filen er beholdt ved siden av opptaket.")
            .param("file", short),
    );
}

/// Remove a capture WAV and what remembers its delivery. The caller of a
/// `keep_audio_capture` delivery uses this once the separate audio is made.
pub(crate) async fn remove_capture(wav: &str) {
    let _ = tokio::fs::remove_file(wav).await;
    let _ = tokio::fs::remove_file(delivered_marker_path(wav)).await;
}

/// Move video files that could not be played into the folder of the delivery
/// they belong to, as `<delivery>_video.mkv` (`_video_2` …), instead of leaving
/// them in the hidden capture folder for ever or deleting the only copy of the
/// picture. A file ffmpeg cannot read may still be repairable. Zero-byte files
/// are not recordings and are removed. Returns where each one went.
pub(crate) async fn park_unplayed_video(mkvs: &[PathBuf], delivery: &str) -> Vec<PathBuf> {
    let delivery = Path::new(delivery);
    let dir = delivery.parent().unwrap_or_else(|| Path::new("."));
    let stem = delivery
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "recording".into());
    park_video_into(mkvs, dir, &stem).await
}

/// [`park_unplayed_video`] with the folder and the name's stem given.
pub(crate) async fn park_video_into(mkvs: &[PathBuf], dir: &Path, stem: &str) -> Vec<PathBuf> {
    let mut moved = Vec::new();
    for mkv in mkvs {
        match tokio::fs::metadata(mkv).await {
            Ok(m) if m.len() == 0 => {
                let _ = tokio::fs::remove_file(mkv).await;
                continue;
            }
            Ok(_) => {}
            Err(_) => continue,
        }
        let n = moved.len() + 1;
        let name = if n == 1 {
            format!("{stem}_video.mkv")
        } else {
            format!("{stem}_video_{n}.mkv")
        };
        let target = PathBuf::from(free_delivery_path(&dir.join(name).to_string_lossy()));
        let result = match tokio::fs::rename(mkv, &target).await {
            Ok(()) => Ok(()),
            // Another volume: copy, make it durable, and only then let go.
            Err(_) => match tokio::fs::copy(mkv, &target).await {
                Ok(_) if sync_file_and_dir(&target).await.is_ok() => {
                    let _ = tokio::fs::remove_file(mkv).await;
                    Ok(())
                }
                Ok(_) => {
                    let _ = tokio::fs::remove_file(&target).await;
                    Err(std::io::Error::other("could not flush the copy"))
                }
                Err(e) => Err(e),
            },
        };
        match result {
            Ok(()) => {
                tracing::warn!(
                    from = %mkv.display(),
                    to = %target.display(),
                    "recorder: kept an unplayed video beside the delivery"
                );
                moved.push(target);
            }
            Err(e) => tracing::error!(
                video = %mkv.display(),
                "recorder: could not move the unplayed video out of the capture folder: {e}"
            ),
        }
    }
    moved
}

/// Can ffprobe find a video stream in `path`? Like [`output_is_valid`], a probe
/// that cannot run counts as yes: the size gate is the hard guarantee.
pub(crate) async fn video_is_readable(path: &Path) -> bool {
    if !output_exists_nonempty(path).await {
        return false;
    }
    let probe = crate::util::hidden_command(ffprobe_path())
        .args([
            "-v",
            "error",
            "-select_streams",
            "v",
            "-show_entries",
            "stream=codec_type",
            "-of",
            "csv=p=0",
        ])
        .arg(path)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .output();
    match tokio::time::timeout(Duration::from_secs(15), probe).await {
        Ok(Ok(out)) if out.status.success() => {
            String::from_utf8_lossy(&out.stdout).contains("video")
        }
        Ok(Ok(_)) => false,
        _ => true,
    }
}

/// Seconds of audio in a PCM WAV: the bytes after its `data` chunk header over
/// the frame size. Works for a growing or killed capture (the size fields are
/// not trusted, the file length is).
pub(crate) async fn wav_secs(path: &Path) -> Option<f64> {
    use tokio::io::AsyncReadExt;
    let mut f = tokio::fs::File::open(path).await.ok()?;
    let len = f.metadata().await.ok()?.len();
    let mut buf = vec![0u8; 4096];
    let n = f.read(&mut buf).await.ok()?;
    buf.truncate(n);
    let info = sundayrec_core::wav::parse_header(&buf)?;
    let data = buf.windows(4).position(|w| w == b"data")? as u64 + 8;
    let frame = u64::from(info.channels) * u64::from(info.bits_per_sample / 8);
    if frame == 0 || info.sample_rate == 0 {
        return None;
    }
    Some((len.saturating_sub(data) / frame) as f64 / f64::from(info.sample_rate))
}

/// What [`merge_video_fragments`] made of a deliverable's video.
struct VideoJoin {
    /// Seconds of sound before the first picture.
    lead_secs: f64,
    /// Video files ffmpeg could not read. They are not in the join and are not
    /// deleted.
    unreadable: Vec<PathBuf>,
}

/// Join a deliverable's video fragments into the MKV beside its primary WAV,
/// returning the lead (seconds of audio at the start with no video).
///
/// Each MKV is declared as long as ITS WAV fragment (`video_concat_plan`), so
/// the joined video stays on the audio's timeline even when one fragment's
/// video came up short or is missing. The other MKVs are removed once the
/// join is in place; on any failure nothing is touched and the error returns
/// before the audio is merged, so a retry sees the same fragments.
///
/// ⚠️ HARDWARE-UNVERIFIED — spawns ffmpeg + touches the filesystem.
async fn merge_video_fragments(fragments: &[String], primary: &str) -> AppResult<VideoJoin> {
    use sundayrec_core::video_track::{
        build_video_concat_list, video_concat_plan, video_fragment_path,
    };
    let mut info = Vec::with_capacity(fragments.len());
    let mut unreadable: Vec<PathBuf> = Vec::new();
    for f in fragments {
        let secs = wav_secs(Path::new(f)).await.unwrap_or(0.0);
        let mkv = video_fragment_path(f);
        let mut present = tokio::fs::metadata(&mkv).await.is_ok_and(|m| m.len() > 0);
        // ffmpeg's concat demuxer meets an unreadable file with an error LINE and
        // exit 0: the join stops there, and the file is deleted as «merged». So a
        // file that cannot be read is left out of the join (its length is covered
        // like a missing one) and is kept.
        if present && !video_is_readable(Path::new(&mkv)).await {
            unreadable.push(PathBuf::from(&mkv));
            present = false;
        }
        info.push((secs, present));
    }
    let plan = video_concat_plan(&info);
    let target = PathBuf::from(video_fragment_path(primary));
    let lead_marker = target.with_extension("lead");
    let done = |lead_secs: f64, unreadable: Vec<PathBuf>| VideoJoin {
        lead_secs,
        unreadable,
    };
    if plan.files.is_empty() {
        return Ok(done(plan.lead_secs, unreadable));
    }
    let entries: Vec<(String, f64)> = plan
        .files
        .iter()
        .map(|&(i, secs)| (video_fragment_path(&fragments[i]), secs))
        .collect();
    if entries.len() == 1 && Path::new(&entries[0].0) == target {
        // Already ONE file. Either the only fragment with video — or the join
        // an earlier try made, whose other MKVs are gone and whose lead (the
        // sound before the first picture) only its marker remembers (M3R #9).
        if let Some(lead) = read_lead_marker(&lead_marker).await {
            return Ok(done(lead, unreadable));
        }
        return Ok(done(plan.lead_secs, unreadable));
    }
    let stem = target
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "recording".into());
    let dir = target.parent().unwrap_or_else(|| Path::new("."));
    let list = dir.join(format!("{stem}_video_merge.txt"));
    let tmp = dir.join(format!("{stem}_video_merge_tmp.mkv"));
    tokio::fs::write(&list, build_video_concat_list(&entries, is_windows()))
        .await
        .map_err(|e| AppError::Recording(format!("concat: failed to write video list: {e}")))?;
    let args: Vec<String> = vec![
        "-nostdin".into(),
        "-hide_banner".into(),
        "-f".into(),
        "concat".into(),
        "-safe".into(),
        "0".into(),
        "-i".into(),
        list.to_string_lossy().into_owned(),
        "-c".into(),
        "copy".into(),
        "-y".into(),
        tmp.to_string_lossy().into_owned(),
    ];
    let joined = run_concat(&args).await;
    let _ = tokio::fs::remove_file(&list).await;
    if let Err(e) = joined {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(e);
    }
    if let Err(e) = sync_file_and_dir(&tmp).await {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(AppError::Recording(format!(
            "concat: could not flush the joined video for {primary}: {e}"
        )));
    }
    // The lead goes down BEFORE the join takes its place, so there is no
    // moment where a joined file exists without it.
    if plan.lead_secs > 0.0 {
        let body = format!("{:.6}", plan.lead_secs);
        if let Err(e) = crate::util::write_atomic_async(&lead_marker, body.as_bytes()).await {
            tracing::warn!("concat: could not write the video lead marker: {e}");
        }
    } else {
        let _ = tokio::fs::remove_file(&lead_marker).await;
    }
    atomic_replace(&tmp, &target).await?;
    for (path, _) in &entries {
        if Path::new(path) != target {
            let _ = tokio::fs::remove_file(path).await;
        }
    }
    tracing::info!(
        inputs = entries.len(),
        lead_secs = plan.lead_secs,
        output = %target.display(),
        "recorder: joined the video fragments (concat -c copy, declared durations)"
    );
    Ok(done(plan.lead_secs, unreadable))
}

async fn read_lead_marker(path: &Path) -> Option<f64> {
    let secs: f64 = tokio::fs::read_to_string(path)
        .await
        .ok()?
        .trim()
        .parse()
        .ok()?;
    (secs.is_finite() && secs > 0.0).then_some(secs)
}

/// `true` if `path` exists and is past the pure size gate (non-empty enough to be
/// a real file). Cheap metadata-only check used to validate the pre-roll clip.
async fn output_exists_nonempty(path: &Path) -> bool {
    matches!(tokio::fs::metadata(path).await, Ok(m) if is_plausible_output(m.len()))
}

/// Read a file's leading bytes and parse its WAV `fmt ` chunk, if it has one.
async fn read_wav_info(path: &Path) -> Option<sundayrec_core::wav::WavHeaderInfo> {
    use tokio::io::AsyncReadExt;
    let mut f = tokio::fs::File::open(path).await.ok()?;
    let mut buf = vec![0u8; 4096];
    let n = f.read(&mut buf).await.ok()?;
    buf.truncate(n);
    sundayrec_core::wav::parse_header(&buf)
}

/// May the pre-roll clip be `-c copy`-prepended to the capture primary?
/// Both parse as WAV → they must be copy-compatible (same s16 PCM format).
/// Anything unparseable (legacy/video containers) keeps the historic behavior
/// and lets the concat try.
async fn wav_prepend_compatible(clip: &Path, primary: &Path) -> bool {
    match (read_wav_info(clip).await, read_wav_info(primary).await) {
        (Some(c), Some(p)) => c.copy_compatible_with(&p),
        _ => true,
    }
}

/// Best-effort validity check for a FINISHED output: it must exist, clear the pure
/// size gate ([`is_plausible_output`]), and — when ffprobe is available — report at
/// least one audio stream. A missing / un-spawnable / slow ffprobe degrades to the
/// size check alone, so this NEVER blocks a real recording on a box without the
/// ffprobe sidecar (ffprobe is advisory; the size gate is the hard guarantee).
///
/// ⚠️ HARDWARE-UNVERIFIED — may spawn ffprobe + touches the filesystem.
pub(crate) async fn output_is_valid(path: &Path) -> bool {
    if !output_exists_nonempty(path).await {
        return false;
    }
    let probe = crate::util::hidden_command(ffprobe_path())
        .args([
            "-v",
            "error",
            "-select_streams",
            "a",
            "-show_entries",
            "stream=codec_type",
            "-of",
            "csv=p=0",
        ])
        .arg(path)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        // A timed-out probe is dropped below; without this the wedged ffprobe
        // would outlive the future and leak.
        .kill_on_drop(true)
        .output();
    match tokio::time::timeout(Duration::from_secs(15), probe).await {
        Ok(Ok(out)) if out.status.success() => {
            String::from_utf8_lossy(&out.stdout).contains("audio")
        }
        // ffprobe missing / failed / timed out → trust the size gate (advisory).
        _ => true,
    }
}

/// Build the scratch paths next to the primary file: the concat-list `.txt` and
/// the muxed temp (same extension as the primary so the demuxer picks the right
/// muxer). Mirrors Electron's `${base}_merge.txt` / `${base}_merge_tmp${ext}`.
fn scratch_paths(primary: &Path) -> (PathBuf, PathBuf) {
    let dir = primary.parent().unwrap_or_else(|| Path::new("."));
    let stem = primary
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "recording".to_string());
    let ext = primary
        .extension()
        .map(|e| e.to_string_lossy().into_owned());
    let list = dir.join(format!("{stem}_merge.txt"));
    let tmp = match &ext {
        Some(e) => dir.join(format!("{stem}_merge_tmp.{e}")),
        None => dir.join(format!("{stem}_merge_tmp")),
    };
    (list, tmp)
}

/// Atomically move `tmp` onto `target`. POSIX: a single `rename`. Windows: a
/// Atomically replace the deliverable's primary file with the muxed temp.
///
/// `rename` is ATOMIC on the same volume on BOTH platforms: Rust's Windows rename
/// uses `MoveFileExW` with replace-existing, so the target ends up as either the
/// old file or the COMPLETE new one — never a half-written mix. The temp is
/// created next to the target (same volume), so this is the safe path everywhere.
/// (The old Windows branch did `copy`+`unlink`, where a crash mid-copy left a
/// corrupt deliverable — that's the data-loss bug this fixes.)
async fn atomic_replace(tmp: &Path, target: &Path) -> AppResult<()> {
    match tokio::fs::rename(tmp, target).await {
        Ok(()) => Ok(()),
        // Windows fallback: rename can still fail if the target is held open by
        // another handle. Recover with copy+remove (NON-atomic — a crash mid-copy
        // could corrupt the deliverable, but that beats failing the whole finalize
        // and losing the recording). POSIX rename rarely needs this.
        Err(rename_err) if is_windows() => {
            tracing::warn!("concat: rename failed ({rename_err}); falling back to copy+remove");
            tokio::fs::copy(tmp, target).await.map_err(|e| {
                AppError::Recording(format!(
                    "concat: failed to copy {} → {}: {e}",
                    tmp.display(),
                    target.display()
                ))
            })?;
            let _ = tokio::fs::remove_file(tmp).await;
            Ok(())
        }
        Err(e) => Err(AppError::Recording(format!(
            "concat: failed to rename {} → {}: {e}",
            tmp.display(),
            target.display()
        ))),
    }
}

/// Run the concat ffmpeg to completion under the [`CONCAT_WATCHDOG`] timeout.
/// `-c copy` so this is a fast lossless mux; a timeout means ffmpeg hung and is
/// killed. Returns an error on a non-zero exit, a spawn failure, or a timeout.
///
/// ⚠️ HARDWARE-UNVERIFIED — spawns ffmpeg.
async fn run_concat(args: &[String]) -> AppResult<()> {
    let mut child = crate::util::hidden_command(ffmpeg_path())
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| AppError::Recording(format!("concat: failed to spawn ffmpeg: {e}")))?;

    match tokio::time::timeout(CONCAT_WATCHDOG, child.wait()).await {
        Ok(Ok(status)) if status.success() => Ok(()),
        Ok(Ok(status)) => Err(AppError::Recording(format!(
            "concat: ffmpeg exited with status {status}"
        ))),
        Ok(Err(e)) => Err(AppError::Recording(format!(
            "concat: failed to await ffmpeg: {e}"
        ))),
        Err(_) => {
            // Timed out → kill the wedged process (kill_on_drop also covers the
            // handle being dropped, but be explicit).
            let _ = child.start_kill();
            Err(AppError::Recording(
                "concat: ffmpeg exceeded the 15-minute watchdog — killed".into(),
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn deliverable(primary: &str, frags: &[&str]) -> Deliverable {
        Deliverable {
            primary_path: primary.to_string(),
            fragments: frags.iter().map(|s| s.to_string()).collect(),
            started_at_ms: 0,
        }
    }

    #[tokio::test]
    async fn single_fragment_no_preroll_returns_primary_untouched() {
        // No concat needed → returns the primary path without spawning ffmpeg or
        // touching the filesystem (the file need not even exist for this path).
        let d = deliverable("/rec/g.mp3", &["/rec/g.mp3"]);
        let out = finalize_deliverable(&d, None, None).await.unwrap();
        assert_eq!(out, "/rec/g.mp3");
    }

    #[test]
    fn scratch_paths_sit_next_to_the_primary_with_its_extension() {
        let (list, tmp) = scratch_paths(Path::new("/rec/sermon.m4a"));
        assert_eq!(list, Path::new("/rec/sermon_merge.txt"));
        assert_eq!(tmp, Path::new("/rec/sermon_merge_tmp.m4a"));
    }

    #[test]
    fn scratch_paths_handle_no_extension() {
        let (list, tmp) = scratch_paths(Path::new("/rec/sermon"));
        assert_eq!(list, Path::new("/rec/sermon_merge.txt"));
        assert_eq!(tmp, Path::new("/rec/sermon_merge_tmp"));
    }

    #[tokio::test]
    async fn output_exists_nonempty_rejects_missing_and_zero_byte() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("nope.m4a");
        assert!(!output_exists_nonempty(&missing).await, "missing → invalid");

        let empty = dir.path().join("empty.m4a");
        tokio::fs::write(&empty, b"").await.unwrap();
        assert!(!output_exists_nonempty(&empty).await, "0-byte → invalid");

        let tiny = dir.path().join("tiny.m4a");
        tokio::fs::write(&tiny, vec![0u8; 16]).await.unwrap();
        assert!(!output_exists_nonempty(&tiny).await, "below gate → invalid");

        let ok = dir.path().join("ok.m4a");
        tokio::fs::write(&ok, vec![0u8; 4096]).await.unwrap();
        assert!(output_exists_nonempty(&ok).await, "≥ gate → valid");
    }

    #[tokio::test]
    async fn output_is_valid_rejects_missing_and_zero_byte() {
        // The size gate is the hard guarantee (ffprobe is advisory and skipped /
        // tolerant when the sidecar is absent), so missing + zero-byte are caught
        // regardless of the environment.
        let dir = tempfile::tempdir().unwrap();
        assert!(!output_is_valid(&dir.path().join("missing.m4a")).await);
        let empty = dir.path().join("empty.m4a");
        tokio::fs::write(&empty, b"").await.unwrap();
        assert!(!output_is_valid(&empty).await);
    }

    #[tokio::test]
    async fn preroll_missing_clip_falls_back_to_no_preroll() {
        // A single fragment + a STALE pre-roll path → the pre-roll is dropped, so
        // no concat is needed and the primary is returned untouched (the recording
        // is never lost to a missing clip).
        let dir = tempfile::tempdir().unwrap();
        let primary = dir.path().join("g.mp3");
        tokio::fs::write(&primary, vec![0u8; 4096]).await.unwrap();
        let primary_s = primary.to_string_lossy().into_owned();
        let d = deliverable(&primary_s, &[&primary_s]);
        let out = finalize_deliverable(&d, Some("/nope/stale_preroll.mp3"), None)
            .await
            .unwrap();
        assert_eq!(out, primary_s, "primary returned untouched");
    }

    #[tokio::test]
    async fn output_is_valid_accepts_a_real_above_gate_file() {
        // A real file past the size gate is accepted. ffprobe is advisory: when the
        // sidecar is absent (CI / dev box without it) `output_is_valid` trusts the
        // size gate, so this passes regardless of the environment.
        let dir = tempfile::tempdir().unwrap();
        let ok = dir.path().join("real.m4a");
        // Comfortably above the plausible-output gate.
        tokio::fs::write(&ok, vec![0u8; 64 * 1024]).await.unwrap();
        assert!(output_is_valid(&ok).await, "a real ≥gate file is valid");
    }

    #[tokio::test]
    async fn output_is_valid_rejects_a_below_gate_file() {
        // A file that exists but is below the plausible-output size gate is rejected
        // (a header-only / truncated concat output must never count as valid).
        let dir = tempfile::tempdir().unwrap();
        let tiny = dir.path().join("tiny.m4a");
        tokio::fs::write(&tiny, vec![0u8; 8]).await.unwrap();
        assert!(!output_is_valid(&tiny).await, "below-gate file is invalid");
    }

    #[tokio::test]
    async fn finalize_leaves_primary_and_fragments_intact_when_concat_cannot_run() {
        // A multi-fragment deliverable forces the concat path. With no real ffmpeg
        // sidecar (CI/dev), `run_concat` fails to spawn → `finalize_deliverable`
        // returns an error and, crucially, LEAVES the primary + every fragment file
        // on disk so no audio is ever lost to a failed merge.
        //
        // If a real ffmpeg IS on PATH the concat may instead succeed (or be rejected
        // by the validity gate) — either way the primary must still exist. We assert
        // the invariant that holds in BOTH cases: the primary survives.
        let dir = tempfile::tempdir().unwrap();
        let primary = dir.path().join("seg.m4a");
        let frag2 = dir.path().join("seg_r1.m4a");
        // Distinct, above-gate contents so we can detect an unwanted overwrite.
        tokio::fs::write(&primary, vec![1u8; 8192]).await.unwrap();
        tokio::fs::write(&frag2, vec![2u8; 8192]).await.unwrap();
        let primary_s = primary.to_string_lossy().into_owned();
        let frag2_s = frag2.to_string_lossy().into_owned();

        let d = deliverable(&primary_s, &[&primary_s, &frag2_s]);
        let _ = finalize_deliverable(&d, None, None).await;

        // Invariant across success/failure: the deliverable's primary still exists
        // and is non-empty — the recording is never lost.
        assert!(
            primary.exists(),
            "primary must survive a failed/blocked concat"
        );
        let meta = tokio::fs::metadata(&primary).await.unwrap();
        assert!(meta.len() > 0, "primary must remain non-empty");

        // The scratch temp must never be left behind as a valid replacement.
        let (list_path, tmp_path) = scratch_paths(&primary);
        assert!(
            !tmp_path.exists(),
            "merge temp must be cleaned up, not orphaned"
        );
        assert!(!list_path.exists(), "concat list must be cleaned up");
    }

    #[tokio::test]
    async fn phantom_fragment_is_dropped_instead_of_poisoning_the_concat() {
        // A `_r1` path that never became a file (failed respawn / aborted capture)
        // must NOT reach the concat demuxer. With it filtered out only the primary
        // remains → no concat is needed → the primary is returned untouched, and
        // the recording is delivered instead of falling back to the raw capture.
        let dir = tempfile::tempdir().unwrap();
        let primary = dir.path().join("seg.wav");
        tokio::fs::write(&primary, vec![1u8; 8192]).await.unwrap();
        let primary_s = primary.to_string_lossy().into_owned();
        let phantom_s = dir.path().join("seg_r1.wav").to_string_lossy().into_owned();

        let d = deliverable(&primary_s, &[&primary_s, &phantom_s]);
        let out = finalize_deliverable(&d, None, None).await.unwrap();

        assert_eq!(out, primary_s, "primary returned untouched");
        assert_eq!(
            tokio::fs::read(&primary).await.unwrap(),
            vec![1u8; 8192],
            "no concat ran, so the primary is byte-identical"
        );
        let (list_path, tmp_path) = scratch_paths(&primary);
        assert!(
            !list_path.exists() && !tmp_path.exists(),
            "no scratch litter"
        );
    }

    /// The fetched ffmpeg/ffprobe sidecar, when this box has one (`npm run ffmpeg`).
    /// NOTE: production resolution (`ffmpeg_path()`) does NOT look here — it goes
    /// env → exe-dir sidecar → bare PATH name — so a test that runs the real
    /// binary must point `SUNDAYREC_FFMPEG` at this path under the shared
    /// `media::ffmpeg::tests::ENV_LOCK`. Relying on a PATH ffmpeg instead passes
    /// on a dev Mac (homebrew) and fails on CI runners with none.
    ///
    /// F2-W7: this used to be a local `is_file()`-only copy, which called the
    /// Windows CI job's 0-byte stub (ci.yml's "Stub ffmpeg sidecars" step)
    /// present and let `sine_wav`'s `Command::new(ffmpeg)` below run it — that
    /// fails to spawn (not a valid executable), turning this test's tolerant
    /// SKIP into a hard panic on a lane that never has a real sidecar. Delegate
    /// to the canonical helper instead, which also confirms the binary RUNS.
    use crate::media::ffmpeg::tests::fetched_sidecar;

    /// Write a real `secs`-second s16 PCM WAV at `path` via lavfi (no hardware).
    fn sine_wav(ffmpeg: &Path, path: &Path, secs: u32) {
        let ok = std::process::Command::new(ffmpeg)
            .args(["-hide_banner", "-v", "error", "-f", "lavfi", "-i"])
            .arg(format!("sine=frequency=440:duration={secs}"))
            .args(["-ar", "48000", "-ac", "2", "-c:a", "pcm_s16le", "-y"])
            .arg(path)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        assert!(ok, "lavfi source generation must succeed");
    }

    /// A media file's duration in seconds, via the fetched ffprobe.
    fn probe_secs(ffprobe: &Path, path: &Path) -> f64 {
        let out = std::process::Command::new(ffprobe)
            .args([
                "-v",
                "error",
                "-show_entries",
                "format=duration",
                "-of",
                "csv=p=0",
            ])
            .arg(path)
            .output()
            .expect("ffprobe runs");
        String::from_utf8_lossy(&out.stdout).trim().parse().unwrap()
    }

    // ENV_LOCK is held across the full `finalize_deliverable(...).await` (which
    // runs the concat to completion) — same justified-false-positive as the
    // other real-ffmpeg tests: nothing else can observe the env while we hold
    // the shared lock, and it is restored before release.
    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn phantom_fragment_does_not_truncate_the_merge_or_skips() {
        // THE data-loss case, with a real ffmpeg. A phantom fragment in the MIDDLE
        // of the concat list does NOT make ffmpeg fail: it logs "Impossible to
        // open", stops demuxing there, and still exits 0 — so the old code accepted
        // a merged file holding only the fragments BEFORE the phantom, atomically
        // replaced the primary with it, and then DELETED the real later fragments.
        // A 90-minute service could come out 2 minutes long, "successfully".
        // Filtering the phantom first is what keeps the later audio.
        let (Some(ffmpeg), Some(ffprobe)) = (fetched_sidecar("ffmpeg"), fetched_sidecar("ffprobe"))
        else {
            eprintln!("SKIP: no fetched ffmpeg/ffprobe sidecar (run `npm run ffmpeg`)");
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let primary = dir.path().join("seg.wav");
        let later = dir.path().join("seg_r2.wav");
        sine_wav(&ffmpeg, &primary, 2);
        sine_wav(&ffmpeg, &later, 3);
        let primary_s = primary.to_string_lossy().into_owned();
        let later_s = later.to_string_lossy().into_owned();
        // `seg_r1` was appended when a reconnect was decided; its respawn failed, so
        // the file never existed.
        let phantom_s = dir.path().join("seg_r1.wav").to_string_lossy().into_owned();

        let d = deliverable(&primary_s, &[&primary_s, &phantom_s, &later_s]);
        let out = {
            let _guard = crate::media::ffmpeg::tests::ENV_LOCK
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            // SAFETY: serialised by ENV_LOCK; restored before releasing the lock.
            unsafe {
                std::env::set_var("SUNDAYREC_FFMPEG", &ffmpeg);
                std::env::set_var("SUNDAYREC_FFPROBE", &ffprobe);
            }
            let result = finalize_deliverable(&d, None, None).await;
            unsafe {
                std::env::remove_var("SUNDAYREC_FFMPEG");
                std::env::remove_var("SUNDAYREC_FFPROBE");
            }
            result.expect("the phantom must not fail the finalize")
        };

        assert_eq!(out, primary_s);
        let merged = probe_secs(&ffprobe, &primary);
        assert!(
            (merged - 5.0).abs() < 0.2,
            "merged must hold BOTH real fragments (2 s + 3 s), got {merged} s"
        );
        assert!(!later.exists(), "the merged fragment is consumed");
        let (list_path, tmp_path) = scratch_paths(&primary);
        assert!(
            !tmp_path.exists() && !list_path.exists(),
            "no scratch litter"
        );
    }

    /// An earlier recording already owns the delivery path (a same-day take, or
    /// the previous session still finalising): the new delivery must land on a
    /// FREE sibling, return THAT path, and leave the earlier file byte-identical.
    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn delivery_onto_an_existing_file_goes_to_a_new_path() {
        let (Some(ffmpeg), Some(ffprobe)) = (fetched_sidecar("ffmpeg"), fetched_sidecar("ffprobe"))
        else {
            eprintln!("SKIP: no fetched ffmpeg/ffprobe sidecar (run `npm run ffmpeg`)");
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("cap.wav");
        sine_wav(&ffmpeg, &wav, 2);
        let wav_s = wav.to_string_lossy().into_owned();
        let taken = dir.path().join("2026-10-04.wav");
        std::fs::write(&taken, b"the FIRST recording").unwrap();
        let spec = DeliverySpec {
            delivery_path: taken.to_string_lossy().into_owned(),
            ext: "wav".into(),
            channels: 2,
            sample_rate: None,
            bitrate_kbps: 192,
            mode: DeliveryMode::AudioEncode,
            hvc1_tag: false,
            keep_audio_capture: false,
        };
        let d = deliverable(&wav_s, &[&wav_s]);
        let out = {
            let _guard = crate::media::ffmpeg::tests::ENV_LOCK
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            // SAFETY: serialised by ENV_LOCK; restored before releasing the lock.
            unsafe {
                std::env::set_var("SUNDAYREC_FFMPEG", &ffmpeg);
                std::env::set_var("SUNDAYREC_FFPROBE", &ffprobe);
            }
            let result = finalize_deliverable(&d, None, Some(&spec)).await;
            unsafe {
                std::env::remove_var("SUNDAYREC_FFMPEG");
                std::env::remove_var("SUNDAYREC_FFPROBE");
            }
            result.expect("delivery must succeed")
        };
        assert_ne!(
            Path::new(&out),
            taken,
            "must not deliver onto the taken path"
        );
        assert!(out.ends_with("2026-10-04_2.wav"), "{out}");
        assert_eq!(
            std::fs::read(&taken).unwrap(),
            b"the FIRST recording",
            "the earlier recording is untouched"
        );
        assert!(
            probe_secs(&ffprobe, Path::new(&out)) > 1.5,
            "the new file is real audio"
        );
        assert!(
            !wav.exists(),
            "the capture is consumed after a good delivery"
        );
    }

    #[tokio::test]
    async fn preroll_below_gate_clip_is_dropped_like_a_missing_one() {
        // A pre-roll clip that exists but is too small (below the plausible-output
        // gate — e.g. a truncated harvest) is treated exactly like a missing clip:
        // dropped, and with a single fragment no concat is needed, so the primary is
        // returned untouched.
        let dir = tempfile::tempdir().unwrap();
        let primary = dir.path().join("g.mp3");
        tokio::fs::write(&primary, vec![0u8; 8192]).await.unwrap();
        let preroll = dir.path().join("preroll.mp3");
        tokio::fs::write(&preroll, vec![0u8; 4]).await.unwrap(); // below gate
        let primary_s = primary.to_string_lossy().into_owned();
        let preroll_s = preroll.to_string_lossy().into_owned();

        let d = deliverable(&primary_s, &[&primary_s]);
        let out = finalize_deliverable(&d, Some(&preroll_s), None)
            .await
            .unwrap();
        assert_eq!(out, primary_s, "below-gate pre-roll dropped, primary kept");
        // The below-gate pre-roll guard means no concat ran → primary untouched.
        assert_eq!(tokio::fs::read(&primary).await.unwrap(), vec![0u8; 8192]);
    }

    #[test]
    fn the_delivery_scratch_file_is_hidden_beside_the_delivery_and_keeps_its_extension() {
        let tmp = delivery_tmp_path("/rec/sermon.mp3");
        // Same folder (so the rename stays on one volume and atomic), same extension
        // (so ffmpeg picks the muxer), and a leading dot (so Finder does not list it).
        assert_eq!(Path::new(&tmp), Path::new("/rec/.sermon_deliver_tmp.mp3"));
        assert_eq!(
            Path::new(&delivery_tmp_path("/rec/sermon")),
            Path::new("/rec/.sermon_deliver_tmp")
        );
        let name = Path::new(&tmp)
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        assert!(
            is_delivery_tmp_name(&name),
            "the startup sweep must know its own name"
        );
        assert!(
            is_delivery_tmp_name("sermon_deliver_tmp.mp3"),
            "and the old visible one"
        );
        assert!(!is_delivery_tmp_name("sermon.mp3"));
    }

    #[tokio::test]
    async fn a_crash_mid_transcode_leaves_no_file_under_the_delivery_name() {
        let dir = tempfile::tempdir().unwrap();
        let delivery = dir.path().join("sermon.mp3").to_string_lossy().into_owned();
        // The transcode writes part of the file, then fails (a crash looks the
        // same on disk: the partial output exists, the process never finished).
        let r = deliver_via_temp(&delivery, |tmp| async move {
            tokio::fs::write(&tmp, vec![1u8; 64 * 1024]).await.unwrap();
            Err(AppError::Recording("ffmpeg died".into()))
        })
        .await;
        assert!(r.is_err());
        assert!(
            !Path::new(&delivery).exists(),
            "no partial under the real name"
        );
        assert!(
            !Path::new(&delivery_tmp_path(&delivery)).exists(),
            "temp cleaned up"
        );
    }

    #[tokio::test]
    async fn the_writer_only_sees_the_delivery_name_after_a_finished_transcode() {
        let dir = tempfile::tempdir().unwrap();
        let delivery = dir.path().join("sermon.mp3").to_string_lossy().into_owned();
        let seen_tmp = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
        let seen = std::sync::Arc::clone(&seen_tmp);
        let target = delivery.clone();
        let out = deliver_via_temp(&delivery, |tmp| async move {
            assert_ne!(tmp, target, "ffmpeg must write to a temp, not the delivery");
            assert!(!Path::new(&target).exists());
            *seen.lock().unwrap() = tmp.clone();
            tokio::fs::write(&tmp, vec![1u8; 64 * 1024]).await.unwrap();
            Ok(())
        })
        .await
        .unwrap();
        assert_eq!(out, delivery);
        assert!(Path::new(&delivery).exists());
        assert!(!Path::new(&seen_tmp.lock().unwrap().clone()).exists());
    }

    #[tokio::test]
    async fn a_stale_temp_from_an_earlier_crash_is_cleared_before_the_next_delivery() {
        let dir = tempfile::tempdir().unwrap();
        let delivery = dir.path().join("sermon.mp3").to_string_lossy().into_owned();
        let stale = delivery_tmp_path(&delivery);
        tokio::fs::write(&stale, b"partial from the crash")
            .await
            .unwrap();
        let out = deliver_via_temp(&delivery, |tmp| async move {
            // ffmpeg runs with -n: a surviving temp would make it refuse.
            assert!(!Path::new(&tmp).exists(), "stale temp must be gone");
            tokio::fs::write(&tmp, vec![1u8; 64 * 1024]).await.unwrap();
            Ok(())
        })
        .await
        .unwrap();
        assert_eq!(out, delivery);
        assert_eq!(
            tokio::fs::metadata(&delivery).await.unwrap().len(),
            64 * 1024
        );
    }

    #[tokio::test]
    async fn capture_is_kept_when_the_delivery_cannot_be_made_durable() {
        let dir = tempfile::tempdir().unwrap();
        let capture = dir.path().join("cap.wav");
        tokio::fs::write(&capture, b"lossless").await.unwrap();
        let missing = dir.path().join("never-written.mp3");
        let removed = remove_capture_once_delivery_durable(
            &capture.to_string_lossy(),
            &missing.to_string_lossy(),
        )
        .await;
        assert!(!removed, "no durable delivery → capture must stay");
        assert!(capture.exists());
    }

    #[tokio::test]
    async fn capture_is_removed_after_a_durable_delivery() {
        let dir = tempfile::tempdir().unwrap();
        let capture = dir.path().join("cap.wav");
        let delivery = dir.path().join("out.mp3");
        tokio::fs::write(&capture, b"lossless").await.unwrap();
        tokio::fs::write(&delivery, b"mp3").await.unwrap();
        assert!(
            remove_capture_once_delivery_durable(
                &capture.to_string_lossy(),
                &delivery.to_string_lossy()
            )
            .await
        );
        assert!(!capture.exists());
        assert!(delivery.exists());
    }

    #[tokio::test]
    async fn atomic_replace_posix_moves_file() {
        if is_windows() {
            return; // POSIX rename path only.
        }
        let dir = tempfile::tempdir().unwrap();
        let tmp = dir.path().join("tmp.bin");
        let target = dir.path().join("final.bin");
        tokio::fs::write(&tmp, b"merged").await.unwrap();
        atomic_replace(&tmp, &target).await.unwrap();
        assert!(!tmp.exists(), "temp consumed");
        assert_eq!(tokio::fs::read(&target).await.unwrap(), b"merged");
    }

    // ── delivery_transcode_args — both delivery modes ─────────────────────────

    fn has_pair(args: &[String], a: &str, b: &str) -> bool {
        args.windows(2).any(|w| w[0] == a && w[1] == b)
    }

    fn spec(ext: &str, mode: DeliveryMode, hvc1_tag: bool) -> DeliverySpec {
        DeliverySpec {
            delivery_path: format!("/rec/out.{ext}"),
            ext: ext.into(),
            channels: 2,
            sample_rate: None,
            bitrate_kbps: 256,
            mode,
            hvc1_tag,
            keep_audio_capture: false,
        }
    }

    #[test]
    fn delivery_never_asks_ffmpeg_to_overwrite() {
        for mode in [DeliveryMode::AudioEncode, DeliveryMode::RemuxCopy] {
            let args = delivery_transcode_args("/cap/x.wav", &spec("mp3", mode, false));
            assert!(!args.iter().any(|a| a == "-y"), "{args:?}");
            // `-n` sits right before the output path.
            assert_eq!(args[args.len() - 2], "-n");
        }
    }

    #[test]
    fn free_delivery_path_skips_a_taken_path() {
        let dir = tempfile::tempdir().unwrap();
        let want = dir
            .path()
            .join("2026-10-04.mp3")
            .to_string_lossy()
            .into_owned();
        assert_eq!(free_delivery_path(&want), want, "free path is kept");
        std::fs::write(&want, b"first recording").unwrap();
        let got = free_delivery_path(&want);
        assert_ne!(got, want);
        assert!(got.ends_with("2026-10-04_2.mp3"), "{got}");
    }

    #[test]
    fn free_delivery_path_skips_a_path_the_papirkurv_remembers() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir
            .path()
            .join("2026-10-04.mp3")
            .to_string_lossy()
            .into_owned();
        std::fs::write(&a, b"A").unwrap();
        crate::trash::move_into_trash(dir.path(), std::slice::from_ref(&a)).unwrap();
        assert!(!Path::new(&a).exists(), "A is in the trash, not on disk");
        let got = free_delivery_path(&a);
        assert!(got.ends_with("2026-10-04_2.mp3"), "{got}");
    }

    #[test]
    fn audio_encode_args_shape() {
        // AudioEncode: the WAV capture is ENCODED via the audio_encode_args seam.
        let args = delivery_transcode_args(
            "/cap/sermon.wav",
            &spec("mp3", DeliveryMode::AudioEncode, false),
        );
        assert!(has_pair(&args, "-i", "/cap/sermon.wav"));
        assert!(has_pair(&args, "-c:a", "libmp3lame"));
        assert!(has_pair(&args, "-b:a", "256k"));
        assert!(has_pair(&args, "-ac", "2"));
        // No -ar: native rate passes through.
        assert!(!args.iter().any(|a| a == "-ar"));
        // Never a stream copy in encode mode.
        assert!(!args.iter().any(|a| a == "copy"));
        assert_eq!(args.last().unwrap(), "/rec/out.mp3");
    }

    #[test]
    fn audio_encode_caps_lossy_sample_rate_but_leaves_lossless_alone() {
        // T9: a captured/forced 96 kHz rate must not reach a lossy delivery
        // container verbatim — AAC "supports" 96 kHz, but real players and
        // platforms dislike it. `output_sample_rate`'s existing editor-export
        // rule caps it; lossless containers keep the exact rate unchanged.
        let m4a = delivery_transcode_args(
            "/cap/sermon.wav",
            &DeliverySpec {
                sample_rate: Some(96_000),
                ..spec("m4a", DeliveryMode::AudioEncode, false)
            },
        );
        assert!(has_pair(&m4a, "-ar", "48000"));

        let wav = delivery_transcode_args(
            "/cap/sermon.wav",
            &DeliverySpec {
                sample_rate: Some(96_000),
                ..spec("wav", DeliveryMode::AudioEncode, false)
            },
        );
        assert!(has_pair(&wav, "-ar", "96000"), "wav: rate unchanged");

        let flac = delivery_transcode_args(
            "/cap/sermon.wav",
            &DeliverySpec {
                sample_rate: Some(96_000),
                ..spec("flac", DeliveryMode::AudioEncode, false)
            },
        );
        assert!(has_pair(&flac, "-ar", "96000"), "flac: rate unchanged");
    }

    #[test]
    fn remux_copy_args_stream_copy_all_with_faststart() {
        // RemuxCopy: every stream copied untouched, faststart for the ISO container.
        let args = delivery_transcode_args(
            "/cap/service.mkv",
            &spec("mp4", DeliveryMode::RemuxCopy, false),
        );
        assert!(has_pair(&args, "-i", "/cap/service.mkv"));
        assert!(has_pair(&args, "-map", "0"), "all streams mapped");
        assert!(has_pair(&args, "-c", "copy"), "lossless stream copy");
        assert!(has_pair(&args, "-movflags", "+faststart"));
        // h264 needs no FourCC tag.
        assert!(!args.iter().any(|a| a == "-tag:v"));
        // No audio re-encode in remux mode.
        assert!(!args.iter().any(|a| a == "-c:a"));
        assert_eq!(args.last().unwrap(), "/rec/out.mp4");
    }

    #[test]
    fn remux_copy_stamps_hvc1_for_hevc() {
        // An HEVC recording must be tagged hvc1 in mp4/mov — Apple players reject
        // the default hev1.
        let args = delivery_transcode_args(
            "/cap/service.mkv",
            &spec("mp4", DeliveryMode::RemuxCopy, true),
        );
        assert!(has_pair(&args, "-tag:v", "hvc1"));
    }

    #[test]
    fn remux_copy_omits_faststart_for_non_iso_container() {
        // Defensive: a non-ISO delivery ext (shouldn't happen for video — the
        // scheduler pins mp4/mov) must not get the mp4-only movflags.
        let args = delivery_transcode_args(
            "/cap/service.mkv",
            &spec("mkv", DeliveryMode::RemuxCopy, false),
        );
        assert!(!args.iter().any(|a| a == "-movflags"));
    }

    // ── Video deliveries against a real ffmpeg (M3R #9 #10 #11) ─────────────────

    use crate::media::ffmpeg::tests::sidecar_or_skip;

    /// A real `secs`-second test-picture MKV at `path`.
    fn picture_mkv(path: &Path, secs: u32) {
        let ffmpeg = std::env::var("SUNDAYREC_FFMPEG").expect("pinned sidecar");
        let ok = std::process::Command::new(ffmpeg)
            .args(["-hide_banner", "-v", "error", "-f", "lavfi", "-i"])
            .arg(format!("testsrc=size=160x120:rate=10:duration={secs}"))
            .args([
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                "-y",
            ])
            .arg(path)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        assert!(ok, "lavfi picture generation must succeed");
    }

    fn sound_wav(path: &Path, secs: u32) {
        let ffmpeg = std::env::var("SUNDAYREC_FFMPEG").expect("pinned sidecar");
        sine_wav(Path::new(&ffmpeg), path, secs);
    }

    /// An MKV that starts like one and holds nothing: not empty, not readable.
    fn corrupt_mkv(path: &Path) {
        let mut bytes = vec![0x1A, 0x45, 0xDF, 0xA3, 0x84, 0x42, 0x82, 0x84];
        bytes.extend((0..4000u32).map(|i| (i % 251) as u8));
        std::fs::write(path, bytes).unwrap();
    }

    /// The stream kinds ffprobe finds in `path`, e.g. `["audio", "video"]`.
    fn stream_kinds(path: &Path) -> Vec<String> {
        let ffprobe = std::env::var("SUNDAYREC_FFPROBE").expect("pinned sidecar");
        let out = std::process::Command::new(ffprobe)
            .args([
                "-v",
                "error",
                "-show_entries",
                "stream=codec_type",
                "-of",
                "csv=p=0",
            ])
            .arg(path)
            .output()
            .expect("ffprobe runs");
        let mut kinds: Vec<String> = String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect();
        kinds.sort();
        kinds
    }

    fn mux_spec(out_dir: &Path, stem: &str, keep_wav: bool) -> DeliverySpec {
        DeliverySpec {
            delivery_path: out_dir
                .join(format!("{stem}.mp4"))
                .to_string_lossy()
                .into_owned(),
            ext: "mp4".into(),
            channels: 2,
            sample_rate: None,
            bitrate_kbps: 128,
            mode: DeliveryMode::MuxAudioVideo,
            hvc1_tag: false,
            keep_audio_capture: keep_wav,
        }
    }

    fn files_with_ext(dir: &Path, ext: &str) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(ext))
            .collect();
        v.sort();
        v
    }

    /// M3R #11: an MKV that is not empty but cannot be read must not stop the
    /// delivery. The sound is delivered in the mp4, the caller is told, and the
    /// video file is kept beside the delivery rather than lost or left behind.
    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn an_unreadable_mkv_still_delivers_the_sound_and_keeps_the_video() {
        let Some(_pin) = sidecar_or_skip() else {
            return;
        };
        let cap = tempfile::tempdir().unwrap();
        let out = tempfile::tempdir().unwrap();
        let wav = cap.path().join("seg.wav");
        sound_wav(&wav, 2);
        corrupt_mkv(&cap.path().join("seg.mkv"));
        let wav_s = wav.to_string_lossy().into_owned();
        let d = deliverable(&wav_s, &[&wav_s]);

        let done = finalize_deliverable_noted(&d, None, Some(&mux_spec(out.path(), "seg", false)))
            .await
            .expect("the sound must be delivered");

        assert!(
            done.video_dropped,
            "the caller must be told the picture is missing"
        );
        assert_eq!(Path::new(&done.path), out.path().join("seg.mp4"));
        assert_eq!(stream_kinds(Path::new(&done.path)), vec!["audio"]);
        assert_eq!(
            files_with_ext(out.path(), ".mkv"),
            vec!["seg_video.mkv"],
            "the unread video is kept beside the delivery"
        );
        assert!(!cap.path().join("seg.mkv").exists());
        assert!(!wav.exists(), "the sound is delivered, so the capture goes");
        assert_eq!(files_with_ext(out.path(), ".mp4").len(), 1);
    }

    /// M3R #11, the other shape: the JOIN of several video fragments fails
    /// because one of them is unreadable. Same answer.
    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn an_unreadable_fragment_is_left_out_of_the_join_and_kept() {
        let Some(_pin) = sidecar_or_skip() else {
            return;
        };
        let cap = tempfile::tempdir().unwrap();
        let out = tempfile::tempdir().unwrap();
        let wav = cap.path().join("seg.wav");
        let wav_r1 = cap.path().join("seg_r1.wav");
        sound_wav(&wav, 2);
        sound_wav(&wav_r1, 2);
        picture_mkv(&cap.path().join("seg.mkv"), 2);
        corrupt_mkv(&cap.path().join("seg_r1.mkv"));
        let (a, b) = (
            wav.to_string_lossy().into_owned(),
            wav_r1.to_string_lossy().into_owned(),
        );
        let d = deliverable(&a, &[&a, &b]);

        let done = finalize_deliverable_noted(&d, None, Some(&mux_spec(out.path(), "seg", false)))
            .await
            .expect("the sound must be delivered");

        assert!(
            done.video_dropped,
            "the caller must be told the picture is incomplete"
        );
        assert_eq!(
            stream_kinds(Path::new(&done.path)),
            vec!["audio", "video"],
            "the readable fragment's picture is in the delivery"
        );
        assert!(
            (probe_secs(
                Path::new(&std::env::var("SUNDAYREC_FFPROBE").unwrap()),
                Path::new(&done.path)
            ) - 4.0)
                .abs()
                < 0.3,
            "both fragments' sound is in the delivery"
        );
        assert_eq!(
            files_with_ext(out.path(), ".mkv"),
            vec!["seg_video.mkv"],
            "only the unreadable file is kept; the readable one is inside the mp4"
        );
        assert!(files_with_ext(cap.path(), ".mkv").is_empty());
    }

    /// M3R #9: the first fragment has no video, a later one has. A first try
    /// joins the MKVs and then fails before the sound is merged; the second try
    /// sees ONE MKV and used to say the lead was 0, so the picture started as
    /// early as the first fragment was long.
    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn a_second_try_keeps_the_lead_of_the_first_fragment_without_video() {
        let Some(_pin) = sidecar_or_skip() else {
            return;
        };
        let cap = tempfile::tempdir().unwrap();
        let wav = cap.path().join("seg.wav");
        let wav_r1 = cap.path().join("seg_r1.wav");
        sound_wav(&wav, 3);
        sound_wav(&wav_r1, 2);
        picture_mkv(&cap.path().join("seg_r1.mkv"), 2);
        let (a, b) = (
            wav.to_string_lossy().into_owned(),
            wav_r1.to_string_lossy().into_owned(),
        );
        let frags = vec![a.clone(), b];

        let first = merge_video_fragments(&frags, &a).await.unwrap().lead_secs;
        assert!(
            (first - 3.0).abs() < 0.01,
            "3 s of sound before the picture, got {first}"
        );
        assert!(
            !cap.path().join("seg_r1.mkv").exists(),
            "the join consumed the fragment (this is the state a failed try leaves)"
        );

        let second = merge_video_fragments(&frags, &a).await.unwrap().lead_secs;
        assert!(
            (second - 3.0).abs() < 0.01,
            "the second try must see the same lead, got {second}"
        );
    }

    /// M3R #10: a crash after the mp4 is delivered and before the WAV is gone
    /// must not make a second, sound-only mp4 at the next start.
    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn a_capture_that_was_delivered_is_not_delivered_again() {
        let Some(_pin) = sidecar_or_skip() else {
            return;
        };
        let cap = tempfile::tempdir().unwrap();
        let out = tempfile::tempdir().unwrap();
        let wav = cap.path().join("seg.wav");
        sound_wav(&wav, 2);
        picture_mkv(&cap.path().join("seg.mkv"), 2);
        let wav_s = wav.to_string_lossy().into_owned();
        let d = deliverable(&wav_s, &[&wav_s]);

        // The first pass, as `keep_separate_audio` leaves it: mp4 delivered, MKV
        // gone, WAV kept — then the app dies.
        let first = finalize_deliverable_noted(&d, None, Some(&mux_spec(out.path(), "seg", true)))
            .await
            .unwrap();
        assert_eq!(stream_kinds(Path::new(&first.path)), vec!["audio", "video"]);
        assert!(wav.exists() && !cap.path().join("seg.mkv").exists());

        // The next start finishes the same capture.
        let second =
            finalize_deliverable_noted(&d, None, Some(&mux_spec(out.path(), "seg", false)))
                .await
                .unwrap();

        assert_eq!(second.path, first.path, "same delivery, not a sibling");
        assert_eq!(files_with_ext(out.path(), ".mp4"), vec!["seg.mp4"]);
        assert_eq!(
            stream_kinds(Path::new(&second.path)),
            vec!["audio", "video"],
            "the picture is still there"
        );
        assert!(!wav.exists(), "now the capture is cleared");
        assert!(files_with_ext(cap.path(), ".delivered").is_empty());
    }
}
