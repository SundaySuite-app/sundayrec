#![cfg(test)]

use super::*;
use std::sync::{Arc, Mutex};

// Serialise the `SUNDAYREC_*` env overrides against the parallel suite.
// Shared with media/ffmpeg.rs's tests — env vars are process-global,
// so ONE lock must serialise every mutator (see its doc comment).
//
// F2-W7: `fetched_sidecar` comes from the same module — it used to be a
// local `is_file()`-only copy, which called the Windows CI job's 0-byte
// stub (ci.yml's "Stub ffmpeg sidecars" step) present and let the
// `Command::new(ffmpeg)` calls below run it — that fails to spawn (not
// a valid executable), turning every `_or_skips` test in this module
// into a hard panic on a lane that never has a real sidecar. The
// canonical helper also confirms the binary RUNS, so it skips cleanly
// there instead.
use crate::media::ffmpeg::tests::{ENV_LOCK, fetched_sidecar};

/// A sidecar, or `None` → the caller SKIPs — unless the lane REQUIRES
/// one (`SUNDAYREC_REQUIRE_SIDECAR=1`: ci.yml's `check` job,
/// `scripts/ci-local.sh`), in which case a missing binary is a panic.
///
/// A green run that measured nothing must not look like a green run that
/// measured everything: the audio bugs this file's smoke tests exist to
/// catch are invisible to every other kind of test.
pub(super) fn sidecar_or_skip(name: &str) -> Option<std::path::PathBuf> {
    match fetched_sidecar(name) {
        Some(p) => Some(p),
        None => {
            assert!(
                std::env::var_os("SUNDAYREC_REQUIRE_SIDECAR").is_none(),
                "SUNDAYREC_REQUIRE_SIDECAR=1 but no runnable {name} sidecar — \
                         run `npm run ffmpeg` first (a lane that requires the sidecar \
                         must not silently skip the measurements)"
            );
            eprintln!("SKIP: no fetched {name} sidecar (run `npm run ffmpeg`)");
            None
        }
    }
}

/// Generate a 2 s lavfi A/V source (testsrc video + sine audio) in `dir`
/// and return its path. HARDWARE-FREE — lavfi synthesises both streams.
fn lavfi_source(ffmpeg: &std::path::Path, dir: &std::path::Path) -> String {
    let src = dir.join("source.mp4");
    let r#gen = std::process::Command::new(ffmpeg)
        .args([
            "-hide_banner",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=320x240:rate=15:duration=2",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=2",
            "-shortest",
            "-pix_fmt",
            "yuv420p",
            "-y",
        ])
        .arg(&src)
        .output()
        .expect("ffmpeg should run to generate the lavfi source");
    assert!(
        r#gen.status.success(),
        "lavfi source generation failed: {}",
        String::from_utf8_lossy(&r#gen.stderr)
    );
    src.to_string_lossy().into_owned()
}

/// The peaks sidecar beside a media path.
fn sidecar_of(media: &str, suffix: &str) -> std::path::PathBuf {
    let p = std::path::Path::new(media);
    p.parent().unwrap().join(format!(
        "{}{suffix}",
        p.file_stem().unwrap().to_string_lossy()
    ))
}

/// Count the `sundayrec-editor-*` dirs currently in the OS temp root —
/// the leak the old peaks path produced one of per open.
fn legacy_temp_dir_count() -> usize {
    use sundayrec_core::editor::is_editor_temp_dir_name;
    std::fs::read_dir(std::env::temp_dir())
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.file_name().to_str().is_some_and(is_editor_temp_dir_name))
                .count()
        })
        .unwrap_or(0)
}

/// REAL clip scan: a 3 s tone that is overdriven between 1.0 s and 1.2 s (and clean
/// elsewhere) gives ONE mark near 1.0 s.
#[test]
fn clip_scan_finds_an_overdriven_stretch_or_skips() {
    // The scan probes the source first, so it needs ffprobe too (CI's
    // test job has only ffmpeg: skip there, like the export smokes).
    let (Some(ffmpeg), Some(ffprobe)) = (sidecar_or_skip("ffmpeg"), sidecar_or_skip("ffprobe"))
    else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("clipped.wav");
    let made = std::process::Command::new(&ffmpeg)
        .args([
            "-hide_banner",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=3,volume=4,volume=volume=6:enable='between(t,1,1.2)'",
            "-ac",
            "2",
            "-c:a",
            "pcm_s16le",
            "-y",
        ])
        .arg(&src)
        .output()
        .expect("ffmpeg should run");
    assert!(made.status.success());
    let rt = tokio::runtime::Runtime::new().unwrap();
    let scan = {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: serialised by ENV_LOCK; removed before releasing it.
        unsafe {
            std::env::set_var("SUNDAYREC_FFMPEG", &ffmpeg);
            std::env::set_var("SUNDAYREC_FFPROBE", &ffprobe);
        }
        let r = rt.block_on(clip_scan(&src.to_string_lossy()));
        unsafe {
            std::env::remove_var("SUNDAYREC_FFMPEG");
            std::env::remove_var("SUNDAYREC_FFPROBE");
        }
        r.expect("the scan should run")
    };
    assert_eq!(scan.runs.len(), 1, "got {:?}", scan.runs);
    assert!(
        (scan.runs[0].start_sec - 1.0).abs() < 0.1,
        "got {:?}",
        scan.runs
    );
    // The overdriven stretch is 1.0–1.2 s: the run reaches the end of it.
    assert!(scan.runs[0].end_sec > 1.1, "got {:?}", scan.runs);
}

/// REAL peaks over a real 2 s source: 100 buckets/second means 200 peaks,
/// they must actually carry the sine's amplitude, no temp dir is left
/// behind, and the sidecar cache is written.
#[test]
fn peaks_stream_a_lavfi_source_and_cache_it_or_skips() {
    // F2-C-E T7: `sidecar_or_skip`, not `fetched_sidecar` directly — the
    // latter skips unconditionally, even under `SUNDAYREC_REQUIRE_SIDECAR=1`
    // (ci.yml's `check` job), where a missing sidecar must panic instead.
    let Some(ffmpeg) = sidecar_or_skip("ffmpeg") else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let src = lavfi_source(&ffmpeg, dir.path());
    let rt = tokio::runtime::Runtime::new().unwrap();

    let before_dirs = legacy_temp_dir_count();
    // Collect the decode's progress ticks: the Fase 9 bar is only as
    // honest as this sink, and "it compiles" is not evidence that any
    // event ever leaves the read loop.
    let ticks = std::sync::Arc::new(std::sync::Mutex::new(Vec::<f32>::new()));
    let sink = ticks.clone();
    let first = {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: serialised by ENV_LOCK; removed before releasing it.
        unsafe { std::env::set_var("SUNDAYREC_FFMPEG", &ffmpeg) };
        let r = rt.block_on(peaks(&src, move |f| sink.lock().unwrap().push(f)));
        unsafe { std::env::remove_var("SUNDAYREC_FFMPEG") };
        r.expect("peaks should stream out of the lavfi source")
    };

    {
        let seen = ticks.lock().unwrap();
        assert!(
            !seen.is_empty(),
            "the waveform decode reported no progress at all — the bar \
                     would sit on «Analyserer bølgeform…» with nothing moving"
        );
        assert_eq!(
            seen.last().copied(),
            Some(1.0),
            "the last tick must be 1.0 so the bar always reaches the end; got {seen:?}"
        );
        let mut prev = 0.0f32;
        for f in seen.iter() {
            assert!(
                (0.0..=1.0).contains(f) && *f >= prev,
                "progress must be monotone within 0..1; got {seen:?}"
            );
            prev = *f;
        }
    }

    assert_eq!(first.sample_rate, 8000);
    // 2 s × 100 peaks/s. ±2 for the encoder's frame padding.
    let n = first.peaks.len() as i64;
    assert!(
        (198..=202).contains(&n),
        "a 2 s source must yield ~200 peaks at 100/s; got {n}"
    );
    // A 440 Hz sine is not silence.
    let max = first.peaks.iter().cloned().fold(0.0f32, f32::max);
    assert!(max > 0.1, "the sine's peaks came out flat: max {max}");
    assert!(
        first.peaks.iter().all(|p| (0.0..=1.0).contains(p)),
        "peaks must be normalised 0..1"
    );
    // The streaming path writes NOTHING to the OS temp dir.
    assert_eq!(
        legacy_temp_dir_count(),
        before_dirs,
        "the streaming peaks path must not create a temp dir"
    );

    // The cache landed beside the recording …
    let cache_path = sidecar_of(&src, ".peaks.json");
    assert!(
        cache_path.exists(),
        "expected a peaks cache at {}",
        cache_path.display()
    );

    // … and a second call comes back identical.
    let second = rt.block_on(peaks(&src, |_| {})).expect("second call");
    assert_eq!(second.peaks.len(), first.peaks.len());

    eprintln!(
        "editor peaks smoke: {} peaks (max {max:.3}) cached to {}",
        n,
        cache_path.display()
    );
}

/// The second open must READ the sidecar, not re-decode. Proven by
/// poisoning the cache with values ffmpeg could never produce and
/// demanding them back verbatim — with `SUNDAYREC_FFMPEG` unset, a
/// recompute would also have nowhere to find ffmpeg.
#[test]
fn peaks_second_open_reads_the_sidecar_or_skips() {
    // F2-C-E T7: `sidecar_or_skip`, not `fetched_sidecar` directly — the
    // latter skips unconditionally, even under `SUNDAYREC_REQUIRE_SIDECAR=1`
    // (ci.yml's `check` job), where a missing sidecar must panic instead.
    let Some(ffmpeg) = sidecar_or_skip("ffmpeg") else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let src = lavfi_source(&ffmpeg, dir.path());
    let rt = tokio::runtime::Runtime::new().unwrap();

    {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: serialised by ENV_LOCK; removed before releasing it.
        unsafe { std::env::set_var("SUNDAYREC_FFMPEG", &ffmpeg) };
        let r = rt.block_on(peaks(&src, |_| {}));
        unsafe { std::env::remove_var("SUNDAYREC_FFMPEG") };
        r.expect("first (computing) call");
    }

    // Poison the freshly-written cache, keeping its key intact.
    let cache_path = sidecar_of(&src, ".peaks.json");
    let mut cache: PeaksCache =
        serde_json::from_str(&std::fs::read_to_string(&cache_path).unwrap()).unwrap();
    cache.peaks = vec![255, 0, 255, 0];
    std::fs::write(&cache_path, serde_json::to_string(&cache).unwrap()).unwrap();

    let again = rt.block_on(peaks(&src, |_| {})).expect("cached call");
    assert_eq!(again.peaks.len(), 4, "a recompute would have given ~200");
    assert!((again.peaks[0] - 1.0).abs() < 1e-6);
    assert_eq!(again.peaks[1], 0.0);
    eprintln!("editor peaks smoke: second open served the sidecar verbatim");
}

/// A request and the places the command layer resolved for it (the
/// source, the jingles, the folder) — the two things `editor_export`
/// hands the seam. Derefs to the request, so a test tunes its knobs
/// (`case.podcast_audio = …`) as before.
pub(super) struct ExportCase {
    pub(super) req: EditorExportRequest,
    pub(super) inputs: ResolvedExport,
}

impl std::ops::Deref for ExportCase {
    type Target = EditorExportRequest;
    fn deref(&self) -> &EditorExportRequest {
        &self.req
    }
}

impl std::ops::DerefMut for ExportCase {
    fn deref_mut(&mut self) -> &mut EditorExportRequest {
        &mut self.req
    }
}

/// `""` is the «Samme mappe» default; anything else a picked folder.
fn folder_of(output_folder: &str) -> ExportFolder {
    if output_folder.is_empty() {
        ExportFolder::BesideSource
    } else {
        ExportFolder::Picked(output_folder.to_string())
    }
}

/// An export request for `input_path` into `output_folder` (pass `""`
/// for the "Samme mappe" default), cutting the middle 0.5 s out. Carries
/// a title so the zero-chapter metadata path (tags via `-metadata`, no
/// FFMETADATA input) is exercised on every real export.
fn cut_to_mp3_request(input_path: String, output_folder: &str) -> ExportCase {
    let req = EditorExportRequest {
        source_token: "t".into(),
        cut_regions: vec![EditorCutRegion {
            start: 0.75,
            end: 1.25,
        }],
        duration: 2.0,
        format: "mp3".into(),
        output_folder_token: None,
        bitrate: Some(128),
        bit_depth: None,
        podcast_audio: false,
        use_intro: false,
        use_outro: false,
        auto_level: false,
        trim_db: 0.0,
        gain_db: 0.0,
        title: Some("Søndag".into()),
        speaker: None,
        description: None,
        album: None,
        date: None,
        video_codec: None,
    };
    ExportCase {
        req,
        inputs: ResolvedExport {
            source: input_path,
            intro: None,
            outro: None,
            folder: folder_of(output_folder),
        },
    }
}

/// An export request with the knobs the quality tests turn. `cuts` are
/// `(start, end)` pairs on the source timeline.
fn export_request(
    input_path: &str,
    output_folder: &str,
    format: &str,
    cuts: &[(f64, f64)],
    duration: f64,
) -> ExportCase {
    let req = EditorExportRequest {
        source_token: "t".into(),
        cut_regions: cuts
            .iter()
            .map(|(start, end)| EditorCutRegion {
                start: *start,
                end: *end,
            })
            .collect(),
        duration,
        format: format.to_string(),
        output_folder_token: None,
        bitrate: None,
        bit_depth: None,
        podcast_audio: false,
        use_intro: false,
        use_outro: false,
        auto_level: false,
        trim_db: 0.0,
        gain_db: 0.0,
        title: None,
        speaker: None,
        description: None,
        album: None,
        date: None,
        video_codec: None,
    };
    ExportCase {
        req,
        inputs: ResolvedExport {
            source: input_path.to_string(),
            intro: None,
            outro: None,
            folder: folder_of(output_folder),
        },
    }
}

