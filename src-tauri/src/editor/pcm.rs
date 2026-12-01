//! The shell half of the in-Rust loudness (B1b): spawn ffmpeg, move raw f32 PCM through
//! [`sundayrec_core::pcm_stream`], and keep cancel, the stall budget and progress working while
//! the work runs on a blocking thread.
//!
//! A mastered export is three steps (the decision between "stage the processed PCM on disk" and
//! "run the chain twice" is in docs/archive/LYDMOTOR.md: disk won, 95 s against 111 s on 90 minutes):
//!
//! 1. [`run_blocking`] over a [`Program`]: the cut recording is read as the playback engine plays
//!    it (M4R #6); Rust runs the audio chain over it ([`ChainReader`], B2b), meters it and copies
//!    it to a [`StagedPcm`] file.
//! 2. [`run_blocking`]: dry runs of the gain stage over the staged file until the limiter's cost
//!    in loudness is corrected (only when a limiter is planned).
//! 3. the encode (in `run_export_ffmpeg`): a [`Feed`] reads the staged file, applies the plan and
//!    writes it to the encoder's stdin.

use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use std::sync::Mutex;

use sundayrec_core::chain::{Chain, ChainReader};
use sundayrec_core::loudness::{GainPlan, LevelSpec, Loudness};
use sundayrec_core::pcm_stream::{self, PcmFormat, STAGED_PREFIX};

use super::program::Program;
use super::{
    EXPORT_PHASE_MEASURING, ExportEngine, bail_if_cancelled, ffmpeg_exit_error, spawn_stderr_tail,
};
use crate::error::{AppError, AppResult};

/// The encoder's feeder: reads the staged PCM, applies the plan, writes to ffmpeg's stdin. Called
/// once per encode attempt (a failed hardware render is retried in software, so it may run
/// twice). The `AtomicBool` is the abort flag: set once the pass is over or stalled.
pub(super) type Feed =
    Arc<dyn Fn(&mut dyn Write, &Arc<AtomicBool>) -> io::Result<()> + Send + Sync + 'static>;

/// The PCM format the processed signal is carried in: the source's own rate (never resampled
/// here) and its channel layout, mono kept mono and anything else carried as stereo. A source the
/// probe could not describe is carried as 48 kHz stereo.
pub(super) fn pcm_format(source_rate: Option<u32>, channels: Option<u32>) -> PcmFormat {
    PcmFormat {
        sample_rate: source_rate.filter(|r| *r >= 8_000).unwrap_or(48_000),
        channels: if channels == Some(1) { 1 } else { 2 },
    }
}

/// The processed PCM parked in the OS temp dir between the measure and the encode. Deleted when
/// dropped, on every way out of the export; a crash leaves it for the startup sweep
/// ([`sundayrec_core::pcm_stream::is_staged_pcm_name`]).
pub(super) struct StagedPcm {
    path: PathBuf,
}

impl StagedPcm {
    pub(super) fn new() -> Self {
        Self {
            path: std::env::temp_dir().join(format!(
                "{STAGED_PREFIX}{}.f32",
                uuid::Uuid::now_v7().simple()
            )),
        }
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for StagedPcm {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Bytes the staged copy of `seconds` of audio takes.
pub(super) fn staged_bytes(fmt: PcmFormat, seconds: f64) -> u64 {
    (seconds.max(0.0) * fmt.bytes_per_second() as f64) as u64
}

/// A reader that fails (rather than blocks or ends quietly) once `abort` is set.
pub(super) struct Abortable<R> {
    pub(super) inner: R,
    pub(super) abort: Arc<AtomicBool>,
}

impl<R: Read> Read for Abortable<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.abort.load(Ordering::Relaxed) {
            return Err(io::Error::other("aborted"));
        }
        self.inner.read(buf)
    }
}

/// A blocking [`Read`] over a tokio pipe, for use on a `spawn_blocking` thread.
struct PipeReader<R> {
    rt: tokio::runtime::Handle,
    inner: R,
}

impl<R: tokio::io::AsyncRead + Unpin> Read for PipeReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        use tokio::io::AsyncReadExt;
        self.rt.block_on(self.inner.read(buf))
    }
}

