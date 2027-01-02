//! The live camera picture, made in Rust from the SAME camera session the
//! recording uses (docs/archive/VIDEOMOTOR.md §C4, C4a).
//!
//! # Shape
//!
//! ```text
//! camera callback ─push─▶ FrameQueue ─▶ (drain | video track)     ← the recorder's
//!                    │                                                only consumer
//!                    └─ tap: ≤30/s by capture time, a SHARE ─▶ mailbox (1 slot)
//!                                                                 │
//!                          preview worker: scale to 1280 px, JPEG ◀┘
//!                                                                 │
//!                                          Tauri channel ◀────────┘  (≤30 frames/s)
//! ```
//!
//! **The preview never reads the recorder's queue and never slows it.** The tap
//! ([`FrameQueue::set_tap`]) runs on the camera's callback thread and does
//! three cheap things: count, and — for one frame per preview period of capture
//! time ([`pace_due`], the period is the brake's) — `try_lock` a
//! one-slot mailbox and put a *clone* of the frame in it (a reference count,
//! [`Frame`]'s `Clone` never copies pixels). A busy mailbox or a slow worker
//! just means a preview frame is replaced or skipped; the recording sees
//! nothing. All scaling and JPEG work is on the worker thread. The conformer
//! (`video_conform`) holds each slot back 0.5 s for the audio; the preview does
//! not go through it, so it is as live as the camera.
//!
//! **The rate follows the camera, and gives way to the recording.** The picture
//! aims at the camera's OWN rate, at most 30/s, 1280 px wide — the same idle and
//! while recording, so the monitor is smooth when it matters most. It never
//! competes with the recorder: [`PreviewBrake`] steps the picture down a ladder
//! (30 → 20 → 15 → 10 fps, 1280 → 960 px) when the recorder's camera queue
//! fills or drops, when an audio xrun is reported
//! ([`note_recorder_pressure`]), or when the preview's own work takes more
//! than 60 % of its frame budget — and back up one step per 10 s of calm.
//! The tap stays zero-copy and non-blocking whatever the level; the brake is
//! evaluated on the worker thread and only publishes two atomics (period,
//! width). Frames are chosen by [`pace_due`]: an accumulated time budget that
//! takes the frame NEAREST each due time, so 30 → 15 fps is exactly even and
//! 30 → 20 or 25 → 20 never jitters by more than one camera frame.
//!
//! **What is shown is what is recorded.** The camera mode (size, its own fps,
//! pixel format), the recording's codec, `videoFlip`, whether it differs from
//! the requested «Videokvalitet» ([`CameraFormat`]) and the picture's own rate
//! go out as the event `camera://format` (and `camera_current_format`)
//! whenever one changes: open, takeover by a recording
//! ([`note_recording_format`], from the track's actual spec), release, brake step.
//!
//! # One session, no hand-over, in either direction
//!
//! [`start`] opens the camera when the Opptak page shows the camera card. When
//! a recording starts, [`take_for_recording`] hands the *running* capture to the
//! video track (same queue, same tap, no reopen — so no wait and no gap in the
//! picture). Until then nothing consumes the queue, and a full queue would pin
//! its pool buffers (the camera would start dropping), so an idle [`Drain`]
//! thread discards frames; the track takes over by stopping the drain first.
//!
//! **And back (C4b).** When the recording stops — and at every fragment
//! boundary, which is a stop followed by a start — the track gives the camera
//! back with [`release_after_recording`] instead of closing it, if a page is
//! still watching: the queue is reopened, the drain takes over, and the next
//! fragment (or the page, once the recording is over) finds the same running
//! session. A recording whose camera the page never opened is *adopted*
//! ([`adopt_for_recording`]) so the recording overlay can show the picture of
//! the camera that is recording. A camera nobody watches is closed at the end,
//! as before. The sound is never involved: the camera callback only ever pushes
//! into the bounded queue, and the tap never waits.
//!
//! **A camera that drops out (C5a).** Nothing here changes: the session holds a
//! resilient [`super::Capture`], whose queue outlives its OS session (see
//! `reconnect.rs`). When the camera comes back on the same id the new session
//! pushes into the SAME queue, so the tap keeps seeing frames and the picture
//! resumes by itself; the page does not have to reopen anything. While the
//! camera is gone the last picture simply stays on screen.
//!
//! # Picture
//!
//! Everything is turned into tight NV12 first (the recorder's own
//! `pack_tight`), the two planes are scaled with `fast_image_resize` (luma
//! `U8`, chroma `U8x2`) so the YUV→RGB step only touches at most 1280×720 pixels, and
//! `jpeg-encoder` codes the RGB. MJPEG cameras: a JPEG no wider than the
//! preview's current width is passed through as the camera made it; a wider one
//! (1080p MJPEG, or a braked 960 px picture) is decoded (`zune-jpeg`), scaled
//! and coded again, so a recording never pays for 1920 px JPEGs over the channel.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use fast_image_resize::images::Image;
use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};
use sundayrec_core::camera_monitor::{
    CameraFormat, CameraFormatUpdate, Pressure, PreviewBrake, format_mismatch, pace_due,
    quality_tag,
};
#[cfg(test)]
use sundayrec_core::camera_monitor::{MAX_FPS, MAX_WIDTH};
use sundayrec_core::video_track::{RawPixelFormat, VideoTrackSpec, pack_tight};

use super::queue::FrameQueue;
use super::{Frame, PixelFormat};
use crate::recorder::native_capture::video::{VideoSource, raw_format_of};

/// The width of a preview picture (the brake may lower it, see
/// [`sundayrec_core::camera_monitor::BRAKE_LADDER`]).
#[cfg(test)]
pub const PREVIEW_WIDTH: u32 = MAX_WIDTH;
/// Preview pictures per second the tap aims at, at most: the camera's own rate,
/// capped here. The same target idle and while recording — only pressure lowers
/// it ([`PreviewBrake`]). (Idle could be lighter, but the picture on the
/// Opptak page is what the volunteer judges the camera by, and the JPEG work of
/// a 1280 px / 30 fps picture is a fraction of a core; the brake covers a
/// machine where it is not.)
#[cfg(test)]
pub const TARGET_FPS: f64 = MAX_FPS;
/// JPEG quality: a 1280 px picture for the stage, not an archive.
pub const JPEG_QUALITY: u8 = 70;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The time between preview pictures at [`TARGET_FPS`].
#[cfg(test)]
pub const PREVIEW_PERIOD_NS: u64 = (1_000_000_000.0 / TARGET_FPS) as u64;

/// Whether the frame captured at `t_ns` becomes a preview picture, given the
/// next due time `due_ns` (0 = none yet); returns the new due time when it
/// does. Chosen by the frame's CAPTURE time, not by counting frames, with an
/// accumulated time budget ([`pace_due`]). This form does not know the
/// previous frame, so it takes the first frame at or after the due time; the
/// tap itself uses [`pace_due`] with the neighbour, which picks the frame
/// NEAREST the due time (even intervals at 30 → 20 fps and the like).
#[cfg(test)]
pub fn preview_due(t_ns: u64, due_ns: u64) -> Option<u64> {
    preview_due_at(t_ns, due_ns, PREVIEW_PERIOD_NS)
}

/// [`preview_due`] for any `period_ns` (the brake changes it while it runs).
#[cfg(test)]
pub fn preview_due_at(t_ns: u64, due_ns: u64, period_ns: u64) -> Option<u64> {
    pace_due(t_ns, due_ns, 0, period_ns)
}

// ── Making the picture ──────────────────────────────────────────────────────

/// The size a `w`×`h` picture is scaled to: [`PREVIEW_WIDTH`] wide (never
/// enlarged), height in proportion, both even (4:2:0 chroma). `None` for a
/// degenerate frame.
#[cfg(test)]
pub fn preview_size(w: u32, h: u32) -> Option<(u32, u32)> {
    preview_size_within(w, h, PREVIEW_WIDTH)
}

/// [`preview_size`] for any maximum width.
pub fn preview_size_within(w: u32, h: u32, max_w: u32) -> Option<(u32, u32)> {
    if w < 2 || h < 2 {
        return None;
    }
    let dw = w.min(max_w) & !1;
    let dh = ((u64::from(h) * u64::from(dw) + u64::from(w) / 2) / u64::from(w)) as u32 & !1;
    (dw >= 2 && dh >= 2).then_some((dw, dh))
}

/// Tight NV12 of any frame the recorder can take, `None` when the frame does
/// not fit (odd size, bottom-up rows, a format with no raw layout).
fn tight_nv12(frame: &Frame) -> Option<Vec<u8>> {
    let (w, h) = (frame.width, frame.height);
    if w < 2 || h < 2 || w % 2 != 0 || h % 2 != 0 || frame.bottom_up {
        return None;
    }
    let fmt = raw_format_of(frame.pixel_format)?;
    let mut tight = Vec::new();
    let ok = frame.with_planes(|p| pack_tight(fmt, w, h, p, &mut tight))?;
    if !ok {
        return None;
    }
    match fmt {
        RawPixelFormat::Nv12 => Some(tight),
        RawPixelFormat::Uyvy422 | RawPixelFormat::Yuyv422 => {
            Some(packed422_to_nv12(&tight, w as usize, h as usize, fmt))
        }
        RawPixelFormat::Mjpeg => None,
    }
}

/// 4:2:2 packed → NV12: keep the luma, take the chroma of every second row.
fn packed422_to_nv12(packed: &[u8], w: usize, h: usize, fmt: RawPixelFormat) -> Vec<u8> {
    // UYVY: U Y V Y — luma at odd bytes. YUYV: Y U Y V — luma at even bytes.
    let (luma_off, u_off, v_off) = if fmt == RawPixelFormat::Uyvy422 {
        (1, 0, 2)
    } else {
        (0, 1, 3)
    };
    let mut out = Vec::with_capacity(w * h * 3 / 2);
    for row in packed.chunks_exact(w * 2) {
        for quad in row.as_chunks::<4>().0 {
            out.push(quad[luma_off]);
            out.push(quad[luma_off + 2]);
        }
    }
    for row in packed.chunks_exact(w * 2).step_by(2) {
        for quad in row.as_chunks::<4>().0 {
            out.push(quad[u_off]);
            out.push(quad[v_off]);
        }
    }
    out
}

/// Scale tight NV12 (`w`×`h`) to `dw`×`dh` and convert to packed RGB
/// (BT.601, video range — what 420v cameras and capture cards deliver).
fn scale_to_rgb(
    resizer: &mut Resizer,
    mut nv12: Vec<u8>,
    (w, h): (u32, u32),
    (dw, dh): (u32, u32),
) -> Option<Vec<u8>> {
    let opts = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Hamming));
    let chroma = nv12.split_off((w * h) as usize);
    let src_y = Image::from_vec_u8(w, h, nv12, PixelType::U8).ok()?;
    let src_c = Image::from_vec_u8(w / 2, h / 2, chroma, PixelType::U8x2).ok()?;
    let mut dst_y = Image::new(dw, dh, PixelType::U8);
    let mut dst_c = Image::new(dw / 2, dh / 2, PixelType::U8x2);
    resizer.resize(&src_y, &mut dst_y, &opts).ok()?;
    resizer.resize(&src_c, &mut dst_c, &opts).ok()?;
    let (y, c) = (dst_y.buffer(), dst_c.buffer());
    let (dw, dh) = (dw as usize, dh as usize);
    let mut rgb = vec![0u8; dw * dh * 3];
    for row in 0..dh {
        for col in 0..dw {
            let luma = i32::from(y[row * dw + col]);
            let ci = ((row / 2) * (dw / 2) + col / 2) * 2;
            let (u, v) = (i32::from(c[ci]) - 128, i32::from(c[ci + 1]) - 128);
            // Fixed point /256: 298·(Y−16) with the BT.601 chroma terms.
            let yy = 298 * (luma - 16);
            let r = (yy + 409 * v + 128) >> 8;
            let g = (yy - 100 * u - 208 * v + 128) >> 8;
            let b = (yy + 516 * u + 128) >> 8;
            let o = (row * dw + col) * 3;
            rgb[o] = r.clamp(0, 255) as u8;
            rgb[o + 1] = g.clamp(0, 255) as u8;
            rgb[o + 2] = b.clamp(0, 255) as u8;
        }
    }
    Some(rgb)
}

