//! The WAV writer thread: drains the SPSC ring and writes the capture WAV
//! directly — the file half of the native capture engine.
//!
//! One writer per capture fragment for a RECONNECT (the whole stack is torn
//! down and rebuilt, mirroring the ffmpeg respawn semantics). A timer or size
//! SPLIT of an audio-only session does not tear anything down (X1): the writer
//! is asked to [rotate](Rotation) — it closes the current WAV at a frame
//! boundary and goes on draining the SAME ring into the next part's file, so
//! not a single sample falls between the two parts. A dedicated
//! `std::thread` with blocking I/O: deterministic flushing, no tokio runtime
//! contention, and the ring consumer never crosses an async boundary.
//!
//! Durability model (better than ffmpeg's WAV muxer, which leaves the header
//! zeroed until finalize):
//! - every [`WriterConfig::flush_every`] (250 ms in production) the buffered
//!   bytes are flushed AND the RIFF/data size fields are patched in place via
//!   a second file handle — a process crash (the OS survives) at any instant
//!   leaves a playable WAV, and the recovery scan's 900 ms two-sample growth
//!   probe always sees the file growing;
//! - flush only hands bytes to the OS page cache, so every
//!   [`WriterConfig::sync_every`] (5 s in production) the writer also calls
//!   `sync_data` right after the header patch — data AND header size fields
//!   reach stable storage together, and a power cut or bluescreen loses at most
//!   the last few seconds instead of whatever the OS had not yet written back
//!   (tens of seconds on macOS);
//! - the final `sync_all` runs at finalize.
//!
//! The writer also owns the in-process [`SilenceDetector`] feed: it sees every
//! routed block anyway, so it computes the block peak and forwards debounced
//! silence events — replacing ffmpeg's `silencedetect` stderr markers.

use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::lufs::LoudnessSlot;
use ringbuf::HeapCons;
use ringbuf::traits::Consumer;
use sundayrec_core::silence::{SilenceDetector, SilenceEvent};
use sundayrec_core::wav::{self, WavSpec};

/// How often the writer drains, flushes and patches in production.
///
/// Must stay well under the recovery scan's live-writer probe interval
/// (`recovery::WRITER_PROBE_WINDOW` / its 300 ms sampling), so an orphaned
/// NATIVE capture is always seen as growing and recovery defers instead of
/// concatenating the file out from under it. Unlike ffmpeg — which lands its
/// output in 256 KiB AVIO blocks, seconds apart on a slow capture, and whose
/// invisibility to the old 900 ms probe was the E6.4 defect — this writer
/// flushes on a fixed clock, so it was never at risk.
pub const FLUSH_EVERY: Duration = Duration::from_millis(250);

/// How often the writer forces captured audio to stable storage
/// (`sync_data`). Runs on the writer thread, never the RT callback; the ring
/// (several seconds deep) absorbs the stall of an fsync on a slow disk.
pub const SYNC_EVERY: Duration = Duration::from_secs(5);

/// Sleep when the ring is empty (matches the legacy pipe writer's cadence).
const IDLE_SLEEP: Duration = Duration::from_millis(2);

/// Drain scratch size in samples (f32), matching the legacy writer.
const DRAIN_CHUNK: usize = 8192;

/// What went wrong, pre-classified so the segment runner maps it straight to a
/// `RecordingErrorCode` without text sniffing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriterErrorKind {
    /// The disk filled up (ENOSPC) — graceful disk-stop territory.
    DiskFull,
    /// Any other I/O failure (permissions, device gone, …).
    Io,
}

/// Events the writer reports to the segment runner. Sent over an unbounded
/// channel — the writer is a normal thread (not the RT callback), and the
/// event rate is tiny (one `Started`, rare silence transitions, one error).
#[derive(Debug)]
pub enum WriterEvent {
    /// First block successfully written AND flushed to the OS — proof that
    /// samples flow end-to-end (device → ring → disk). Drives `Started`.
    Started,
    /// A debounced silence transition from the in-process detector.
    Silence(SilenceEvent),
    /// A write/flush failed; the writer has stopped.
    Error {
        kind: WriterErrorKind,
        message: String,
    },
}

/// Final accounting, returned from the thread on a clean finalize.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WriterSummary {
    pub data_bytes: u64,
    pub frames: u64,
    /// Number of periodic `sync_data` calls made during capture (excludes the
    /// final `sync_all`).
    pub periodic_syncs: u64,
}