/// A blocking [`Write`] over a tokio pipe, for use on a `spawn_blocking` thread. Dropping it
/// closes the pipe, which is how the encoder learns the input has ended.
pub(super) struct PipeWriter<W> {
    pub(super) rt: tokio::runtime::Handle,
    pub(super) inner: W,
}

impl<W: tokio::io::AsyncWrite + Unpin> Write for PipeWriter<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        use tokio::io::AsyncWriteExt;
        self.rt.block_on(self.inner.write(buf))
    }

    fn flush(&mut self) -> io::Result<()> {
        use tokio::io::AsyncWriteExt;
        self.rt.block_on(self.inner.flush())
    }
}

/// Watch a blocking job: report its progress, enforce the stall budget, honour a cancel.
///
/// `frames` is what the job reports (frames done, any monotone count against `total`); `abort`
/// is set when the job should stop. A cancel or a stall also kills whatever ffmpeg is parked in
/// `engine`. Errors are the bare `cancelled` / `timeout` codes the renderer maps; otherwise the
/// job's own io result is handed back for the caller to interpret.
#[allow(clippy::too_many_arguments)] // one call site per pass, each argument a different fact
async fn drive<T, P>(
    engine: &ExportEngine,
    mut job: tokio::task::JoinHandle<io::Result<T>>,
    frames: &AtomicU64,
    abort: &AtomicBool,
    total: u64,
    stall_ms: u64,
    span: (f32, f32),
    phase: &str,
    on_progress: &P,
) -> AppResult<io::Result<T>>
where
    P: Fn(f32, &str),
{
    let stall = Duration::from_millis(stall_ms);
    let mut ticker = tokio::time::interval(Duration::from_millis(200));
    let mut last_frames = 0u64;
    let mut last_advance = Instant::now();
    let mut last_pct = span.0;
    let mut why: Option<&'static str> = None;
    let joined = loop {
        tokio::select! {
            r = &mut job => break r,
            _ = ticker.tick() => {
                let now_frames = frames.load(Ordering::Relaxed);
                if now_frames != last_frames {
                    last_frames = now_frames;
                    last_advance = Instant::now();
                    if total > 0 {
                        let frac = (now_frames as f64 / total as f64).clamp(0.0, 1.0) as f32;
                        let pct = span.0 + frac * (span.1 - span.0);
                        if pct > last_pct {
                            last_pct = pct;
                            on_progress(pct.clamp(0.0, 99.0), phase);
                        }
                    }
                }
                if why.is_none() {
                    if engine.is_cancelled() {
                        why = Some("cancelled");
                    } else if last_advance.elapsed() >= stall {
                        why = Some("timeout");
                    }
                    if why.is_some() {
                        abort.store(true, Ordering::Relaxed);
                        if let Some(mut c) = engine.take() {
                            let _ = c.kill().await;
                        }
                    }
                }
            }
        }
    };
    let result = joined.map_err(|e| AppError::Recording(format!("export worker: {e}")))?;
    if let Some(code) = why {
        return Err(AppError::Recording(code.into()));
    }
    if engine.is_cancelled() {
        return Err(AppError::Recording("cancelled".into()));
    }
    Ok(result)
}