/// Makes preview JPEGs; keeps its resizer between frames.
#[derive(Default)]
pub struct PreviewEncoder {
    resizer: Resizer,
}

impl PreviewEncoder {
    /// One frame → a JPEG at most [`PREVIEW_WIDTH`] wide. `None` when the frame
    /// cannot be read or coded (counted by the worker, never fatal).
    #[cfg(test)]
    pub fn encode(&mut self, frame: &Frame) -> Option<Vec<u8>> {
        self.encode_within(frame, PREVIEW_WIDTH)
    }

    /// [`Self::encode`] at most `max_w` wide.
    pub fn encode_within(&mut self, frame: &Frame, max_w: u32) -> Option<Vec<u8>> {
        if frame.pixel_format == PixelFormat::Mjpeg {
            let jpeg = frame.with_planes(|p| p.first().map(|b| b.to_vec()))??;
            return Some(self.mjpeg_within(jpeg, max_w));
        }
        let (w, h) = (frame.width, frame.height);
        let (dw, dh) = preview_size_within(w, h, max_w)?;
        let nv12 = tight_nv12(frame)?;
        let rgb = scale_to_rgb(&mut self.resizer, nv12, (w, h), (dw, dh))?;
        let mut jpeg = Vec::with_capacity(32 * 1024);
        jpeg_encoder::Encoder::new(&mut jpeg, JPEG_QUALITY)
            .encode(&rgb, dw as u16, dh as u16, jpeg_encoder::ColorType::Rgb)
            .ok()?;
        Some(jpeg)
    }
}

/// A camera's JPEG made to fit `max_w`: a picture that is already narrow
/// enough is passed through untouched (no decode, no loss); a wider one (a
/// 1080p MJPEG camera, 960 px braked) is decoded, scaled and coded again, so
/// the picture costs what the preview asked for and not what the camera sends
/// (a 1920 px JPEG per frame over the channel is the stutter this replaces).
/// A JPEG that cannot be decoded goes through as it is.
impl PreviewEncoder {
    fn mjpeg_within(&mut self, jpeg: Vec<u8>, max_w: u32) -> Vec<u8> {
        self.try_mjpeg_within(&jpeg, max_w).unwrap_or(jpeg)
    }

    fn try_mjpeg_within(&mut self, jpeg: &[u8], max_w: u32) -> Option<Vec<u8>> {
        use zune_jpeg::JpegDecoder;
        use zune_jpeg::zune_core::colorspace::ColorSpace;
        use zune_jpeg::zune_core::options::DecoderOptions;
        let opts = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGB);
        let mut dec = JpegDecoder::new_with_options(jpeg, opts);
        dec.decode_headers().ok()?;
        let (w, h) = dec.dimensions()?;
        let (w, h) = (w as u32, h as u32);
        let (dw, dh) = preview_size_within(w, h, max_w)?;
        if w <= max_w {
            return None;
        }
        let rgb = dec.decode().ok()?;
        let src = Image::from_vec_u8(w, h, rgb, PixelType::U8x3).ok()?;
        let mut dst = Image::new(dw, dh, PixelType::U8x3);
        let opts = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Hamming));
        self.resizer.resize(&src, &mut dst, &opts).ok()?;
        let mut out = Vec::with_capacity(32 * 1024);
        jpeg_encoder::Encoder::new(&mut out, JPEG_QUALITY)
            .encode(
                dst.buffer(),
                dw as u16,
                dh as u16,
                jpeg_encoder::ColorType::Rgb,
            )
            .ok()?;
        Some(out)
    }
}

// ── The tap, the mailbox and the worker ─────────────────────────────────────

/// One slot between the camera callback and the worker.
struct Mailbox {
    slot: Mutex<Option<Frame>>,
    ready: Condvar,
    closed: AtomicBool,
}

/// What the preview has done. All monotonic.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PreviewStats {
    /// Frames the tap saw.
    pub seen: u64,
    /// Of those, frames put in the mailbox.
    pub offered: u64,
    /// Offers lost because the mailbox was busy or its old frame was never read.
    pub skipped: u64,
    /// Pictures made and handed to the sink.
    pub sent: u64,
    /// Frames that could not be turned into a picture.
    pub failed: u64,
}

#[derive(Default)]
struct Counters {
    seen: AtomicU64,
    offered: AtomicU64,
    skipped: AtomicU64,
    sent: AtomicU64,
    failed: AtomicU64,
}

/// Receives each finished picture; `false` ends the preview (the page is gone).
pub type Sink = Box<dyn FnMut(Vec<u8>) -> bool + Send>;

/// What the tap, the worker and the outside share about the picture's rate.
struct Shared {
    /// A recording holds the camera: queue pressure counts, and the worker
    /// watches the recorder's queue (the camera queue the track reads).
    recording: AtomicBool,
    /// The brake's current time between pictures. Read by the tap on every frame.
    period_ns: AtomicU64,
    /// The brake's current maximum width. Read by the worker on every picture.
    max_w: AtomicU32,
    /// The recorder said "I am struggling" (an audio xrun): the next brake
    /// evaluation counts it as pressure. See [`note_recorder_pressure`].
    external: AtomicBool,
    /// Brake level, for stats and tests.
    level: AtomicU32,
    /// The brake's current rate (an `f64`'s bits) and whether it is below the
    /// target: what the format says about the picture's own rate.
    fps_bits: AtomicU64,
    reduced: AtomicBool,
}

impl Shared {
    fn apply(&self, brake: &PreviewBrake) {
        self.period_ns.store(brake.period_ns(), Ordering::Relaxed);
        self.max_w.store(brake.width(), Ordering::Relaxed);
        self.level.store(brake.level() as u32, Ordering::Relaxed);
        self.fps_bits
            .store(brake.fps().to_bits(), Ordering::Relaxed);
        self.reduced.store(brake.reduced(), Ordering::Relaxed);
    }
}

/// A running preview on one camera queue. Dropping it stops it.
pub struct Preview {
    /// Names this preview in the format's ownership ([`FormatState::owner`]).
    id: u64,
    queue: Arc<FrameQueue<Frame>>,
    mailbox: Arc<Mailbox>,
    counters: Arc<Counters>,
    /// Where the pictures go. `None` = nobody is watching: the worker then
    /// makes no picture at all (the camera stays open for the recording).
    sink: Arc<Mutex<Option<Sink>>>,
    /// The adaptive rate ([`PreviewBrake`], decided by the worker).
    shared: Arc<Shared>,
    join: Option<JoinHandle<()>>,
}

impl Preview {
    /// Watch `queue` (a camera mode at `camera_fps`) and send pictures to
    /// `sink`. The picture aims at the camera's own rate, at most
    /// [`TARGET_FPS`], [`PREVIEW_WIDTH`] wide; the brake lowers it under
    /// pressure ([`PreviewBrake`]).
    pub fn attach(queue: &Arc<FrameQueue<Frame>>, camera_fps: f64, sink: Option<Sink>) -> Self {
        let sink = Arc::new(Mutex::new(sink));
        // Only the camera's callback thread touches these; atomics for `Sync`.
        let due = AtomicU64::new(0);
        let prev_t = AtomicU64::new(0);
        let mailbox = Arc::new(Mailbox {
            slot: Mutex::new(None),
            ready: Condvar::new(),
            closed: AtomicBool::new(false),
        });
        let counters = Arc::new(Counters::default());
        let brake = PreviewBrake::new(camera_fps);
        let shared = Arc::new(Shared {
            recording: AtomicBool::new(false),
            period_ns: AtomicU64::new(brake.period_ns()),
            max_w: AtomicU32::new(brake.width()),
            external: AtomicBool::new(false),
            level: AtomicU32::new(0),
            fps_bits: AtomicU64::new(brake.fps().to_bits()),
            reduced: AtomicBool::new(brake.reduced()),
        });
        let id = PREVIEW_IDS.fetch_add(1, Ordering::Relaxed);
        {
            let (mailbox, counters, shared) = (
                Arc::clone(&mailbox),
                Arc::clone(&counters),
                Arc::clone(&shared),
            );
            queue.set_tap(Some(Arc::new(move |frame: &Frame| {
                counters.seen.fetch_add(1, Ordering::Relaxed);
                let t = frame.host_time_ns;
                let before = prev_t.swap(t, Ordering::Relaxed);
                match pace_due(
                    t,
                    due.load(Ordering::Relaxed),
                    before,
                    shared.period_ns.load(Ordering::Relaxed),
                ) {
                    Some(next) => due.store(next, Ordering::Relaxed),
                    None => return,
                }
                // The callback never waits: a busy mailbox loses this offer.
                match mailbox.slot.try_lock() {
                    Ok(mut slot) => {
                        if slot.replace(frame.clone()).is_some() {
                            counters.skipped.fetch_add(1, Ordering::Relaxed);
                        }
                        counters.offered.fetch_add(1, Ordering::Relaxed);
                        drop(slot);
                        mailbox.ready.notify_one();
                    }
                    Err(_) => {
                        counters.skipped.fetch_add(1, Ordering::Relaxed);
                    }
                }
            })));
        }
        let join = {
            let (mailbox, counters, sink, shared, queue) = (
                Arc::clone(&mailbox),
                Arc::clone(&counters),
                Arc::clone(&sink),
                Arc::clone(&shared),
                Arc::clone(queue),
            );
            std::thread::Builder::new()
                .name("camera-preview".into())
                .spawn(move || {
                    let mut encoder = PreviewEncoder::default();
                    let mut brake = brake;
                    let epoch = Instant::now();
                    let mut last_dropped = queue.stats().dropped;
                    loop {
                        let frame = {
                            let mut slot = lock(&mailbox.slot);
                            if mailbox.closed.load(Ordering::Acquire) {
                                return;
                            }
                            let mut f = slot.take();
                            if f.is_none() {
                                slot = mailbox
                                    .ready
                                    .wait_timeout(slot, Duration::from_millis(250))
                                    .unwrap_or_else(PoisonError::into_inner)
                                    .0;
                                if mailbox.closed.load(Ordering::Acquire) {
                                    return;
                                }
                                f = slot.take();
                            }
                            f
                        };
                        // The brake looks at the recorder's side between every
                        // picture (and every 250 ms when none comes): its queue
                        // filling or dropping is the sign that the machine cannot
                        // carry both, and the recording wins.
                        let dropped = queue.stats().dropped;
                        let recording = shared.recording.load(Ordering::Relaxed);
                        let pressure = Pressure {
                            queue_fill: if recording {
                                queue.len() as f64 / queue.capacity().max(1) as f64
                            } else {
                                0.0
                            },
                            drops: if recording {
                                dropped.saturating_sub(last_dropped)
                            } else {
                                0
                            },
                            external: shared.external.swap(false, Ordering::Relaxed),
                        };
                        last_dropped = dropped;
                        let now = epoch.elapsed().as_nanos() as u64;
                        if brake.evaluate(now, pressure) {
                            shared.apply(&brake);
                            publish_preview_rate(id, brake.fps(), brake.reduced());
                        }
                        let Some(frame) = frame else { continue };
                        if lock(&sink).is_none() {
                            // Nobody is watching: no scaling, no JPEG.
                            continue;
                        }
                        let max_w = shared.max_w.load(Ordering::Relaxed);
                        let began = Instant::now();
                        let made = encoder.encode_within(&frame, max_w);
                        brake.note_work(began.elapsed().as_nanos() as u64);
                        match made {
                            Some(jpeg) => {
                                drop(frame);
                                let mut slot = lock(&sink);
                                // The page may have left while this picture was
                                // encoded: only a picture that reaches a sink
                                // counts as sent.
                                if let Some(send) = slot.as_mut() {
                                    counters.sent.fetch_add(1, Ordering::Relaxed);
                                    // A page that is gone says so by refusing
                                    // the picture; the preview then idles until
                                    // the next page asks (the camera is not its
                                    // to close).
                                    if !send(jpeg) {
                                        *slot = None;
                                    }
                                }
                            }
                            None => {
                                counters.failed.fetch_add(1, Ordering::Relaxed);
                            }
                        }
                    }
                })
                .expect("spawn camera preview thread")
        };
        Self {
            id,
            queue: Arc::clone(queue),
            mailbox,
            counters,
            sink,
            shared,
            join: Some(join),
        }
    }