/// Everything a writer life needs, fixed at spawn.
pub struct WriterConfig {
    pub path: PathBuf,
    pub spec: WavSpec,
    pub flush_every: Duration,
    /// Cadence of the periodic `sync_data` (see [`SYNC_EVERY`]).
    pub sync_every: Duration,
    pub silence: SilenceDetector,
    /// D3: the deliverable's loudness meter, fed from the same drained block as
    /// the silence detector. `None` = no measuring (tests, pre-roll).
    pub loudness: Option<Arc<LoudnessSlot>>,
    /// Live mirror of [`WriterSummary::periodic_syncs`], bumped after each
    /// periodic `sync_data`. `None` in production; tests use it to wait for
    /// real syncs instead of guessing how long an fsync takes on a busy disk.
    pub sync_count: Option<Arc<AtomicU64>>,
}

/// A request to the running writer: close the current WAV and continue in
/// `path` (X1 — a split without a hole in the sound).
///
/// The switch happens between two ring drains, which are always whole frames,
/// so the last frame of the old file and the first frame of the new one are
/// consecutive samples of the same stream. The new file is opened FIRST: when
/// that fails nothing changes (the old file keeps growing) and the reply says
/// so, and the caller falls back to stopping the stack and opening a new one.
pub struct Rotation {
    /// The next part's capture WAV.
    pub path: PathBuf,
    /// The next deliverable's loudness meter (D3); the old one is parked.
    pub loudness: Option<Arc<LoudnessSlot>>,
    /// Who owns `path`: taken by the writer before it touches the file, or by
    /// a caller that gave up waiting (see [`RotationClaim`]).
    pub claim: RotationClaim,
    /// Answered as soon as the writer has switched (or could not).
    pub done: tokio::sync::oneshot::Sender<RotationOutcome>,
}

/// Decides, once, who may create the next part's file. The writer takes the
/// claim before opening it; a caller whose wait ran out takes it to call the
/// rotation off. Only one of them wins, so a caller that opens `path` itself
/// can never truncate a file the writer is writing.
#[derive(Debug, Clone, Default)]
pub struct RotationClaim(Arc<AtomicBool>);

impl RotationClaim {
    /// `true` for the first caller only.
    pub fn take(&self) -> bool {
        !self.0.swap(true, Ordering::AcqRel)
    }
}

/// What became of a [`Rotation`].
#[derive(Debug)]
pub enum RotationOutcome {
    /// The writer is writing the new file. The old one is being made final
    /// (flushed, header patched, synced) on its own thread, which reports here
    /// when it is done; only then may it be delivered. An error there is the
    /// same as a failed finalize at a stop: the file holds what reached the
    /// disk, and delivery still tries it.
    Rotated(tokio::sync::oneshot::Receiver<Result<WriterSummary, String>>),
    /// The new file could not be opened; the writer is still on the old one.
    NotRotated(String),
}

/// Classify an I/O error for the event channel (pure; unit-tested).
pub fn classify_io_error(e: &std::io::Error) -> WriterErrorKind {
    // ENOSPC is 28 on unix; ErrorKind::StorageFull covers it portably where
    // stabilized, the raw code keeps older mappings honest.
    if matches!(e.kind(), std::io::ErrorKind::StorageFull) || e.raw_os_error() == Some(28) {
        WriterErrorKind::DiskFull
    } else {
        WriterErrorKind::Io
    }
}

/// Spawn the writer thread. It runs until `stop` flips AND the ring is fully
/// drained, then finalizes (final patch + `sync_all`) and returns its summary.
/// Counters:
/// - `segment_bytes` — header + data bytes on disk (the watchdog/progress/disk
///   guard truth, replacing ffmpeg's `size=` lines);
/// - `frames_written` — exact frame count (the truth-measurement cross-check).
pub fn spawn_wav_writer(
    cons: HeapCons<f32>,
    cfg: WriterConfig,
    stop: Arc<AtomicBool>,
    segment_bytes: Arc<AtomicU64>,
    frames_written: Arc<AtomicU64>,
    events: tokio::sync::mpsc::UnboundedSender<WriterEvent>,
) -> std::io::Result<JoinHandle<Result<WriterSummary, String>>> {
    std::thread::Builder::new()
        .name("wav-writer".into())
        .spawn(move || run_writer(cons, cfg, stop, segment_bytes, frames_written, events, None))
}