/// Sets the abort flag when dropped. A caller that drops the export future (a superseded clip
/// scan, level plan or listen preparation) would otherwise leave the blocking decode running to
/// the end of the file: `drive` only raises `abort` itself on a stall or a cancel.
struct AbortOnDrop(Arc<AtomicBool>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// Run `job` on a blocking thread under [`drive`]'s watch (no ffmpeg of its own: the dry runs).
/// `job` gets the frame counter and the abort flag.
#[allow(clippy::too_many_arguments)]
pub(super) async fn run_blocking<T, P, J>(
    engine: &ExportEngine,
    total: u64,
    stall_ms: u64,
    span: (f32, f32),
    phase: &str,
    on_progress: &P,
    job: J,
) -> AppResult<T>
where
    T: Send + 'static,
    P: Fn(f32, &str),
    J: FnOnce(Arc<AtomicU64>, Arc<AtomicBool>) -> io::Result<T> + Send + 'static,
{
    bail_if_cancelled(engine)?;
    let frames = Arc::new(AtomicU64::new(0));
    let abort = Arc::new(AtomicBool::new(false));
    let _abort_on_drop = AbortOnDrop(abort.clone());
    let handle = {
        let (f, a) = (frames.clone(), abort.clone());
        tokio::task::spawn_blocking(move || job(f, a))
    };
    drive(
        engine,
        handle,
        &frames,
        &abort,
        total,
        stall_ms,
        span,
        phase,
        on_progress,
    )
    .await?
    .map_err(|e| AppError::Recording(format!("export pcm: {e}")))
}

/// Spawn ffmpeg with `args` (ending in the raw-PCM output options), feed its stdout to `consume`
/// on a blocking thread and wait for both. The child is parked in `engine` so Avbryt reaches it.
#[allow(clippy::too_many_arguments)]
pub(super) async fn run_chain<T, P, C>(
    engine: &ExportEngine,
    args: &[String],
    total_frames: u64,
    stall_ms: u64,
    span: (f32, f32),
    phase: &str,
    on_progress: &P,
    consume: C,
) -> AppResult<T>
where
    T: Send + 'static,
    P: Fn(f32, &str),
    C: FnOnce(&mut dyn Read, &AtomicU64) -> io::Result<T> + Send + 'static,
{
    bail_if_cancelled(engine)?;
    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let mut child = crate::util::hidden_command(crate::media::ffmpeg::ffmpeg_path())
        .args(&arg_refs)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| AppError::Recording(format!("export spawn: {e}")))?;
    let stdout = child.stdout.take();
    let stderr_task = spawn_stderr_tail(child.stderr.take());
    engine.hold(child);
    // Lost-cancel guard, as in `run_export_ffmpeg`.
    if engine.is_cancelled()
        && let Some(mut c) = engine.take()
    {
        let _ = c.kill().await;
    }

    let frames = Arc::new(AtomicU64::new(0));
    let abort = Arc::new(AtomicBool::new(false));
    let _abort_on_drop = AbortOnDrop(abort.clone());
    let handle = {
        let (f, a) = (frames.clone(), abort.clone());
        let rt = tokio::runtime::Handle::current();
        tokio::task::spawn_blocking(move || {
            let Some(out) = stdout else {
                return Err(io::Error::other("no stdout"));
            };
            let mut reader = Abortable {
                inner: PipeReader { rt, inner: out },
                abort: a,
            };
            consume(&mut reader, &f)
        })
    };
    let consumed = drive(
        engine,
        handle,
        &frames,
        &abort,
        total_frames,
        stall_ms,
        span,
        phase,
        on_progress,
    )
    .await;
    // Whatever the outcome, no ffmpeg may outlive this pass.
    let child = engine.take();
    let consumed = match consumed {
        Ok(c) => c,
        Err(e) => {
            if let Some(mut c) = child {
                let _ = c.kill().await;
            }
            return Err(e);
        }
    };
    let status = match child {
        Some(mut c) => {
            match tokio::time::timeout(Duration::from_millis(stall_ms), c.wait()).await {
                Ok(r) => r.map_err(|e| AppError::Recording(format!("export wait: {e}")))?,
                Err(_elapsed) => {
                    let _ = c.kill().await;
                    return Err(AppError::Recording("timeout".into()));
                }
            }
        }
        None => return Err(AppError::Recording("cancelled".into())),
    };
    let tail = stderr_task.await.unwrap_or_default();
    if !status.success() {
        return Err(ffmpeg_exit_error(&tail));
    }
    consumed.map_err(|e| AppError::Recording(format!("export pcm: {e}")))
}

/// The measured, planned and parked programme an export encodes from.
pub(super) struct MasteredPcm {
    pub(super) staged: StagedPcm,
    pub(super) fmt: PcmFormat,
    /// The plan to render with (already corrected for the limiter's cost in loudness).
    pub(super) plan: GainPlan,
    /// Frames in the staged copy.
    pub(super) frames: u64,
    /// The auto-level target, LUFS (0 with a raw gain or no level stage).
    pub(super) target_lufs: f64,
    /// True when the level stage levelled the programme. False for a chain-only export (the
    /// plan is then "leave the level alone") and for a programme that measured as silence.
    pub(super) levelled: bool,
}