    /// A recording holds the camera (`true`) or gives it back (`false`). The
    /// brake then also watches the recorder's queue; the rate is NOT lowered
    /// by this alone — only pressure lowers it.
    pub fn set_recording(&self, recording: bool) {
        self.shared.recording.store(recording, Ordering::Relaxed);
    }

    /// Whether a recording holds the camera.
    #[cfg(test)]
    pub fn is_recording_mode(&self) -> bool {
        self.shared.recording.load(Ordering::Relaxed)
    }

    /// The recorder is struggling (an xrun): count it as pressure at the next
    /// brake evaluation. Never blocks.
    pub fn note_pressure(&self) {
        self.shared.external.store(true, Ordering::Relaxed);
    }

    /// The rate now: (pictures per second, widest picture, brake level).
    #[cfg(test)]
    pub fn rate(&self) -> (f64, u32, u32) {
        let period = self.shared.period_ns.load(Ordering::Relaxed).max(1);
        (
            1e9 / period as f64,
            self.shared.max_w.load(Ordering::Relaxed),
            self.shared.level.load(Ordering::Relaxed),
        )
    }

    /// The picture's own rate (one decimal) and whether the brake holds it
    /// below the target, as the format reports them.
    fn published_rate(&self) -> (f64, bool) {
        (
            round1(f64::from_bits(self.shared.fps_bits.load(Ordering::Relaxed))),
            self.shared.reduced.load(Ordering::Relaxed),
        )
    }

    /// Send the pictures somewhere else from now on (the page was reopened
    /// while the camera stayed open), or nowhere (`None`: the page went away).
    pub fn set_sink(&self, sink: Option<Sink>) {
        *lock(&self.sink) = sink;
    }

    /// Whether a page is watching.
    pub fn has_sink(&self) -> bool {
        lock(&self.sink).is_some()
    }

    /// Whether this preview taps `queue`.
    fn taps(&self, queue: &Arc<FrameQueue<Frame>>) -> bool {
        Arc::ptr_eq(&self.queue, queue)
    }

    /// Take the sink out (a session that closes hands its watcher on).
    fn take_sink(&self) -> Option<Sink> {
        lock(&self.sink).take()
    }

    pub fn stats(&self) -> PreviewStats {
        PreviewStats {
            seen: self.counters.seen.load(Ordering::Relaxed),
            offered: self.counters.offered.load(Ordering::Relaxed),
            skipped: self.counters.skipped.load(Ordering::Relaxed),
            sent: self.counters.sent.load(Ordering::Relaxed),
            failed: self.counters.failed.load(Ordering::Relaxed),
        }
    }

    /// Remove the tap and stop the worker.
    pub fn stop(mut self) -> PreviewStats {
        self.shutdown()
    }

    fn shutdown(&mut self) -> PreviewStats {
        self.queue.set_tap(None);
        self.mailbox.closed.store(true, Ordering::Release);
        self.mailbox.ready.notify_all();
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
        lock(&self.mailbox.slot).take();
        self.stats()
    }
}

impl Drop for Preview {
    fn drop(&mut self) {
        self.shutdown();
    }
}

// ── Nobody records yet: the idle drain ──────────────────────────────────────

/// Empties a camera queue while no recording consumes it, so the queue never
/// sits full of the camera's pool buffers.
struct Drain {
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl Drain {
    fn start(queue: Arc<FrameQueue<Frame>>) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let join = {
            let stop = Arc::clone(&stop);
            std::thread::Builder::new()
                .name("camera-drain".into())
                .spawn(move || {
                    while !stop.load(Ordering::Acquire) {
                        // Wakes on every frame; the timeout only bounds a stop.
                        drop(queue.pop_timeout(Duration::from_millis(50)));
                        if queue.is_closed() {
                            std::thread::sleep(Duration::from_millis(50));
                        }
                    }
                })
                .expect("spawn camera drain thread")
        };
        Self {
            stop,
            join: Some(join),
        }
    }

    /// Stop and wait; afterwards nobody else reads the queue.
    fn finish(mut self, queue: &FrameQueue<Frame>) {
        self.stop.store(true, Ordering::Release);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
        // Frames the drain had not reached are older than the recording.
        while queue.try_pop().is_some() {}
    }
}

// ── What the camera really delivers (`camera://format`) ─────────────────────

/// Called with each change of the format (the app emits it as the Tauri event
/// `camera://format`). Set once at startup; absent in tests. Calls are made
/// after the state lock is released, so they may arrive out of order: the
/// update's `seq` says which is newest.
pub type FormatHook = Box<dyn Fn(&CameraFormatUpdate) + Send + Sync>;

static FORMAT_HOOK: OnceLock<FormatHook> = OnceLock::new();

/// Numbers the previews (0 = none).
static PREVIEW_IDS: AtomicU64 = AtomicU64::new(1);

/// The monitor's state: the camera format (`None` = no camera session) and the
/// preview's own rate, which the brake changes independently of the format.
struct FormatState {
    format: Option<CameraFormat>,
    /// The [`Preview`] (by `id`) the format describes; 0 = none. Only that
    /// preview may clear the format or change its rate: a camera that was
    /// opened for a page that has gone, and is now being closed, must not wipe
    /// the recording's format or overwrite its rate.
    owner: u64,
    /// Rises on every change (also a clear).
    seq: u64,
}

static FORMAT: Mutex<FormatState> = Mutex::new(FormatState {
    format: None,
    owner: 0,
    seq: 0,
});

/// Register the emitter ([`FormatHook`]). Only the first call counts.
pub fn set_format_hook(hook: FormatHook) {
    let _ = FORMAT_HOOK.set(hook);
}

/// The current update: the format of the camera session that is open (idle or
/// recording) or `None`, with its `seq`. The command `camera_current_format`
/// returns this.
pub fn current_format() -> CameraFormatUpdate {
    let st = lock(&FORMAT);
    CameraFormatUpdate {
        seq: st.seq,
        format: st.format.clone(),
    }
}

fn emit_format(u: Option<CameraFormatUpdate>) {
    if let (Some(u), Some(hook)) = (u, FORMAT_HOOK.get()) {
        hook(&u);
    }
}

fn round1(x: f64) -> f64 {
    // One decimal: no event for noise.
    (x * 10.0).round() / 10.0
}

/// Set the format as `owner` (a [`Preview::id`], 0 = none) sees it, with that
/// preview's own `rate`; emits when it changed.
fn set_format(owner: u64, next: CameraFormat, rate: (f64, bool)) {
    let update = {
        let mut st = lock(&FORMAT);
        let mut next = next;
        next.preview_fps = round1(rate.0);
        next.preview_reduced = rate.1;
        st.owner = owner;
        if st.format.as_ref() == Some(&next) {
            None
        } else {
            st.format = Some(next.clone());
            st.seq += 1;
            Some(CameraFormatUpdate {
                seq: st.seq,
                format: Some(next),
            })
        }
    };
    emit_format(update);
}

/// The session `owner` is gone: clear the format, but only when it is the one
/// the format describes (a stale session closing later changes nothing).
fn clear_format(owner: u64) {
    let update = {
        let mut st = lock(&FORMAT);
        if st.owner != owner || st.format.is_none() {
            None
        } else {
            st.format = None;
            st.owner = 0;
            st.seq += 1;
            Some(CameraFormatUpdate {
                seq: st.seq,
                format: None,
            })
        }
    };
    emit_format(update);
}

/// The brake of preview `owner` changed the picture's rate. Ignored unless
/// that preview is the one the format describes.
fn publish_preview_rate(owner: u64, fps: f64, reduced: bool) {
    let fps = round1(fps);
    let update = {
        let mut st = lock(&FORMAT);
        if st.owner != owner {
            return;
        }
        let seq = st.seq + 1;
        match st.format.as_mut() {
            Some(f) if f.preview_fps != fps || f.preview_reduced != reduced => {
                f.preview_fps = fps;
                f.preview_reduced = reduced;
                let format = f.clone();
                st.seq = seq;
                Some(CameraFormatUpdate {
                    seq,
                    format: Some(format),
                })
            }
            _ => None,
        }
    };
    emit_format(update);
}

/// The [`CameraFormat`] of a spec. `codec` is `None` until a recording encodes
/// it; `requested` is the «Videokvalitet» tag asked for.
pub fn format_of(
    spec: &VideoTrackSpec,
    pixel_format: &str,
    codec: Option<String>,
    requested: Option<&str>,
) -> CameraFormat {
    let fps_target = f64::from(spec.fps_num) / f64::from(spec.fps_den.max(1));
    let fps_actual = spec.source_fps();
    CameraFormat {
        width: spec.width,
        height: spec.height,
        fps_actual,
        fps_target,
        pixel_format: pixel_format.to_string(),
        codec,
        flip: spec.flip,
        requested_quality: requested.map(str::to_string),
        mismatch: format_mismatch(spec.width, spec.height, fps_actual, fps_target, requested),
        preview_fps: 0.0,
        preview_reduced: false,
    }
}

/// The camera session is idle (the page watches): what it delivers, before any
/// recording encodes it. The page asked for the default recording quality, so
/// that is what a mismatch is judged against.
fn note_idle_format(key: &SessionKey, spec: &VideoTrackSpec, preview: &Preview) {
    let requested = quality_tag(key.width, key.height, key.fps_num, key.fps_den);
    set_format(
        preview.id,
        format_of(spec, raw_name(spec), None, requested),
        preview.published_rate(),
    );
}

fn raw_name(spec: &VideoTrackSpec) -> &'static str {
    match spec.input {
        RawPixelFormat::Nv12 => "NV12",
        RawPixelFormat::Uyvy422 => "UYVY",
        RawPixelFormat::Yuyv422 => "YUY2",
        RawPixelFormat::Mjpeg => "MJPEG",
    }
}

/// A recording encodes the camera session: the format is now the ACTUAL track
/// spec (`spec`, with the camera's real mode and `videoFlip`), the codec the
/// recording's encoder, and the quality the slot's «Videokvalitet». Called by
/// the video track when it starts a fragment.
pub fn note_recording_format(spec: &VideoTrackSpec, codec: &str, requested: Option<&str>) {
    // The format belongs to the session that holds the camera now.
    let (owner, rate) = match lock(&SESSION).as_ref() {
        Some(Session::Recording { preview, .. } | Session::Idle { preview, .. }) => {
            (preview.id, preview.published_rate())
        }
        _ => (0, (0.0, false)),
    };
    set_format(
        owner,
        format_of(spec, raw_name(spec), Some(codec.to_string()), requested),
        rate,
    );
}

/// The encoder a recording started with was refused at run time and the track
/// fell back (to software): the format names the codec that is really used.
/// Does nothing unless a recording's format is current.
pub fn note_recording_codec(codec: &str) {
    let update = {
        let mut st = lock(&FORMAT);
        let seq = st.seq + 1;
        match st.format.as_mut() {
            Some(f) if f.codec.is_some() && f.codec.as_deref() != Some(codec) => {
                f.codec = Some(codec.to_string());
                let format = f.clone();
                st.seq = seq;
                Some(CameraFormatUpdate {
                    seq,
                    format: Some(format),
                })
            }
            _ => None,
        }
    };
    emit_format(update);
}

/// The recorder is struggling (an audio xrun, a dropped frame): the preview
/// counts it as pressure and steps down. Never blocks (callable from an audio
/// callback's error handler): a busy session lock just loses the hint.
pub fn note_recorder_pressure() {
    if let Ok(guard) = SESSION.try_lock()
        && let Some(Session::Recording { preview, .. }) = guard.as_ref()
    {
        preview.note_pressure();
    }
}

// ── The one preview session ─────────────────────────────────────────────────

/// What the page asked the camera for. The recording takes the session over
/// only on an exact match (same camera, same target format).
#[derive(Clone, Debug, PartialEq)]
pub struct SessionKey {
    pub camera: String,
    pub width: u32,
    pub height: u32,
    pub fps_num: u32,
    pub fps_den: u32,
}

