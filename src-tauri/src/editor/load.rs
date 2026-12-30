//! Opening a recording: what it is, its waveform, and what the ear should know
//! (clipping, a dead channel).

use super::*;

/// Probe a recording's duration/streams for the editor's first paint.
#[cfg(not(feature = "editor"))]
pub async fn load_recording(_input_path: &str) -> AppResult<EditorMediaInfo> {
    disabled("load")
}

/// Decode the audio to a renderer waveform (peaks + sample rate).
#[cfg(not(feature = "editor"))]
pub async fn peaks<F>(_input_path: &str, _on_progress: F) -> AppResult<EditorPeaks>
where
    F: Fn(f32),
{
    disabled("peaks")
}

/// Grant the webview's `asset://` scope read access to ONE media file.
#[cfg(not(feature = "editor"))]
pub fn allow_asset_path<F>(_input_path: &str, _grant: F) -> AppResult<()>
where
    F: FnOnce(&Path) -> AppResult<()>,
{
    disabled("allowAssetPath")
}

/// Probe a recording: spawn ffprobe with the core's argv, parse its output with
/// the core. HARDWARE-UNVERIFIED — needs real media.
#[cfg(feature = "editor")]
pub async fn load_recording(input_path: &str) -> AppResult<EditorMediaInfo> {
    use sundayrec_core::editor::{ffprobe_load_args, parse_probe_output};

    if !std::path::Path::new(input_path).exists() {
        return Err(AppError::Validation("file_not_found".into()));
    }
    let args = ffprobe_load_args(input_path);
    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    // ffprobe is a one-shot probe → `std::process::Command::output()` is enough
    // (no streaming). We resolve the sidecar through the shared media module.
    let output = crate::util::hidden_command(crate::media::ffmpeg::ffprobe_path())
        .args(&arg_refs)
        .output()
        .await
        .map_err(|e| AppError::Recording(format!("ffprobe spawn: {e}")))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let p = parse_probe_output(&stdout);
    if !p.has_audio && !p.has_video {
        return Err(AppError::Recording(
            "ffprobe found no audio or video stream".into(),
        ));
    }
    Ok(EditorMediaInfo {
        duration_sec: p.duration_sec,
        has_video: p.has_video,
        has_audio: p.has_audio,
        channels: p.channels,
        sample_fmt: p.sample_fmt,
        sample_rate: p.sample_rate,
    })
}

/// Read the waveform cache for `input_path`, if one is present AND still
/// describes this exact file. Returns the dequantised peaks. Never errors: a
/// missing, corrupt, stale, or wrong-version cache is simply a miss.
#[cfg(feature = "editor")]
pub(super) fn read_peaks_cache(
    input_path: &str,
    size_bytes: u64,
    mtime_ms: u64,
) -> Option<Vec<f32>> {
    use sundayrec_core::editor::{cache_is_fresh, dequantize_peaks};

    let cache: PeaksCache = read_sidecar_typed(input_path, EditorSidecar::Peaks)?;
    cache_is_fresh(
        cache.version,
        EDITOR_CACHE_VERSION,
        cache.size_bytes,
        cache.mtime_ms,
        Some(cache.per_sec),
        size_bytes,
        mtime_ms,
    )
    .then(|| dequantize_peaks(&cache.peaks))
}

/// The waveform: 100 peaks per second of the 8 kHz mono mix — the SAME rate the renderer's
/// waveform indexes against (`pi = sec*100`). Cached next to the recording, so every reopen is a
/// file read instead of a full decode.
///
/// B4a: a cache miss is not a decode of its own any more. It is the open round ([`open`]): ONE
/// ffmpeg read of the file, in its own rate and channels, that the waveform,
/// the channel diagnosis and «Tale» all share, with the 8 kHz mix made in Rust
/// ([`sundayrec_core::open_read`]). Whoever of them asks first starts the read, and the rest find
/// it done or wait for it.
///
/// What this replaced (P3): a full decode to an 8 kHz WAV written into a per-call temp dir that
/// was NEVER deleted, then read back into RAM in its entirety. Then (until B4a): a decode of its
/// own to a pipe, a few kB of buffer, and a second, third and fourth decode for the rest.
///
/// `on_progress` receives the read's 0..1 fraction, measured as frames folded in over the frames
/// the probed duration implies. Callers that want no progress pass `|_| {}`.
///
/// HARDWARE-UNVERIFIED (the decode itself is proven only by the smoke test).
#[cfg(feature = "editor")]
pub async fn peaks<F>(input_path: &str, on_progress: F) -> AppResult<EditorPeaks>
where
    F: Fn(f32),
{
    use sundayrec_core::editor::{PEAKS_PER_SEC, PEAKS_SAMPLE_RATE, quantize_peaks};

    let Some((size_bytes, mtime_ms)) = media_stat(input_path) else {
        return Err(AppError::Validation("file_not_found".into()));
    };

    // Cache hit → no ffmpeg at all. This is the whole point: reopening a service
    // paints its waveform in the time it takes to read a few MB of JSON.
    if let Some(cached) = read_peaks_cache(input_path, size_bytes, mtime_ms) {
        return Ok(EditorPeaks {
            peaks: cached,
            sample_rate: PEAKS_SAMPLE_RATE,
        });
    }

    // First decode of this file in this build — a good moment to clear out the
    // temp dirs older versions leaked here.
    sweep_editor_temp_once();

    let engine = ExportEngine::new();
    let opened = open::opened(&engine, input_path, &on_progress).await?;
    // The decode IS done, whatever the byte arithmetic came to (an ffprobe duration is a
    // container header and can be a little short or long). Say so once, unconditionally, so the
    // bar always reaches the end — and so a source whose duration could not be probed still gets
    // one honest event.
    on_progress(1.0);

    let peaks = opened.peaks.clone();
    // Best-effort cache write: a read-only folder or a full disk costs a
    // recompute next time, never an error here (same contract as the autosave
    // sidecars).
    let cache = PeaksCache {
        version: EDITOR_CACHE_VERSION,
        size_bytes,
        mtime_ms,
        per_sec: PEAKS_PER_SEC,
        peaks: quantize_peaks(&peaks),
    };
    if let Ok(json) = serde_json::to_string(&cache) {
        let _ = write_sidecar_raw(input_path, EditorSidecar::Peaks, &json);
    }

    Ok(EditorPeaks {
        peaks,
        sample_rate: PEAKS_SAMPLE_RATE,
    })
}