/// Generate an audio-only lavfi source with an 18 dB LOUDNESS STEP in
/// the middle: a quiet first half (~-38 dBFS) and a loud second half
/// (~-20 dBFS), at `rate` Hz for `secs` seconds. (lavfi's `sine` is
/// itself ~-18 dBFS, hence the absolute levels.)
///
/// The step is what makes it a real loudness-measurement subject: keep
/// one half and the integrated loudness of what gets ENCODED is ~18 LU
/// away from the loudness of the whole file — so a two-pass that
/// measures the file instead of the edit misses by a mile, while each
/// half on its own is uniform enough (LRA ≈ 0) for the honest two-pass
/// to land on the target within a fraction of a LU.
fn lavfi_dynamic_tone(
    ffmpeg: &std::path::Path,
    dir: &std::path::Path,
    name: &str,
    rate: u32,
    secs: f64,
) -> String {
    let src = dir.join(name);
    let r#gen = std::process::Command::new(ffmpeg)
        .args([
            "-hide_banner",
            "-f",
            "lavfi",
            "-i",
            &format!("sine=frequency=440:sample_rate={rate}:duration={secs}"),
            "-af",
            // Single quotes protect the commas from the FILTER parser
            // (this reaches ffmpeg as one argv element — no shell).
            &format!(
                "volume='if(lt(t,{}),0.1,0.8)':eval=frame",
                (secs / 2.0).round()
            ),
            "-y",
        ])
        .arg(&src)
        .output()
        .expect("ffmpeg should run to generate the dynamic tone source");
    assert!(
        r#gen.status.success(),
        "dynamic tone generation failed: {}",
        String::from_utf8_lossy(&r#gen.stderr)
    );
    src.to_string_lossy().into_owned()
}

/// A lavfi tone that alternates between two levels every `step_secs`,
/// with the levels chosen to give a WIDE loudness range.
///
/// Unlike [`lavfi_dynamic_tone`] the two levels are only ~15 dB apart and
/// each segment is longer than the 3 s short-term window, which is what
/// makes the range MEASURABLE: EBU R128 gates blocks more than 20 LU
/// under the programme loudness out of the LRA entirely, so a −40/−10
/// alternation measures a LOW range, not a high one, and a 2 s
/// alternation smears both levels into every short-term window. Both
/// levels also sit under the presets' compressor thresholds, so the
/// preset chain passes the range through instead of squashing it.
///
/// The result measures LRA ≈ 15 — over every preset's LRA target, which
/// is exactly what a gain rider would have squeezed.
fn lavfi_wide_range_tone(
    ffmpeg: &std::path::Path,
    dir: &std::path::Path,
    name: &str,
    secs: f64,
    step_secs: f64,
) -> String {
    lavfi_tone(
        ffmpeg,
        dir,
        name,
        secs,
        // −39 dBFS / −24 dBFS on lavfi's −18.06 dBFS sine.
        &format!(
            "if(lt(mod(t,{}),{step_secs}),0.0891,0.5012)",
            step_secs * 2.0
        ),
    )
}

/// A lavfi tone with a QUIET body and rare, brief loud transients — the
/// synthetic stand-in for a sermon at a sane level with a cough, a
/// dropped hymnal or a hand on the mic in it.
///
/// High crest factor is the point: the bursts are too short to lift the
/// gated integrated loudness much, but they set the true peak. That gap
/// (≈ 20 dB) is what makes the preset's target unreachable with a single
/// gain — the case that needs the true-peak limiter.
fn lavfi_peaky_tone(
    ffmpeg: &std::path::Path,
    dir: &std::path::Path,
    name: &str,
    secs: f64,
) -> String {
    // Body ≈ −22.7 dBFS; 5 ms bursts at ≈ −1.2 dBFS every 2 s.
    lavfi_tone(ffmpeg, dir, name, secs, "if(lt(mod(t,2),0.005),7.0,0.584)")
}

/// Render a 440 Hz lavfi sine through a per-frame `volume` expression.
/// The expression reaches ffmpeg as ONE argv element inside single
/// quotes, so its commas belong to the filter parser, not a shell.
fn lavfi_tone(
    ffmpeg: &std::path::Path,
    dir: &std::path::Path,
    name: &str,
    secs: f64,
    volume_expr: &str,
) -> String {
    let src = dir.join(name);
    let r#gen = std::process::Command::new(ffmpeg)
        .args([
            "-hide_banner",
            "-f",
            "lavfi",
            "-i",
            &format!("sine=frequency=440:sample_rate=48000:duration={secs}"),
            "-af",
            &format!("volume='{volume_expr}':eval=frame"),
            "-y",
        ])
        .arg(&src)
        .output()
        .expect("ffmpeg should run to generate the tone source");
    assert!(
        r#gen.status.success(),
        "tone generation failed: {}",
        String::from_utf8_lossy(&r#gen.stderr)
    );
    src.to_string_lossy().into_owned()
}

/// What ffmpeg's `ebur128` says a file measures — the external oracle the
/// in-Rust meter is checked against (B1a's `loudness_oracle` does the same
/// for the core). `window` restricts it to `(start, duration)` seconds.
struct Ebu {
    input_i: f64,
    input_lra: f64,
    input_tp: f64,
}

fn measure_ebu_r128(
    ffmpeg: &std::path::Path,
    path: &std::path::Path,
    window: Option<(f64, f64)>,
) -> Ebu {
    let mut cmd = std::process::Command::new(ffmpeg);
    cmd.args(["-nostdin", "-hide_banner", "-nostats", "-v", "error"]);
    if let Some((start, dur)) = window {
        cmd.args(["-ss", &format!("{start}"), "-t", &format!("{dur}")]);
    }
    let out = cmd
        .arg("-i")
        .arg(path)
        .args([
            "-af",
            "ebur128=peak=true:metadata=1,ametadata=mode=print:file=-",
            "-f",
            "null",
            "-",
        ])
        .output()
        .expect("ffmpeg should run the verification measure pass");
    assert!(
        out.status.success(),
        "ebur128 pass failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout);
    let (mut i, mut lra, mut tp) = (f64::NAN, f64::NAN, f64::NAN);
    // The metadata is printed per frame; the last values are the final ones.
    for line in text.lines() {
        if let Some((k, v)) = line
            .strip_prefix("lavfi.r128.")
            .and_then(|l| l.split_once('='))
        {
            let v: f64 = v.trim().parse().unwrap_or(f64::NAN);
            match k {
                "I" => i = v,
                "LRA" => lra = v,
                "true_peak" => tp = 20.0 * v.log10(),
                _ => {}
            }
        }
    }
    assert!(i.is_finite(), "no ebur128 loudness in: {text}");
    Ebu {
        input_i: i,
        input_lra: lra,
        input_tp: tp,
    }
}

/// Just the integrated loudness (LUFS) of [`measure_ebu_r128`].
fn measure_integrated_lufs(
    ffmpeg: &std::path::Path,
    path: &std::path::Path,
    window: Option<(f64, f64)>,
) -> f64 {
    measure_ebu_r128(ffmpeg, path, window).input_i
}

/// `(codec_name, sample_rate)` of the first audio stream.
fn probe_audio_stream(ffprobe: &std::path::Path, path: &std::path::Path) -> (String, u32) {
    let probe = std::process::Command::new(ffprobe)
        .args([
            "-v",
            "error",
            "-select_streams",
            "a:0",
            "-show_entries",
            "stream=codec_name,sample_rate",
            "-of",
            "default=noprint_wrappers=1:nokey=1",
        ])
        .arg(path)
        .output()
        .expect("ffprobe should run on the export output");
    let text = String::from_utf8_lossy(&probe.stdout).into_owned();
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    let codec = lines.next().unwrap_or_default().to_string();
    let rate = lines
        .next()
        .and_then(|r| r.parse::<u32>().ok())
        .unwrap_or_else(|| panic!("ffprobe reported no sample rate: {text}"));
    (codec, rate)
}

/// Drive the REAL export seam with both sidecars wired through the env
/// overrides (the production fallback path).
fn run_export_blocking(
    ffmpeg: &std::path::Path,
    ffprobe: &std::path::Path,
    req: &ExportCase,
) -> (AppResult<EditorExportResult>, Ticks) {
    run_export_blocking_with(ffmpeg, ffprobe, req, true)
}

/// [`run_export_blocking`] with the B6 copy path switchable.
fn run_export_blocking_with(
    ffmpeg: &std::path::Path,
    ffprobe: &std::path::Path,
    req: &ExportCase,
    allow_copy: bool,
) -> (AppResult<EditorExportResult>, Ticks) {
    let engine = ExportEngine::new();
    let (ticks, on_progress) = sink();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: serialised by ENV_LOCK; removed before releasing it.
    unsafe {
        std::env::set_var("SUNDAYREC_FFMPEG", ffmpeg);
        std::env::set_var("SUNDAYREC_FFPROBE", ffprobe);
    }
    let r = rt.block_on(export_inner(
        &engine,
        req,
        &req.inputs,
        false,
        allow_copy,
        on_progress,
    ));
    unsafe {
        std::env::remove_var("SUNDAYREC_FFMPEG");
        std::env::remove_var("SUNDAYREC_FFPROBE");
    }
    (r, ticks)
}

/// A progress sink that records every `(pct, phase)` the seam reports.
type Ticks = Arc<Mutex<Vec<(f32, String)>>>;

fn sink() -> (Ticks, impl Fn(f32, &str)) {
    let ticks: Ticks = Arc::new(Mutex::new(Vec::new()));
    let sink = ticks.clone();
    (ticks, move |pct: f32, phase: &str| {
        sink.lock().unwrap().push((pct, phase.to_string()))
    })
}

/// Assert the recorded ticks never go backwards — a bar that jumps back
/// reads as "it restarted" to the user, and is the classic symptom of
/// re-parsing an accumulating `-progress` buffer.
fn assert_monotonic(ticks: &Ticks) {
    let seen = ticks.lock().unwrap();
    assert!(
        !seen.is_empty(),
        "export reported no progress at all — the bar would sit frozen"
    );
    let mut last = f32::NEG_INFINITY;
    for (pct, phase) in seen.iter() {
        assert!(
            *pct >= last,
            "progress went backwards: {last} → {pct} ({phase}); ticks: {seen:?}"
        );
        assert!(
            (0.0..=100.0).contains(pct),
            "progress out of range: {pct} ({phase})"
        );
        last = *pct;
    }
    assert_eq!(
        seen.last().map(|(p, _)| *p),
        Some(100.0),
        "a finished export must end at 100 %; ticks: {seen:?}"
    );
}

/// ffprobe the codec + duration of `path` as one CSV-ish report.
fn probe_report(ffprobe: &std::path::Path, path: &std::path::Path) -> String {
    let probe = std::process::Command::new(ffprobe)
        .args([
            "-v",
            "error",
            "-select_streams",
            "a:0",
            "-show_entries",
            "stream=codec_name:format=duration",
            "-of",
            "default=noprint_wrappers=1:nokey=1",
        ])
        .arg(path)
        .output()
        .expect("ffprobe should run on the export output");
    assert!(
        probe.status.success(),
        "ffprobe failed on export output: {}",
        String::from_utf8_lossy(&probe.stderr)
    );
    String::from_utf8_lossy(&probe.stdout).into_owned()
}

#[test]
fn export_cuts_and_encodes_mp3_or_skips() {
    // F2-C-E T7: `sidecar_or_skip`, not `fetched_sidecar` directly — see
    // the note on the single-sidecar tests above.
    let (Some(ffmpeg), Some(ffprobe)) = (sidecar_or_skip("ffmpeg"), sidecar_or_skip("ffprobe"))
    else {
        return;
    };

    let dir = tempfile::tempdir().unwrap();
    let src_s = lavfi_source(&ffmpeg, dir.path());

    // Drive the editor's REAL export seam: cut the middle 0.5 s out and
    // encode the remainder to mp3. The seam resolves ffmpeg via the
    // SUNDAYREC_FFMPEG override (the production fallback path).
    let req = cut_to_mp3_request(src_s, &dir.path().to_string_lossy());
    let engine = ExportEngine::new();
    let (ticks, on_progress) = sink();

    let rt = tokio::runtime::Runtime::new().unwrap();
    let out_path = {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: serialised by ENV_LOCK; removed before releasing it.
        unsafe { std::env::set_var("SUNDAYREC_FFMPEG", &ffmpeg) };
        let result = rt.block_on(export(&engine, &req, &req.inputs, false, on_progress));
        unsafe { std::env::remove_var("SUNDAYREC_FFMPEG") };
        result.expect("editor export should succeed against the lavfi source")
    };

    // The output exists, is non-empty, and ffprobes as a real mp3 stream
    // shorter than the input (we cut 0.5 s out of 2 s ⇒ ~1.5 s).
    let out = std::path::Path::new(&out_path.output_path);
    let len = std::fs::metadata(out).expect("export output exists").len();
    assert!(len > 0, "export produced an empty file");

    let report = probe_report(&ffprobe, out);
    assert!(
        report.contains("mp3"),
        "export should be an mp3 stream; ffprobe: {report}"
    );
    // Duration should reflect the cut (input 2 s − 0.5 s cut ≈ 1.5 s).
    let dur: f64 = report
        .lines()
        .find_map(|l| l.trim().parse::<f64>().ok())
        .expect("ffprobe should report a numeric duration");
    assert!(
        (1.0..1.9).contains(&dur),
        "cut export duration {dur}s should be ~1.5 s (2 s − 0.5 s cut)"
    );
    // The renderer's progress bar is driven by these ticks.
    assert_monotonic(&ticks);
    // The video source must NOT leak into the audio export (`-vn -map
    // 0:a:0` on the simple path).
    let video = probe_report_streams(&ffprobe, out);
    assert!(
        !video.contains("video"),
        "an audio export of a video source must carry no video stream; ffprobe: {video}"
    );
    // v0.15: the request carries NO chapters any more, so the FFMETADATA
    // input is absent — and the file must still be valid AND still carry
    // the title tag, which now travels through `-metadata` alone.
    let tags = probe_format_tags(&ffprobe, out);
    assert!(
        tags.contains("Søndag"),
        "the title tag must survive a zero-chapter export; ffprobe tags: {tags}"
    );
    eprintln!(
        "editor export smoke: wrote {} ({dur:.2}s mp3, {} progress ticks)",
        out.display(),
        ticks.lock().unwrap().len()
    );
}

/// ffprobe the container's format tags (`title=…` lines).
fn probe_format_tags(ffprobe: &std::path::Path, path: &std::path::Path) -> String {
    let probe = std::process::Command::new(ffprobe)
        .args([
            "-v",
            "error",
            "-show_entries",
            "format_tags=title",
            "-of",
            "default=noprint_wrappers=1",
        ])
        .arg(path)
        .output()
        .expect("ffprobe should run on the export output");
    String::from_utf8_lossy(&probe.stdout).into_owned()
}

/// ffprobe every stream's codec_type — proves the simple audio path drops
/// the source's video stream.
fn probe_report_streams(ffprobe: &std::path::Path, path: &std::path::Path) -> String {
    let probe = std::process::Command::new(ffprobe)
        .args([
            "-v",
            "error",
            "-show_entries",
            "stream=codec_type",
            "-of",
            "default=noprint_wrappers=1:nokey=1",
        ])
        .arg(path)
        .output()
        .expect("ffprobe should run on the export output");
    String::from_utf8_lossy(&probe.stdout).into_owned()
}

/// The DEFAULT destination ("Samme mappe") sends an EMPTY folder. Before
/// the fix that string reached the path guard and every out-of-the-box
/// export died with "path must be absolute"; now it lands next to the
/// source file.
#[test]
fn export_with_empty_folder_lands_next_to_the_source_or_skips() {
    // F2-C-E T7: `sidecar_or_skip`, not `fetched_sidecar` directly — the
    // latter skips unconditionally, even under `SUNDAYREC_REQUIRE_SIDECAR=1`
    // (ci.yml's `check` job), where a missing sidecar must panic instead.
    let Some(ffmpeg) = sidecar_or_skip("ffmpeg") else {
        return;
    };

    let dir = tempfile::tempdir().unwrap();
    let src_s = lavfi_source(&ffmpeg, dir.path());
    let req = cut_to_mp3_request(src_s, "");
    let engine = ExportEngine::new();
    let (ticks, on_progress) = sink();

    let rt = tokio::runtime::Runtime::new().unwrap();
    let out = {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: serialised by ENV_LOCK; removed before releasing it.
        unsafe { std::env::set_var("SUNDAYREC_FFMPEG", &ffmpeg) };
        let result = rt.block_on(export(&engine, &req, &req.inputs, false, on_progress));
        unsafe { std::env::remove_var("SUNDAYREC_FFMPEG") };
        result.expect("an export with the default destination must succeed")
    };

    let written = std::path::Path::new(&out.output_path);
    assert_eq!(
        written.parent().and_then(|p| p.canonicalize().ok()),
        dir.path().canonicalize().ok(),
        "the default destination must write beside the source; got {}",
        written.display()
    );
    // `cut_to_mp3_request` carries the title «Søndag» and no date, so
    // the delivered name is the title (`export_stem`), not
    // `source_redigert` — the name an upload form will offer.
    assert_eq!(
        written
            .file_name()
            .map(|f| f.to_string_lossy().into_owned()),
        Some("Søndag.mp3".to_string())
    );
    assert!(std::fs::metadata(written).unwrap().len() > 0);
    assert_monotonic(&ticks);
    eprintln!(
        "editor export smoke: default destination wrote {}",
        written.display()
    );
}

// ── P4: export QUALITY, measured on the finished file ────────────────

/// THE claim of Phase 4: a mastered export actually lands on the
/// preset's loudness target.
///
/// It could not before. Pass 1 measured the RAW UNCUT original through
/// the preset chain alone, then pass 2 applied those numbers to a signal
/// that had since been trimmed, vocal-chained and volume-shifted — so
/// the target was missed by however much the edit changed the loudness.
///
/// The fixture makes that error impossible to miss: the export keeps the
/// QUIET half of a stepped tone, so the loudness of what is encoded is
/// ~18 LU below the loudness of the file. Measure the file and the
/// finished mp3 lands ~18 LU dark; measure the edit and it lands on
/// -16 LUFS. A normalize gain is thrown in too — with a preset active it
/// must be ignored (the preset owns the level), and applying it would
/// shift the result by another 6 LU.
#[test]
fn mastered_export_lands_on_the_preset_target_or_skips() {
    // F2-C-E T7: `sidecar_or_skip`, not `fetched_sidecar` directly — see
    // the note on the single-sidecar tests above.
    let (Some(ffmpeg), Some(ffprobe)) = (sidecar_or_skip("ffmpeg"), sidecar_or_skip("ffprobe"))
    else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let src = lavfi_dynamic_tone(&ffmpeg, dir.path(), "dynamic.wav", 48_000, 12.0);

    let target = sundayrec_core::mastering::podcast_preset().target_lufs;
    // The fixture only proves anything while the file and the KEPT half
    // measure far apart — that gap is exactly the error the old pass-1
    // baked into every mastered export.
    let src_path = std::path::Path::new(&src);
    let whole_file = measure_integrated_lufs(&ffmpeg, src_path, None);
    let kept_part = measure_integrated_lufs(&ffmpeg, src_path, Some((0.0, 6.0)));
    assert!(
        (whole_file - kept_part).abs() > 10.0,
        "fixture no longer exercises the bug: the whole file measures \
                 {whole_file:.2} LUFS and the kept half {kept_part:.2} LUFS — \
                 measuring the wrong one would barely matter"
    );

    // Keep the QUIET half; cut the loud one.
    let mut req = export_request(
        &src,
        &dir.path().to_string_lossy(),
        "mp3",
        &[(6.0, 12.0)],
        12.0,
    );
    req.podcast_audio = true;
    // A raw gain the export must IGNORE — auto-level owns the level.
    req.auto_level = true;
    req.gain_db = 6.0;

    let (result, ticks) = run_export_blocking(&ffmpeg, &ffprobe, &req);
    let out = result.expect("a mastered export should succeed");
    let path = std::path::Path::new(&out.output_path);

    let measured = measure_integrated_lufs(&ffmpeg, path, None);
    let delta = measured - target;
    assert!(
        delta.abs() <= 0.5,
        "mastered export missed its target: measured {measured:.2} LUFS vs target \
                 {target:.2} (Δ {delta:+.2} LU) — the two-pass measured the wrong signal \
                 (whole file {whole_file:.2}, kept half {kept_part:.2})"
    );

    // The bar walks measure (0–50) → encode (50–100), never backwards.
    assert_monotonic(&ticks);
    let seen = ticks.lock().unwrap();
    assert!(
        seen.iter()
            .any(|(_, phase)| phase == EXPORT_PHASE_MEASURING),
        "a mastered export must report the measure phase; ticks: {seen:?}"
    );
    eprintln!(
        "editor export smoke: mastered mp3 measured {measured:.2} LUFS \
                 (target {target:.2}, Δ {delta:+.2} LU; whole file {whole_file:.2}, \
                 kept half {kept_part:.2} LUFS before mastering)"
    );
}

/// B2b: an export with a normalize gain and NO mastering preset used to
/// hand ffmpeg a filter string. It now goes through the Rust chain like the mastered
/// one does: decode + cut in ffmpeg, the chain in Rust, encode. The normalize gain is the
/// easiest stage to prove from the outside: +6 dB must come out as +6 dB, and the first
/// stage of a chain-only export must not stall the progress bar.
#[test]
fn chain_only_export_runs_the_chain_in_rust_or_skips() {
    let (Some(ffmpeg), Some(ffprobe)) = (sidecar_or_skip("ffmpeg"), sidecar_or_skip("ffprobe"))
    else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let src = lavfi_dynamic_tone(&ffmpeg, dir.path(), "dynamic.wav", 48_000, 8.0);
    let out_dir = dir.path().to_string_lossy().into_owned();

    let plain = export_request(&src, &out_dir, "wav", &[(6.0, 8.0)], 8.0);
    let (plain_res, _) = run_export_blocking(&ffmpeg, &ffprobe, &plain);
    let plain_path = plain_res.expect("plain export").output_path;

    let mut gained = export_request(&src, &out_dir, "wav", &[(6.0, 8.0)], 8.0);
    gained.gain_db = 6.0;
    let (gained_res, ticks) = run_export_blocking(&ffmpeg, &ffprobe, &gained);
    let gained_path = gained_res.expect("chain-only export").output_path;

    let a = measure_integrated_lufs(&ffmpeg, std::path::Path::new(&plain_path), None);
    let b = measure_integrated_lufs(&ffmpeg, std::path::Path::new(&gained_path), None);
    assert!(
        ((b - a) - 6.0).abs() < 0.3,
        "+6 dB gain came out as {:+.2} dB ({a:.2} -> {b:.2} LUFS)",
        b - a
    );
    assert_monotonic(&ticks);
    let seen = ticks.lock().unwrap();
    assert!(
        seen.iter()
            .any(|(_, phase)| phase == EXPORT_PHASE_MEASURING),
        "a chain-only export reports the processing phase; ticks: {seen:?}"
    );
}

/// B1b: wall-clock of one mastered export of a REAL recording.
/// `SUNDAYREC_BENCH_FILE=<fil> SUNDAYREC_BENCH_SECS=<varighet>` (and
/// optionally `SUNDAYREC_BENCH_FORMAT`, default `mp3`) and
/// `cargo test --release -p sundayrec --lib bench_mastered_export -- --ignored --nocapture`.
/// Reads the file, writes only into a temp dir that is removed after.
#[test]
#[ignore = "manual benchmark: needs SUNDAYREC_BENCH_FILE"]
fn bench_mastered_export() {
    let (Some(ffmpeg), Some(ffprobe)) = (sidecar_or_skip("ffmpeg"), sidecar_or_skip("ffprobe"))
    else {
        return;
    };
    let Ok(file) = std::env::var("SUNDAYREC_BENCH_FILE") else {
        eprintln!("SKIP: SUNDAYREC_BENCH_FILE not set");
        return;
    };
    let secs: f64 = std::env::var("SUNDAYREC_BENCH_SECS")
        .ok()
        .and_then(|v| v.parse().ok())
        .expect("SUNDAYREC_BENCH_SECS");
    let format = std::env::var("SUNDAYREC_BENCH_FORMAT").unwrap_or_else(|_| "mp3".into());
    let dir = tempfile::tempdir().unwrap();
    // `SUNDAYREC_BENCH_CUTS=60:120,900:960` names the cut regions (default one cut,
    // 60:120) and `SUNDAYREC_BENCH_PRESET=none` leaves the mastering off (default
    // `speech-clear`): the cut-only export is the one the join path decides.
    let cuts: Vec<(f64, f64)> = std::env::var("SUNDAYREC_BENCH_CUTS")
        .unwrap_or_else(|_| "60:120".into())
        .split(',')
        .filter_map(|c| {
            let (a, b) = c.split_once(':')?;
            Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
        })
        .collect();
    let mut req = export_request(&file, &dir.path().to_string_lossy(), &format, &cuts, secs);
    req.podcast_audio = std::env::var("SUNDAYREC_BENCH_PRESET").as_deref() != Ok("none");
    req.auto_level = std::env::var("SUNDAYREC_BENCH_PRESET").as_deref() != Ok("none");
    let started = std::time::Instant::now();
    let (result, _ticks) = run_export_blocking(&ffmpeg, &ffprobe, &req);
    let took = started.elapsed();
    let out = result.expect("bench export");
    let bytes = std::fs::metadata(&out.output_path)
        .map(|m| m.len())
        .unwrap_or(0);
    eprintln!(
        "BENCH mastered export: {:.1} s wall ({bytes} bytes out) — {:?}",
        took.as_secs_f64(),
        out.loudness
    );
    // What an independent meter says the delivered file is.
    let done = measure_ebu_r128(&ffmpeg, std::path::Path::new(&out.output_path), None);
    eprintln!(
        "BENCH delivered file (ebur128): {:.2} LUFS, {:.2} dBTP",
        done.input_i, done.input_tp
    );
}

// ── F2-C-B, B1b: the mastering is ONE gain, and says what it landed on ─
//
// Landing on the target (above) says nothing about HOW. A rider that reaches
// −16 LUFS by moving the level in short steps compresses, which is the one thing
// the recipe promises not to do, and no string test can
// see it. Since B1b the level is a plain linear gain (plus a limiter only for the
// rare peak), measured in Rust; these two run the real bundled ffmpeg over
// material chosen to make each half of that claim visible, and read the answer
// back with ffmpeg's own `ebur128`. They are the ears we don't have.

/// A recording whose loudness range (15 LU) is wider than every preset's range
/// target is levelled by ONE gain: it lands on the target and its range comes out
/// as it went in.
#[test]
fn a_wide_range_mastered_export_lands_on_target_with_one_gain_or_skips() {
    let (Some(ffmpeg), Some(ffprobe)) = (sidecar_or_skip("ffmpeg"), sidecar_or_skip("ffprobe"))
    else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let src = lavfi_wide_range_tone(&ffmpeg, dir.path(), "wide.wav", 20.0, 5.0);

    let preset = sundayrec_core::mastering::podcast_preset();
    // The fixture only proves anything while its range is wide: a gain rider would
    // have squeezed it.
    let m = measure_ebu_r128(&ffmpeg, std::path::Path::new(&src), None);
    assert!(
        m.input_lra > preset.target_lra,
        "fixture no longer exercises the bug: measured LRA {:.2} is inside \
                 speech-clear's LRA {:.2}, so a rider would not have been tempted",
        m.input_lra,
        preset.target_lra
    );

    let mut req = export_request(&src, &dir.path().to_string_lossy(), "wav", &[], 20.0);
    req.podcast_audio = true;
    req.auto_level = true;
    let (result, _ticks) = run_export_blocking(&ffmpeg, &ffprobe, &req);
    let out = result.expect("a mastered export should succeed");

    let loudness = out
        .loudness
        .expect("a mastered export must report what the normalisation did");
    assert!(!loudness.peak_limited, "there is 20 dB of headroom here");
    assert_eq!(loudness.target_lufs, preset.target_lufs);

    // …and it lands where it says it does, as an independent meter reads it.
    let done = measure_ebu_r128(&ffmpeg, std::path::Path::new(&out.output_path), None);
    assert!(
        (done.input_i - preset.target_lufs).abs() <= 0.5,
        "linear master measured {:.2} LUFS against the preset's {:.2}",
        done.input_i,
        preset.target_lufs
    );
    assert!(
        (done.input_i - loudness.achieved_lufs).abs() <= 0.3,
        "the receipt says {:.2} LUFS, the file measures {:.2}",
        loudness.achieved_lufs,
        done.input_i
    );
    // One gain moves no range. (The preset's compressor sits above both levels.)
    assert!(
        (done.input_lra - m.input_lra).abs() <= 1.5,
        "the loudness range went from {:.2} to {:.2} LU — that is not one gain",
        m.input_lra,
        done.input_lra
    );
    eprintln!(
        "editor export smoke: wide-range master ({:.1} LU) levelled to {:.2} LUFS, \
                 range {:.1} LU",
        m.input_lra, done.input_i, done.input_lra
    );
}

/// A recording at −25 LUFS whose transients already reach −5 dBTP cannot be lifted
/// to −16 by gain alone: +9 LU would put the peaks at +4 dBTP. The old answer was
/// to land quieter; the answer now is the target, with a true-peak limiter taking
/// the rare peaks — and the true-peak ceiling HOLDS as an independent meter reads it.
#[test]
fn a_peaky_mastered_export_keeps_the_target_and_the_ceiling_or_skips() {
    let (Some(ffmpeg), Some(ffprobe)) = (sidecar_or_skip("ffmpeg"), sidecar_or_skip("ffprobe"))
    else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let src = lavfi_peaky_tone(&ffmpeg, dir.path(), "peaky.wav", 12.0);

    let preset = sundayrec_core::mastering::podcast_preset();
    // The fixture only proves anything while the gain the target implies does NOT
    // fit under the ceiling.
    let m = measure_ebu_r128(&ffmpeg, std::path::Path::new(&src), None);
    let crest = m.input_tp - m.input_i;
    let needed = preset.target_lufs - preset.true_peak_db;
    assert!(
        crest > needed,
        "fixture no longer exercises the bug: crest factor {crest:.2} dB fits \
                 inside the {needed:.2} dB the preset needs, so the ceiling never binds"
    );

    let mut req = export_request(&src, &dir.path().to_string_lossy(), "wav", &[], 12.0);
    req.podcast_audio = true;
    req.auto_level = true;
    let (result, _ticks) = run_export_blocking(&ffmpeg, &ffprobe, &req);
    let out = result.expect("a mastered export should succeed");

    let loudness = out
        .loudness
        .expect("a mastered export must report what the normalisation did");

    // The claim on the receipt has to survive a re-measure of the file…
    let done = measure_ebu_r128(&ffmpeg, std::path::Path::new(&out.output_path), None);
    assert!(
        (done.input_i - loudness.achieved_lufs).abs() <= 0.3,
        "the receipt says {:.2} LUFS, the file measures {:.2}",
        loudness.achieved_lufs,
        done.input_i
    );
    // …the target is kept (or the receipt owns up to missing it)…
    assert!(
        (done.input_i - preset.target_lufs).abs() <= 0.5 || loudness.peak_limited,
        "landed at {:.2} LUFS against {:.2} without saying why: {loudness:?}",
        done.input_i,
        preset.target_lufs
    );
    // …and the ceiling holds.
    assert!(
        done.input_tp <= preset.true_peak_db,
        "the export peaked at {:.2} dBTP, over the {:.2} dBTP ceiling",
        done.input_tp,
        preset.true_peak_db
    );
    eprintln!(
        "editor export smoke: peaky master (crest {crest:.1} dB) levelled to \
                 {:.2} LUFS / {:.2} dBTP (asked {:.2}); limited: {}",
        done.input_i, done.input_tp, preset.target_lufs, loudness.peak_limited
    );
}

/// B3a: the analysis reads a real file through the real ffmpeg: a 50 Hz hum under
/// speech-like bursts is found, a clean take of the same bursts is left alone, and the
/// second read of the same file comes from the cache.
#[test]
fn tale_finds_hum_in_a_real_file_and_leaves_a_clean_one_alone_or_skips() {
    let (Some(ffmpeg), Some(ffprobe)) = (sidecar_or_skip("ffmpeg"), sidecar_or_skip("ffprobe"))
    else {
        return;
    };
    let sr = 48_000usize;
    let secs = 24usize;
    let mut seed = 0x2545f4914f6cdd1du64;
    let mut clean = vec![0.0f32; sr * secs];
    let mut lp = 0.0f32;
    for (i, v) in clean.iter_mut().enumerate() {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let n = (seed >> 11) as f32 / (1u64 << 53) as f32 * 2.0 - 1.0;
        lp = 0.6 * lp + 0.4 * n;
        // Syllables: 0.25 s on, 0.15 s off, a longer pause every fourth.
        let t = i as f32 / sr as f32;
        let phase = (t % 1.9).min(1.9);
        let on = phase < 0.25 || (0.4..0.65).contains(&phase) || (0.8..1.05).contains(&phase);
        let level = if on { 0.25 } else { 0.0 };
        *v = lp * level + n * 0.0006; // room tone ~ -64 dBFS
    }
    let mut hummed = clean.clone();
    for (i, v) in hummed.iter_mut().enumerate() {
        let t = i as f64 / sr as f64;
        for h in 1..=2 {
            *v += (0.02 / f64::from(h)
                * (2.0 * std::f64::consts::PI * 50.0 * f64::from(h) * t).sin())
                as f32;
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let write = |name: &str, x: &[f32]| {
        let mut bytes = Vec::new();
        sundayrec_core::wav::encode_s16le(x, &mut bytes);
        let mut f = Vec::from(sundayrec_core::wav::header(
            sundayrec_core::wav::WavSpec {
                channels: 1,
                sample_rate: sr as u32,
            },
            bytes.len() as u32,
        ));
        f.extend_from_slice(&bytes);
        let p = dir.path().join(name);
        std::fs::write(&p, f).unwrap();
        p.to_string_lossy().into_owned()
    };
    let hum_path = write("hum.wav", &hummed);
    let clean_path = write("clean.wav", &clean);

    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: serialised by ENV_LOCK; removed before releasing it.
    unsafe {
        std::env::set_var("SUNDAYREC_FFMPEG", &ffmpeg);
        std::env::set_var("SUNDAYREC_FFPROBE", &ffprobe);
    }
    let rt = tokio::runtime::Runtime::new().unwrap();
    let engine = ExportEngine::new();
    let (h, c, again) = rt.block_on(async {
        let h = tale_clean_for(&engine, &hum_path).await;
        let c = tale_clean_for(&engine, &clean_path).await;
        let again = tale_clean_for(&engine, &hum_path).await;
        (h, c, again)
    });
    unsafe {
        std::env::remove_var("SUNDAYREC_FFMPEG");
        std::env::remove_var("SUNDAYREC_FFPROBE");
    }
    let h = h.unwrap().expect("analysed");
    let c = c.unwrap().expect("analysed");
    assert_eq!(h.hum, Some(sundayrec_core::tale::Mains::Hz50), "{h:?}");
    assert_eq!(c.hum, None, "{c:?}");
    assert!(
        c.denoise,
        "a -64 dBFS floor under -20 dBFS speech is worth cleaning: {c:?}"
    );
    assert!(!c.declick && c.dereverb.is_none(), "{c:?}");
    assert_eq!(again.unwrap(), Some(h));
}

// ── B4a: the open round ──────────────────────────────────────────────────────────────

/// A stereo 32-bit float WAV in `dir`: speech-like syllables in noise, a 50 Hz hum on the
/// left channel only, the right 6 dB lower and without hum. Odd rate on purpose (44.1
/// kHz): the round resamples it to 16 kHz with the rational ratio 160/441. Float, because
/// `astats` (which the round replaced, and which the oracle test still runs) loses its
/// noise floor on 16-bit samples this quiet: its queue of window maxima breaks on the many
/// equal values a quantised room tone has.
fn open_fixture(
    ffmpeg: &std::path::Path,
    dir: &std::path::Path,
    name: &str,
    rate: u32,
    secs: f64,
) -> String {
    let n = (secs * f64::from(rate)) as usize;
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    let mut noise = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 11) as f32 / (1u64 << 53) as f32 * 2.0 - 1.0
    };
    let mut raw = Vec::with_capacity(n * 8);
    let (mut lp_l, mut lp_r) = (0.0f32, 0.0f32);
    for i in 0..n {
        let t = i as f32 / rate as f32;
        let phase = t % 1.9;
        let on = phase < 0.25 || (0.4..0.65).contains(&phase) || (0.8..1.05).contains(&phase);
        let level = if on { 0.25 } else { 0.0 };
        let (a, b) = (noise(), noise());
        lp_l = 0.6 * lp_l + 0.4 * a;
        lp_r = 0.6 * lp_r + 0.4 * b;
        let hum = 0.02 * (2.0 * std::f32::consts::PI * 50.0 * t).sin();
        raw.extend_from_slice(&(lp_l * level + a * 0.0006 + hum).to_le_bytes());
        raw.extend_from_slice(&(0.5 * (lp_r * level + b * 0.0006)).to_le_bytes());
    }
    let raw_path = dir.join(format!("{name}.raw"));
    std::fs::write(&raw_path, raw).unwrap();
    let out = dir.join(name);
    let made = std::process::Command::new(ffmpeg)
        .args([
            "-nostdin",
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "f32le",
        ])
        .args(["-ar", &rate.to_string(), "-ac", "2", "-i"])
        .arg(&raw_path)
        .args(["-c:a", "pcm_f32le", "-y"])
        .arg(&out)
        .output()
        .expect("ffmpeg runs");
    assert!(
        made.status.success(),
        "{}",
        String::from_utf8_lossy(&made.stderr)
    );
    out.to_string_lossy().into_owned()
}

/// Point the ffmpeg lookups at the sidecars for the length of `f`, under ENV_LOCK.
fn with_sidecars<T>(
    ffmpeg: &std::path::Path,
    ffprobe: &std::path::Path,
    f: impl FnOnce(&tokio::runtime::Runtime) -> T,
) -> T {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: serialised by ENV_LOCK; removed before releasing it.
    unsafe {
        std::env::set_var("SUNDAYREC_FFMPEG", ffmpeg);
        std::env::set_var("SUNDAYREC_FFPROBE", ffprobe);
    }
    let rt = tokio::runtime::Runtime::new().unwrap();
    let out = f(&rt);
    unsafe {
        std::env::remove_var("SUNDAYREC_FFMPEG");
        std::env::remove_var("SUNDAYREC_FFPROBE");
    }
    out
}

/// THE claim of B4a: opening a recording and asking everything the editor asks (the
/// waveform, «Tale»'s sentence and its decision) reads the file ONCE.
#[test]
fn opening_a_recording_reads_it_once_for_every_consumer_or_skips() {
    let (Some(ffmpeg), Some(ffprobe)) = (sidecar_or_skip("ffmpeg"), sidecar_or_skip("ffprobe"))
    else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let src = open_fixture(&ffmpeg, dir.path(), "open.wav", 44_100, 30.0);
    with_sidecars(&ffmpeg, &ffprobe, |rt| {
        rt.block_on(async {
            let engine = ExportEngine::new();
            load_recording(&src).await.expect("load");
            let pk = peaks(&src, |_| {}).await.expect("peaks");
            assert!(
                (2999..=3001).contains(&pk.peaks.len()),
                "100 a second: {}",
                pk.peaks.len()
            );
            assert_eq!(pk.sample_rate, 8000);
            let said = tale_said(&src).await.expect("sentence");
            assert!(
                said.analysed && said.said.contains(&"hum".to_string()),
                "{said:?}"
            );
            let clean = tale_clean_for(&engine, &src).await.unwrap().unwrap();
            assert_eq!(clean.hum, Some(sundayrec_core::tale::Mains::Hz50));
            let pk2 = peaks(&src, |_| {}).await.expect("peaks again");
            assert_eq!(pk2.peaks.len(), pk.peaks.len());
        });
    });
    assert_eq!(
        analysis_decodes_of(&src),
        1,
        "every consumer must be served from the one read"
    );
}

/// The consumers do not have to ask politely one after the other: asked all at once (the
/// sound step opens the sentence and the preview together), they still share the read.
#[test]
fn consumers_asking_at_once_share_one_read_or_skips() {
    let (Some(ffmpeg), Some(ffprobe)) = (sidecar_or_skip("ffmpeg"), sidecar_or_skip("ffprobe"))
    else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let src = open_fixture(&ffmpeg, dir.path(), "once.wav", 48_000, 20.0);
    with_sidecars(&ffmpeg, &ffprobe, |rt| {
        rt.block_on(async {
            let engine = ExportEngine::new();
            let (pk, said, clean) = tokio::join!(
                peaks(&src, |_| {}),
                tale_said(&src),
                tale_clean_for(&engine, &src),
            );
            pk.expect("peaks");
            assert!(said.expect("sentence").analysed);
            assert!(clean.unwrap().is_some());
        });
    });
    assert_eq!(analysis_decodes_of(&src), 1);
}

/// A warm sidecar still means no read for what it answers; what is not on disk (the
/// channel levels and «Tale»'s decision) costs ONE read together, not one each.
#[test]
fn sidecars_answer_themselves_or_skips() {
    let (Some(ffmpeg), Some(ffprobe)) = (sidecar_or_skip("ffmpeg"), sidecar_or_skip("ffprobe"))
    else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let src = open_fixture(&ffmpeg, dir.path(), "warm.wav", 44_100, 20.0);
    let key = format!("{:?}", tale_cache_key(&src).unwrap());
    with_sidecars(&ffmpeg, &ffprobe, |rt| {
        rt.block_on(async {
            peaks(&src, |_| {}).await.expect("peaks");
            assert_eq!(analysis_decodes_of(&src), 1);

            // A new process: the book is empty, the sidecars are on disk.
            open::OPEN_BOOK.forget(&key);
            let pk = peaks(&src, |_| {}).await.expect("warm peaks");
            assert!(!pk.peaks.is_empty());
            assert_eq!(analysis_decodes_of(&src), 1, "warm sidecars read nothing");

            // The sound step: «Tale»'s sentence and decision share one read.
            tale_said(&src).await.expect("sentence");
            assert_eq!(analysis_decodes_of(&src), 2);
        });
    });
}

/// The round against ffmpeg itself, on the same file: ffmpeg's own resampler (`-ar 16000`),
/// its own `astats` and its own 8 kHz mono downmix are the ORACLE, a second implementation
/// the round did not write. They are what the app ran before B4a (four reads); here they
/// are run the old way, in the test only, and the one read through [`open::opened`] must
/// reach the same decisions and the same numbers. The core tests pin the meter and the
/// resampler against brute force of their own definitions; this is what pins those
/// definitions to what ffmpeg measures.
#[test]
fn the_round_agrees_with_ffmpeg_itself_or_skips() {
    use sundayrec_core::editor::{PEAKS_BUCKET_SAMPLES, PeakAccumulator, peaks_pipe_args};
    let (Some(ffmpeg), Some(ffprobe)) = (sidecar_or_skip("ffmpeg"), sidecar_or_skip("ffprobe"))
    else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let src = open_fixture(&ffmpeg, dir.path(), "same.wav", 44_100, 90.0);
    let run = |args: Vec<String>| {
        let out = std::process::Command::new(&ffmpeg)
            .args(&args)
            .output()
            .expect("ffmpeg runs");
        assert!(out.status.success());
        out
    };

    // The old reads.
    let mut tale_args: Vec<String> = ["-nostdin", "-hide_banner", "-i", &src, "-vn"]
        .map(String::from)
        .to_vec();
    tale_args.extend(sundayrec_core::pcm_stream::output_args(
        sundayrec_core::pcm_stream::PcmFormat {
            sample_rate: 16_000,
            channels: 2,
        },
    ));
    let tale_bytes = run(tale_args).stdout;
    let old_analysis = sundayrec_core::tale::analyze_stream(
        &mut tale_bytes.as_slice(),
        sundayrec_core::pcm_stream::PcmFormat {
            sample_rate: 16_000,
            channels: 2,
        },
        |_| {},
    )
    .unwrap();
    let mut acc = PeakAccumulator::new(PEAKS_BUCKET_SAMPLES);
    acc.push_bytes(&run(peaks_pipe_args(&src)).stdout);
    let old_peaks = acc.finish();

    // The new one.
    let new = with_sidecars(&ffmpeg, &ffprobe, |rt| {
        rt.block_on(async {
            let engine = ExportEngine::new();
            open::opened(&engine, &src, &|_| {}).await.expect("round")
        })
    });
    let opened = new;

    // «Tale»: the same decision, the same numbers to within the histogram's step.
    assert_eq!(
        opened.analysis.decide().said(),
        old_analysis.decide().said()
    );
    assert_eq!(opened.analysis.decide().hum, old_analysis.decide().hum);
    assert_eq!(
        opened.analysis.hum.map(|h| h.0),
        old_analysis.hum.map(|h| h.0)
    );
    assert!(
        (opened.analysis.noise_floor_db - old_analysis.noise_floor_db).abs() <= 0.5,
        "floor {} vs {}",
        opened.analysis.noise_floor_db,
        old_analysis.noise_floor_db
    );
    assert!(
        (opened.analysis.speech_db - old_analysis.speech_db).abs() <= 0.5,
        "speech {} vs {}",
        opened.analysis.speech_db,
        old_analysis.speech_db
    );
    assert_eq!(
        opened.analysis.channel_crackle,
        old_analysis.channel_crackle
    );

    // The waveform: same length (±1 bucket), the same shape.
    assert!(
        opened.peaks.len().abs_diff(old_peaks.len()) <= 1,
        "{} vs {}",
        opened.peaks.len(),
        old_peaks.len()
    );
    let worst = opened
        .peaks
        .iter()
        .zip(&old_peaks)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f32, f32::max);
    assert!(worst < 0.02, "worst peak difference {worst}");
}

/// A 90-minute mono FLAC at 8 kHz (a sine that switches between loud and quiet every few
/// seconds, so the meters have something to find). Small on disk and
/// quick to make, but 5400 s long to every consumer: the duration, the byte counts and the
/// progress arithmetic are those of a whole service.
fn ninety_minute_fixture(ffmpeg: &std::path::Path, dir: &std::path::Path, name: &str) -> String {
    let out = dir.join(name);
    let made = std::process::Command::new(ffmpeg)
        .args(["-nostdin", "-hide_banner", "-loglevel", "error"])
        .args(["-f", "lavfi", "-i"])
        .arg("sine=frequency=300:sample_rate=8000:duration=5400")
        .args(["-af", "volume='if(lt(mod(t,12),7),0.5,0.02)':eval=frame"])
        .args(["-ac", "1", "-c:a", "flac", "-y"])
        .arg(&out)
        .output()
        .expect("ffmpeg runs");
    assert!(
        made.status.success(),
        "{}",
        String::from_utf8_lossy(&made.stderr)
    );
    out.to_string_lossy().into_owned()
}

/// THE gate of B4b: a 90-minute recording is opened (waveform, channel
/// diagnosis, one-click chain, «Tale»'s sentence and decision, all asked at once and then
/// again) and the counter says the file was decoded ONCE: one whole-file read, of the
/// open kind, and no other kind of read. Not an assumption: every whole-file read that
/// measures goes through [`count_analysis_decode`].
#[test]
fn a_ninety_minute_recording_is_decoded_once_or_skips() {
    let (Some(ffmpeg), Some(ffprobe)) = (sidecar_or_skip("ffmpeg"), sidecar_or_skip("ffprobe"))
    else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let src = ninety_minute_fixture(&ffmpeg, dir.path(), "service.flac");
    with_sidecars(&ffmpeg, &ffprobe, |rt| {
        rt.block_on(async {
            let engine = ExportEngine::new();
            let info = load_recording(&src).await.expect("load");
            assert!(
                (5399.0..=5401.0).contains(&info.duration_sec),
                "a 90-minute file: {} s",
                info.duration_sec
            );
            assert_eq!(analysis_decodes_of(&src), 0, "opening is not reading");
            let (pk, said, clean) = tokio::join!(
                peaks(&src, |_| {}),
                tale_said(&src),
                tale_clean_for(&engine, &src),
            );
            let pk = pk.expect("peaks");
            assert!(
                (539_000..=541_000).contains(&pk.peaks.len()),
                "100 a second for 90 minutes: {}",
                pk.peaks.len()
            );
            assert!(said.expect("sentence").analysed);
            assert!(clean.unwrap().is_some());
            // And asked again, one by one, the way the editor does over the next minutes.
            peaks(&src, |_| {}).await.expect("peaks again");
            tale_said(&src).await.expect("sentence again");
        });
    });
    assert_eq!(
        analysis_decodes_of(&src),
        1,
        "a 90-minute recording is decoded once, however many ask"
    );
    assert_eq!(analysis_decodes_by(&src, Decode::Open), 1);
}

/// The reads that do NOT share the open round are counted as what they are, so they
/// cannot hide: the export's measuring pass (the kept parts through the chain, staged)
/// and the preview's programme measure each read the source once per request, apart from
/// the open round, and a second identical preview request reads nothing.
#[test]
fn the_reads_that_do_not_share_the_open_round_are_counted_apart_or_skips() {
    let (Some(ffmpeg), Some(ffprobe)) = (sidecar_or_skip("ffmpeg"), sidecar_or_skip("ffprobe"))
    else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let src = open_fixture(&ffmpeg, dir.path(), "apart.wav", 44_100, 20.0);
    let out_dir = tempfile::tempdir().unwrap();
    let req = EditorMasterPreviewRequest {
        source_token: "t".into(),
        podcast_audio: true,
        auto_level: true,
        trim_db: 0.0,
        gain_db: 0.0,
        start_sec: 2.0,
        duration_sec: 8.0,
        cut_regions: Vec::new(),
        full_length_sec: Some(20.0),
    };
    let mut ex = export_request(&src, &out_dir.path().to_string_lossy(), "wav", &[], 20.0);
    ex.podcast_audio = true;
    ex.auto_level = true;
    // One hold of the sidecar lock for the whole sequence: the open book keeps only a few
    // recordings, and other tests reading files at the same time would push this one out
    // between the steps.
    with_sidecars(&ffmpeg, &ffprobe, |rt| {
        rt.block_on(async {
            peaks(&src, |_| {}).await.expect("peaks");
            assert_eq!(analysis_decodes_by(&src, Decode::Open), 1);
            assert_eq!(analysis_decodes_of(&src), 1);

            assert!(prepare_listen(&req, &src).await.expect("prepare"));
            assert!(prepare_listen(&req, &src).await.expect("prepare again"));
            assert_eq!(
                analysis_decodes_by(&src, Decode::Programme),
                1,
                "the programme is measured once per request"
            );
            assert_eq!(analysis_decodes_by(&src, Decode::Open), 1);

            let engine = ExportEngine::new();
            let (_, on_progress) = sink();
            export(&engine, &ex, &ex.inputs, false, on_progress)
                .await
                .expect("the export should succeed");
            assert_eq!(
                analysis_decodes_by(&src, Decode::Staging),
                1,
                "the export measures the kept parts once"
            );
            assert_eq!(
                analysis_decodes_by(&src, Decode::Open),
                1,
                "and «Tale» comes from the round already made"
            );
        });
    });
    assert_eq!(analysis_decodes_of(&src), 3);
}

/// B4a: the clock for opening a long recording and exporting it. NOT part of the suite:
/// it needs a real, long file (`SUNDAYREC_BENCH_FILE`, read-only; its sidecars are written
/// next to it, so point it at a symlink in a scratch folder) and prints what it measured.
///
/// Runs the calls in the order the editor makes them (load, waveform, segments, the sound
/// step's channel diagnosis and sentence), then a «Tale» mp3 export of the whole file.
/// `SUNDAYREC_BENCH_NO_EXPORT=1` stops after the open.
/// `cargo test --release -p sundayrec --lib bench_open_to_export -- --ignored --nocapture`
#[test]
#[ignore = "needs SUNDAYREC_BENCH_FILE: a long real recording"]
fn bench_open_to_export() {
    let Ok(file) = std::env::var("SUNDAYREC_BENCH_FILE") else {
        eprintln!("SKIP: SUNDAYREC_BENCH_FILE is not set");
        return;
    };
    let (Some(ffmpeg), Some(ffprobe)) = (sidecar_or_skip("ffmpeg"), sidecar_or_skip("ffprobe"))
    else {
        return;
    };
    let _ = tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter("sundayrec_lib=info")
        .try_init();
    let out_dir = std::env::var("SUNDAYREC_BENCH_OUT")
        .unwrap_or_else(|_| std::env::temp_dir().to_string_lossy().into_owned());
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: serialised by ENV_LOCK; removed before releasing it.
    unsafe {
        std::env::set_var("SUNDAYREC_FFMPEG", &ffmpeg);
        std::env::set_var("SUNDAYREC_FFPROBE", &ffprobe);
    }
    let rt = tokio::runtime::Runtime::new().unwrap();
    let t0 = std::time::Instant::now();
    let lap = |what: &str| {
        eprintln!(
            "BENCH {what:<28} {:>7.2} s since start, {} analysis decodes ({} open, {} staging, {} programme)",
            t0.elapsed().as_secs_f64(),
            analysis_decodes_of(&file),
            analysis_decodes_by(&file, Decode::Open),
            analysis_decodes_by(&file, Decode::Staging),
            analysis_decodes_by(&file, Decode::Programme)
        );
    };
    rt.block_on(async {
        let info = load_recording(&file).await.expect("load");
        lap("load_recording");
        let pk = peaks(&file, |_| {}).await.expect("peaks");
        let sum: f64 = pk.peaks.iter().map(|p| f64::from(*p)).sum();
        eprintln!(
            "BENCH peaks n={} sum={sum:.3} max={:.4}",
            pk.peaks.len(),
            pk.peaks.iter().cloned().fold(0.0f32, f32::max)
        );
        lap("peaks");
        let said = tale_said(&file).await.expect("tale_said");
        eprintln!("BENCH tale_said {said:?}");
        lap("tale_said");
        let engine = ExportEngine::new();
        let clean = tale_clean_for(&engine, &file).await;
        eprintln!("BENCH tale decision {clean:?}");
        lap("tale decision (cached)");
        if std::env::var_os("SUNDAYREC_BENCH_NO_EXPORT").is_some() {
            return;
        }

        let req = EditorExportRequest {
            source_token: "t".into(),
            cut_regions: Vec::new(),
            duration: info.duration_sec,
            format: "mp3".into(),
            output_folder_token: None,
            bitrate: Some(128),
            bit_depth: None,
            podcast_audio: true,
            use_intro: false,
            use_outro: false,
            auto_level: true,
            trim_db: 0.0,
            gain_db: 0.0,
            title: Some("bench".into()),
            speaker: None,
            description: None,
            album: None,
            date: None,
            video_codec: None,
        };
        let inputs = ResolvedExport {
            source: file.clone(),
            intro: None,
            outro: None,
            folder: ExportFolder::Picked(out_dir.clone()),
        };
        let before_export = t0.elapsed();
        let res = export(&engine, &req, &inputs, false, |_, _| {}).await;
        eprintln!(
            "BENCH export {:>7.2} s",
            (t0.elapsed() - before_export).as_secs_f64()
        );
        lap("export done");
        match res {
            Ok(r) => {
                eprintln!("BENCH export result {r:?}");
                let _ = std::fs::remove_file(&r.output_path);
            }
            Err(e) => eprintln!("BENCH export FAILED {e}"),
        }
    });
    unsafe {
        std::env::remove_var("SUNDAYREC_FFMPEG");
        std::env::remove_var("SUNDAYREC_FFPROBE");
    }
}

/// B1b: a mastered VIDEO export takes its picture from the source and its sound
/// from the levelled PCM on a second input. Both streams survive, the cut is
/// honoured, and the audio lands on the preset's target.
#[test]
fn a_mastered_video_export_keeps_the_picture_and_levels_the_sound_or_skips() {
    let (Some(ffmpeg), Some(ffprobe)) = (sidecar_or_skip("ffmpeg"), sidecar_or_skip("ffprobe"))
    else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let src = lavfi_source(&ffmpeg, dir.path());
    let mut req = export_request(
        &src,
        &dir.path().to_string_lossy(),
        "mp4",
        &[(0.75, 1.25)],
        2.0,
    );
    req.podcast_audio = true;
    req.auto_level = true;
    req.title = Some("Søndag".into()); // the metadata input must not collide
    let (result, ticks) = run_export_blocking(&ffmpeg, &ffprobe, &req);
    let out = result.expect("a mastered video export should succeed");
    let path = std::path::Path::new(&out.output_path);

    let streams = probe_report_streams(&ffprobe, path);
    assert!(streams.contains("video"), "no video stream: {streams}");
    assert!(streams.contains("audio"), "no audio stream: {streams}");
    let dur: f64 = probe_report(&ffprobe, path)
        .lines()
        .find_map(|l| l.trim().parse::<f64>().ok())
        .expect("ffprobe should report a numeric duration");
    assert!(
        (1.0..1.9).contains(&dur),
        "cut video export duration {dur}s should be ~1.5 s"
    );
    let target = sundayrec_core::mastering::podcast_preset().target_lufs;
    let loudness = out.loudness.expect("a mastered export reports its level");
    assert!(
        (loudness.achieved_lufs - target).abs() <= 0.5,
        "the sound was levelled to {:.2} LUFS, not {target}",
        loudness.achieved_lufs
    );
    assert_monotonic(&ticks);
}

/// B1b: the level is set on the SERMON. A jingle louder than the sermon is
/// levelled on its own and concatenated after, so it cannot pull the measure (and
/// the gain) of the sermon towards itself.
#[test]
fn a_mastered_export_levels_the_sermon_not_the_jingles_or_skips() {
    let (Some(ffmpeg), Some(ffprobe)) = (sidecar_or_skip("ffmpeg"), sidecar_or_skip("ffprobe"))
    else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let src = lavfi_dynamic_tone(&ffmpeg, dir.path(), "main.wav", 48_000, 12.0);
    // 1 s jingles, a lot louder than the quiet half of the sermon that is kept.
    let jingle = lavfi_tone(&ffmpeg, dir.path(), "jingle.wav", 1.0, "1.0");
    let mut case = export_request(
        &src,
        &dir.path().to_string_lossy(),
        "wav",
        &[(6.0, 12.0)],
        12.0,
    );
    case.podcast_audio = true;
    case.auto_level = true;
    case.inputs.intro = Some(jingle.clone());
    case.inputs.outro = Some(jingle);
    let (result, _ticks) = run_export_blocking(&ffmpeg, &ffprobe, &case);
    let out = result.expect("a mastered export with jingles should succeed");
    let path = std::path::Path::new(&out.output_path);

    let target = sundayrec_core::mastering::podcast_preset().target_lufs;
    // The sermon sits between the two 1 s jingles.
    let sermon = measure_integrated_lufs(&ffmpeg, path, Some((1.0, 6.0)));
    assert!(
        (sermon - target).abs() <= 0.7,
        "the sermon measures {sermon:.2} LUFS against the preset's {target:.2}: \
                 the jingles leaked into the measure"
    );
    let dur: f64 = probe_report(&ffprobe, path)
        .lines()
        .find_map(|l| l.trim().parse::<f64>().ok())
        .expect("ffprobe should report a numeric duration");
    assert!(
        (7.5..8.5).contains(&dur),
        "intro + 6 s sermon + outro should be ~8 s, got {dur}"
    );
}

/// A speech-like source: a 220 Hz tone with a 4 Hz syllable tremolo, `secs` long, at
/// the given linear `volume` (the tone is mono, 44.1 kHz — unlike the stereo 48 kHz
/// sermon, so the pin to the source's format is exercised too).
fn lavfi_speechlike(
    ffmpeg: &std::path::Path,
    dir: &std::path::Path,
    name: &str,
    secs: f64,
    volume: f64,
    rate: u32,
) -> String {
    let src = dir.join(name);
    let out = std::process::Command::new(ffmpeg)
        .args([
            "-hide_banner",
            "-f",
            "lavfi",
            "-i",
            &format!("sine=frequency=220:sample_rate={rate}:duration={secs}"),
            "-af",
            &format!("tremolo=f=4:d=0.6,volume={volume}"),
            "-y",
        ])
        .arg(&src)
        .output()
        .expect("ffmpeg should run to generate the speech-like source");
    assert!(
        out.status.success(),
        "speech-like generation failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    src.to_string_lossy().into_owned()
}

/// The jingles are levelled by the SAME preset as the sermon: a loud 2 s intro and a
/// quiet 2 s outro around a 6 s speech-like body, «Podkastklar lyd» on. The duration
/// is the sum of the parts, and the FINISHED FILE measures at the preset's target
/// with the true peak under the cap, not just the sermon in the middle.
#[test]
fn a_podcast_export_levels_intro_and_outro_like_the_sermon_or_skips() {
    let (Some(ffmpeg), Some(ffprobe)) = (sidecar_or_skip("ffmpeg"), sidecar_or_skip("ffprobe"))
    else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let src = lavfi_speechlike(&ffmpeg, dir.path(), "body.wav", 6.0, 0.35, 48_000);
    let intro = lavfi_speechlike(&ffmpeg, dir.path(), "intro.wav", 2.0, 1.0, 44_100);
    let outro = lavfi_speechlike(&ffmpeg, dir.path(), "outro.wav", 2.0, 0.12, 44_100);
    let mut case = export_request(&src, &dir.path().to_string_lossy(), "wav", &[], 6.0);
    case.podcast_audio = true;
    case.auto_level = true;
    case.inputs.intro = Some(intro);
    case.inputs.outro = Some(outro);
    let (result, _ticks) = run_export_blocking(&ffmpeg, &ffprobe, &case);
    let out = result.expect("a podcast export with jingles should succeed");
    let path = std::path::Path::new(&out.output_path);

    let preset = sundayrec_core::mastering::podcast_preset();
    let whole = measure_ebu_r128(&ffmpeg, path, None);
    let intro_leg = measure_integrated_lufs(&ffmpeg, path, Some((0.0, 2.0)));
    let sermon_leg = measure_integrated_lufs(&ffmpeg, path, Some((2.0, 6.0)));
    let outro_leg = measure_integrated_lufs(&ffmpeg, path, Some((8.0, 2.0)));
    let dur: f64 = probe_report(&ffprobe, path)
        .lines()
        .find_map(|l| l.trim().parse::<f64>().ok())
        .expect("ffprobe should report a numeric duration");
    eprintln!(
        "JINGLE MEASURE: duration {dur:.3} s, whole {:.2} LUFS, intro {intro_leg:.2}, \
                 sermon {sermon_leg:.2}, outro {outro_leg:.2}, true peak {:.2} dBTP",
        whole.input_i, whole.input_tp
    );
    assert!(
        (9.8..10.3).contains(&dur),
        "2 + 6 + 2 s expected, got {dur}"
    );
    assert!(
        (whole.input_i - preset.target_lufs).abs() <= 0.7,
        "the finished file measures {:.2} LUFS against {:.2}",
        whole.input_i,
        preset.target_lufs
    );
    for (leg, lufs) in [("intro", intro_leg), ("outro", outro_leg)] {
        assert!(
            (lufs - preset.target_lufs).abs() <= 1.5,
            "the {leg} sits at {lufs:.2} LUFS, the preset's target is {:.2}",
            preset.target_lufs
        );
    }
    assert!(
        whole.input_tp <= preset.true_peak_db + 0.3,
        "true peak {:.2} dBTP is over the cap {:.2}",
        whole.input_tp,
        preset.true_peak_db
    );
}

/// B1b: a cancel during the measure pass stops the export and leaves nothing
/// behind — no output, no render temp, no staged copy of the processed audio.
#[test]
fn cancelling_a_mastered_export_leaves_no_staged_audio_or_output_or_skips() {
    let (Some(ffmpeg), Some(ffprobe)) = (fetched_sidecar("ffmpeg"), fetched_sidecar("ffprobe"))
    else {
        eprintln!("SKIP: no fetched ffmpeg/ffprobe sidecar (run `npm run ffmpeg`)");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let src = lavfi_dynamic_tone(&ffmpeg, dir.path(), "long.wav", 48_000, 1200.0);
    let mut req = export_request(&src, &dir.path().to_string_lossy(), "flac", &[], 1200.0);
    req.podcast_audio = true;
    req.auto_level = true;

    let staged_now = || -> Vec<String> {
        std::fs::read_dir(std::env::temp_dir())
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| sundayrec_core::pcm_stream::is_staged_pcm_name(n))
            .collect()
    };

    let engine = Arc::new(ExportEngine::new());
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: serialised by ENV_LOCK; removed before releasing it.
    unsafe {
        std::env::set_var("SUNDAYREC_FFMPEG", &ffmpeg);
        std::env::set_var("SUNDAYREC_FFPROBE", &ffprobe);
    }
    let before = staged_now();
    let canceller = {
        let engine = Arc::clone(&engine);
        let before = before.clone();
        std::thread::spawn(move || {
            // Wait for the measure pass to have parked some audio, then cancel.
            for _ in 0..400 {
                if staged_now().len() > before.len() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            let rt = tokio::runtime::Runtime::new().unwrap();
            let _ = rt.block_on(cancel_export(&engine));
        })
    };
    let result = rt.block_on(export(&engine, &req, &req.inputs, false, |_, _| {}));
    canceller.join().unwrap();
    unsafe {
        std::env::remove_var("SUNDAYREC_FFMPEG");
        std::env::remove_var("SUNDAYREC_FFPROBE");
    }
    let err = result.expect_err("a cancelled export must not succeed");
    assert!(err.to_string().contains("cancelled"), "got: {err}");
    assert_eq!(staged_now(), before, "the staged PCM was left behind");
    let left = leftovers(dir.path());
    assert!(left.is_empty(), "a cancelled mastered export left {left:?}");
}

/// An UNMASTERED export has no loudness claim to make, and must not
/// invent one — nothing normalised the level, so there is nothing to
/// report and the receipt must stay quiet.
#[test]
fn an_unmastered_export_reports_no_loudness_or_skips() {
    let (Some(ffmpeg), Some(ffprobe)) = (sidecar_or_skip("ffmpeg"), sidecar_or_skip("ffprobe"))
    else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let src = lavfi_wide_range_tone(&ffmpeg, dir.path(), "plain.wav", 8.0, 2.0);
    let req = export_request(&src, &dir.path().to_string_lossy(), "wav", &[], 8.0);
    let (result, _ticks) = run_export_blocking(&ffmpeg, &ffprobe, &req);
    let out = result.expect("a plain export should succeed");
    assert!(
        out.loudness.is_none(),
        "an export with no mastering preset claimed a loudness: {:?}",
        out.loudness
    );
}

/// A 16-bit WAV export must be pcm_s16le AT THE SOURCE RATE. Without the
/// `-ar` pin, a mastered export inherited the old graph's 192 kHz.
#[test]
fn wav16_export_is_s16_at_the_source_rate_or_skips() {
    // F2-C-E T7: `sidecar_or_skip`, not `fetched_sidecar` directly — see
    // the note on the single-sidecar tests above.
    let (Some(ffmpeg), Some(ffprobe)) = (sidecar_or_skip("ffmpeg"), sidecar_or_skip("ffprobe"))
    else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let src = lavfi_dynamic_tone(&ffmpeg, dir.path(), "src48.wav", 48_000, 6.0);

    let mut req = export_request(&src, &dir.path().to_string_lossy(), "wav", &[], 6.0);
    req.bit_depth = Some(16);
    // The mastering preset is what used to drag the output to 192 kHz.
    req.podcast_audio = true;
    req.auto_level = true;

    let (result, _ticks) = run_export_blocking(&ffmpeg, &ffprobe, &req);
    let out = result.expect("a wav export should succeed");
    let (codec, rate) = probe_audio_stream(&ffprobe, std::path::Path::new(&out.output_path));
    assert_eq!(codec, "pcm_s16le", "wav16 must encode as pcm_s16le");
    assert_eq!(
        rate, 48_000,
        "the export must stay at the source rate, not a 192 kHz internal rate"
    );
    eprintln!("editor export smoke: wav16 landed as {codec} @ {rate} Hz");
}

/// A VIDEO export keeps its video stream, honours the cut plan, and drives
/// the same progress bar as an audio export.
///
/// SOFTWARE encoder only. The hardware (VideoToolbox) path is deliberately
/// NOT smoke-tested: it exists on macOS alone, and even there a machine
/// with no free encode session fails legitimately — a test that red-lights
/// on CI or on a colleague's Linux box would be measuring the runner, not
/// the code. The retry that covers exactly that case is unit-tested pure
/// (`should_retry_with_software`).
#[test]
fn video_export_keeps_the_video_stream_and_honours_the_cuts_or_skips() {
    // F2-C-E T7: `sidecar_or_skip`, not `fetched_sidecar` directly — see
    // the note on the single-sidecar tests above.
    let (Some(ffmpeg), Some(ffprobe)) = (sidecar_or_skip("ffmpeg"), sidecar_or_skip("ffprobe"))
    else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let src = lavfi_source(&ffmpeg, dir.path());

    // Cut 0.5 s out of the 2 s source ⇒ ~1.5 s of mp4 out.
    let req = export_request(
        &src,
        &dir.path().to_string_lossy(),
        "mp4",
        &[(0.75, 1.25)],
        2.0,
    );
    let (result, ticks) = run_export_blocking(&ffmpeg, &ffprobe, &req);
    let out = result.expect("a software video export should succeed");
    let path = std::path::Path::new(&out.output_path);
    assert!(
        std::fs::metadata(path)
            .expect("video export output exists")
            .len()
            > 0,
        "video export produced an empty file"
    );

    // BOTH streams survive — the whole point of the video path (the audio
    // path asserts the mirror image: no video leaks into an mp3).
    let streams = probe_report_streams(&ffprobe, path);
    assert!(
        streams.contains("video"),
        "a video export must carry a video stream; ffprobe: {streams}"
    );
    assert!(
        streams.contains("audio"),
        "a video export must carry its audio track; ffprobe: {streams}"
    );

    let dur: f64 = probe_report(&ffprobe, path)
        .lines()
        .find_map(|l| l.trim().parse::<f64>().ok())
        .expect("ffprobe should report a numeric duration");
    assert!(
        (1.0..1.9).contains(&dur),
        "cut video export duration {dur}s should be ~1.5 s (2 s − 0.5 s cut)"
    );
    assert_monotonic(&ticks);
    eprintln!("editor export smoke: video landed as {dur:.2}s mp4 ({streams:?})");
}

// ── B6: the cut-only video export copies the picture ─────────────────────────────

/// A `secs`-long 30 fps A/V source that CLAPS once a second: the picture flashes for
/// exactly one frame and the sound beeps for 50 ms at the same instant `k`. Keyframes
/// every `gop` frames (no scene-cut keyframes), B-frames on (x264's `veryfast` has
/// them, as the recorder's encoder does). Where the flash and the beep land in an
/// export is the A/V sync at that point, to the frame.
fn clap_source(
    ffmpeg: &std::path::Path,
    dir: &std::path::Path,
    name: &str,
    gop: u32,
    secs: u32,
) -> String {
    let src = dir.join(name);
    let video = format!(
        "color=c=black:s=320x240:r=30:d={secs},\
                 geq=lum='if(lt(mod(T+0.005,1),0.02),235,16)':cb=128:cr=128"
    );
    let audio = format!(
        "aevalsrc='if(lt(mod(t,1),0.05),0.8*sin(2*PI*1000*t),0)|\
                 if(lt(mod(t,1),0.05),0.8*sin(2*PI*1000*t),0)':s=48000:d={secs}"
    );
    let r#gen = std::process::Command::new(ffmpeg)
        .args(["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i"])
        .arg(video)
        .args(["-f", "lavfi", "-i"])
        .arg(audio)
        .args([
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-g",
            &gop.to_string(),
            "-keyint_min",
            "30",
            "-sc_threshold",
            "0",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-b:a",
            "128k",
            "-y",
        ])
        .arg(&src)
        .output()
        .expect("ffmpeg should run to generate the clap source");
    assert!(
        r#gen.status.success(),
        "clap source generation failed: {}",
        String::from_utf8_lossy(&r#gen.stderr)
    );
    src.to_string_lossy().into_owned()
}

/// The start time of the first `kind` (`v`/`a`) stream.
fn stream_start_secs(ffprobe: &std::path::Path, path: &std::path::Path, kind: &str) -> f64 {
    let out = std::process::Command::new(ffprobe)
        .args([
            "-v",
            "error",
            "-select_streams",
            &format!("{kind}:0"),
            "-show_entries",
            "stream=start_time",
            "-of",
            "csv=p=0",
        ])
        .arg(path)
        .output()
        .expect("ffprobe should run");
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse()
        .unwrap_or(0.0)
}

/// When the picture flashes and when the sound beeps in `path`, seconds on the file's
/// own timeline. Decodes both, so it measures what a player would show.
fn claps(
    ffmpeg: &std::path::Path,
    ffprobe: &std::path::Path,
    path: &std::path::Path,
) -> (Vec<f64>, Vec<f64>) {
    let raw = |args: &[&str]| -> Vec<u8> {
        let out = std::process::Command::new(ffmpeg)
            .args(["-v", "error", "-i"])
            .arg(path)
            .args(args)
            .output()
            .expect("ffmpeg should decode the export");
        assert!(out.status.success(), "decode failed");
        out.stdout
    };
    // 4×4 gray per frame: the mean says flash or not.
    let frames = raw(&[
        "-map",
        "0:v:0",
        "-vf",
        "scale=4:4:flags=area,format=gray",
        "-fps_mode",
        "passthrough",
        "-f",
        "rawvideo",
        "-",
    ]);
    let v0 = stream_start_secs(ffprobe, path, "v");
    let mut flashes = Vec::new();
    let mut prev = false;
    for (i, f) in frames.as_chunks::<16>().0.iter().enumerate() {
        let lit = f.iter().map(|b| u32::from(*b)).sum::<u32>() / 16 > 100;
        if lit && !prev {
            flashes.push(v0 + i as f64 / 30.0);
        }
        prev = lit;
    }
    let pcm = raw(&[
        "-map", "0:a:0", "-ac", "1", "-ar", "48000", "-f", "s16le", "-",
    ]);
    let a0 = stream_start_secs(ffprobe, path, "a");
    let mut beeps: Vec<f64> = Vec::new();
    let mut last_loud: Option<usize> = None;
    for (i, s) in pcm.as_chunks::<2>().0.iter().enumerate() {
        if i16::from_le_bytes([s[0], s[1]]).unsigned_abs() > 8000 {
            if last_loud.is_none_or(|l| i - l > 960) {
                beeps.push(a0 + i as f64 / 48_000.0);
            }
            last_loud = Some(i);
        }
    }
    (flashes, beeps)
}

/// The sizes of the first video stream's packets, in file order: the fingerprint of a
/// bitstream. A re-encode cannot reproduce them; a copy carries them over.
fn video_packet_sizes(ffprobe: &std::path::Path, path: &std::path::Path) -> Vec<u64> {
    let out = std::process::Command::new(ffprobe)
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "packet=size",
            "-of",
            "csv=p=0",
        ])
        .arg(path)
        .output()
        .expect("ffprobe should run");
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| l.trim().parse().ok())
        .collect()
}

/// Every flash has its beep within one frame, and every clap is where the cuts put
/// it (within `slack`).
fn assert_claps_in_sync(what: &str, flashes: &[f64], beeps: &[f64], expected: &[f64], slack: f64) {
    const FRAME: f64 = 1.0 / 30.0;
    assert_eq!(
        flashes.len(),
        expected.len(),
        "{what}: flashes at {flashes:?}, expected {expected:?}"
    );
    assert_eq!(
        beeps.len(),
        expected.len(),
        "{what}: beeps at {beeps:?}, expected {expected:?}"
    );
    for ((f, b), e) in flashes.iter().zip(beeps).zip(expected) {
        assert!(
            (f - b).abs() <= FRAME,
            "{what}: the flash at {f:.3} s and the beep at {b:.3} s are more than a frame \
                     apart (flashes {flashes:?}, beeps {beeps:?})"
        );
        assert!(
            (f - e).abs() <= slack && (b - e).abs() <= slack,
            "{what}: the clap expected at {e:.3} s came at flash {f:.3} / beep {b:.3} \
                     (flashes {flashes:?}, beeps {beeps:?})"
        );
    }
}

/// The codec of the first video stream.
fn video_codec_name(ffprobe: &std::path::Path, path: &std::path::Path) -> String {
    let out = std::process::Command::new(ffprobe)
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=codec_name",
            "-of",
            "csv=p=0",
        ])
        .arg(path)
        .output()
        .expect("ffprobe should run");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// B6: «Behold bare prekenen» on a video copies the picture. Three keeps (3.3–9.5, 13.7–21.5, 25.1–33.5), none of
/// whose starts is on a keyframe (3.3, 13.7 and 25.1 s; keyframes every 2 s): each
/// start snaps BACK to the keyframe before it, each end to the next clean split, and
/// the sound is rendered over exactly those intervals. The clap source puts a flash
/// and a beep at every whole second, so the sync is measured at every cut: within one
/// frame, and each clap where the snapped cuts put it.
#[test]
fn a_cut_only_video_export_copies_the_picture_and_keeps_every_cut_in_sync_or_skips() {
    let (Some(ffmpeg), Some(ffprobe)) = (sidecar_or_skip("ffmpeg"), sidecar_or_skip("ffprobe"))
    else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let src = clap_source(&ffmpeg, dir.path(), "claps.mp4", 60, 40);
    let req = export_request(
        &src,
        &dir.path().to_string_lossy(),
        "mp4",
        &[(0.0, 3.3), (9.5, 13.7), (21.5, 25.1), (33.5, 40.0)],
        40.0,
    );
    let (result, ticks) = run_export_blocking(&ffmpeg, &ffprobe, &req);
    let out = result.expect("a cut-only video export should succeed");
    let path = std::path::Path::new(&out.output_path);
    assert_monotonic(&ticks);

    // The picture was COPIED: the output starts with the source's packets, in size
    // and order, from the keyframe at 2.0 s (3.3 s snapped back). A re-encode cannot
    // reproduce a bitstream.
    let source_sizes = video_packet_sizes(&ffprobe, std::path::Path::new(&src));
    let out_sizes = video_packet_sizes(&ffprobe, path);
    assert!(out_sizes.len() > 100, "{} packets", out_sizes.len());
    // (Not the keyframe packet itself: the muxer repeats the parameter sets in it.)
    let head = &out_sizes[1..45];
    // (The source is searched from packet 40: the early GOPs look alike by size.)
    let at = 40
        + source_sizes[40..]
            .windows(head.len())
            .position(|w| w == head)
            .expect("the first segment's packets should be a run of the source's")
        - 1;
    assert!(
        (58..=62).contains(&at),
        "the copy starts at packet {at}, not ~60"
    );
    assert_eq!(video_codec_name(&ffprobe, path), "h264");

    // The claps, where the snapped cuts put them: segment 1 is 2.0–9.5 (claps 2…9),
    // segment 2 starts at the keyframe 12.0 (claps 12…21), segment 3 at 24.0 (24…33).
    let (seg1, seg2) = (9.5 - 2.0, 21.5 - 12.0);
    let mut expected: Vec<f64> = (2..=9).map(|c| f64::from(c) - 2.0).collect();
    expected.extend((12..=21).map(|c| seg1 + f64::from(c) - 12.0));
    expected.extend((24..=33).map(|c| seg1 + seg2 + f64::from(c) - 24.0));
    let (flashes, beeps) = claps(&ffmpeg, &ffprobe, path);
    // A clean split may run a few frames past the requested end (B-frames), which
    // moves every later segment by that much: room for it in the position, none in the
    // flash-to-beep distance, which is the claim.
    assert_claps_in_sync("cut-only copy", &flashes, &beeps, &expected, 0.4);
    let skew_ms = flashes
        .iter()
        .zip(&beeps)
        .map(|(f, b)| (f - b).abs() * 1000.0)
        .fold(0.0_f64, f64::max);
    eprintln!(
        "B6 sync: {} claps over 3 copied cuts, worst flash-to-beep distance {skew_ms:.1} ms \
                 (one frame is 33.3 ms)",
        flashes.len()
    );
}

/// B6 measurement, not a test: «Behold bare prekenen» on a long video, with the picture
/// re-encoded (what the export did before) and copied (now), without and with the
/// «Tale» preset. `SUNDAYREC_B6_BENCH_SOURCE` names the video, `SUNDAYREC_B6_BENCH_KEEP`
/// the kept span as `start-end` seconds (default 1200-3000, a 30 minute sermon in a
/// 90 minute service). Run with:
/// `SUNDAYREC_B6_BENCH_SOURCE=/path/long.mp4 cargo test --release --features editor
///  --lib b6_bench -- --ignored --nocapture`
#[test]
#[ignore = "measurement: needs SUNDAYREC_B6_BENCH_SOURCE"]
fn b6_bench_the_sermon_cut_on_a_long_video() {
    let Some(source) = std::env::var_os("SUNDAYREC_B6_BENCH_SOURCE") else {
        eprintln!("SKIP: SUNDAYREC_B6_BENCH_SOURCE is not set");
        return;
    };
    let (Some(ffmpeg), Some(ffprobe)) = (sidecar_or_skip("ffmpeg"), sidecar_or_skip("ffprobe"))
    else {
        return;
    };
    let source = source.to_string_lossy().into_owned();
    let (keep_start, keep_end) = std::env::var("SUNDAYREC_B6_BENCH_KEEP")
        .ok()
        .and_then(|v| {
            let (a, b) = v.split_once('-')?;
            Some((a.parse::<f64>().ok()?, b.parse::<f64>().ok()?))
        })
        .unwrap_or((1200.0, 3000.0));
    let total = probe_total_secs(&ffprobe, &source);
    let dir = tempfile::tempdir().unwrap();
    for preset in [false, true] {
        for allow_copy in [false, true] {
            let mut req = export_request(
                &source,
                &dir.path().to_string_lossy(),
                "mp4",
                &[(0.0, keep_start), (keep_end, total)],
                total,
            );
            req.podcast_audio = preset;
            req.auto_level = preset;
            let started = std::time::Instant::now();
            let (result, _ticks) = run_export_blocking_with(&ffmpeg, &ffprobe, &req, allow_copy);
            let took = started.elapsed();
            let out = result.expect("the bench export should succeed");
            let size = std::fs::metadata(&out.output_path)
                .map(|m| m.len())
                .unwrap_or(0);
            eprintln!(
                "B6 BENCH {:>12} preset={:<12} {:6.1} s  ({:.0} MB out, {:.0} s kept)",
                if allow_copy { "copy" } else { "re-encode" },
                if preset { "podcast" } else { "none" },
                took.as_secs_f64(),
                size as f64 / 1e6,
                keep_end - keep_start
            );
            let _ = std::fs::remove_file(&out.output_path);
        }
    }
}

fn probe_total_secs(ffprobe: &std::path::Path, path: &str) -> f64 {
    let out = std::process::Command::new(ffprobe)
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "csv=p=0",
            path,
        ])
        .output()
        .expect("ffprobe should run");
    String::from_utf8_lossy(&out.stdout).trim().parse().unwrap()
}