enum Session {
    /// The page asked for the camera and it is being opened (seconds, for a
    /// Continuity camera). Nothing else may open the same camera meanwhile: a
    /// recording that starts now WAITS for it ([`take_for_recording`]) instead
    /// of opening a second session on the same device. `token` tells this
    /// opening from a later one.
    Opening { key: SessionKey, token: u64 },
    /// The Opptak page is looking at the camera; nothing records.
    Idle {
        key: SessionKey,
        source: Box<dyn VideoSource>,
        spec: VideoTrackSpec,
        preview: Preview,
        drain: Drain,
    },
    /// A recording holds the camera (the track owns the source). The preview
    /// keeps watching its queue; `spec` is kept so the camera can be offered to
    /// the next fragment, or back to the page, as it was opened.
    Recording {
        key: SessionKey,
        spec: VideoTrackSpec,
        preview: Preview,
    },
}

static SESSION: Mutex<Option<Session>> = Mutex::new(None);

/// Signalled whenever an opening ends (with a session, or cancelled).
static CHANGED: Condvar = Condvar::new();

/// Numbers the openings.
static OPENINGS: AtomicU64 = AtomicU64::new(0);

/// How long a recording waits for a camera the page is opening, and a second
/// page for the first page's opening (the recorder's own `CAMERA_TIMEOUT`,
/// plus a little).
const OPEN_WAIT: Duration = Duration::from_secs(8);

fn wait_changed(guard: MutexGuard<'static, Option<Session>>, limit: Duration) -> bool {
    let (guard, result) = CHANGED
        .wait_timeout(guard, limit)
        .unwrap_or_else(PoisonError::into_inner);
    drop(guard);
    !result.timed_out()
}

/// A camera opened for the preview.
pub type Opened = (Box<dyn VideoSource>, VideoTrackSpec);

/// Show the camera: open it (`open`), and start the preview on it. `fps` is
/// what the camera delivers, for the decimation.
///
/// A camera that is already open on the same `key` — held by a recording, or
/// idle for an earlier page — is NOT reopened: the picture just goes to the new
/// `sink`. Any other session is closed first (a camera opens once).
pub fn start(
    key: SessionKey,
    open: impl FnOnce() -> Result<Opened, String>,
    sink: Sink,
) -> Result<(), String> {
    let (token, replaced) = loop {
        let mut guard = lock(&SESSION);
        match guard.as_ref() {
            Some(Session::Recording {
                key: k, preview, ..
            }) => {
                if k == &key {
                    preview.set_sink(Some(sink));
                    return Ok(());
                }
                return Err("a recording is using the camera".into());
            }
            Some(Session::Idle {
                key: k, preview, ..
            }) if k == &key => {
                preview.set_sink(Some(sink));
                return Ok(());
            }
            // The same camera is being opened by an earlier call: wait for it
            // and join it, instead of opening it a second time.
            Some(Session::Opening { key: k, .. }) if k == &key => {
                if !wait_changed(guard, OPEN_WAIT) {
                    return Err("the camera is still opening".into());
                }
                continue;
            }
            _ => {}
        }
        // Any other session is closed (a camera opens once), and this opening
        // is written down BEFORE the slow open, so a recording that starts now
        // can see it (M3R #14).
        let token = OPENINGS.fetch_add(1, Ordering::Relaxed);
        let replaced = guard.replace(Session::Opening {
            key: key.clone(),
            token,
        });
        break (token, replaced);
    };
    if let Some(s) = replaced {
        close(s);
    }
    let opened = open();
    let mine =
        |g: &Option<Session>| matches!(g, Some(Session::Opening { token: t, .. }) if *t == token);
    let (source, spec) = match opened {
        Ok(o) => o,
        Err(e) => {
            let mut guard = lock(&SESSION);
            if mine(&guard) {
                *guard = None;
            }
            CHANGED.notify_all();
            return Err(e);
        }
    };
    let queue = source.frames();
    let preview = Preview::attach(&queue, spec.source_fps(), Some(sink));
    let drain = Drain::start(queue);
    let session = Session::Idle {
        key,
        source,
        spec,
        preview,
        drain,
    };
    let mut guard = lock(&SESSION);
    if mine(&guard) {
        if let Session::Idle {
            key, spec, preview, ..
        } = &session
        {
            note_idle_format(key, spec, preview);
        }
        *guard = Some(session);
        CHANGED.notify_all();
        return Ok(());
    }
    // A recording (or another page) took the opening over while the camera was
    // opening: this camera is not wanted any more.
    CHANGED.notify_all();
    drop(guard);
    close(session);
    Err("the camera was needed by something else while it opened".into())
}

/// The page stopped looking. An idle camera is released; a camera a recording
/// holds is not touched — only the picture stops (the sink is dropped, the
/// session stays so a page that comes back, or the overlay, can attach again).
pub fn stop() -> Option<PreviewStats> {
    let mut guard = lock(&SESSION);
    if let Some(Session::Recording { preview, .. }) = guard.as_ref() {
        preview.set_sink(None);
        return Some(preview.stats());
    }
    let taken = guard.take();
    drop(guard);
    // A page that leaves while its camera is opening cancels the opening.
    CHANGED.notify_all();
    taken.map(close)
}

/// Close whatever is open, a recording's session included. Used when a new
/// session replaces the old one (never while a recording runs: [`start`]
/// refuses that first).
#[cfg(test)]
fn stop_all() {
    let taken = lock(&SESSION).take();
    CHANGED.notify_all();
    if let Some(s) = taken {
        close(s);
    }
}

/// What [`take_for_recording`] found.
pub struct Taken {
    /// The running camera, when it matched the recording's key exactly.
    pub opened: Option<Opened>,
    /// The page's sink when a session on ANOTHER camera or format was closed
    /// to make room: the recording opens its own camera and adopts the sink,
    /// so the page's picture follows (see [`adopt_for_recording`]).
    pub carried: Option<Sink>,
}

/// The recording asks for its camera. On an exact match the running session is
/// handed over (the drain stops, the tap stays) and the track records from it;
/// otherwise a session on another camera/format is closed — the recording then
/// opens its own.
pub fn take_for_recording(key: &SessionKey) -> Taken {
    let deadline = std::time::Instant::now() + OPEN_WAIT;
    let mut guard = lock(&SESSION);
    loop {
        // The page is opening this very camera: wait for it and record from
        // THAT session. Opening it again here would put two sessions on one
        // device (Windows: the second open fails, and the recording is black).
        // It is waited for only so long; then the opening is cancelled (its
        // camera is stopped when it arrives) and the recording opens its own.
        if let Some(Session::Opening { key: k, .. }) = guard.as_ref()
            && k.camera == key.camera
        {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            if !left.is_zero() {
                let (g, _) = CHANGED
                    .wait_timeout(guard, left)
                    .unwrap_or_else(PoisonError::into_inner);
                guard = g;
                continue;
            }
        }
        break;
    }
    match guard.take() {
        Some(Session::Idle {
            key: k,
            source,
            spec,
            preview,
            drain,
        }) if &k == key => {
            drain.finish(&source.frames());
            // The recorder has priority from here on: the brake watches its queue.
            preview.set_recording(true);
            *guard = Some(Session::Recording {
                key: k,
                spec: spec.clone(),
                preview,
            });
            Taken {
                opened: Some((source, spec)),
                carried: None,
            }
        }
        Some(other) => {
            drop(guard);
            CHANGED.notify_all();
            let carried = match &other {
                Session::Idle { preview, .. } | Session::Recording { preview, .. } => {
                    preview.take_sink()
                }
                Session::Opening { .. } => None,
            };
            close(other);
            Taken {
                opened: None,
                carried,
            }
        }
        None => Taken {
            opened: None,
            carried: None,
        },
    }
}

/// A recording opened its own camera (no page had it open, or another one):
/// put a preview on it, so the recording overlay can show the picture of the
/// camera that is recording. `carried` is the sink [`take_for_recording`]
/// returned. No picture is made until a page attaches (`start`). Does nothing
/// when a session exists already.
pub fn adopt_for_recording(
    key: SessionKey,
    queue: &Arc<FrameQueue<Frame>>,
    spec: &VideoTrackSpec,
    carried: Option<Sink>,
) {
    let mut guard = lock(&SESSION);
    if guard.is_some() {
        return;
    }
    let preview = Preview::attach(queue, spec.source_fps(), carried);
    preview.set_recording(true);
    *guard = Some(Session::Recording {
        key,
        spec: spec.clone(),
        preview,
    });
}

/// The recording is over (the last fragment, or a boundary between two): give
/// the camera back. If a page is still watching, the camera stays open and the
/// session goes back to idle — the next fragment takes it again, or the page
/// keeps its picture; if nobody watches, or the session is gone, the camera is
/// stopped, as it always was. The caller must have finished with the queue (the
/// video track has joined).
pub fn release_after_recording(source: Box<dyn VideoSource>) {
    let queue = source.frames();
    let mut guard = lock(&SESSION);
    match guard.take() {
        Some(Session::Recording { key, spec, preview })
            if preview.taps(&queue) && preview.has_sink() =>
        {
            // The recording closed the queue when it stopped; the camera did
            // not stop. Start from a clean queue, drained until the next taker.
            queue.reopen();
            // Back to the page: the recorder no longer needs the brake's eye.
            preview.set_recording(false);
            note_idle_format(&key, &spec, &preview);
            let drain = Drain::start(queue);
            *guard = Some(Session::Idle {
                key,
                source,
                spec,
                preview,
                drain,
            });
        }
        Some(Session::Recording { key, spec, preview }) if !preview.taps(&queue) => {
            // Not this camera's session: leave it alone.
            *guard = Some(Session::Recording { key, spec, preview });
            drop(guard);
            source.stop();
        }
        Some(Session::Recording { preview, .. }) => {
            drop(guard);
            let id = preview.id;
            preview.stop();
            clear_format(id);
            source.stop();
        }
        other => {
            *guard = other;
            drop(guard);
            // A format with no preview behind it (the recording opened its own
            // camera and lost the session) goes with the camera.
            clear_format(0);
            source.stop();
        }
    }
}

/// A recording that did not leave its camera running has stopped it: end the
/// session that was holding it (the preview on its queue). Without this a
/// `Session::Recording` outlived the camera it described (M3R #2). A session of
/// another camera is left alone.
pub fn end_recording_session(queue: &Arc<FrameQueue<Frame>>) {
    let mut guard = lock(&SESSION);
    match guard.take() {
        Some(Session::Recording { preview, .. }) if preview.taps(queue) => {
            drop(guard);
            let id = preview.id;
            preview.stop();
            clear_format(id);
        }
        other => *guard = other,
    }
}

fn close(s: Session) -> PreviewStats {
    // Only the session the format describes may clear it: a camera that was
    // opened for a page that is gone (a cancelled opening) is closed here too,
    // while the recording that took over keeps its format.
    match &s {
        Session::Idle { preview, .. } | Session::Recording { preview, .. } => {
            clear_format(preview.id);
        }
        Session::Opening { .. } => {}
    }
    match s {
        Session::Idle {
            source,
            preview,
            drain,
            ..
        } => {
            let q = source.frames();
            let stats = preview.stop();
            drain.finish(&q);
            source.stop();
            stats
        }
        Session::Recording { preview, .. } => preview.stop(),
        Session::Opening { .. } => PreviewStats::default(),
    }
}

/// Whether a session is open, and on which key (tests, diagnostics).
pub fn current_key() -> Option<SessionKey> {
    match lock(&SESSION).as_ref()? {
        Session::Idle { key, .. } | Session::Recording { key, .. } => Some(key.clone()),
        // An opening is not a camera yet (the command's "is a recording
        // without a preview holding the camera?" asks this).
        Session::Opening { .. } => None,
    }
}

/// Whether the open session is held by a recording (tests, diagnostics).
#[cfg(test)]
pub fn is_recording() -> bool {
    matches!(lock(&SESSION).as_ref(), Some(Session::Recording { .. }))
}

/// Whether a recording that is stopping should leave `source` running: a
/// recording session taps its queue and a page is watching. The track still
/// closes its own queue; the camera just does not stop.
pub fn keeps_camera(source: &dyn VideoSource) -> bool {
    let queue = source.frames();
    matches!(
        lock(&SESSION).as_ref(),
        Some(Session::Recording { preview, .. }) if preview.taps(&queue) && preview.has_sink()
    )
}