impl MasteredPcm {
    /// The duration of the staged programme, seconds.
    pub(super) fn seconds(&self) -> f64 {
        self.frames as f64 / f64::from(self.fmt.sample_rate)
    }

    /// The `Feed` that reads the staged copy, applies the plan and writes the levelled PCM to
    /// the encoder. The loudness of what it wrote lands in `measured`.
    pub(super) fn feed(&self, measured: Arc<Mutex<Option<Loudness>>>) -> Feed {
        let (path, fmt, plan) = (self.staged.path().to_path_buf(), self.fmt, self.plan);
        Arc::new(move |w: &mut dyn Write, abort: &Arc<AtomicBool>| {
            let file = std::fs::File::open(&path)?;
            let mut src = Abortable {
                inner: std::io::BufReader::with_capacity(1 << 20, file),
                abort: abort.clone(),
            };
            let (out, _) = pcm_stream::render(&mut src, fmt, &plan, Some(w), true, |_| {})?;
            *measured.lock().unwrap_or_else(|e| e.into_inner()) = out;
            Ok(())
        })
    }
}

/// Pass 1 and the plan (B1b, chain in Rust since B2b): ffmpeg decodes + cuts to raw PCM (no
/// `-af`), the audio chain runs in Rust ([`ChainReader`]), the result is metered while a copy is
/// parked, and with a level stage the gain is planned and the limiter's cost in loudness
/// settled. Without a level stage the plan is "leave the level alone" (chain-only export).
///
/// A programme that measures as silence or room tone is returned with the chain applied and no
/// gain (`levelled == false`): the caller exports the cut as it is. Progress: 0–45 % for the
/// measure, 45–50 % for the dry runs, both `measuring`.
#[allow(clippy::too_many_arguments)] // one call site; each argument is a different fact
pub(super) async fn measure_and_plan<P>(
    engine: &ExportEngine,
    source: &str,
    chain: &Chain,
    level: &LevelSpec,
    keeps: &[sundayrec_core::editor::KeepSegment],
    source_duration: f64,
    fmt: PcmFormat,
    stall_ms: u64,
    on_progress: &P,
) -> AppResult<MasteredPcm>
where
    P: Fn(f32, &str),
{
    // The chain is built for the decoded format; an out-channel count that differs (a mono
    // source upmixed by channel repair) is the format of everything after it.
    let built = chain
        .build(fmt.sample_rate as f32, fmt.channels)
        .map_err(|e| AppError::Recording(format!("audio chain: {e}")))?;
    let fmt_in = fmt;
    let fmt = PcmFormat {
        sample_rate: fmt_in.sample_rate,
        channels: built.out_channels(),
    };
    let program = Program::new(source, keeps, source_duration, fmt_in);

    // The parked copy needs room too. Refuse BEFORE spending minutes on the measure, with the
    // same code the output-folder guard uses.
    let need = staged_bytes(fmt, program.seconds());
    if let Ok(free) = fs4::available_space(std::env::temp_dir())
        && free < need.saturating_add(STAGING_MARGIN_BYTES)
    {
        tracing::warn!(
            free_bytes = free,
            need_bytes = need,
            "export refused: no room to stage the processed audio"
        );
        return Err(AppError::Recording(format!(
            "disk_low_for_export: {} MB free, ~{} MB needed",
            free / 1_000_000,
            need.saturating_add(STAGING_MARGIN_BYTES) / 1_000_000
        )));
    }

    let staged = StagedPcm::new();
    let total_frames = program.frames();
    let path = staged.path().to_path_buf();
    super::count_analysis_decode(source, super::Decode::Staging);
    let (input, frames) = run_blocking(
        engine,
        total_frames,
        stall_ms,
        (0.0, 45.0),
        EXPORT_PHASE_MEASURING,
        on_progress,
        move |done, abort| {
            let mut r = program.reader(&abort);
            let file = std::fs::File::create(&path)?;
            let mut w = std::io::BufWriter::with_capacity(1 << 20, file);
            let mut processed = ChainReader::new(&mut r, built);
            let out = pcm_stream::measure(&mut processed, fmt, Some(&mut w), |n| {
                done.store(n, Ordering::Relaxed)
            })?;
            w.flush()?;
            Ok(out)
        },
    )
    .await?;

    if level.is_identity() {
        // Chain only: the signal keeps the level the chain gave it.
        return Ok(MasteredPcm {
            staged,
            fmt,
            plan: unity_plan(),
            frames,
            target_lufs: 0.0,
            levelled: false,
        });
    }
    let plan = level.plan(&input);
    if !plan.measurable {
        return Ok(MasteredPcm {
            staged,
            fmt,
            plan: unity_plan(),
            frames,
            target_lufs: level.target_lufs(),
            levelled: false,
        });
    }
    tracing::info!(
        auto_level = level.auto_level,
        input_lufs = input.integrated_lufs,
        input_true_peak = input.true_peak_dbtp,
        gain_db = plan.gain_db,
        limiter = plan.limiter.is_some(),
        peak_overshoot_db = plan.peak_overshoot_db,
        "level plan"
    );

    // With a limiter in the plan, find out what it costs in loudness and correct the gain.
    // Only auto-level settles: a raw gain is what it says, the limiter takes the peaks and
    // nothing is corrected back up to a target.
    let settled = if plan.limiter.is_some() && level.auto_level {
        let path = staged.path().to_path_buf();
        run_blocking(
            engine,
            // The first round is the one that counts; later rounds only top the bar up.
            frames.saturating_mul(2),
            stall_ms,
            (45.0, 50.0),
            EXPORT_PHASE_MEASURING,
            on_progress,
            move |done, abort| {
                pcm_stream::settle(
                    &input,
                    plan,
                    fmt,
                    || {
                        Ok(Abortable {
                            inner: std::io::BufReader::with_capacity(
                                1 << 20,
                                std::fs::File::open(&path)?,
                            ),
                            abort: abort.clone(),
                        })
                    },
                    |round, n| done.store(round as u64 * frames + n, Ordering::Relaxed),
                )
            },
        )
        .await?
    } else {
        pcm_stream::Settled {
            plan,
            dry_run_output: None,
            rounds: 0,
        }
    };
    tracing::info!(
        gain_db = settled.plan.gain_db,
        dry_runs = settled.rounds,
        "level plan settled"
    );
    Ok(MasteredPcm {
        staged,
        fmt,
        plan: settled.plan,
        frames,
        target_lufs: if level.auto_level {
            level.target_lufs()
        } else {
            0.0
        },
        levelled: true,
    })
}