/// B6: a source whose timestamps start at 100 s (a container that does not start at
/// zero) is cut at the same claps: the plan works on `pts - start_time`, as the audio
/// side does, and the concat list on the container's own times.
#[test]
fn a_source_that_starts_late_is_copied_in_sync_too_or_skips() {
    let (Some(ffmpeg), Some(ffprobe)) = (sidecar_or_skip("ffmpeg"), sidecar_or_skip("ffprobe"))
    else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let plain = clap_source(&ffmpeg, dir.path(), "plain.mp4", 60, 40);
    let late = dir.path().join("late.mp4");
    let remux = std::process::Command::new(&ffmpeg)
        .args(["-v", "error", "-i"])
        .arg(&plain)
        .args(["-c", "copy", "-output_ts_offset", "100.37", "-y"])
        .arg(&late)
        .output()
        .unwrap();
    assert!(remux.status.success());
    let req = export_request(
        &late.to_string_lossy(),
        &dir.path().to_string_lossy(),
        "mp4",
        &[(0.0, 5.3), (11.5, 40.0)],
        40.0,
    );
    let (result, _ticks) = run_export_blocking(&ffmpeg, &ffprobe, &req);
    let out = result.expect("a copy of a late-starting source should succeed");
    let path = std::path::Path::new(&out.output_path);
    let source_sizes = video_packet_sizes(&ffprobe, &late);
    let out_sizes = video_packet_sizes(&ffprobe, path);
    assert!(
        source_sizes[40..]
            .windows(30)
            .any(|w| w == &out_sizes[1..31]),
        "a late-starting source should still be copied, not re-encoded"
    );
    // Keep 5.3–11.5 snapped back to 4.0 (claps 4…11 ⇒ 0…7).
    let expected: Vec<f64> = (4..=11).map(|c| f64::from(c) - 4.0).collect();
    let (flashes, beeps) = claps(&ffmpeg, &ffprobe, path);
    assert_claps_in_sync("late-starting source", &flashes, &beeps, &expected, 0.4);
}