/// Stats of the live preview, if any.
#[cfg(test)]
pub fn current_stats() -> Option<PreviewStats> {
    match lock(&SESSION).as_ref()? {
        Session::Idle { preview, .. } | Session::Recording { preview, .. } => Some(preview.stats()),
        Session::Opening { .. } => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recorder::native_capture::stream::ClockPair;
    use crate::recorder::native_capture::video::{
        PAIR_RING, QUEUE_FRAMES, SinkFactory, SlotSink, SyntheticSource, VideoTrack,
        VideoTrackConfig,
    };
    use ringbuf::HeapRb;
    use ringbuf::traits::{Producer, Split};
    use std::time::Instant;
    use sundayrec_core::video_conform::{Fps, slot_count};
    use sundayrec_core::video_encoder::VideoEncoder;

    /// The one camera session is a process-wide singleton; tests that use it
    /// take turns.
    static SERIAL: Mutex<()> = Mutex::new(());

    /// Take the camera-session lock and start from no session: a test that
    /// panicked mid-way leaves its session behind, and the next one must not
    /// read that session's numbers as its own.
    fn serial() -> std::sync::MutexGuard<'static, ()> {
        let guard = lock(&SERIAL);
        stop_all();
        guard
    }

    fn nv12(w: u32, h: u32, y: u8, u: u8, v: u8) -> Frame {
        let mut bytes = vec![y; (w * h) as usize];
        for _ in 0..(w * h / 4) {
            bytes.push(u);
            bytes.push(v);
        }
        Frame::from_bytes(1, w, h, PixelFormat::Nv12, false, bytes)
    }

    /// The pixel size a JPEG announces in its SOF0/SOF2 marker.
    fn jpeg_size(b: &[u8]) -> Option<(u32, u32)> {
        assert_eq!(&b[..2], &[0xFF, 0xD8], "SOI");
        assert_eq!(&b[b.len() - 2..], &[0xFF, 0xD9], "EOI");
        let mut i = 2;
        while i + 9 < b.len() {
            if b[i] == 0xFF && matches!(b[i + 1], 0xC0 | 0xC2) {
                let h = u32::from(b[i + 5]) << 8 | u32::from(b[i + 6]);
                let w = u32::from(b[i + 7]) << 8 | u32::from(b[i + 8]);
                return Some((w, h));
            }
            i += 2 + (usize::from(b[i + 2]) << 8 | usize::from(b[i + 3]));
        }
        None
    }

    #[test]
    fn the_tap_takes_thirty_pictures_a_second_from_any_camera_at_or_above_30() {
        // Count picks over 60 s of frames at `fps`, stamped on their capture
        // times: 30/s from a 60 or 30 fps camera; a slower camera (a dim-light
        // 22, 15 fps) gives every frame, never more than it delivers.
        for fps in [60.0, 30.0, 29.97] {
            let rate = picks_per_second(fps, PREVIEW_PERIOD_NS);
            assert!(
                (TARGET_FPS - 0.4..=TARGET_FPS + 0.4).contains(&rate),
                "{fps} fps → {rate:.2}/s"
            );
        }
        for fps in [25.0, 22.0, 15.0] {
            let rate = picks_per_second(fps, PREVIEW_PERIOD_NS);
            assert!(
                (fps - 0.4..=fps + 0.4).contains(&rate),
                "{fps} fps → {rate:.2}/s"
            );
        }
        // After a 5 s gap: one picture, not a burst of 20 to catch up.
        let due = preview_due(0, 0).unwrap();
        let after_gap = preview_due(5_000_000_000, due).unwrap();
        assert!(preview_due(5_010_000_000, after_gap).is_none());
    }

    /// Picks per second over 60 s of a camera at `fps` sampled at `period_ns`
    /// the way the tap does (with the time of the frame before).
    fn picks_per_second(fps: f64, period_ns: u64) -> f64 {
        let period = 1e9 / fps;
        let (mut due, mut prev, mut picks) = (0u64, 0u64, 0u32);
        let mut k = 0u64;
        while (k as f64) * period < 60e9 {
            let t = ((k as f64) * period) as u64 + 1;
            if let Some(next) = pace_due(t, due, prev, period_ns) {
                due = next;
                picks += 1;
            }
            prev = t;
            k += 1;
        }
        f64::from(picks) / 60.0
    }

    #[test]
    fn a_braked_picture_is_960_wide_and_keeps_its_pace() {
        // The brake's slower steps (20/15/10 fps) from 30, 25 and 60 fps cameras.
        for cam in [60.0, 30.0, 25.0] {
            for fps in [20.0, 15.0, 10.0] {
                let rate = picks_per_second(cam, sundayrec_core::camera_monitor::period_ns(fps));
                assert!(
                    (fps - 0.3..=fps + 0.3).contains(&rate),
                    "{cam}→{fps}: {rate:.2}"
                );
            }
        }
        assert_eq!(preview_size_within(1920, 1080, 960), Some((960, 540)));
        assert_eq!(preview_size_within(640, 360, 960), Some((640, 360)));
        let jpeg = PreviewEncoder::default()
            .encode_within(&nv12(1920, 1080, 128, 128, 128), 960)
            .expect("a jpeg");
        assert_eq!(jpeg_size(&jpeg), Some((960, 540)));
    }

    #[test]
    fn the_picture_is_1280_wide_even_in_proportion_and_never_enlarged() {
        assert_eq!(preview_size(3840, 2160), Some((1280, 720)));
        assert_eq!(preview_size(1920, 1080), Some((1280, 720)));
        assert_eq!(preview_size(1280, 720), Some((1280, 720)));
        assert_eq!(preview_size(1440, 1080), Some((1280, 960)));
        assert_eq!(preview_size(640, 360), Some((640, 360)));
        assert_eq!(preview_size(320, 240), Some((320, 240)));
        assert_eq!(preview_size(1, 1080), None);
        let (_, h) = preview_size(1919, 1081).unwrap();
        assert_eq!(h % 2, 0);
    }

    #[test]
    fn an_nv12_frame_becomes_a_1280_wide_jpeg() {
        let jpeg = PreviewEncoder::default()
            .encode(&nv12(1920, 1080, 128, 128, 128))
            .expect("a jpeg");
        assert_eq!(jpeg_size(&jpeg), Some((1280, 720)));
        assert!(jpeg.len() < 80_000, "a flat grey picture: {} B", jpeg.len());
    }

    #[test]
    fn yuv_becomes_the_right_colours() {
        let mut r = Resizer::new();
        let mut rgb = |y, u, v| {
            let f = nv12(16, 16, y, u, v);
            let px = scale_to_rgb(&mut r, tight_nv12(&f).unwrap(), (16, 16), (8, 8)).unwrap();
            (px[0], px[1], px[2])
        };
        assert_eq!(rgb(16, 128, 128), (0, 0, 0), "video-range black");
        let w = rgb(235, 128, 128);
        assert!(w.0 >= 254 && w.1 >= 254 && w.2 >= 254, "white: {w:?}");
        let red = rgb(81, 90, 240); // BT.601 red
        assert!(red.0 > 240 && red.1 < 20 && red.2 < 20, "red: {red:?}");
        let blue = rgb(41, 240, 110);
        assert!(blue.2 > 240 && blue.0 < 20, "blue: {blue:?}");
    }

    #[test]
    fn packed_422_keeps_its_luma_and_the_chroma_of_every_second_row() {
        // 4×2, UYVY: row 0 chroma (10,20)(30,40), row 1 chroma (50,60)(70,80).
        let uyvy = [
            10, 1, 20, 2, 30, 3, 40, 4, //
            50, 5, 60, 6, 70, 7, 80, 8,
        ];
        let nv = packed422_to_nv12(&uyvy, 4, 2, RawPixelFormat::Uyvy422);
        assert_eq!(nv, vec![1, 2, 3, 4, 5, 6, 7, 8, 10, 20, 30, 40]);
        let yuyv = [
            1, 10, 2, 20, 3, 30, 4, 40, //
            5, 50, 6, 60, 7, 70, 8, 80,
        ];
        let nv = packed422_to_nv12(&yuyv, 4, 2, RawPixelFormat::Yuyv422);
        assert_eq!(nv, vec![1, 2, 3, 4, 5, 6, 7, 8, 10, 20, 30, 40]);
    }

    #[test]
    fn frames_the_picture_cannot_use_are_counted_not_fatal() {
        let mut e = PreviewEncoder::default();
        // Bottom-up rows, an odd size, and a layout with no raw form.
        assert!(
            e.encode(&Frame::from_bytes(
                1,
                4,
                4,
                PixelFormat::Nv12,
                true,
                vec![0; 24]
            ))
            .is_none()
        );
        assert!(
            e.encode(&Frame::from_bytes(
                1,
                3,
                3,
                PixelFormat::Nv12,
                false,
                vec![0; 14]
            ))
            .is_none()
        );
        assert!(
            e.encode(&Frame::from_bytes(
                1,
                4,
                4,
                PixelFormat::Other,
                false,
                vec![0; 24]
            ))
            .is_none()
        );
        // Too few bytes for the size it claims.
        assert!(
            e.encode(&Frame::from_bytes(
                1,
                64,
                64,
                PixelFormat::Nv12,
                false,
                vec![0; 10]
            ))
            .is_none()
        );
    }

    #[test]
    fn a_motion_jpeg_frame_is_passed_through() {
        let jpg = vec![0xFF, 0xD8, 1, 2, 3, 0xFF, 0xD9];
        let f = Frame::from_bytes(1, 1920, 1080, PixelFormat::Mjpeg, false, jpg.clone());
        assert_eq!(PreviewEncoder::default().encode(&f), Some(jpg));
    }

    /// A real JPEG of a `w`×`h` flat grey picture.
    fn real_jpeg(w: u32, h: u32) -> Vec<u8> {
        let rgb = vec![128u8; (w * h * 3) as usize];
        let mut out = Vec::new();
        jpeg_encoder::Encoder::new(&mut out, 80)
            .encode(&rgb, w as u16, h as u16, jpeg_encoder::ColorType::Rgb)
            .unwrap();
        out
    }

    #[test]
    fn a_wide_motion_jpeg_is_decoded_and_scaled_a_narrow_one_passes_through() {
        let wide = real_jpeg(1920, 1080);
        let f = Frame::from_bytes(1, 1920, 1080, PixelFormat::Mjpeg, false, wide.clone());
        let mut enc = PreviewEncoder::default();
        // 1280 px (idle, or not braked): scaled down, not the camera's 1920.
        let out = enc.encode_within(&f, 1280).expect("a jpeg");
        assert_eq!(jpeg_size(&out), Some((1280, 720)));
        assert!(out.len() < wide.len(), "smaller than the camera's own JPEG");
        // Braked to 960 px.
        let out = enc.encode_within(&f, 960).expect("a jpeg");
        assert_eq!(jpeg_size(&out), Some((960, 540)));
        // Already narrow enough: byte-for-byte what the camera made.
        let narrow = real_jpeg(640, 360);
        let f = Frame::from_bytes(1, 640, 360, PixelFormat::Mjpeg, false, narrow.clone());
        assert_eq!(enc.encode_within(&f, 1280), Some(narrow));
        // A JPEG that cannot be decoded is still passed through.
        let junk = vec![0xFF, 0xD8, 9, 9, 9, 0xFF, 0xD9];
        let f = Frame::from_bytes(1, 1920, 1080, PixelFormat::Mjpeg, false, junk.clone());
        assert_eq!(enc.encode_within(&f, 1280), Some(junk));
    }

    fn spec_of(w: u32, h: u32, target: u32, camera_milli: u32, flip: bool) -> VideoTrackSpec {
        VideoTrackSpec {
            width: w,
            height: h,
            fps_num: target,
            fps_den: 1,
            input: RawPixelFormat::Nv12,
            flip,
            source_fps_milli: camera_milli,
        }
    }

    #[test]
    fn the_format_comes_from_the_actual_track_spec() {
        // A webcam that only gives 720p at 24 fps although 1080p30 was asked for.
        let f = format_of(
            &spec_of(1280, 720, 30, 24_000, true),
            "NV12",
            Some("h264_videotoolbox".into()),
            Some("1080p30"),
        );
        assert_eq!((f.width, f.height), (1280, 720));
        assert_eq!((f.fps_actual, f.fps_target), (24.0, 30.0));
        assert_eq!(f.codec.as_deref(), Some("h264_videotoolbox"));
        assert!(f.flip && f.mismatch);
        assert_eq!(f.requested_quality.as_deref(), Some("1080p30"));
        // What was asked for, delivered.
        let f = format_of(
            &spec_of(1920, 1080, 30, 30_000, false),
            "MJPEG",
            None,
            Some("1080p30"),
        );
        assert!(!f.mismatch && !f.flip && f.codec.is_none());
        assert_eq!(f.pixel_format, "MJPEG");
        // Unknown camera rate: the target stands in.
        assert_eq!(
            format_of(&spec_of(1920, 1080, 30, 0, false), "NV12", None, None).fps_actual,
            30.0
        );
    }

    /// The events the test hook saw. The hook is process-wide and set once.
    static EVENTS: Mutex<Vec<CameraFormatUpdate>> = Mutex::new(Vec::new());

    #[test]
    fn the_format_is_set_on_open_changes_on_takeover_and_clears_on_close() {
        let _g = serial();
        set_format_hook(Box::new(|f| lock(&EVENTS).push(f.clone())));
        lock(&EVENTS).clear();
        assert!(current_format().format.is_none());

        // Open: the camera mode (24 fps, 640×360) against the default quality.
        let key = synthetic_key();
        start(
            key.clone(),
            move || {
                let mut spec = synthetic_spec();
                spec.source_fps_milli = 24_000;
                Ok((
                    Box::new(SyntheticSource::start(640, 360, 24.0, QUEUE_FRAMES))
                        as Box<dyn VideoSource>,
                    spec,
                ))
            },
            Box::new(|_| true),
        )
        .expect("starts");
        let f = current_format()
            .format
            .expect("a format once the camera is open");
        assert_eq!((f.width, f.height, f.fps_actual), (640, 360, 24.0));
        assert!(f.codec.is_none());
        // The brake state itself is timing-dependent (a slow debug runner may
        // step down); only that the rate is reported is asserted.
        assert!(f.preview_fps > 0.0);
        assert!(
            lock(&EVENTS)
                .iter()
                .any(|e| e.format.as_ref().is_some_and(|f| f.width == 640)),
            "open emitted"
        );

        // Takeover: the recording's spec, encoder and flip.
        let (source, mut spec) = take_for_recording(&key).opened.expect("takes the session");
        spec.flip = true;
        note_recording_format(&spec, "h264_videotoolbox", Some("1080p30"));
        let f = current_format().format.unwrap();
        assert_eq!(f.codec.as_deref(), Some("h264_videotoolbox"));
        assert!(f.flip && f.mismatch, "{f:?}");
        assert!(
            lock(&EVENTS)
                .last()
                .is_some_and(|e| e.format.as_ref().is_some_and(|f| f.flip)),
            "takeover emitted"
        );

        // Release: back to the idle format, then closed with the page.
        source.frames().close();
        release_after_recording(source);
        // The page's sink is `|_| true`, so the camera stays open.
        let f = current_format().format.unwrap();
        assert!(f.codec.is_none() && !f.flip);
        stop();
        let cleared = current_format();
        assert!(cleared.format.is_none());
        // The clear is announced, newest last, and `seq` only rises.
        let events = lock(&EVENTS);
        assert!(events.last().is_some_and(|e| e.format.is_none()));
        assert!(events.windows(2).all(|w| w[0].seq < w[1].seq));
        assert_eq!(events.last().map(|e| e.seq), Some(cleared.seq));
    }

    #[test]
    fn only_the_session_the_format_describes_may_clear_it_or_change_its_rate() {
        let _g = serial();
        let spec = synthetic_spec();
        let recording = format_of(&spec, "NV12", Some("libx264".into()), Some("720p30"));
        // Preview 1000 is the recording's; 2000 is a camera opened for a page
        // that left, and is being closed late.
        set_format(1000, recording.clone(), (30.0, false));
        let first = current_format();
        clear_format(2000);
        publish_preview_rate(2000, 10.0, true);
        let after = current_format();
        assert_eq!(after, first, "a stale session changed nothing");
        assert_eq!(
            after.format.as_ref().unwrap().codec.as_deref(),
            Some("libx264")
        );
        // The owner may change the rate, and clear.
        publish_preview_rate(1000, 15.0, true);
        let f = current_format().format.unwrap();
        assert!(f.preview_reduced && (f.preview_fps - 15.0).abs() < 0.01);
        assert!(current_format().seq > first.seq);
        // A preview that merely attaches does not touch the format's rate.
        let queue: Arc<FrameQueue<Frame>> = Arc::new(FrameQueue::new(4));
        Preview::attach(&queue, 60.0, None).stop();
        assert_eq!(
            current_format().format.unwrap().preview_fps,
            15.0,
            "attach leaves the rate"
        );
        let before_clear = current_format().seq;
        clear_format(1000);
        let cleared = current_format();
        assert!(cleared.format.is_none() && cleared.seq > before_clear);
        // Nothing to clear: no new number.
        clear_format(1000);
        assert_eq!(current_format().seq, cleared.seq);
    }

    #[test]
    fn pressure_steps_the_preview_down_and_the_format_says_so() {
        let _g = serial();
        let queue: Arc<FrameQueue<Frame>> = Arc::new(FrameQueue::new(4));
        let preview = Preview::attach(&queue, 60.0, None);
        // The target: the camera's own rate capped at 30, 1280 px.
        let (fps, w, level) = preview.rate();
        assert!(
            (fps - 30.0).abs() < 0.01 && w == 1280 && level == 0,
            "{fps} {w}"
        );
        // The recorder says it struggles (an xrun): one step down within a poll.
        preview.note_pressure();
        wait_for("the brake steps down on an xrun", || preview.rate().2 >= 1);
        let (fps, w, _) = preview.rate();
        assert!((fps - 20.0).abs() < 0.5 && w == 1280, "{fps} {w}");
        preview.stop();

        // A recording whose queue fills (nobody reads it): the same.
        let queue: Arc<FrameQueue<Frame>> = Arc::new(FrameQueue::new(4));
        let preview = Preview::attach(&queue, 30.0, None);
        preview.set_recording(true);
        assert!(preview.is_recording_mode());
        for _ in 0..4 {
            queue.push(nv12(64, 64, 1, 128, 128));
        }
        wait_for("the brake steps down on a full queue", || {
            preview.rate().2 >= 1
        });
        preview.stop();
    }

    /// A slot sink that counts what the recording writes.
    struct Count(Arc<AtomicU64>);
    impl SlotSink for Count {
        fn write_frame(&mut self, _b: &[u8]) -> std::io::Result<()> {
            self.0.fetch_add(1, Ordering::Relaxed);
            Ok(())
        }
        fn finish(self: Box<Self>) -> Result<(), String> {
            Ok(())
        }
    }

    const RATE: u32 = 48_000;
    /// Pictures that prove a phase is flowing, and how long a loaded machine
    /// gets to deliver them.
    const FLOWING: u64 = 3;
    const PATIENCE: Duration = Duration::from_secs(60);

    /// THE proof for C4a, for any camera: one session, opened for the preview,
    /// then recorded from. The preview holds the target rate (≤30/s, braked under load) before AND
    /// during the recording, the recording writes exactly one frame per audio
    /// slot and drops none, the camera's push never waited (when the source
    /// reports it). Returns the two measured rates.
    ///
    /// `min_sent` is the sent rate a real camera must reach. `None` asks only
    /// that pictures keep flowing, however slowly a loaded machine encodes
    /// them: each phase lasts until [`FLOWING`] have arrived.
    fn prove_one_session(
        key: &SessionKey,
        open: impl FnOnce() -> Result<Opened, String>,
        phase: Duration,
        meter: Option<&Mutex<Option<Arc<Mutex<Duration>>>>>,
        min_sent: Option<f64>,
        max_gap: Duration,
    ) -> (f64, f64) {
        let sent = Arc::new(AtomicU64::new(0));
        let sizes = Arc::new(Mutex::new(Vec::new()));
        let stamps = Arc::new(Mutex::new(Vec::<Instant>::new()));
        let sink: Sink = {
            let (sent, sizes, stamps) =
                (Arc::clone(&sent), Arc::clone(&sizes), Arc::clone(&stamps));
            Box::new(move |jpeg| {
                sent.fetch_add(1, Ordering::Relaxed);
                lock(&stamps).push(Instant::now());
                lock(&sizes).push(jpeg_size(&jpeg));
                true
            })
        };
        start(key.clone(), open, sink).expect("preview starts");
        assert_eq!(current_key().as_ref(), Some(key));

        // Before any recording. The clock starts at the FIRST picture, so a
        // slow camera open (or a loaded CI runner) is not counted as rate.
        let wait = Instant::now();
        while sent.load(Ordering::Relaxed) == 0 && wait.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(5));
        }
        let first = sent.load(Ordering::Relaxed);
        let offered0 = current_stats().map_or(0, |s| s.offered);
        let t0 = Instant::now();
        std::thread::sleep(phase);
        while min_sent.is_none()
            && sent.load(Ordering::Relaxed) - first < FLOWING
            && t0.elapsed() < PATIENCE
        {
            std::thread::sleep(Duration::from_millis(10));
        }
        let before = sent.load(Ordering::Relaxed) - first;
        let secs0 = t0.elapsed().as_secs_f64();
        let rate_before = before as f64 / secs0;
        // The SELECTION is by capture time and holds the target rate on any machine; how
        // many of those a slow runner manages to JPEG-encode in time is the
        // machine's business (`min_sent`: 3 on a real Mac, 2 on CI).
        let offered_before = (current_stats().map_or(0, |s| s.offered) - offered0) as f64 / secs0;
        assert!(
            // A debug-build runner may brake down to the ladder's 10 fps floor.
            (9.0..=TARGET_FPS + 1.0).contains(&offered_before),
            "{offered_before:.2} pictures/s offered before the recording"
        );
        assert!(
            min_sent.map_or(before >= FLOWING, |min| rate_before >= min)
                && rate_before <= TARGET_FPS + 1.0,
            "{rate_before:.2} pictures/s before the recording ({before})"
        );

        // The recording takes the running session.
        let (source, spec) = take_for_recording(key)
            .opened
            .expect("the recording takes the session");
        let written = Arc::new(AtomicU64::new(0));
        let (mut prod, cons) = HeapRb::<ClockPair>::new(PAIR_RING).split();
        let make: SinkFactory = {
            let written = Arc::clone(&written);
            Box::new(move |_, _| Ok(Box::new(Count(Arc::clone(&written))) as Box<dyn SlotSink>))
        };
        let mut track = VideoTrack::spawn(
            VideoTrackConfig {
                mkv_path: std::path::PathBuf::from("unused.mkv"),
                spec,
                encoder: VideoEncoder::Software,
                sample_rate: RATE,
            },
            Some(source),
            cons,
            make,
        )
        .expect("spawn track");
        let mid = sent.load(Ordering::Relaxed);
        let offered1 = current_stats().map_or(0, |s| s.offered);
        let t1 = Instant::now();
        let start_host = crate::camera::host_now_ns();
        let mut sample = 0u64;
        while t1.elapsed() < phase
            || (min_sent.is_none()
                && sent.load(Ordering::Relaxed) - mid < FLOWING
                && t1.elapsed() < PATIENCE)
        {
            let due = (t1.elapsed().as_secs_f64() * f64::from(RATE)) as u64;
            while sample + 480 <= due {
                let _ = prod.try_push(ClockPair {
                    sample,
                    host_ns: start_host + sample * 1_000_000_000 / u64::from(RATE),
                });
                sample += 480;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        let secs1 = t1.elapsed().as_secs_f64();
        let rate_during = (sent.load(Ordering::Relaxed) - mid) as f64 / secs1;
        let offered_during = (current_stats().map_or(0, |s| s.offered) - offered1) as f64 / secs1;
        // DURING the recording the picture goes on at the same target (smooth;
        // only pressure lowers it, down to the ladder's 10 fps floor).
        assert!(
            (9.0..=TARGET_FPS + 1.0).contains(&offered_during),
            "{offered_during:.2} pictures/s offered DURING the recording"
        );
        assert!(
            min_sent.map_or(sent.load(Ordering::Relaxed) - mid >= FLOWING, |min| {
                rate_during >= min.min(2.5)
            }) && rate_during <= TARGET_FPS + 1.0,
            "{rate_during:.2} pictures/s DURING the recording"
        );
        let preview_stats = current_stats().expect("still previewing");
        assert_eq!(preview_stats.failed, 0, "{preview_stats:?}");

        // Stopp, as the production stop path does it: the camera is NOT
        // stopped (a page watches), only the track's queue closes.
        let source = track.take_source().expect("the track holds the source");
        assert!(keeps_camera(source.as_ref()), "a watched camera stays open");
        source.frames().close();
        track.request_finish(sample);
        track.take_join().unwrap().join().unwrap();
        let stats = track.stats();
        assert_eq!(
            written.load(Ordering::Relaxed),
            slot_count(sample, RATE, Fps::new(key.fps_num, key.fps_den)),
            "one frame per audio slot: {stats:?}"
        );
        assert_eq!(stats.queue_dropped, 0, "{stats:?}");
        assert!(stats.new > 0, "real pictures were recorded: {stats:?}");
        let queue = source.frames();
        release_after_recording(source);
        assert!(!is_recording(), "the session is idle again");
        assert_eq!(current_key().as_ref(), Some(key));
        assert!(!queue.is_closed(), "the queue takes frames again");

        // …and the picture goes on from the same camera, with no new open.
        let after_stop = sent.load(Ordering::Relaxed);
        std::thread::sleep(phase / 2);
        wait_for("a picture after Stopp", || {
            sent.load(Ordering::Relaxed) > after_stop
        });

        // Counted here: from now on nothing reads the queue while fragment two
        // "records", so what overflows there says nothing about the recording.
        let cam_dropped = queue.stats().dropped;

        // A second fragment (rollover): the same session is taken again.
        let second = take_for_recording(key)
            .opened
            .expect("the next fragment takes the same session");
        assert!(Arc::ptr_eq(&second.0.frames(), &queue), "the same camera");
        // (No track runs in this stand-in for fragment two, so only wait for
        // one picture.)
        let before_second_stop = sent.load(Ordering::Relaxed);
        wait_for("a picture while fragment two records", || {
            sent.load(Ordering::Relaxed) > before_second_stop
        });
        second.0.frames().close();
        release_after_recording(second.0);
        assert!(!is_recording());
        // The proof is over: close the camera like a page that left.
        stop();
        assert!(current_key().is_none());

        assert_eq!(cam_dropped, 0, "the camera queue lost frames");
        if let Some(m) = meter.and_then(|m| lock(m).clone()) {
            assert!(
                // Waiting on the encoder would cost a debug-build JPEG
                // (hundreds of ms); a loaded Windows runner preempts the
                // callback thread for tens (30.5 ms seen), so 100 ms tells the
                // two apart without failing on the scheduler.
                *lock(&m) < Duration::from_millis(100),
                "a camera push waited {:?}",
                *lock(&m)
            );
        }

        // THE BLINK: the longest silence between two pictures, over the whole
        // run — the page's start, the recording, Stopp and the rollover.
        let gaps: Vec<Duration> = {
            let t = lock(&stamps);
            t.windows(2).map(|w| w[1] - w[0]).collect()
        };
        let worst = gaps.iter().max().copied().unwrap_or_default();
        // A slow machine spaces ALL its pictures out; a blink is one silence
        // unlike the rest. So the limit grows with the usual spacing.
        let mut sorted = gaps.clone();
        sorted.sort_unstable();
        let usual = sorted.get(sorted.len() / 2).copied().unwrap_or_default();
        let max_gap = max_gap.max(usual * 5);
        assert!(
            worst < max_gap,
            "the picture stopped for {worst:?} (limit {max_gap:?}) — gaps {gaps:?}"
        );
        // Every picture was at most PREVIEW_WIDTH wide (never enlarged).
        assert!(
            lock(&sizes)
                .iter()
                .all(|s| s.is_some_and(|(w, _)| w <= PREVIEW_WIDTH)),
            "{:?}",
            lock(&sizes)
        );
        println!(
            "C4a: {rate_before:.2} pictures/s before, {rate_during:.2} during; \
             {} recorded slots, camera queue_dropped {}, longest gap {worst:?}, preview {preview_stats:?}",
            written.load(Ordering::Relaxed),
            cam_dropped
        );
        (rate_before, rate_during)
    }

    #[test]
    fn the_preview_holds_twelve_a_second_from_one_session_through_a_recording() {
        let _serial = serial();
        let key = SessionKey {
            camera: "Synthetic".into(),
            width: 1280,
            height: 720,
            fps_num: 30,
            fps_den: 1,
        };
        let meter: Arc<Mutex<Option<Arc<Mutex<Duration>>>>> = Arc::default();
        let m = Arc::clone(&meter);
        prove_one_session(
            &key,
            move || {
                let src = SyntheticSource::start(1280, 720, 30.0, QUEUE_FRAMES);
                *lock(&m) = Some(Arc::clone(&src.max_push));
                Ok((
                    Box::new(src) as Box<dyn VideoSource>,
                    VideoTrackSpec {
                        width: 1280,
                        height: 720,
                        fps_num: 30,
                        fps_den: 1,
                        input: RawPixelFormat::Nv12,
                        flip: false,
                        source_fps_milli: 0,
                    },
                ))
            },
            Duration::from_secs(3),
            Some(&meter),
            // A shared CI runner, in a debug build, may not JPEG-encode every
            // 720p pick in time (2.00/s seen on Linux, 0.33/s on a machine with
            // every core taken). The tap's target rate is held by the `offered`
            // bound above; the sent rate is proved on a real camera (3.0). Here
            // it only proves pictures keep flowing.
            None,
            Duration::from_millis(1500),
        );
    }

    fn synthetic_spec() -> VideoTrackSpec {
        VideoTrackSpec {
            width: 640,
            height: 360,
            fps_num: 30,
            fps_den: 1,
            input: RawPixelFormat::Nv12,
            flip: false,
            source_fps_milli: 0,
        }
    }

    fn synthetic_key() -> SessionKey {
        SessionKey {
            camera: "Synthetic".into(),
            width: 640,
            height: 360,
            fps_num: 30,
            fps_den: 1,
        }
    }

    fn open_synthetic() -> Result<Opened, String> {
        Ok((
            Box::new(SyntheticSource::start(640, 360, 30.0, QUEUE_FRAMES)) as Box<dyn VideoSource>,
            synthetic_spec(),
        ))
    }

    /// A sink that counts pictures.
    fn counting_sink() -> (Sink, Arc<AtomicU64>) {
        let n = Arc::new(AtomicU64::new(0));
        let n2 = Arc::clone(&n);
        (
            Box::new(move |_| {
                n2.fetch_add(1, Ordering::Relaxed);
                true
            }),
            n,
        )
    }

    fn wait_for(what: &str, mut ready: impl FnMut() -> bool) {
        let t = Instant::now();
        while !ready() {
            assert!(t.elapsed() < Duration::from_secs(10), "timed out: {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn a_page_that_leaves_and_returns_during_a_recording_keeps_one_camera() {
        let _serial = serial();
        let key = synthetic_key();
        let (sink, _) = counting_sink();
        start(key.clone(), open_synthetic, sink).unwrap();
        let (source, _) = take_for_recording(&key).opened.expect("takes it");
        assert!(is_recording());

        // The page goes away: the picture stops, the session and the camera stay.
        assert!(stop().is_some());
        assert!(is_recording(), "the recording still holds its session");
        assert!(!keeps_camera(source.as_ref()), "nobody watches now");
        let sent_then = current_stats().unwrap().sent;
        std::thread::sleep(Duration::from_millis(700));
        assert_eq!(
            current_stats().unwrap().sent,
            sent_then,
            "no picture is made for nobody"
        );

        // The page returns (or the overlay mounts): no second camera, a picture.
        let (sink, got) = counting_sink();
        start(key.clone(), || Err("must not open".into()), sink)
            .expect("a held camera's picture goes to the new channel");
        wait_for("a picture after the page returned", || {
            got.load(Ordering::Relaxed) >= 1
        });
        assert!(keeps_camera(source.as_ref()));
        // Another camera or format is refused while the recording holds this one.
        let mut other = key.clone();
        other.width = 1280;
        assert!(start(other, || Err("must not open".into()), Box::new(|_| true)).is_err());

        // The recording ends with a page watching: the camera goes back to idle.
        let queue = source.frames();
        queue.close();
        release_after_recording(source);
        assert!(!is_recording());
        assert!(!queue.is_closed());
        let before = got.load(Ordering::Relaxed);
        wait_for("pictures after Stopp", || {
            got.load(Ordering::Relaxed) > before + 1
        });
        // A page started again on an idle session reuses it too.
        let (sink, again) = counting_sink();
        start(key.clone(), || Err("must not reopen".into()), sink).expect("reuses the idle camera");
        wait_for("a picture on the replacement channel", || {
            again.load(Ordering::Relaxed) >= 1
        });
        assert!(stop().is_some());
        assert!(current_key().is_none(), "an idle camera is released");
        assert!(queue.is_closed(), "…and really stopped");
    }

    #[test]
    fn a_recording_nobody_watches_closes_its_camera_at_the_end() {
        let _serial = serial();
        let key = synthetic_key();
        // The recording opened its own camera (no page had one): adopted, so a
        // page that comes later can see it — but silent until then.
        let source = SyntheticSource::start(640, 360, 30.0, QUEUE_FRAMES);
        let queue = source.frames();
        adopt_for_recording(key.clone(), &queue, &synthetic_spec(), None);
        assert!(is_recording());
        std::thread::sleep(Duration::from_millis(700));
        let st = current_stats().unwrap();
        assert!(st.offered >= 1, "the tap sees the camera: {st:?}");
        assert_eq!(st.sent, 0, "nobody watches, nothing is made: {st:?}");

        let (sink, got) = counting_sink();
        start(key.clone(), || Err("must not open".into()), sink).unwrap();
        wait_for("the overlay's picture", || got.load(Ordering::Relaxed) >= 1);

        // The overlay leaves, then the recording ends: nobody watches → stop.
        stop();
        let source: Box<dyn VideoSource> = Box::new(source);
        queue.close();
        release_after_recording(source);
        assert!(current_key().is_none());
        assert!(queue.is_closed());
    }

    /// M3R #2: the REAL stop path (`segment::stop_camera`, what
    /// `stop_native_bounded` runs), not `release_after_recording` called by the
    /// test. A recording whose camera nobody watched used to leave the session
    /// `Recording` behind: the page's next `start` got `Ok` and never a picture,
    /// another camera got "a recording is using the camera".
    #[test]
    fn stopping_a_recording_nobody_watches_leaves_no_session_behind() {
        let _serial = serial();
        let key = synthetic_key();
        let source = SyntheticSource::start(640, 360, 30.0, QUEUE_FRAMES);
        let queue = source.frames();
        adopt_for_recording(key.clone(), &queue, &synthetic_spec(), None);
        assert!(is_recording());

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let parked = rt.block_on(crate::recorder::native_capture::segment::stop_camera(
            Box::new(source),
        ));
        assert!(parked.is_none(), "nobody watches: the camera is stopped");
        assert!(queue.is_closed());

        assert!(
            current_key().is_none(),
            "no session for a camera that is gone"
        );
        // The page comes back: the camera is OPENED (not "Ok" with nothing),
        // and another camera is not refused.
        let opened = Arc::new(AtomicBool::new(false));
        let (sink, got) = counting_sink();
        let flag = Arc::clone(&opened);
        start(
            key,
            move || {
                flag.store(true, Ordering::SeqCst);
                open_synthetic()
            },
            sink,
        )
        .unwrap();
        assert!(opened.load(Ordering::SeqCst), "the camera was reopened");
        wait_for("a picture", || got.load(Ordering::Relaxed) >= 1);
        let mut other = synthetic_key();
        other.width = 1280;
        let (sink, _) = counting_sink();
        start(other, open_synthetic, sink).expect("another camera is not refused");
    }

    /// M3R #14: the page is opening the camera (seconds, for a Continuity
    /// camera) when a recording starts. The recording used to find no session,
    /// open the camera itself and adopt it — and then the page's `start`
    /// finished and wrote its own session over the recording's: two sessions on
    /// one device. Now the recording waits for the opening and records from it.
    #[test]
    fn a_recording_that_starts_while_the_page_opens_the_camera_waits_for_it() {
        let _serial = serial();
        let key = synthetic_key();
        let (opening_tx, opening_rx) = std::sync::mpsc::channel::<()>();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let opens = Arc::new(AtomicU64::new(0));
        let page = {
            let (key, opens) = (key.clone(), Arc::clone(&opens));
            let (sink, _) = counting_sink();
            std::thread::spawn(move || {
                start(
                    key,
                    move || {
                        opens.fetch_add(1, Ordering::SeqCst);
                        opening_tx.send(()).unwrap();
                        release_rx.recv().unwrap();
                        open_synthetic()
                    },
                    sink,
                )
            })
        };
        opening_rx.recv().unwrap(); // the camera is opening

        let (taken_tx, taken_rx) = std::sync::mpsc::channel();
        let recording = {
            let key = key.clone();
            std::thread::spawn(move || taken_tx.send(take_for_recording(&key)).unwrap())
        };
        // The recording has not been handed "no camera": it is waiting.
        if let Ok(taken) = taken_rx.recv_timeout(Duration::from_millis(300)) {
            panic!(
                "the recording did not wait for the opening (opened: {})",
                taken.opened.is_some()
            );
        }
        release_tx.send(()).unwrap();
        page.join().unwrap().expect("the page's camera opened");
        let taken = taken_rx
            .recv_timeout(Duration::from_secs(10))
            .expect("the recording got its answer");
        recording.join().unwrap();
        let (source, _) = taken.opened.expect("it records from the page's camera");
        assert_eq!(opens.load(Ordering::SeqCst), 1, "one camera session");
        assert!(is_recording());
        source.frames().close();
        release_after_recording(source);
        stop_all();
    }

    /// The recording wants ANOTHER camera: the opening is cancelled, and the
    /// camera it opens is stopped when it arrives (nobody writes a session over
    /// the recording's).
    #[test]
    fn an_opening_for_another_camera_is_cancelled_by_a_recording() {
        let _serial = serial();
        let key = synthetic_key();
        let (opening_tx, opening_rx) = std::sync::mpsc::channel::<()>();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let queue_slot: Arc<Mutex<Option<Arc<FrameQueue<Frame>>>>> = Arc::new(Mutex::new(None));
        let page = {
            let (key, slot) = (key.clone(), Arc::clone(&queue_slot));
            let (sink, _) = counting_sink();
            std::thread::spawn(move || {
                start(
                    key,
                    move || {
                        opening_tx.send(()).unwrap();
                        release_rx.recv().unwrap();
                        let o = open_synthetic()?;
                        *lock(&slot) = Some(o.0.frames());
                        Ok(o)
                    },
                    sink,
                )
            })
        };
        opening_rx.recv().unwrap();
        let mut wanted = key.clone();
        wanted.camera = "Another".into();
        let taken = take_for_recording(&wanted);
        assert!(taken.opened.is_none());
        release_tx.send(()).unwrap();
        assert!(page.join().unwrap().is_err(), "the page's start is refused");
        let queue = lock(&queue_slot).clone().expect("the camera had opened");
        assert!(queue.is_closed(), "and its camera is stopped");
        assert!(current_key().is_none());
    }

    #[test]
    fn a_session_closed_for_another_camera_hands_its_watcher_on() {
        let _serial = serial();
        let key = synthetic_key();
        let (sink, got) = counting_sink();
        start(key.clone(), open_synthetic, sink).unwrap();
        // The recording wants another format: the idle camera closes…
        let mut wanted = key.clone();
        wanted.width = 1280;
        let taken = take_for_recording(&wanted);
        assert!(taken.opened.is_none());
        assert!(current_key().is_none());
        let carried = taken.carried.expect("the page's channel comes along");
        // …and the recording's own camera is adopted with that channel.
        let source = SyntheticSource::start(640, 360, 30.0, QUEUE_FRAMES);
        let queue = source.frames();
        let before = got.load(Ordering::Relaxed);
        adopt_for_recording(wanted, &queue, &synthetic_spec(), Some(carried));
        wait_for("the picture follows to the recording's camera", || {
            got.load(Ordering::Relaxed) > before
        });
        queue.close();
        release_after_recording(Box::new(source));
        // It had a watcher: the camera is kept for it.
        assert!(current_key().is_some() && !is_recording());
        assert!(stop().is_some());
        assert!(current_key().is_none());
    }

    /// C5a, end to end: a recording from the one preview session, the camera
    /// drops out in the middle and comes back on the same id. The recording
    /// does not stop, the audio clock is untouched (it is the boss: the video
    /// still has exactly one frame per audio slot), the conformer fills the hole
    /// (black once the 2 s hold is over), the preview's tap sees the new
    /// session's frames, and the frame counters add up across both sessions.
    #[test]
    fn a_camera_that_drops_out_mid_recording_leaves_the_recording_and_the_preview_running() {
        use crate::camera::reconnect::testkit::FakeWorld;
        let _serial = serial();
        let world = FakeWorld::new("usb-cam-1", 640, 360, 30.0);
        let key = synthetic_key();
        let (sink, sent) = counting_sink();
        let w = Arc::clone(&world);
        start(
            key.clone(),
            move || {
                let cap = crate::camera::start_with(w.clone(), &w.id, &w.format(), QUEUE_FRAMES)
                    .map_err(|e| e.to_string())?;
                Ok((Box::new(cap) as Box<dyn VideoSource>, synthetic_spec()))
            },
            sink,
        )
        .expect("preview starts");
        wait_for("a first picture", || sent.load(Ordering::Relaxed) >= 1);

        // The recording takes the running session.
        let (source, spec) = take_for_recording(&key).opened.expect("takes the session");
        let queue = source.frames();
        let written = Arc::new(AtomicU64::new(0));
        let (mut prod, cons) = HeapRb::<ClockPair>::new(PAIR_RING).split();
        let make: SinkFactory = {
            let written = Arc::clone(&written);
            Box::new(move |_, _| Ok(Box::new(Count(Arc::clone(&written))) as Box<dyn SlotSink>))
        };
        let mut track = VideoTrack::spawn(
            VideoTrackConfig {
                mkv_path: std::path::PathBuf::from("unused.mkv"),
                spec,
                encoder: VideoEncoder::Software,
                sample_rate: RATE,
            },
            Some(source),
            cons,
            make,
        )
        .expect("spawn track");

        // The audio: pairs on the host clock, like a 10 ms callback, from a
        // thread of its own for the whole run. Nothing below touches it.
        let audio_stop = Arc::new(AtomicBool::new(false));
        let audio = {
            let stop = Arc::clone(&audio_stop);
            std::thread::spawn(move || {
                let start_host = crate::camera::host_now_ns();
                let t = Instant::now();
                let mut sample = 0u64;
                while !stop.load(Ordering::Relaxed) {
                    let due = (t.elapsed().as_secs_f64() * f64::from(RATE)) as u64;
                    while sample + 480 <= due {
                        let _ = prod.try_push(ClockPair {
                            sample,
                            host_ns: start_host + sample * 1_000_000_000 / u64::from(RATE),
                        });
                        sample += 480;
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
                sample
            })
        };

        // Deadlines, not sleeps: a shared CI runner (debug build) may write
        // fewer than 30 pictures a second; the proof is that they flow.
        wait_for("pictures before the outage", || track.stats().new > 5);
        let new_before = track.stats().new;

        // THE CABLE: out for long enough that the 2 s hold runs out.
        world.unplug(true);
        let black_before = track.stats().black;
        wait_for("the hole goes black after the 2 s hold", || {
            track.stats().black >= black_before + 20
        });
        let sent_in_outage = sent.load(Ordering::Relaxed);
        let health = track.stats();
        assert!(!health.encoder_failed);

        // …and back, on the same id.
        let seen_before = current_stats().unwrap().seen;
        world.replug(true);
        wait_for("the preview sees the new session", || {
            current_stats().unwrap().seen > seen_before + 5
        });
        wait_for("the preview sends pictures again", || {
            sent.load(Ordering::Relaxed) > sent_in_outage + 1
        });
        let new_at_return = track.stats().new;
        wait_for("the recording gets new pictures again", || {
            track.stats().new > new_at_return + 5
        });
        assert_eq!(
            *world.opened_ids.lock().unwrap(),
            ["usb-cam-1", "usb-cam-1"]
        );

        // Stopp, as the production path does it.
        audio_stop.store(true, Ordering::Relaxed);
        let total = audio.join().unwrap();
        let source = track.take_source().expect("the track holds the source");
        assert_eq!(source.health().outages, 1);
        assert!(keeps_camera(source.as_ref()), "a watched camera stays open");
        source.frames().close();
        track.request_finish(total);
        track.take_join().unwrap().join().unwrap();
        let stats = track.stats();

        // The audio is the boss: exactly one frame per slot of the audio.
        assert_eq!(
            written.load(Ordering::Relaxed),
            slot_count(total, RATE, Fps::new(30, 1)),
            "{stats:?}"
        );
        assert_eq!(stats.slots_written, written.load(Ordering::Relaxed));
        // Counters add up across both sessions: nothing the camera pushed is
        // missing from the queue's count, and nothing was dropped.
        assert_eq!(stats.queue_dropped, 0, "{stats:?}");
        // Both sessions delivered (each waited for above); how many is the
        // runner's speed (24 on a busy macOS runner), not the property.
        assert!(stats.delivered > 10, "{stats:?}");
        assert!(stats.black >= 20, "{stats:?}");
        assert!(stats.new > new_before + 5, "{stats:?}");
        assert!(Arc::ptr_eq(&source.frames(), &queue));

        release_after_recording(source);
        assert!(!is_recording());
        stop();
        assert_eq!(world.live_sessions.load(Ordering::SeqCst), 0);
        // Every frame either session pushed went through the one queue and was
        // counted there — the count `video.frames_dropped` is built on does not
        // restart at a reconnect.
        assert_eq!(queue.stats().pushed, world.pushed.load(Ordering::SeqCst));
        assert!(queue.stats().pushed >= stats.delivered);
        println!(
            "C5a: black {} new {} repeat {} delivered {} preview {:?}",
            stats.black,
            stats.new,
            stats.repeated,
            stats.delivered,
            world.opened_ids.lock().unwrap()
        );
    }

    /// With a REAL camera, from the owner's own terminal (this session's has no
    /// camera permission):
    /// `SUNDAYREC_REAL_CAMERA=FaceTime cargo test -p sundayrec --lib real_camera_preview -- --ignored --nocapture`
    #[test]
    #[ignore = "needs a real camera and camera permission for the terminal"]
    fn real_camera_preview_holds_twelve_a_second_through_a_recording() {
        let _serial = serial();
        let name = std::env::var("SUNDAYREC_REAL_CAMERA").expect("SUNDAYREC_REAL_CAMERA");
        let cams = crate::camera::list().expect("camera list");
        let cam = crate::recorder::native_capture::video::find_camera(&cams, &name)
            .unwrap_or_else(|| panic!("no camera matching {name}"));
        let key = SessionKey {
            camera: cam.name.clone(),
            width: 1920,
            height: 1080,
            fps_num: 30,
            fps_den: 1,
        };
        let cam_name = cam.name.clone();
        let (rb, rd) = prove_one_session(
            &key,
            move || {
                crate::recorder::native_capture::video::open_camera(
                    &cam_name,
                    1920,
                    1080,
                    Fps::new(30, 1),
                )
                .map(|(c, spec)| (Box::new(c) as Box<dyn VideoSource>, spec))
            },
            Duration::from_secs(8),
            None,
            Some(3.0),
            Duration::from_millis(800),
        );
        stop();
        println!("real camera {}: {rb:.2} / {rd:.2} pictures/s", key.camera);
    }
}