/// A jingle levelled by the SAME preset as the programme, parked as raw f32 PCM in the OS temp
/// dir. Deleted when dropped; a crash leaves it for the startup sweep (it carries
/// [`STAGED_PREFIX`] and the `.f32` suffix).
pub(super) struct MasteredClip {
    staged: StagedPcm,
    pub(super) fmt: PcmFormat,
    /// Frames in the parked copy.
    frames: u64,
}

impl MasteredClip {
    pub(super) fn path(&self) -> &Path {
        self.staged.path()
    }

    pub(super) fn seconds(&self) -> f64 {
        self.frames as f64 / f64::from(self.fmt.sample_rate)
    }
}

/// The sentence-carrying refusal for a jingle ffprobe or the decoder cannot make sense of.
/// Same code a stored-but-gone clip gets (`commands::editor::export_clip_error`).
fn clip_unusable() -> AppError {
    AppError::Validation(
        "export_clip_unusable: the saved intro or outro clip cannot be used".into(),
    )
}

/// Level one jingle with the programme's mastering preset (no speech chain: a jingle is
/// music, the chain's de-essing and compression are for a voice). Same measure, same gain
/// plan, same true-peak limiter as the sermon, so intro, sermon and outro all sit at the
/// preset's target and the finished file measures at it too. The levelled clip is parked as
/// raw f32 PCM at the clip's own rate and layout; the concat graph pins it to the source's.
pub(super) async fn master_clip(
    engine: &ExportEngine,
    clip: &str,
    level: &LevelSpec,
    stall_ms: u64,
) -> AppResult<MasteredClip> {
    let info = super::load_recording(clip)
        .await
        .map_err(|_| clip_unusable())?;
    if !info.has_audio || !(info.duration_sec.is_finite() && info.duration_sec > 0.0) {
        return Err(clip_unusable());
    }
    let fmt = pcm_format(info.sample_rate, info.channels);
    let keeps = [sundayrec_core::editor::KeepSegment {
        start: 0.0,
        end: info.duration_sec,
    }];
    let m = measure_and_plan(
        engine,
        clip,
        &Chain::default(),
        level,
        &keeps,
        info.duration_sec,
        fmt,
        stall_ms,
        &|_, _| {},
    )
    .await?;
    let out = StagedPcm::new();
    let (src, dst, fmt, plan) = (
        m.staged.path().to_path_buf(),
        out.path().to_path_buf(),
        m.fmt,
        m.plan,
    );
    let frames = tokio::task::spawn_blocking(move || -> io::Result<u64> {
        let mut r = io::BufReader::with_capacity(1 << 20, std::fs::File::open(src)?);
        let mut w = io::BufWriter::with_capacity(1 << 20, std::fs::File::create(dst)?);
        let (_, frames) = pcm_stream::render(&mut r, fmt, &plan, Some(&mut w), false, |_| {})?;
        w.flush()?;
        Ok(frames)
    })
    .await
    .map_err(|e| AppError::Recording(format!("jingle level: {e}")))?
    .map_err(|e| AppError::Recording(format!("jingle level: {e}")))?;
    drop(m);
    Ok(MasteredClip {
        staged: out,
        fmt,
        frames,
    })
}