/// RIG-DAY (v10) 3, the clap test: a video made the way the recorder makes one
/// (raw NV12 frames into the video-only ffmpeg with `video_track_args`, the sound a
/// WAV, the two joined by `mux_args`, exactly the delivery of a native recording),
/// 2 minutes long with a clap every 10 s, and a cut that is NOT on a keyframe: 33.0 to
/// 47.3 s removed, keyframes every 2 s. The export copies the picture (the packets are
/// the source's), and every clap on both sides of the cut has its flash within one
/// frame of its beep, at the place the snapped cut puts it.
#[test]
fn a_cut_only_export_of_a_recorded_video_keeps_every_clap_in_sync_or_skips() {
    use sundayrec_core::video_track::{RawPixelFormat, VideoTrackSpec, mux_args, video_track_args};
    let (Some(ffmpeg), Some(ffprobe)) = (sidecar_or_skip("ffmpeg"), sidecar_or_skip("ffprobe"))
    else {
        return;
    };
    const SECS: u32 = 120;
    let dir = tempfile::tempdir().unwrap();
    let (mkv, wav, src) = (
        dir.path().join("rec.mkv"),
        dir.path().join("rec.wav"),
        dir.path().join("rec.mp4"),
    );
    let run = |args: Vec<String>| {
        let out = std::process::Command::new(&ffmpeg)
            .args(&args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    // The picture: lavfi frames, flashing white for one frame every 10 s, as raw NV12
    // into the recorder's own encoder command.
    let mut feed = std::process::Command::new(&ffmpeg)
        .args(["-v", "error", "-nostdin", "-f", "lavfi", "-i"])
        .arg(format!(
            "color=c=black:s=320x240:r=30:d={SECS},\
                     geq=lum='if(lt(mod(T+0.005,10),0.02),235,16)':cb=128:cr=128,\
                     noise=alls=40:allf=t"
        ))
        .args(["-f", "rawvideo", "-pix_fmt", "nv12", "-"])
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let spec = VideoTrackSpec {
        width: 320,
        height: 240,
        fps_num: 30,
        fps_den: 1,
        input: RawPixelFormat::Nv12,
        flip: false,
        source_fps_milli: 0,
    };
    let encoder = std::process::Command::new(&ffmpeg)
        .args(video_track_args(
            &spec,
            sundayrec_core::video_encoder::VideoEncoder::Software,
            &mkv.to_string_lossy(),
        ))
        .stdin(feed.stdout.take().unwrap())
        .output()
        .unwrap();
    assert!(
        encoder.status.success(),
        "{}",
        String::from_utf8_lossy(&encoder.stderr)
    );
    assert!(feed.wait().unwrap().success());
    // The sound: a 50 ms beep at every clap.
    let beeps =
        format!("aevalsrc='if(lt(mod(t,10),0.05),0.8*sin(2*PI*1000*t),0)':s=48000:d={SECS}");
    run(["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i"]
        .iter()
        .map(|a| (*a).to_string())
        .chain([
            beeps,
            "-c:a".into(),
            "pcm_s16le".into(),
            "-y".into(),
            wav.to_string_lossy().into_owned(),
        ])
        .collect());
    // The delivery of a native recording: the MKV copied, the sound to AAC.
    run(mux_args(
        Some(&mkv.to_string_lossy()),
        0.0,
        &wav.to_string_lossy(),
        None,
        192,
        "mp4",
        false,
        &src.to_string_lossy(),
    ));
    let (flashes0, beeps0) = claps(&ffmpeg, &ffprobe, &src);
    assert_eq!(flashes0.len(), 12, "the source has 12 claps: {flashes0:?}");
    assert_eq!(beeps0.len(), 12, "{beeps0:?}");

    let started = std::time::Instant::now();
    let req = export_request(
        &src.to_string_lossy(),
        &dir.path().to_string_lossy(),
        "mp4",
        &[(33.0, 47.3)],
        f64::from(SECS),
    );
    let (result, _ticks) = run_export_blocking(&ffmpeg, &ffprobe, &req);
    let took = started.elapsed();
    let out = result.expect("a cut-only video export should succeed");
    let path = std::path::Path::new(&out.output_path);

    // The picture was copied, not re-encoded: 40 packets well after the cut (the
    // picture is noisy, so no two runs look alike) are a run of the source's. A
    // re-encode cannot reproduce a bitstream.
    let source_sizes = video_packet_sizes(&ffprobe, &src);
    let out_sizes = video_packet_sizes(&ffprobe, path);
    assert!(out_sizes.len() > 2500, "{} packets", out_sizes.len());
    assert!(
        // (The muxer repeats the parameter sets in every keyframe: +36 bytes there.)
        source_sizes.windows(40).any(|w| w
            .iter()
            .zip(&out_sizes[1100..1140])
            .all(|(s, o)| o == s || *o == s + 36)),
        "the exported picture should be the recording's own packets, not a re-encode"
    );

    // Claps 0…30 are before the cut; 50…110 after it. The part after the cut starts at
    // the keyframe at or before 47.3 s (46.0), and the part before ends at 33.0 or the
    // next clean split a little later.
    let (flashes, beeps) = claps(&ffmpeg, &ffprobe, path);
    // (The keyframe is looked up, not assumed: the noisy picture gets scene-cut
    // keyframes between the two-second ones.)
    let packets = sundayrec_core::video_copy::parse_packets(&String::from_utf8_lossy(
        &std::process::Command::new(&ffprobe)
            .args(sundayrec_core::video_copy::packet_args(
                &src.to_string_lossy(),
            ))
            .output()
            .unwrap()
            .stdout,
    ));
    let key = packets
        .iter()
        .filter(|p| p.key && p.pts <= 47.3 + 0.001)
        .map(|p| p.pts)
        .fold(0.0_f64, f64::max);
    assert!((46.0..=47.3).contains(&key), "keyframe {key}");
    let before = 33.0;
    let mut expected: Vec<f64> = (0..=30).step_by(10).map(f64::from).collect();
    expected.extend((50..=110).step_by(10).map(|c| before + f64::from(c) - key));
    assert_claps_in_sync(
        "recorded video, cut at 33 s",
        &flashes,
        &beeps,
        &expected,
        1.1,
    );
    let skew_ms = flashes
        .iter()
        .zip(&beeps)
        .map(|(f, b)| (f - b).abs() * 1000.0)
        .fold(0.0_f64, f64::max);
    eprintln!(
        "v10 clap test: {} claps, worst flash-to-beep distance {skew_ms:.1} ms (a frame is \
                 33.3 ms); the cut-only export of 120 s took {took:?}",
        flashes.len()
    );
}

/// B6: a cut-only export of a recording whose keyframes are too far apart (an old
/// recording, 10 s groups) cannot be copied exactly, so it is re-encoded as before:
/// the cut lands on the requested second, and the sync holds.
#[test]
fn a_recording_with_far_apart_keyframes_is_re_encoded_exactly_or_skips() {
    let (Some(ffmpeg), Some(ffprobe)) = (sidecar_or_skip("ffmpeg"), sidecar_or_skip("ffprobe"))
    else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let src = clap_source(&ffmpeg, dir.path(), "sparse.mp4", 300, 40);
    let req = export_request(
        &src,
        &dir.path().to_string_lossy(),
        "mp4",
        &[(0.0, 14.0), (22.0, 40.0)],
        40.0,
    );
    let (result, _ticks) = run_export_blocking(&ffmpeg, &ffprobe, &req);
    let out = result.expect("the re-encode fallback should succeed");
    let path = std::path::Path::new(&out.output_path);
    let source_sizes = video_packet_sizes(&ffprobe, std::path::Path::new(&src));
    let out_sizes = video_packet_sizes(&ffprobe, path);
    assert!(
        !source_sizes.windows(30).any(|w| w == &out_sizes[1..31]),
        "keyframes 10 s apart cannot be copied at 14.0 s: this must have been re-encoded"
    );
    // The cut is where it was asked for: claps 14…21 only, exactly.
    let expected: Vec<f64> = (14..22).map(|c| f64::from(c) - 14.0).collect();
    let (flashes, beeps) = claps(&ffmpeg, &ffprobe, path);
    assert_claps_in_sync("re-encode fallback", &flashes, &beeps, &expected, 0.05);
}

/// B6: a cut that is shorter than the snap (0.6 s between two keeps, keyframes 2 s
/// apart) would vanish in a copy, so the export is re-encoded and the cut is honoured.
#[test]
fn a_cut_shorter_than_the_keyframe_gap_is_not_swallowed_or_skips() {
    let (Some(ffmpeg), Some(ffprobe)) = (sidecar_or_skip("ffmpeg"), sidecar_or_skip("ffprobe"))
    else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let src = clap_source(&ffmpeg, dir.path(), "claps.mp4", 60, 20);
    // Cut 8.7–9.3 (contains no clap, but the beep at 9.0 starts inside it).
    let req = export_request(
        &src,
        &dir.path().to_string_lossy(),
        "mp4",
        &[(0.0, 4.0), (8.7, 9.3), (14.0, 20.0)],
        20.0,
    );
    let (result, _ticks) = run_export_blocking(&ffmpeg, &ffprobe, &req);
    let out = result.expect("the fallback should succeed");
    let path = std::path::Path::new(&out.output_path);
    let (flashes, beeps) = claps(&ffmpeg, &ffprobe, path);
    // Kept: 4.0–8.7 (claps 4…8 ⇒ 0…4) and 9.3–14.0 (claps 10…13 ⇒ 5.4…8.4): the
    // clap at 9 is the cut, and it is gone.
    let expected: Vec<f64> = vec![0.0, 1.0, 2.0, 3.0, 4.0, 5.4, 6.4, 7.4, 8.4];
    assert_claps_in_sync("short cut", &flashes, &beeps, &expected, 0.08);
    let video = video_codec_name(&ffprobe, path);
    assert_eq!(video, "h264");
}

/// F2-8: the video path's AAC track lands at the pinned rate.
///
/// Until F2-8 the seam answered `None` for the video path's
/// `source_rate` and neither video codec-arg builder emitted `-ar`, so
/// the encoder took whatever the graph handed it — 192 kHz out of
/// the old level filter with a mastering preset, 96 kHz off a high-rate master
/// without one. Here a 96 kHz source is exported to mp4 and the audio
/// stream must come back at 48 kHz: the cap `output_sample_rate`
/// already states for every OTHER lossy target.
#[test]
fn video_export_pins_the_aac_rate_or_skips() {
    let (Some(ffmpeg), Some(ffprobe)) = (fetched_sidecar("ffmpeg"), fetched_sidecar("ffprobe"))
    else {
        eprintln!("SKIP: no fetched ffmpeg/ffprobe sidecar (run `npm run ffmpeg`)");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    // A 96 kHz A/V source. mkv + flac audio, because 96 kHz is exactly
    // the rate an mp4/AAC source container would refuse to hold.
    let src = dir.path().join("src96.mkv");
    let r#gen = std::process::Command::new(&ffmpeg)
        .args([
            "-hide_banner",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=320x240:rate=15:duration=2",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=96000:duration=2",
            "-shortest",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "flac",
            "-y",
        ])
        .arg(&src)
        .output()
        .expect("ffmpeg should run to generate the 96 kHz A/V source");
    assert!(
        r#gen.status.success(),
        "96 kHz A/V source generation failed: {}",
        String::from_utf8_lossy(&r#gen.stderr)
    );

    let req = export_request(
        &src.to_string_lossy(),
        &dir.path().to_string_lossy(),
        "mp4",
        &[(0.75, 1.25)],
        2.0,
    );
    let (result, _ticks) = run_export_blocking(&ffmpeg, &ffprobe, &req);
    let out = result.expect("a software video export should succeed");
    let (codec, rate) = probe_audio_stream(&ffprobe, std::path::Path::new(&out.output_path));
    assert_eq!(codec, "aac", "the video path encodes AAC");
    assert_eq!(
        rate, 48_000,
        "a video export's AAC track must be pinned at min(source, 48 kHz), \
                 not left to the encoder's own guess"
    );
    eprintln!("editor export smoke: video AAC pinned at {rate} Hz from a 96 kHz source");
}

/// The mirror hazard: a 96 kHz master must NOT be quietly downsampled.
/// This one also exercises the filter_complex path's `-ar` (two keeps).
#[test]
fn flac_export_of_a_96k_source_stays_96k_or_skips() {
    // F2-C-E T7: `sidecar_or_skip`, not `fetched_sidecar` directly — see
    // the note on the single-sidecar tests above.
    let (Some(ffmpeg), Some(ffprobe)) = (sidecar_or_skip("ffmpeg"), sidecar_or_skip("ffprobe"))
    else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let src = lavfi_dynamic_tone(&ffmpeg, dir.path(), "src96.flac", 96_000, 6.0);

    let req = export_request(
        &src,
        &dir.path().to_string_lossy(),
        "flac",
        &[(2.0, 3.0)],
        6.0,
    );
    let (result, _ticks) = run_export_blocking(&ffmpeg, &ffprobe, &req);
    let out = result.expect("a flac export should succeed");
    let (codec, rate) = probe_audio_stream(&ffprobe, std::path::Path::new(&out.output_path));
    assert_eq!(codec, "flac");
    assert_eq!(rate, 96_000, "a 96 kHz service must survive the export");
    eprintln!("editor export smoke: 96 kHz flac survived as {codec} @ {rate} Hz");
}

/// The de-click fades are asserted as strings in the core tests; here we
/// only prove the graph they produce actually RUNS — a multi-cut export
/// (three keeps, four interior fades) completes and lands the expected
/// duration.
#[test]
fn multi_cut_export_with_join_fades_runs_or_skips() {
    // F2-C-E T7: `sidecar_or_skip`, not `fetched_sidecar` directly — see
    // the note on the single-sidecar tests above.
    let (Some(ffmpeg), Some(ffprobe)) = (sidecar_or_skip("ffmpeg"), sidecar_or_skip("ffprobe"))
    else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let src = lavfi_dynamic_tone(&ffmpeg, dir.path(), "fades.wav", 48_000, 8.0);

    // Two interior cuts → three keeps → an out-fade + in-fade per splice.
    let req = export_request(
        &src,
        &dir.path().to_string_lossy(),
        "mp3",
        &[(2.0, 3.0), (5.0, 6.0)],
        8.0,
    );
    let (result, ticks) = run_export_blocking(&ffmpeg, &ffprobe, &req);
    let out = result.expect("a multi-cut export should succeed");
    let path = std::path::Path::new(&out.output_path);
    let report = probe_report(&ffprobe, path);
    let dur: f64 = report
        .lines()
        .find_map(|l| l.trim().parse::<f64>().ok())
        .expect("ffprobe should report a numeric duration");
    // 8 s − 2 s cut = 6 s; the fades are gain envelopes, not trims, so
    // the duration must be untouched by them.
    assert!(
        (5.5..6.5).contains(&dur),
        "fades must not change the length: got {dur}s, expected ~6 s"
    );
    assert_monotonic(&ticks);
    eprintln!("editor export smoke: 3-keep fade graph rendered {dur:.2}s");
}

/// Decode `path` to planar `f32` with the pinned ffmpeg, in the source's own rate.
fn decode_f32(
    ffmpeg: &std::path::Path,
    path: &std::path::Path,
    channels: usize,
    rate: u32,
) -> Vec<Vec<f32>> {
    let out = std::process::Command::new(ffmpeg)
        .args(["-v", "error", "-i"])
        .arg(path)
        .args(["-map", "0:a:0", "-f", "f32le", "-c:a", "pcm_f32le"])
        .args(["-ar", &rate.to_string(), "-ac", &channels.to_string(), "-"])
        .output()
        .expect("ffmpeg should decode the export");
    assert!(out.status.success(), "decode failed");
    program::test_support::planar(&out.stdout, channels)
}

/// M4R #6: «what you hear is what you get» at a cut. The export of a recording with
/// cuts is the playback engine's programme (the same `CutPlan`/`ProgramReader`), here
/// proven through the whole export seam: a lossless 24-bit WAV, decoded again, equals the
/// engine's samples to the 24-bit quantisation, at every join, and is exactly as long as
/// the kept parts. Also a trim at the head only (the edge fade) and the uncut whole.
#[test]
fn a_cut_export_is_the_engines_programme_sample_for_sample_or_skips() {
    use sundayrec_core::playback::{CutPlan, ProgramReader};
    let (Some(ffmpeg), Some(ffprobe)) = (sidecar_or_skip("ffmpeg"), sidecar_or_skip("ffprobe"))
    else {
        return;
    };
    const RATE: u32 = 48_000;
    let dir = tempfile::tempdir().unwrap();
    let src = program::test_support::signal(program::test_support::noise, RATE, 2, 10.0);
    let wav = dir.path().join("src.wav");
    program::test_support::write_f32_wav(&wav, RATE, &src);
    let engine_programme = |keeps: &[sundayrec_core::editor::KeepSegment], export: bool| {
        let plan = if export {
            CutPlan::for_export(keeps, 10.0, RATE)
        } else {
            CutPlan::new(keeps, 10.0, RATE)
        };
        let mut r = ProgramReader::new(
            plan,
            program::test_support::MemOpener(Arc::new(src.clone())),
            2,
            0,
        );
        let mut out = vec![Vec::new(); 2];
        let mut buf = Vec::new();
        loop {
            let n = r.read_block(&mut buf, 4096).unwrap();
            if n == 0 {
                return out;
            }
            for (o, b) in out.iter_mut().zip(&buf) {
                o.extend_from_slice(&b[..n]);
            }
        }
    };
    let cases: [(&str, &[(f64, f64)]); 3] = [
        ("two joins", &[(2.0, 3.5), (6.0, 7.25)]),
        ("head trimmed", &[(0.0, 4.0)]),
        ("uncut", &[]),
    ];
    for (what, cuts) in cases {
        let mut req = export_request(
            &wav.to_string_lossy(),
            &dir.path().to_string_lossy(),
            "wav",
            cuts,
            10.0,
        );
        req.req.bit_depth = Some(24);
        let (result, ticks) = run_export_blocking(&ffmpeg, &ffprobe, &req);
        let out = result.unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_monotonic(&ticks);
        let got = decode_f32(&ffmpeg, std::path::Path::new(&out.output_path), 2, RATE);
        let cut_regions: Vec<sundayrec_core::editor::CutRegion> = cuts
            .iter()
            .map(|&(start, end)| sundayrec_core::editor::CutRegion { start, end })
            .collect();
        let keeps = sundayrec_core::editor::build_keeps(&cut_regions, 10.0);
        let want = engine_programme(&keeps, true);
        let kept: u64 = keeps
            .iter()
            .map(|k| {
                (k.end * f64::from(RATE)).round() as u64
                    - (k.start * f64::from(RATE)).round() as u64
            })
            .sum();
        assert_eq!(
            got[0].len() as u64,
            kept,
            "{what}: the file is the kept parts long"
        );
        assert_eq!(want[0].len() as u64, kept);
        let worst = got
            .iter()
            .zip(&want)
            .flat_map(|(g, w)| g.iter().zip(w).map(|(a, b)| (a - b).abs()))
            .fold(0.0_f32, f32::max);
        assert!(worst < 1e-6, "{what}: worst sample difference {worst:e}");
        // The engine's own plan: the same samples through every join.
        if keeps.len() > 1 {
            let engine = engine_programme(&keeps, false);
            let edge = 480;
            for c in 0..2 {
                let n = got[c].len();
                let worst = (edge..n - edge)
                    .map(|i| (got[c][i] - engine[c][i]).abs())
                    .fold(0.0_f32, f32::max);
                assert!(worst < 1e-6, "{what}: against the engine's plan {worst:e}");
            }
        }
        eprintln!(
            "M4R #6 {what}: {} frames, worst difference {worst:.2e}",
            kept
        );
    }
}

/// M4R #6 under B6: with the picture copied the sound is the programme over the
/// keyframe-snapped intervals, so its length is the sum of THOSE (± one AAC frame) and
/// the picture is as long. (The claps in the sync test above are the instant check.)
#[test]
fn a_copied_video_export_is_as_long_as_its_snapped_intervals_or_skips() {
    let (Some(ffmpeg), Some(ffprobe)) = (sidecar_or_skip("ffmpeg"), sidecar_or_skip("ffprobe"))
    else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let src = clap_source(&ffmpeg, dir.path(), "claps.mp4", 60, 40);
    let cuts = [(0.0, 3.3), (9.5, 13.7), (21.5, 25.1), (33.5, 40.0)];
    let req = export_request(&src, &dir.path().to_string_lossy(), "mp4", &cuts, 40.0);
    let keeps = sundayrec_core::editor::build_keeps(
        &cuts
            .iter()
            .map(|&(start, end)| sundayrec_core::editor::CutRegion { start, end })
            .collect::<Vec<_>>(),
        40.0,
    );
    let snapped: f64 = {
        let _pin = crate::media::ffmpeg::tests::sidecar_or_skip().unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let plan = rt
            .block_on(plan_video_copy(&src, &keeps, "mp4", false))
            .expect("this source can be copied");
        plan.plan.keeps.iter().map(|k| k.end - k.start).sum()
    };
    let (result, _ticks) = run_export_blocking(&ffmpeg, &ffprobe, &req);
    let out = result.expect("a cut-only video export should succeed");
    let (v, a) = rt_stream_durations(&out.output_path);
    eprintln!("M4R #6 B6: snapped {snapped:.3} s, picture {v:.3} s, sound {a:.3} s");
    assert!((a - snapped).abs() < 0.05, "sound {a} vs snapped {snapped}");
    assert!(
        (v - snapped).abs() < 0.07,
        "picture {v} vs snapped {snapped}"
    );
}

fn rt_stream_durations(path: &str) -> (f64, f64) {
    let _pin = crate::media::ffmpeg::tests::sidecar_or_skip().unwrap();
    tokio::runtime::Runtime::new()
        .unwrap()
        .block_on(stream_durations(path))
        .expect("both streams have a length")
}

/// A wedged render must be killed, not waited on forever. Drives a REAL
/// export with the kill-timer overridden to 1 ms.
#[test]
fn export_timeout_kills_the_render_or_skips() {
    // F2-C-E T7: `sidecar_or_skip`, not `fetched_sidecar` directly — the
    // latter skips unconditionally, even under `SUNDAYREC_REQUIRE_SIDECAR=1`
    // (ci.yml's `check` job), where a missing sidecar must panic instead.
    let Some(ffmpeg) = sidecar_or_skip("ffmpeg") else {
        return;
    };

    let dir = tempfile::tempdir().unwrap();
    let src_s = lavfi_source(&ffmpeg, dir.path());
    let req = cut_to_mp3_request(src_s, &dir.path().to_string_lossy());
    let engine = ExportEngine::new();

    let rt = tokio::runtime::Runtime::new().unwrap();
    let err = {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: serialised by ENV_LOCK; removed before releasing it.
        unsafe {
            std::env::set_var("SUNDAYREC_FFMPEG", &ffmpeg);
            // 1 ms — even a spawn takes longer than that.
            std::env::set_var("SUNDAYREC_EXPORT_TIMEOUT_MS_OVERRIDE", "1");
        }
        let result = rt.block_on(export(&engine, &req, &req.inputs, false, |_, _| {}));
        unsafe {
            std::env::remove_var("SUNDAYREC_FFMPEG");
            std::env::remove_var("SUNDAYREC_EXPORT_TIMEOUT_MS_OVERRIDE");
        }
        result.expect_err("a 1 ms kill-timer must abort the export")
    };
    let msg = err.to_string();
    assert!(
        msg.contains("timeout"),
        "the renderer maps the bare `timeout` code to a friendly sentence; got {msg}"
    );
    // The child was killed AND reaped by the timeout path, so nothing is
    // left in flight for a cancel to find (no orphan ffmpeg).
    assert!(
        !rt.block_on(cancel_export(&engine)).unwrap(),
        "the timeout must leave no ffmpeg child behind"
    );
    // F2-4: and it leaves no FILE behind either. Before, the render
    // wrote straight to `<stem>_redigert.mp3`; a kill at 40 % left that
    // name occupied by an mp3 that stops mid-sentence — which looks
    // finished in Finder, and which the next attempt politely stepped
    // around as `_redigert_2`.
    assert_eq!(
        leftovers(dir.path()),
        Vec::<String>::new(),
        "an aborted export must leave the folder as it found it"
    );
    eprintln!("editor export smoke: kill-timer aborted the render ({msg})");
}

/// Every name an export could have left in `dir` — the delivered one and
/// the temp it renders through. The source file is not one of them.
fn leftovers(dir: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .expect("the export folder is readable")
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains("_redigert") || n.contains(".__editor_tmp"))
        .collect();
    names.sort();
    names
}

/// F2-4: a CANCELLED export leaves nothing behind — and does not poison
/// the good name for the retry.
///
/// The cancel path is the one a volunteer actually takes ("Avbryt" is a
/// Tuesday; the kill-timer is a wedged machine), and it is where the
/// whole bug lived: the render wrote straight to `<stem>_redigert.flac`,
/// so an abort at 40 % left that name occupied by a file that plays for
/// a while and then stops. The retry then landed as `_redigert_2`, and
/// the one the pastor reaches for first is the broken one.
///
/// It is also where the mutation proof aims: disarm `TempRender`'s Drop
/// and this test finds a `long_redigert.__editor_tmp.flac` in the folder.
///
/// F2-4b rides along: WHILE ffmpeg is writing, the journal names the
/// temp (read through a second connection, as the next launch would),
/// and once the cancel has taken the file the row is gone too.
#[test]
fn export_cancel_leaves_no_half_file_or_skips() {
    let (Some(ffmpeg), Some(ffprobe)) = (fetched_sidecar("ffmpeg"), fetched_sidecar("ffprobe"))
    else {
        eprintln!("SKIP: no fetched ffmpeg/ffprobe sidecar (run `npm run ffmpeg`)");
        return;
    };

    let dir = tempfile::tempdir().unwrap();
    // A LONG source, so the render is still running when the cancel
    // lands — a 2 s clip would finish before the cancel could be aimed.
    let src = lavfi_dynamic_tone(&ffmpeg, dir.path(), "long.wav", 48_000, 600.0);
    let req = export_request(
        &src,
        &dir.path().to_string_lossy(),
        "flac",
        &[(100.0, 101.0)],
        600.0,
    );

    let engine = Arc::new(ExportEngine::new());
    let rt = tokio::runtime::Runtime::new().unwrap();
    let (pool, db_dir) = rt.block_on(journal_pool());
    engine.attach_journal(pool.clone());
    let temp = sundayrec_core::editor::editor_tmp_path(
        &dir.path().to_string_lossy(),
        "long_redigert",
        "flac",
    );
    let (err, (journalled_mid_render, swept, journalled_after_sweep, temp_survived)) = {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: serialised by ENV_LOCK; removed before releasing it.
        unsafe {
            std::env::set_var("SUNDAYREC_FFMPEG", &ffmpeg);
        }
        // Cancel once the render has actually produced some output —
        // cancelling an export that has not written a byte would prove
        // nothing about cleaning up a half-written file.
        let canceller = {
            let engine = Arc::clone(&engine);
            let dir = dir.path().to_path_buf();
            let db_path = db_dir.path().join("t.sqlite");
            let temp = temp.clone();
            std::thread::spawn(move || {
                let rt = tokio::runtime::Runtime::new().unwrap();
                // Open the second connection (runs the migrations —
                // slow on a Windows runner) BEFORE the render starts, so
                // the time between "the temp has bytes" and the cancel is
                // only the probes themselves.
                let second = rt.block_on(async {
                    crate::db::store::open_pool(&db_path)
                        .await
                        .expect("a second connection to the app database")
                });
                for _ in 0..600 {
                    let wrote_something = std::fs::read_dir(&dir)
                        .into_iter()
                        .flatten()
                        .flatten()
                        .any(|e| {
                            // `std::fs::metadata(path)`, NOT `e.metadata()`:
                            // on Windows a DirEntry's size comes from the
                            // directory listing, which can lag
                            // while ffmpeg still holds the file open (it
                            // reads 0 until the render has finished), so the
                            // cancel arrived after the render was done.
                            e.file_name().to_string_lossy().contains(".__editor_tmp.")
                                && std::fs::metadata(e.path())
                                    .map(|m| m.len() > 0)
                                    .unwrap_or(false)
                        });
                    if wrote_something {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(25));
                }
                // What a launch right now would find in the journal — and
                // what this process's own background sweep, landing now,
                // would do about it: nothing, the render is in flight.
                let mid_render = rt.block_on(async {
                    let before = journalled_paths(&second).await;
                    let swept = export_journal::sweep(
                        &second,
                        engine.render_temp.clone(),
                        crate::util::now_ms(),
                    )
                    .await;
                    let after = journalled_paths(&second).await;
                    let survived = std::path::Path::new(&temp).exists();
                    (before, swept, after, survived)
                });
                let _ = rt.block_on(cancel_export(&engine));
                mid_render
            })
        };
        let result = rt.block_on(export(&engine, &req, &req.inputs, false, |_, _| {}));
        let journalled = canceller.join().expect("the canceller thread");
        unsafe {
            std::env::remove_var("SUNDAYREC_FFMPEG");
        }
        (
            result.expect_err("a cancelled export must not report success"),
            journalled,
        )
    };
    assert!(
        err.to_string().contains("cancelled"),
        "the renderer's `isCancelled` matches the bare code; got {err}"
    );
    assert_eq!(
        leftovers(dir.path()),
        Vec::<String>::new(),
        "Avbryt must take the half-written render with it"
    );
    assert_eq!(
        journalled_mid_render,
        vec![temp.clone()],
        "the temp must be in the journal while ffmpeg is writing it"
    );
    // The claim `TempRender::armed` takes is what stops a sweep from
    // deleting a render in flight — remove it and these fail.
    assert_eq!(swept, 0, "a sweep mid-render must delete nothing");
    assert!(temp_survived, "the live render survives a sweep");
    assert_eq!(
        journalled_after_sweep,
        vec![temp.clone()],
        "and so does its row"
    );
    assert!(
        rt.block_on(journalled_paths(&pool)).is_empty(),
        "a cancelled export must not leave its journal row behind"
    );

    // …and the retry gets the name the volunteer expects. This is the
    // half of F2-4 a user can SEE: before, the aborted attempt had
    // already claimed `long_redigert.flac`, so this line would come
    // back `long_redigert_2.flac` with a truncated file sitting in
    // front of it. Keep 1 s out of the 600 so the retry is quick.
    let retry_req = export_request(
        &src,
        &dir.path().to_string_lossy(),
        "flac",
        &[(0.0, 300.0), (301.0, 600.0)],
        600.0,
    );
    let retry = run_export_blocking(&ffmpeg, &ffprobe, &retry_req)
        .0
        .expect("the retry after a cancel should succeed");
    assert!(
        retry.output_path.ends_with("long_redigert.flac"),
        "a cancelled attempt must not have taken the good name: {retry:?}"
    );
    assert_eq!(
        leftovers(dir.path()),
        vec!["long_redigert.flac".to_string()],
        "one delivered file, no temp"
    );
    eprintln!("editor export smoke: cancel left the folder clean, retry got the name");
}

/// F2-4: the DELIVERED name is picked after the render, not before —
/// and two exports in a row therefore land side by side.
///
/// The old order (name first, render into it) is what made an aborted
/// export poison the good name: attempt 1 died holding `_redigert`, so
/// attempt 2 became `_redigert_2` and the broken file stayed first in
/// the folder. Here BOTH exports succeed, so both names are legitimate
/// — the assertion is that the second did not overwrite the first, and
/// that no temp survives either of them.
#[test]
fn two_exports_land_side_by_side_or_skips() {
    let (Some(ffmpeg), Some(ffprobe)) = (fetched_sidecar("ffmpeg"), fetched_sidecar("ffprobe"))
    else {
        eprintln!("SKIP: no fetched ffmpeg/ffprobe sidecar (run `npm run ffmpeg`)");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let src = lavfi_dynamic_tone(&ffmpeg, dir.path(), "service.wav", 48_000, 4.0);
    let req = export_request(
        &src,
        &dir.path().to_string_lossy(),
        "mp3",
        &[(1.0, 2.0)],
        4.0,
    );

    let first = run_export_blocking(&ffmpeg, &ffprobe, &req)
        .0
        .expect("the first export should succeed");
    let first_len = std::fs::metadata(&first.output_path)
        .expect("the first export exists")
        .len();
    assert!(
        first.output_path.ends_with("service_redigert.mp3"),
        "{first:?}"
    );

    let second = run_export_blocking(&ffmpeg, &ffprobe, &req)
        .0
        .expect("the second export should succeed");
    assert!(
        second.output_path.ends_with("service_redigert_2.mp3"),
        "the second export steps around the first: {second:?}"
    );
    assert_eq!(
        std::fs::metadata(&first.output_path)
            .expect("the first export still exists")
            .len(),
        first_len,
        "the second export must not have written over the first"
    );
    assert_eq!(
        leftovers(dir.path()),
        vec![
            "service_redigert.mp3".to_string(),
            "service_redigert_2.mp3".to_string()
        ],
        "two delivered files and not a single temp"
    );
    eprintln!("editor export smoke: two exports landed side by side");
}

// ── F2-4b: the journal, against the real render ──────────────────────

/// [`run_export_blocking`] on a caller's runtime and engine — the one
/// with a journal attached.
fn run_journalled_export(
    ffmpeg: &std::path::Path,
    ffprobe: &std::path::Path,
    rt: &tokio::runtime::Runtime,
    engine: &ExportEngine,
    req: &ExportCase,
) -> AppResult<EditorExportResult> {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: serialised by ENV_LOCK; removed before releasing it.
    unsafe {
        std::env::set_var("SUNDAYREC_FFMPEG", ffmpeg);
        std::env::set_var("SUNDAYREC_FFPROBE", ffprobe);
    }
    let r = rt.block_on(export(engine, req, &req.inputs, false, |_, _| {}));
    unsafe {
        std::env::remove_var("SUNDAYREC_FFMPEG");
        std::env::remove_var("SUNDAYREC_FFPROBE");
    }
    r
}

/// A delivered export's row goes with its temp: the next launch must
/// find nothing to do, not a row naming a file that was renamed away.
#[test]
fn a_delivered_export_to_a_picked_folder_leaves_no_journal_row_or_skips() {
    let (Some(ffmpeg), Some(ffprobe)) = (sidecar_or_skip("ffmpeg"), sidecar_or_skip("ffprobe"))
    else {
        return;
    };
    let src_dir = tempfile::tempdir().unwrap();
    let picked = tempfile::tempdir().unwrap();
    let src = lavfi_dynamic_tone(&ffmpeg, src_dir.path(), "service.wav", 48_000, 4.0);
    let req = export_request(
        &src,
        &picked.path().to_string_lossy(),
        "mp3",
        &[(1.0, 2.0)],
        4.0,
    );
    let rt = tokio::runtime::Runtime::new().unwrap();
    let (pool, _db) = rt.block_on(journal_pool());
    let engine = ExportEngine::new();
    engine.attach_journal(pool.clone());

    let out = run_journalled_export(&ffmpeg, &ffprobe, &rt, &engine, &req)
        .expect("the export should succeed");
    assert!(out.output_path.ends_with("service_redigert.mp3"), "{out:?}");
    assert!(
        rt.block_on(journalled_paths(&pool)).is_empty(),
        "a delivered export must leave no journal row"
    );
    assert_eq!(
        leftovers(picked.path()),
        vec!["service_redigert.mp3".to_string()]
    );
}

/// The export matters more than the sweep: a journal that cannot be
/// written costs the crash cleanup, never the file.
#[test]
fn an_export_whose_journal_cannot_be_written_still_delivers_or_skips() {
    let (Some(ffmpeg), Some(ffprobe)) = (sidecar_or_skip("ffmpeg"), sidecar_or_skip("ffprobe"))
    else {
        return;
    };
    let src_dir = tempfile::tempdir().unwrap();
    let picked = tempfile::tempdir().unwrap();
    let src = lavfi_dynamic_tone(&ffmpeg, src_dir.path(), "service.wav", 48_000, 4.0);
    let req = export_request(
        &src,
        &picked.path().to_string_lossy(),
        "mp3",
        &[(1.0, 2.0)],
        4.0,
    );
    let rt = tokio::runtime::Runtime::new().unwrap();
    let (pool, _db) = rt.block_on(journal_pool());
    // The database is unusable by the time the export wants it.
    rt.block_on(pool.close());
    let engine = ExportEngine::new();
    engine.attach_journal(pool);

    let out = run_journalled_export(&ffmpeg, &ffprobe, &rt, &engine, &req)
        .expect("a journal failure must not fail the export");
    assert!(out.output_path.ends_with("service_redigert.mp3"), "{out:?}");
    assert!(std::fs::metadata(&out.output_path).unwrap().len() > 0);
    assert_eq!(
        leftovers(picked.path()),
        vec!["service_redigert.mp3".to_string()],
        "delivered, and no temp left beside it"
    );
}

/// THE case F2-4b exists for, end to end: a power cut mid-export to a
/// folder picked by hand, and the next launch.
///
/// A power cut runs no `Drop` anywhere, so the test takes the export
/// future away the same way: `mem::forget`, mid-render — no
/// `TempRender` cleanup, no row forgotten, nothing. (ffmpeg is then
/// killed through the engine, as the power cut would have.) What is left
/// is exactly what a dead machine leaves: a half-written temp in a
/// folder that is neither the save folder nor a library folder, and the
/// journal row written before ffmpeg started. A FRESH engine and sweep
/// — the next launch — must reap that one file and nothing else.
///
/// The mutation proof aims here too: delete the
/// `engine.journal_render_temp` line in `export_claimed` and the row
/// is missing, so the temp survives the "next launch".
#[test]
fn a_power_cut_mid_export_is_reaped_from_a_picked_folder_on_the_next_launch_or_skips() {
    let Some(ffmpeg) = sidecar_or_skip("ffmpeg") else {
        return;
    };
    let src_dir = tempfile::tempdir().unwrap();
    let picked = tempfile::tempdir().unwrap();
    // A LONG source, so the render is still running when the lights go.
    let src = lavfi_dynamic_tone(&ffmpeg, src_dir.path(), "long.wav", 48_000, 600.0);
    let req = export_request(
        &src,
        &picked.path().to_string_lossy(),
        "flac",
        &[(100.0, 101.0)],
        600.0,
    );
    let temp = sundayrec_core::editor::editor_tmp_path(
        &picked.path().to_string_lossy(),
        "long_redigert",
        "flac",
    );
    let rt = tokio::runtime::Runtime::new().unwrap();
    let (pool, _db) = rt.block_on(journal_pool());
    let engine = ExportEngine::new();
    engine.attach_journal(pool.clone());

    {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: serialised by ENV_LOCK; removed before releasing it.
        unsafe {
            std::env::set_var("SUNDAYREC_FFMPEG", &ffmpeg);
        }
        let mut render = Box::pin(export(&engine, &req, &req.inputs, false, |_, _| {}));
        let wrote_something = || {
            std::fs::metadata(&temp)
                .map(|m| m.len() > 0)
                .unwrap_or(false)
        };
        rt.block_on(async {
            for _ in 0..600 {
                tokio::select! {
                    r = &mut render => panic!("the render ended before the power cut: {r:?}"),
                    _ = tokio::time::sleep(std::time::Duration::from_millis(25)) => {}
                }
                if wrote_something() {
                    return;
                }
            }
            panic!("the render never wrote to its temp");
        });
        // The power cut. No destructor of the export runs — not the
        // temp guard, not the journal clean-up, not the slot.
        std::mem::forget(render);
        // …and the machine takes ffmpeg down with it.
        rt.block_on(cancel_export(&engine)).unwrap();
        unsafe {
            std::env::remove_var("SUNDAYREC_FFMPEG");
        }
    }
    assert!(
        std::path::Path::new(&temp).exists(),
        "the half-written temp is what a power cut leaves"
    );
    assert_eq!(rt.block_on(journalled_paths(&pool)), vec![temp.clone()]);

    // The next launch: a new engine, nothing in flight, no save folder,
    // an empty library — the folder scan has nowhere to look.
    let os_temp = tempfile::tempdir().unwrap();
    let removed = rt.block_on(startup_sweep_in(
        &pool,
        &ExportEngine::new(),
        os_temp.path().to_path_buf(),
    ));
    assert_eq!(removed, 1, "the crashed render's temp, and only it");
    assert_eq!(leftovers(picked.path()), Vec::<String>::new());
    assert!(
        std::path::Path::new(&src).exists(),
        "the source is never touched"
    );
    assert!(rt.block_on(journalled_paths(&pool)).is_empty());
    eprintln!("editor export smoke: a power cut's temp was reaped from a picked folder");
}