/// [`spawn_wav_writer`] that also takes [`Rotation`] requests on `rotate` (X1).
pub fn spawn_rotating_wav_writer(
    cons: HeapCons<f32>,
    cfg: WriterConfig,
    stop: Arc<AtomicBool>,
    segment_bytes: Arc<AtomicU64>,
    frames_written: Arc<AtomicU64>,
    events: tokio::sync::mpsc::UnboundedSender<WriterEvent>,
    rotate: std::sync::mpsc::Receiver<Rotation>,
) -> std::io::Result<JoinHandle<Result<WriterSummary, String>>> {
    std::thread::Builder::new()
        .name("wav-writer".into())
        .spawn(move || {
            run_writer(
                cons,
                cfg,
                stop,
                segment_bytes,
                frames_written,
                events,
                Some(rotate),
            )
        })
}

/// Create a capture WAV and write its header: the data handle (buffered) and
/// the positional patch handle.
fn open_capture(
    path: &std::path::Path,
    spec: WavSpec,
) -> Result<(BufWriter<File>, File), (WriterErrorKind, String)> {
    let file = File::create(path)
        .map_err(|e| (classify_io_error(&e), format!("creating capture wav: {e}")))?;
    let patch = OpenOptions::new()
        .write(true)
        .open(path)
        .map_err(|e| (classify_io_error(&e), format!("opening patch handle: {e}")))?;
    let mut out = BufWriter::with_capacity(64 * 1024, file);
    out.write_all(&wav::header(spec, 0))
        .map_err(|e| (classify_io_error(&e), format!("writing wav header: {e}")))?;
    Ok((out, patch))
}

/// Make a closed capture WAV final: last flush, header patch, `sync_all`.
fn finalize_capture(
    mut out: BufWriter<File>,
    patch: &File,
    data_bytes: u64,
) -> std::io::Result<()> {
    out.flush()
        .and_then(|_| patch_sizes(patch, data_bytes))
        .and_then(|_| out.get_ref().sync_all())
}

/// Patch bytes at an absolute offset through a dedicated handle. On unix
/// `write_all_at` is positional (pwrite) and never touches a cursor; on
/// Windows `seek_write` moves THIS handle's file pointer, which is why the
/// patch handle is separate from the `BufWriter`'s.
pub(crate) fn patch_at(file: &File, offset: u64, bytes: &[u8]) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileExt;
        file.write_all_at(bytes, offset)
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileExt;
        let mut off = offset;
        let mut rest = bytes;
        while !rest.is_empty() {
            let n = file.seek_write(rest, off)?;
            off += n as u64;
            rest = &rest[n..];
        }
        Ok(())
    }
}

/// Patch both RIFF size fields for `data_bytes` of payload. Shared with the
/// native pre-roll's rotating writer — one place where a growing capture WAV's
/// header is made truthful.
pub(crate) fn patch_sizes(patch: &File, data_bytes: u64) -> std::io::Result<()> {
    let (riff, data) = wav::size_fields(data_bytes);
    patch_at(patch, wav::RIFF_SIZE_OFFSET, &riff.to_le_bytes())?;
    patch_at(patch, wav::DATA_SIZE_OFFSET, &data.to_le_bytes())
}