/// Grant the webview's `asset://` scope read access to ONE media file, handing
/// the actual grant to `grant` (the caller owns the `AppHandle`; this seam owns
/// the "does it exist" decision and the feature gate).
///
/// The static `assetProtocol.scope.allow` globs in `tauri.conf.json` only cover
/// the standard user folders. Churches record straight onto an external drive or
/// a mounted share, and those paths match NO glob — the `<audio src="asset://…">`
/// then fails with an opaque media error and playback is simply dead. The scope
/// is extendable at runtime, so we widen it one file at a time (never a
/// directory) right before the element is pointed at it.
#[cfg(feature = "editor")]
pub fn allow_asset_path<F>(input_path: &str, grant: F) -> AppResult<()>
where
    F: FnOnce(&Path) -> AppResult<()>,
{
    let path = Path::new(input_path);
    if !path.exists() {
        return Err(AppError::Validation("file_not_found".into()));
    }
    grant(path)
}

/// Is one side of the recording dead? Reads the channel meter the open round already ran (one
/// decode shared with the waveform and «Tale»). Never an error: a recording that cannot be read
/// says nothing, and the editor then says nothing too.
#[cfg(feature = "editor")]
pub async fn channel_check(input_path: &str) -> EditorChannelCheck {
    let engine = ExportEngine::new();
    let dead_side = match open::opened(&engine, input_path, &|_| {}).await {
        Ok(opened) => dead_side_of(opened.levels.levels),
        Err(_) => None,
    };
    EditorChannelCheck { dead_side }
}

#[cfg(not(feature = "editor"))]
pub async fn channel_check(_input_path: &str) -> EditorChannelCheck {
    EditorChannelCheck { dead_side: None }
}

/// The side code for measured levels. Mono (no right peak) has nothing to compare. Pure.
#[cfg_attr(not(feature = "editor"), allow(dead_code))]
pub(super) fn dead_side_of(
    levels: Option<sundayrec_core::levels::ChannelLevels>,
) -> Option<String> {
    use sundayrec_core::processing::{ChannelLevelsDb, DeadSide, dead_channel};
    let l = levels?;
    let side = dead_channel(ChannelLevelsDb {
        peak_left_db: l.peak_db_left,
        peak_right_db: l.peak_db_right?,
        rms_left_db: l.rms_db_left,
        rms_right_db: l.rms_db_right,
    })?;
    Some(
        match side {
            DeadSide::Left => "left",
            DeadSide::Right => "right",
        }
        .to_string(),
    )
}

/// Where the recording clips: one streamed decode of the whole source, no cuts and no chain
/// (the damage is in the file; the page hides marks inside removed regions). Superseded by a
/// newer scan and by [`cancel_listen_prepare`], like [`level_plan`].
#[cfg(feature = "editor")]
pub async fn clip_scan(input_path: &str) -> AppResult<ClipScan> {
    let work = async {
        if !std::path::Path::new(input_path).exists() {
            return Err(AppError::Validation("file_not_found".into()));
        }
        let engine = ExportEngine::new();
        let info = load_recording(input_path).await?;
        let fmt = pcm::pcm_format(info.sample_rate, info.channels);
        let duration = info.duration_sec;
        if !duration.is_finite() || duration <= 0.0 {
            return Err(AppError::Validation("invalid_duration".into()));
        }
        let runs = pcm::scan_clips(&engine, input_path, duration, fmt, export_stall_ms())
            .await?
            .into_iter()
            .map(|r| ClipRun {
                start_sec: r.start_sec,
                end_sec: r.end_sec,
            })
            .collect();
        Ok(ClipScan { runs })
    };
    until_superseded(clip_epoch(), work)
        .await
        .unwrap_or_else(|| Err(AppError::Validation("clip_scan_superseded".into())))
}

/// No clip scan without the editor.
#[cfg(not(feature = "editor"))]
pub async fn clip_scan(_input_path: &str) -> AppResult<ClipScan> {
    disabled("clipScan")
}

/// Which clip scan is the latest. Own epoch (see [`level_epoch`]).
#[cfg(any(feature = "editor", test))]
pub(super) fn clip_epoch() -> &'static tokio::sync::watch::Sender<u64> {
    static EPOCH: std::sync::OnceLock<tokio::sync::watch::Sender<u64>> = std::sync::OnceLock::new();
    EPOCH.get_or_init(|| tokio::sync::watch::channel(0).0)
}