/// The loudness of the whole PROGRAMME the export will encode: the cut, run through `chain`,
/// metered and thrown away (no staged copy, so no disk and no dry runs). This is what the
/// windowed preview levels against, so a 20-second window gets the gain the export gives the
/// programme and not the gain that happens to suit those 20 seconds (M2R #3c). It costs one
/// full chain pass, the same as the export's own measure.
#[allow(clippy::too_many_arguments)] // one call site; each argument is a different fact
pub(super) async fn measure_program<P>(
    engine: &ExportEngine,
    source: &str,
    chain: &Chain,
    keeps: &[sundayrec_core::editor::KeepSegment],
    source_duration: f64,
    fmt: PcmFormat,
    stall_ms: u64,
    on_progress: &P,
) -> AppResult<Loudness>
where
    P: Fn(f32, &str),
{
    let built = chain
        .build(fmt.sample_rate as f32, fmt.channels)
        .map_err(|e| AppError::Recording(format!("audio chain: {e}")))?;
    let fmt_out = PcmFormat {
        sample_rate: fmt.sample_rate,
        channels: built.out_channels(),
    };
    let program = Program::new(source, keeps, source_duration, fmt);
    let total_frames = program.frames();
    super::count_analysis_decode(source, super::Decode::Programme);
    let (loud, _frames) = run_blocking(
        engine,
        total_frames,
        stall_ms,
        (0.0, 100.0),
        EXPORT_PHASE_MEASURING,
        on_progress,
        move |done, abort| {
            let mut r = program.reader(&abort);
            let mut processed = ChainReader::new(&mut r, built);
            pcm_stream::measure(&mut processed, fmt_out, None, |n| {
                done.store(n, Ordering::Relaxed)
            })
        },
    )
    .await?;
    Ok(loud)
}

/// Where the source itself clips: the whole file through the programme reader (no cuts, no
/// chain), scanned block by block ([`sundayrec_core::clip_scan`]). Seconds from the start.
pub(super) async fn scan_clips(
    engine: &ExportEngine,
    source: &str,
    source_duration: f64,
    fmt: PcmFormat,
    stall_ms: u64,
) -> AppResult<Vec<sundayrec_core::clip_scan::ClipRun>> {
    let keeps = sundayrec_core::editor::build_keeps(&[], source_duration);
    let program = Program::new(source, &keeps, source_duration, fmt);
    let total_frames = program.frames();
    let rate = fmt.sample_rate;
    let channels = fmt.channels;
    super::count_analysis_decode(source, super::Decode::Programme);
    run_blocking(
        engine,
        total_frames,
        stall_ms,
        (0.0, 100.0),
        EXPORT_PHASE_MEASURING,
        &|_: f32, _: &str| {},
        move |done, abort| {
            let mut r = program.reader(&abort);
            let mut scan = sundayrec_core::clip_scan::ClipScanner::new(rate);
            let mut frames = 0u64;
            pcm_stream::for_each_block(&mut r, channels, |planar| {
                scan.feed(planar);
                frames += planar.first().map_or(0, Vec::len) as u64;
                done.store(frames, Ordering::Relaxed);
                Ok(())
            })?;
            Ok(scan.finish())
        },
    )
    .await
}