fn run_writer(
    mut cons: HeapCons<f32>,
    mut cfg: WriterConfig,
    stop: Arc<AtomicBool>,
    segment_bytes: Arc<AtomicU64>,
    frames_written: Arc<AtomicU64>,
    events: tokio::sync::mpsc::UnboundedSender<WriterEvent>,
    rotate: Option<std::sync::mpsc::Receiver<Rotation>>,
) -> Result<WriterSummary, String> {
    let channels = cfg.spec.channels.max(1) as usize;

    let fail = |kind: WriterErrorKind,
                msg: String,
                events: &tokio::sync::mpsc::UnboundedSender<WriterEvent>| {
        let _ = events.send(WriterEvent::Error {
            kind,
            message: msg.clone(),
        });
        Err(msg)
    };

    // Open the data handle + the positional patch handle.
    let (mut out, mut patch) = match open_capture(&cfg.path, cfg.spec) {
        Ok(h) => h,
        Err((kind, msg)) => return fail(kind, msg, &events),
    };
    // A fresh detector for every part a rotation opens: the segment runner
    // that watches the new part starts its silence sequence from scratch.
    let fresh_silence = cfg.silence.clone();

    // D3: borrow the deliverable's meter for this fragment. Dropped on every
    // exit of this function (clean or error), which parks it back.
    let mut lufs_tap = cfg
        .loudness
        .as_ref()
        .map(|slot| LoudnessSlot::begin_shared(slot, cfg.spec.sample_rate, channels));

    let mut samples = vec![0.0f32; DRAIN_CHUNK];
    let mut bytes: Vec<u8> = Vec::with_capacity(DRAIN_CHUNK * 2);
    let mut data_bytes: u64 = 0;
    let mut frames: u64 = 0;
    let mut started_sent = false;
    let mut last_flush = Instant::now();
    let mut last_sync = Instant::now();
    let mut periodic_syncs: u64 = 0;

    loop {
        // X1: a split asks for the next part's file. Between two drains, so the
        // switch falls on a frame boundary and no sample is lost or doubled.
        if let Some(rot) = rotate.as_ref().and_then(|r| r.try_recv().ok())
            && rot.claim.take()
        {
            match open_capture(&rot.path, cfg.spec) {
                Err((_, msg)) => {
                    tracing::warn!(path = %rot.path.display(), "wav writer: could not open the next part ({msg}) — staying on the current one");
                    let _ = rot.done.send(RotationOutcome::NotRotated(msg));
                }
                Ok((new_out, new_patch)) => {
                    let old_out = std::mem::replace(&mut out, new_out);
                    let old_patch = std::mem::replace(&mut patch, new_patch);
                    let old = WriterSummary {
                        data_bytes,
                        frames,
                        periodic_syncs,
                    };
                    // The old file's final sync on its own thread: a slow disk
                    // must never stall the drain of the ring while the stream
                    // goes on producing into it.
                    let (closed_tx, closed_rx) = tokio::sync::oneshot::channel();
                    // Answered NOW: the caller must know the switch happened
                    // even when the old file's sync never returns.
                    let _ = rot.done.send(RotationOutcome::Rotated(closed_rx));
                    let spawned = std::thread::Builder::new()
                        .name("wav-writer-close".into())
                        .spawn(move || {
                            let res = finalize_capture(old_out, &old_patch, old.data_bytes)
                                .map(|_| old)
                                .map_err(|e| format!("finalizing capture wav: {e}"));
                            let _ = closed_tx.send(res);
                        });
                    if let Err(e) = spawned {
                        // No thread (out of resources): the old file keeps the
                        // header of its last flush, and the dropped sender tells
                        // the caller it was never confirmed final.
                        tracing::warn!("wav writer: could not spawn the closing thread: {e}");
                    }
                    // The meter: park the old deliverable's, borrow the new one's.
                    drop(lufs_tap.take());
                    cfg.loudness = rot.loudness;
                    lufs_tap = cfg.loudness.as_ref().map(|slot| {
                        LoudnessSlot::begin_shared(slot, cfg.spec.sample_rate, channels)
                    });
                    cfg.path = rot.path;
                    cfg.silence = fresh_silence.clone();
                    data_bytes = 0;
                    frames = 0;
                    periodic_syncs = 0;
                    started_sent = false;
                    last_flush = Instant::now();
                    last_sync = Instant::now();
                    segment_bytes.store(wav::HEADER_LEN as u64, Ordering::Relaxed);
                    frames_written.store(0, Ordering::Relaxed);
                }
            }
        }

        let n = cons.pop_slice(&mut samples);
        if n > 0 {
            // The producer pushes frame-aligned, so n is a whole number of
            // frames as long as the scratch is too (DRAIN_CHUNK is even; the
            // debug_assert catches a violated invariant in tests).
            let block = &samples[..n];
            debug_assert_eq!(n % channels, 0, "ring drain must be frame-aligned");

            // Silence feed: block peak on the routed signal (what's recorded).
            let peak = sundayrec_core::audio::block_peak(block);
            if let Some(ev) = cfg.silence.feed(peak, (n / channels) as u64) {
                let _ = events.send(WriterEvent::Silence(ev));
            }

            // Loudness (D3): after the silence feed, before the disk write — on
            // THIS thread, never in the RT callback.
            if let Some(tap) = lufs_tap.as_mut() {
                tap.feed(block);
            }

            wav::encode_s16le(block, &mut bytes);
            if let Err(e) = out.write_all(&bytes) {
                let _ = patch_sizes(&patch, data_bytes); // best-effort header truth
                return fail(
                    classify_io_error(&e),
                    format!("writing capture wav: {e}"),
                    &events,
                );
            }
            data_bytes += bytes.len() as u64;
            frames += (n / channels) as u64;
            segment_bytes.store(wav::HEADER_LEN as u64 + data_bytes, Ordering::Relaxed);
            frames_written.store(frames, Ordering::Relaxed);

            // First block: force a flush so `Started` proves disk writability,
            // and the file is playable from second zero.
            if !started_sent {
                if let Err(e) = out.flush().and_then(|_| patch_sizes(&patch, data_bytes)) {
                    return fail(
                        classify_io_error(&e),
                        format!("first flush failed: {e}"),
                        &events,
                    );
                }
                last_flush = Instant::now();
                started_sent = true;
                let _ = events.send(WriterEvent::Started);
            }
        } else if stop.load(Ordering::Relaxed) {
            break; // stop requested and ring drained
        } else {
            std::thread::sleep(IDLE_SLEEP);
        }

        if started_sent && last_flush.elapsed() >= cfg.flush_every {
            if let Err(e) = out.flush().and_then(|_| patch_sizes(&patch, data_bytes)) {
                return fail(
                    classify_io_error(&e),
                    format!("periodic flush failed: {e}"),
                    &events,
                );
            }
            last_flush = Instant::now();

            // Force the flushed bytes to stable storage on a slower clock. A
            // failed fsync is as fatal as a failed write: the data is not safe.
            if last_sync.elapsed() >= cfg.sync_every {
                if let Err(e) = out.get_ref().sync_data() {
                    return fail(
                        classify_io_error(&e),
                        format!("periodic sync failed: {e}"),
                        &events,
                    );
                }
                last_sync = Instant::now();
                periodic_syncs += 1;
                if let Some(c) = &cfg.sync_count {
                    c.store(periodic_syncs, Ordering::Relaxed);
                }
            }
        }
    }

    // Finalize: last flush, final header patch, then a real fsync — bounded by
    // the segment runner's STOP_FINALIZE_MS timeout on the join.
    if let Err(e) = finalize_capture(out, &patch, data_bytes) {
        return fail(
            classify_io_error(&e),
            format!("finalizing capture wav: {e}"),
            &events,
        );
    }
    Ok(WriterSummary {
        data_bytes,
        frames,
        periodic_syncs,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ringbuf::HeapRb;
    use ringbuf::traits::{Producer, Split};

    const SPEC: WavSpec = WavSpec {
        channels: 2,
        sample_rate: 48_000,
    };

    fn test_cfg(path: PathBuf) -> WriterConfig {
        WriterConfig {
            path,
            spec: SPEC,
            flush_every: Duration::from_millis(20),
            sync_every: Duration::from_millis(40),
            // −50 dB, 48 kHz — loud test samples never trip it.
            silence: SilenceDetector::new(-50.0, SPEC.sample_rate),
            loudness: None,
            sync_count: None,
        }
    }

    struct Rig {
        prod: ringbuf::HeapProd<f32>,
        stop: Arc<AtomicBool>,
        segment_bytes: Arc<AtomicU64>,
        frames_written: Arc<AtomicU64>,
        events: tokio::sync::mpsc::UnboundedReceiver<WriterEvent>,
        join: JoinHandle<Result<WriterSummary, String>>,
        path: PathBuf,
        _dir: tempfile::TempDir,
    }

    fn spawn_rig() -> Rig {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("capture.wav");
        let (prod, cons) = HeapRb::<f32>::new(1 << 16).split();
        let stop = Arc::new(AtomicBool::new(false));
        let segment_bytes = Arc::new(AtomicU64::new(0));
        let frames_written = Arc::new(AtomicU64::new(0));
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let join = spawn_wav_writer(
            cons,
            test_cfg(path.clone()),
            Arc::clone(&stop),
            Arc::clone(&segment_bytes),
            Arc::clone(&frames_written),
            tx,
        )
        .expect("spawn writer");
        Rig {
            prod,
            stop,
            segment_bytes,
            frames_written,
            events: rx,
            join,
            path,
            _dir: dir,
        }
    }

    /// A loud interleaved stereo block of `frames` frames (L=+0.5, R=−0.5).
    fn loud_block(frames: usize) -> Vec<f32> {
        (0..frames * 2)
            .map(|i| if i % 2 == 0 { 0.5 } else { -0.5 })
            .collect()
    }

    #[test]
    fn writes_playable_wav_with_exact_counts() {
        let mut rig = spawn_rig();
        let frames = 4800usize;
        assert_eq!(rig.prod.push_slice(&loud_block(frames)), frames * 2);
        // Let the writer drain, then stop.
        std::thread::sleep(Duration::from_millis(60));
        rig.stop.store(true, Ordering::Relaxed);
        let summary = rig.join.join().expect("join").expect("clean finalize");

        assert_eq!(summary.frames, frames as u64);
        assert_eq!(summary.data_bytes, (frames * 2 * 2) as u64);
        assert_eq!(rig.frames_written.load(Ordering::Relaxed), frames as u64);
        assert_eq!(
            rig.segment_bytes.load(Ordering::Relaxed),
            wav::HEADER_LEN as u64 + summary.data_bytes
        );

        // The file parses and the header sizes are final.
        let on_disk = std::fs::read(&rig.path).expect("read wav");
        assert_eq!(on_disk.len(), wav::HEADER_LEN + summary.data_bytes as usize);
        let info = wav::parse_header(&on_disk).expect("parse");
        assert_eq!(info.channels, 2);
        assert_eq!(info.sample_rate, 48_000);
        let (riff, data) = wav::size_fields(summary.data_bytes);
        assert_eq!(&on_disk[4..8], &riff.to_le_bytes());
        assert_eq!(&on_disk[40..44], &data.to_le_bytes());
        // First frame roundtrips: +0.5 → 16384, −0.5 → −16384 (s16 LE).
        let l = i16::from_le_bytes([on_disk[44], on_disk[45]]);
        let r = i16::from_le_bytes([on_disk[46], on_disk[47]]);
        assert_eq!((l, r), (16384, -16384));

        // Started fired exactly once, before any silence/error.
        let first = rig.events.try_recv().expect("one event");
        assert!(matches!(first, WriterEvent::Started));
        assert!(rig.events.try_recv().is_err(), "no further events");
    }

    #[test]
    fn header_is_patched_while_still_running() {
        let mut rig = spawn_rig();
        assert!(rig.prod.push_slice(&loud_block(2400)) > 0);
        // Wait past the 20 ms test flush cadence — the file must be a VALID,
        // growing WAV while the writer is alive (crash durability + the
        // recovery growth probe).
        std::thread::sleep(Duration::from_millis(80));
        let mid = std::fs::read(&rig.path).expect("read while running");
        let info = wav::parse_header(&mid).expect("valid mid-flight header");
        assert_eq!(info.sample_rate, 48_000);
        let data_field = u32::from_le_bytes(mid[40..44].try_into().unwrap());
        assert_eq!(data_field as usize, mid.len() - wav::HEADER_LEN);
        assert!(data_field > 0, "data landed and header reflects it");

        rig.stop.store(true, Ordering::Relaxed);
        rig.join.join().expect("join").expect("clean finalize");
    }

    #[test]
    fn audio_is_fsynced_periodically_while_running() {
        // Test cadence: flush 20 ms, sync 40 ms. Wait for two periodic syncs
        // to actually COMPLETE rather than sleeping a fixed 250 ms: on a busy
        // disk (a CI runner with the whole suite writing) one `sync_data` can
        // take well over 100 ms, and the fixed sleep saw only one.
        let dir = tempfile::tempdir().expect("tempdir");
        let (mut prod, cons) = HeapRb::<f32>::new(1 << 16).split();
        let stop = Arc::new(AtomicBool::new(false));
        let syncs = Arc::new(AtomicU64::new(0));
        let mut cfg = test_cfg(dir.path().join("capture.wav"));
        cfg.sync_count = Some(Arc::clone(&syncs));
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let join = spawn_wav_writer(
            cons,
            cfg,
            Arc::clone(&stop),
            Arc::new(AtomicU64::new(0)),
            Arc::new(AtomicU64::new(0)),
            tx,
        )
        .expect("spawn writer");
        assert!(prod.push_slice(&loud_block(2400)) > 0);

        let deadline = Instant::now() + Duration::from_secs(10);
        while syncs.load(Ordering::Relaxed) < 2 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        stop.store(true, Ordering::Relaxed);
        let summary = join.join().expect("join").expect("clean finalize");
        // The live counter and the summary agree, and both saw two syncs
        // during capture — not just the finalize `sync_all`.
        assert_eq!(summary.periodic_syncs, syncs.load(Ordering::Relaxed));
        assert!(
            summary.periodic_syncs >= 2,
            "expected periodic sync_data during capture, got {}",
            summary.periodic_syncs
        );
    }

    #[test]
    fn silence_events_flow_from_the_detector() {
        let mut rig = spawn_rig();
        // 1.2 s of digital silence at 48 kHz → debounced Start; then loud → End.
        let silent = vec![0.0f32; 2 * 4800];
        for _ in 0..12 {
            assert_eq!(rig.prod.push_slice(&silent), silent.len());
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(30));
        assert_eq!(rig.prod.push_slice(&loud_block(4800)), 2 * 4800);
        std::thread::sleep(Duration::from_millis(30));
        rig.stop.store(true, Ordering::Relaxed);
        rig.join.join().expect("join").expect("clean finalize");

        let mut got = Vec::new();
        while let Ok(ev) = rig.events.try_recv() {
            got.push(ev);
        }
        assert!(matches!(got.first(), Some(WriterEvent::Started)));
        assert!(
            got.iter()
                .any(|e| matches!(e, WriterEvent::Silence(SilenceEvent::Start))),
            "expected a debounced silence start, got {got:?}"
        );
        assert!(
            got.iter()
                .any(|e| matches!(e, WriterEvent::Silence(SilenceEvent::End))),
            "expected a silence end after the loud block, got {got:?}"
        );
    }

    #[test]
    fn stop_with_empty_ring_finalizes_an_empty_valid_wav() {
        let rig = spawn_rig();
        rig.stop.store(true, Ordering::Relaxed);
        let summary = rig.join.join().expect("join").expect("clean finalize");
        assert_eq!(
            summary,
            WriterSummary {
                data_bytes: 0,
                frames: 0,
                periodic_syncs: 0
            }
        );
        let on_disk = std::fs::read(&rig.path).expect("read");
        assert_eq!(on_disk.len(), wav::HEADER_LEN);
        assert!(wav::parse_header(&on_disk).is_some());
    }

    #[test]
    fn create_failure_reports_io_error() {
        let (_prod, cons) = HeapRb::<f32>::new(16).split();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let join = spawn_wav_writer(
            cons,
            test_cfg(PathBuf::from("/nonexistent-dir-sundayrec/capture.wav")),
            Arc::new(AtomicBool::new(true)),
            Arc::new(AtomicU64::new(0)),
            Arc::new(AtomicU64::new(0)),
            tx,
        )
        .expect("spawn");
        let err = join.join().expect("join").expect_err("must fail");
        assert!(err.contains("creating capture wav"), "{err}");
        match rx.try_recv().expect("error event") {
            WriterEvent::Error { kind, .. } => assert_eq!(kind, WriterErrorKind::Io),
            other => panic!("expected error event, got {other:?}"),
        }
    }

    /// D3 — the loudness meter on this thread must not cost the capture
    /// anything. The producer below is the RT callback's stand-in: it pushes a
    /// block per tick into the real ring and counts what the callback would
    /// count (`overrun` = samples that did not fit), and watches how full the
    /// ring gets. The same 8-channel stream runs at 10x real time with and
    /// without the meter, writing a real WAV each time.
    ///
    /// The CI bound is generous (no drops, ring never half full); the numbers
    /// are printed for the PR.
    #[test]
    fn the_loudness_meter_does_not_cost_the_capture_a_sample() {
        use ringbuf::traits::{Observer, Producer};

        const CH: u16 = 8;
        const RATE: u32 = 48_000;
        const WALL_SECS: f64 = 3.0;
        // 480 frames = 10 ms of audio per «callback».
        const BLOCK_FRAMES: usize = 480;

        struct Run {
            speedup: u64,
            overrun: u64,
            peak_fill_ms: f64,
            frames: u64,
            wall: Duration,
            integrated: Option<f64>,
        }

        let run = |measure: bool, speedup: u64| -> Run {
            let spec = WavSpec {
                channels: CH,
                sample_rate: RATE,
            };
            let dir = tempfile::tempdir().expect("tempdir");
            let cap = crate::recorder::native_capture::stream::ring_capacity(RATE, CH);
            let (mut prod, cons) = HeapRb::<f32>::new(cap).split();
            let stop = Arc::new(AtomicBool::new(false));
            let frames_written = Arc::new(AtomicU64::new(0));
            let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
            let slot = Arc::new(LoudnessSlot::new());
            let mut cfg = test_cfg(dir.path().join("cap.wav"));
            cfg.spec = spec;
            // Production cadences: the bound being proven is the shipping one.
            cfg.flush_every = FLUSH_EVERY;
            cfg.sync_every = SYNC_EVERY;
            cfg.silence = SilenceDetector::new(-50.0, RATE);
            cfg.loudness = measure.then(|| Arc::clone(&slot));
            let join = spawn_wav_writer(
                cons,
                cfg,
                Arc::clone(&stop),
                Arc::new(AtomicU64::new(0)),
                Arc::clone(&frames_written),
                tx,
            )
            .expect("spawn writer");

            // A speech-like, non-trivial signal on every channel.
            let block: Vec<f32> = (0..BLOCK_FRAMES * CH as usize)
                .map(|i| 0.2 * ((i / CH as usize) as f32 * 0.07).sin())
                .collect();
            let tick = Duration::from_micros(10_000 / speedup);
            let total_blocks = (WALL_SECS / tick.as_secs_f64()) as usize;
            let t0 = Instant::now();
            let mut overrun = 0u64;
            let mut peak = 0usize;
            for n in 0..total_blocks {
                let pushed = prod.push_slice(&block);
                overrun += (block.len() - pushed) as u64;
                peak = peak.max(prod.occupied_len());
                // Pace to the deadline (spin-wait the tail: sleeps are coarse).
                let due = t0 + tick * (n as u32 + 1);
                while Instant::now() < due {
                    std::hint::spin_loop();
                }
            }
            stop.store(true, Ordering::Relaxed);
            let summary = join.join().expect("join").expect("clean finalize");
            let wall = t0.elapsed();
            Run {
                speedup,
                overrun,
                peak_fill_ms: peak as f64 / (f64::from(RATE) * f64::from(CH)) * 1e3,
                frames: summary.frames,
                wall,
                integrated: slot.integrated(),
            }
        };

        // Production needs real time (1x); 10x is margin. A shared CI runner
        // in a debug build (Windows especially: slow fsync) may hold neither
        // pace for 3 s, with or without the meter, so step down until BOTH
        // runs hold, and require that to happen by real time at the latest.
        // On the Mac the pair holds 10x with zero overrun (see the PR).
        let (without, with) = [10, 4, 1]
            .into_iter()
            .find_map(|speedup| {
                let without = run(false, speedup);
                if without.overrun > 0 || without.peak_fill_ms >= 2_500.0 {
                    eprintln!(
                        "{speedup}x: the writer alone dropped {} samples",
                        without.overrun
                    );
                    return None;
                }
                let with = run(true, speedup);
                // Holding a pace means no drops AND the ring never more than
                // half full; past that the writer is falling behind and only
                // the short run hides it.
                if (with.overrun > 0 || with.peak_fill_ms >= 2_500.0) && speedup > 1 {
                    eprintln!(
                        "{speedup}x: the writer with the meter fell behind \
                         (dropped {}, ring peak {:.0} ms)",
                        with.overrun, with.peak_fill_ms
                    );
                    return None;
                }
                Some((without, with))
            })
            .expect("the writer alone must hold real time");
        let speedup = without.speedup;
        eprintln!(
            "D3 writer, 8 ch @ 48 kHz, {speedup}x real time, {WALL_SECS} s wall:\n  \
             without meter: overrun {} samples, ring peak {:.1} ms of 5000 ms, {} frames, {:?}\n  \
             with    meter: overrun {} samples, ring peak {:.1} ms of 5000 ms, {} frames, {:?}",
            without.overrun,
            without.peak_fill_ms,
            without.frames,
            without.wall,
            with.overrun,
            with.peak_fill_ms,
            with.frames,
            with.wall,
        );
        assert_eq!(without.integrated, None, "no meter, no measurement");
        let lufs = with.integrated.expect("the writer fed the meter");
        assert!((-40.0..-5.0).contains(&lufs), "measured {lufs} LUFS");
        assert_eq!(
            with.overrun, 0,
            "the meter must not cause a single dropped sample"
        );
        assert_eq!(
            with.frames, without.frames,
            "same frames on disk with and without"
        );
        assert!(
            with.peak_fill_ms < 2_500.0,
            "the ring never reached half full with the meter ({:.0} ms of 5000)",
            with.peak_fill_ms
        );
    }

    #[test]
    fn classify_maps_enospc_to_disk_full() {
        #[cfg(unix)]
        {
            let e = std::io::Error::from_raw_os_error(28);
            assert_eq!(classify_io_error(&e), WriterErrorKind::DiskFull);
        }
        let generic = std::io::Error::other("boom");
        assert_eq!(classify_io_error(&generic), WriterErrorKind::Io);
    }
}