/// The plan that leaves the level alone: no gain, no limiter.
pub(super) fn unity_plan() -> GainPlan {
    GainPlan {
        gain_db: 0.0,
        limiter: None,
        target_lufs: 0.0,
        ceiling_dbtp: 0.0,
        peak_overshoot_db: 0.0,
        measurable: false,
    }
}

/// Headroom kept free beyond the staged copy itself.
const STAGING_MARGIN_BYTES: u64 = 256 * 1_000_000;

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn dropping_a_blocking_run_aborts_the_job() {
        let engine = ExportEngine::new();
        let (tx, rx) = std::sync::mpsc::channel::<Arc<AtomicBool>>();
        let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
        let run = run_blocking(
            &engine,
            0,
            60_000,
            (0.0, 1.0),
            "test",
            &|_, _| {},
            move |_frames, abort| {
                tx.send(abort.clone()).ok();
                // A decode that only ends when told to.
                while !abort.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                done_tx.send(()).ok();
                Ok(())
            },
        );
        // Let the job start, then drop the future the way `until_superseded` does.
        let _ = tokio::time::timeout(Duration::from_millis(300), run).await;
        let abort = rx
            .recv_timeout(Duration::from_secs(2))
            .expect("job started");
        assert!(
            abort.load(Ordering::Relaxed),
            "dropping the future sets abort"
        );
        done_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("the blocking job saw the flag and stopped");
    }

    #[test]
    fn pcm_format_keeps_mono_and_the_source_rate() {
        assert_eq!(
            pcm_format(Some(44_100), Some(1)),
            PcmFormat {
                sample_rate: 44_100,
                channels: 1
            }
        );
        assert_eq!(
            pcm_format(Some(96_000), Some(2)),
            PcmFormat {
                sample_rate: 96_000,
                channels: 2
            }
        );
        // Surround is carried as stereo; an unprobed source as 48 kHz stereo.
        assert_eq!(pcm_format(Some(48_000), Some(6)).channels, 2);
        assert_eq!(
            pcm_format(None, None),
            PcmFormat {
                sample_rate: 48_000,
                channels: 2
            }
        );
        // A nonsense rate is not trusted.
        assert_eq!(pcm_format(Some(0), Some(2)).sample_rate, 48_000);
    }

    #[test]
    fn staged_file_is_removed_when_dropped_and_named_for_the_sweep() {
        let path = {
            let staged = StagedPcm::new();
            std::fs::write(staged.path(), b"x").unwrap();
            let name = staged.path().file_name().unwrap().to_string_lossy();
            assert!(sundayrec_core::pcm_stream::is_staged_pcm_name(&name));
            staged.path().to_path_buf()
        };
        assert!(!path.exists());
    }

    #[test]
    fn staged_size_follows_the_format() {
        let fmt = PcmFormat {
            sample_rate: 48_000,
            channels: 2,
        };
        // 90 minutes of stereo f32 at 48 kHz: the "around 2 GB" the plan talks about.
        assert_eq!(staged_bytes(fmt, 5400.0), 2_073_600_000);
        assert_eq!(staged_bytes(fmt, -1.0), 0);
    }

    #[test]
    fn an_aborted_reader_fails_instead_of_reading() {
        let abort = Arc::new(AtomicBool::new(false));
        let mut r = Abortable {
            inner: &b"abcd"[..],
            abort: abort.clone(),
        };
        let mut buf = [0u8; 2];
        assert_eq!(r.read(&mut buf).unwrap(), 2);
        abort.store(true, Ordering::Relaxed);
        assert!(r.read(&mut buf).is_err());
    }
}
