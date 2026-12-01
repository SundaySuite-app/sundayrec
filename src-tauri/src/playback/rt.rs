//! The audio callback: what runs on the sound card's real-time thread (B5a).
//!
//! [`RtRenderer::render`] is the WHOLE of what the callback does. It reads two lock-free SPSC
//! rings ([`ringbuf`]: atomics only, no lock, no allocation on push or pop) and a handful of
//! atomics in [`Shared`], and writes the device buffer. Everything that could allocate, lock or
//! take time (ffmpeg, the cut plan, the chain, the resampler) has already happened in the
//! producer thread, BEFORE the ring: the ring carries finished, device-rate, device-channel
//! samples.
//!
//! ## The two rings
//!
//! * `data` — interleaved `f32` samples in the device's layout;
//! * `marks` — [`Marker`]s: where in the `data` stream a generation (one start or seek) begins,
//!   and where it ends. A marker is pushed BEFORE the data it points into, so a callback that
//!   sees a sample of a new generation also sees its marker (both rings publish with release
//!   and observe with acquire). That is the rule [`RtRenderer::flush_step`] leans on: take the
//!   `data` fill level FIRST, then look at the markers, and never discard more than that level.
//!
//! ## The clock
//!
//! The sound card is the clock. Every frame the device takes is counted (`device_frames`);
//! every frame of programme it is handed moves the published position (`position_bits`). Nobody
//! else moves the position: the reporter thread only READS it, so a stalled device is a stalled
//! playhead, never one that runs on by wall time.
//!
//! ## Layers: Før and Etter (B5b)
//!
//! A frame in the ring can carry two layers: the programme as it is (`dry`, «Før») and the
//! programme through the chain (`wet`, «Etter»), time-aligned by the producer. The callback
//! mixes them with a gain it keeps itself: `mix` glides toward the target the control side
//! publishes ([`Shared::wet_target`]) over [`MIX_FADE_SEC`], with a smoothstep curve whose two
//! gains always sum to one (the two layers are the same signal, so equal gain, not equal power,
//! is the right crossfade: no dip and no bump). The switch is therefore heard within
//! [`MIX_FADE_SEC`], whatever is in the ring, and costs the callback one multiply-add per
//! sample. While the output is silent (paused, between generations) the mix snaps to the target
//! so a resume does not start with a glide nobody asked for.
//!
//! ## Fades
//!
//! Start, resume, pause and seek are click-free by a [`FADE_SEC`] raised-sine ramp on the
//! callback's own gain: a seek fades the old audio out (consuming it), discards what is left of
//! the old generation, waits until [`PRIME_SEC`] of the new one is buffered (so the first block
//! after a seek is not an underrun), and fades it in. A pause fades out and then holds: nothing
//! is consumed while paused. After an underrun the gain restarts from zero, so the audio that
//! comes back fades in instead of stepping in.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use ringbuf::HeapCons;
use ringbuf::traits::{Consumer, Observer};

/// Length of the start/stop/seek fade, seconds.
pub const FADE_SEC: f64 = 0.008;
/// Audio buffered before a (re)start is allowed to begin, seconds.
pub const PRIME_SEC: f64 = 0.100;
/// Length of the Før/Etter crossfade, seconds. Short enough to be «now», long enough that the
/// step between two different signals is not a click.
pub const MIX_FADE_SEC: f64 = 0.020;
/// The ceiling of the live peak limiter on «Etter», linear: −1 dBFS, where the export's limiter
/// sits. The baked chain is limited at it already; the live offset can push past it, and this
/// keeps the preview from hard-clipping where the export would limit.
pub const LIVE_CEILING: f32 = 0.891_250_9;
/// Attack of the live limiter (gain reduction follows an over within this), seconds.
pub const LIVE_LIMIT_ATTACK_SEC: f64 = 0.000_3;
/// Release of the live limiter, seconds.
pub const LIVE_LIMIT_RELEASE_SEC: f64 = 0.075;
/// Most frames the callback mixes per pass (the scratch it owns for a two-layer ring).
pub const MAX_MIX_FRAMES: usize = 4096;

/// One frame of the live limiter: moves `lim` (the gain, ≤ 1) so a frame whose largest sample
/// is `peak` stays under [`LIVE_CEILING`]. Fast attack, smooth release; no allocation, no lock.
#[inline]
fn limit_step(lim: &mut f32, peak: f32, attack: f32, release: f32) -> f32 {
    let want = if peak > LIVE_CEILING {
        LIVE_CEILING / peak
    } else {
        1.0
    };
    let coef = if want < *lim { attack } else { release };
    *lim += (want - *lim) * coef;
    if (1.0 - *lim) < 1e-6 {
        *lim = 1.0;
    }
    *lim
}

/// What a marker says about the `data` stream at frame `at` (counted from the first frame ever
/// pushed into the ring).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkKind {
    /// Generation `gen` starts here, at this programme frame (source sample rate).
    Start { program_frame: u64 },
    /// Generation `gen` ends here: the programme is over.
    End,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Marker {
    pub r#gen: u64,
    pub at: u64,
    pub kind: MarkKind,
}

/// The atomics the control side, the producer, the reporter and the callback share.
#[derive(Debug, Default)]
pub struct Shared {
    /// Bumped by every start/seek; the callback follows it.
    pub requested_gen: AtomicU64,
    pub paused: AtomicBool,
    /// Frames the device has asked for (silence included): the clock.
    pub device_frames: AtomicU64,
    /// The programme position just handed to the device, seconds, as `f64::to_bits`.
    pub position_bits: AtomicU64,
    /// The generation the position belongs to (0 = none yet).
    pub playing_gen: AtomicU64,
    /// The generation that has reached its end (0 = none).
    pub ended_gen: AtomicU64,
    /// Callbacks that wanted programme and found the ring empty.
    pub underruns: AtomicU64,
    /// Device-reported glitches (cpal `Xrun` through the error callback).
    pub xruns: AtomicU64,
    /// The device hit a fault other than an xrun (unplugged, …).
    pub device_failed: AtomicBool,
    /// The callback's gain is zero and it is not consuming (safe to tear down).
    pub silent: AtomicBool,
    /// Producer work, for the real-time margin: wall nanoseconds spent, programme frames made.
    pub work_ns: AtomicU64,
    pub work_frames: AtomicU64,
    /// The generation whose last sample the producer has pushed (0 = none).
    pub produced_gen: AtomicU64,
    /// Which layer the ear gets: `f32::to_bits` of 0.0 («Før», the programme as it is) … 1.0
    /// («Etter», through the chain). Only read when the ring has two layers.
    pub wet_target: AtomicU32,
    /// A live level offset in dB on the «Etter» layer (the whole signal for a one-layer ring):
    /// `f32::to_bits` of the dB value, 0.0 (= bits 0, the `Default`) = unity. The callback
    /// glides to it ([`GAIN_SMOOTH_SEC`]), so a slider can move it with no re-render and no
    /// zipper noise. Read it with [`gain_db`](Self::gain_db), write it with
    /// [`set_gain_db`](Self::set_gain_db).
    pub gain_db_bits: AtomicU32,
    /// How long the last new chain took to warm up in its helper thread, milliseconds.
    pub warm_ms: AtomicU64,
    /// The loudest output sample per channel (left, right) since the reporter last took it:
    /// `f32::to_bits` of a non-negative magnitude, which orders like the float, so a plain
    /// `fetch_max` keeps the maximum. Measured AFTER gain, limiter and fade: what reaches the
    /// device. The reporter drains them with `swap(0)`.
    pub peak_l_bits: AtomicU32,
    pub peak_r_bits: AtomicU32,
    /// Clip events on the output since the ring was made: runs of frames with a sample at or
    /// above [`CLIP_LEVEL`], counted once per run.
    pub clips: AtomicU64,
}

/// An output sample at or above this magnitude counts as clipping (−0.009 dBFS).
pub const CLIP_LEVEL: f32 = 0.999;

/// Peak tracking over one block, kept on the callback's stack: `(left, right, clip events)`.
/// `in_clip` carries a clipping run across blocks so one long overload counts once.
#[inline]
fn block_peaks(block: &[f32], ch: usize, in_clip: &mut bool) -> (f32, f32, u64) {
    let (mut pl, mut pr, mut clips) = (0.0f32, 0.0f32, 0u64);
    for frame in block.chunks_exact(ch) {
        let l = frame[0].abs();
        let r = if ch > 1 { frame[1].abs() } else { l };
        pl = pl.max(l);
        pr = pr.max(r);
        let hot = l >= CLIP_LEVEL || r >= CLIP_LEVEL;
        if hot && !*in_clip {
            clips += 1;
        }
        *in_clip = hot;
    }
    (pl, pr, clips)
}

/// Largest live offset either way, dB.
pub const GAIN_DB_LIMIT: f32 = 24.0;
/// Time constant of the callback's glide to a new live gain, seconds.
pub const GAIN_SMOOTH_SEC: f64 = 0.010;

impl Shared {
    /// Set the live level offset, dB (clamped to ±[`GAIN_DB_LIMIT`]; non-finite = 0).
    pub fn set_gain_db(&self, db: f32) {
        let db = if db.is_finite() { db } else { 0.0 };
        self.gain_db_bits.store(
            db.clamp(-GAIN_DB_LIMIT, GAIN_DB_LIMIT).to_bits(),
            Ordering::Release,
        );
    }

    /// The live level offset now asked for, dB.
    pub fn gain_db(&self) -> f32 {
        f32::from_bits(self.gain_db_bits.load(Ordering::Acquire))
    }

    pub fn position_secs(&self) -> f64 {
        f64::from_bits(self.position_bits.load(Ordering::Acquire))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    /// Waiting for the requested generation's start (and its prime).
    Flushing,
    Playing,
    /// The generation reached its end marker.
    Ended,
}

/// The callback's state. Built (and its fade table allocated) off the audio thread; after that,
/// [`render`](Self::render) allocates nothing and waits for nothing.
pub struct RtRenderer {
    data: HeapCons<f32>,
    marks: HeapCons<Marker>,
    shared: Arc<Shared>,
    channels: usize,
    device_rate: f64,
    source_rate: f64,
    /// Device frames popped from `data` (played or discarded), since the ring was made.
    consumed: u64,
    state: State,
    r#gen: u64,
    start: Marker,
    /// The start marker of the generation being flushed to, once seen.
    pending: Option<Marker>,
    end_at: Option<u64>,
    /// Position on the fade, `0..=fade_len`; the gain is `fade[ramp]`.
    ramp: usize,
    fade: Vec<f32>,
    prime: usize,
    /// Layers per frame in the ring: 1 = the finished signal, 2 = `[dry | wet]`.
    layers: usize,
    /// Where the Før/Etter mix stands, 0.0 (all dry) … 1.0 (all wet).
    mix: f32,
    mix_step: f32,
    /// The live gain the callback is at (linear), gliding to [`Shared::gain_db_bits`].
    gain: f32,
    /// One-pole coefficient per frame of that glide.
    gain_coef: f32,
    /// The live peak limiter's gain (1.0 = no reduction) and its per-frame coefficients.
    lim: f32,
    lim_attack: f32,
    lim_release: f32,
    /// Two-layer frames popped from the ring, before they are mixed. Allocated once.
    scratch: Vec<f32>,
    /// The last frame handed to the device was clipping (see [`block_peaks`]).
    in_clip: bool,
}

impl RtRenderer {
    /// `channels` and `device_rate` describe the device; `source_rate` is the programme's rate
    /// (the [`MarkKind::Start`] frames are counted in it).
    pub fn new(
        data: HeapCons<f32>,
        marks: HeapCons<Marker>,
        shared: Arc<Shared>,
        channels: usize,
        device_rate: u32,
        source_rate: u32,
    ) -> Self {
        Self::with_layers(data, marks, shared, channels, device_rate, source_rate, 1)
    }

    /// [`Self::new`] for a ring whose frames carry `layers` (1 or 2) layers of `channels`
    /// channels each. With two, the callback mixes Før and Etter ([`Shared::wet_target`]).
    pub fn with_layers(
        data: HeapCons<f32>,
        marks: HeapCons<Marker>,
        shared: Arc<Shared>,
        channels: usize,
        device_rate: u32,
        source_rate: u32,
        layers: usize,
    ) -> Self {
        let layers = layers.clamp(1, 2);
        let fade_len = ((FADE_SEC * f64::from(device_rate)).round() as usize).max(1);
        let fade = (0..=fade_len)
            .map(|i| {
                let s = (std::f64::consts::FRAC_PI_2 * i as f64 / fade_len as f64).sin();
                (s * s) as f32
            })
            .collect();
        shared.silent.store(true, Ordering::Release);
        let shared_target = shared.wet_target.load(Ordering::Relaxed);
        Self {
            data,
            marks,
            shared,
            channels: channels.max(1),
            device_rate: f64::from(device_rate.max(1)),
            source_rate: f64::from(source_rate.max(1)),
            consumed: 0,
            state: State::Flushing,
            r#gen: 0,
            start: Marker {
                r#gen: 0,
                at: 0,
                kind: MarkKind::Start { program_frame: 0 },
            },
            pending: None,
            end_at: None,
            ramp: 0,
            fade,
            prime: ((PRIME_SEC * f64::from(device_rate)).round() as usize).max(1),
            layers,
            mix: f32::from_bits(shared_target),
            mix_step: (1.0 / (MIX_FADE_SEC * f64::from(device_rate.max(1)))) as f32,
            gain: 1.0,
            gain_coef: (1.0 - (-1.0 / (GAIN_SMOOTH_SEC * f64::from(device_rate.max(1)))).exp())
                as f32,
            lim: 1.0,
            lim_attack: (1.0
                - (-1.0 / (LIVE_LIMIT_ATTACK_SEC * f64::from(device_rate.max(1)))).exp())
                as f32,
            lim_release: (1.0
                - (-1.0 / (LIVE_LIMIT_RELEASE_SEC * f64::from(device_rate.max(1)))).exp())
                as f32,
            scratch: if layers == 2 {
                vec![0.0; MAX_MIX_FRAMES * channels.max(1) * 2]
            } else {
                Vec::new()
            },
            in_clip: false,
        }
    }

    pub fn channels(&self) -> usize {
        self.channels
    }

    /// Frames waiting in the ring (for tests and diagnosis; not used by the callback).
    pub fn buffered_frames(&self) -> usize {
        self.data.occupied_len() / (self.channels * self.layers)
    }

    /// Where the Før/Etter mix stands now, 0.0 … 1.0 (for tests and diagnosis).
    pub fn mix(&self) -> f32 {
        self.mix
    }

    // RT-BEGIN — everything from here to RT-END runs on the audio thread. The ratchet test
    // `rt_section_has_no_allocation_or_lock` holds it to: no allocation, no lock, no I/O.

    /// Fill `out` (interleaved, [`Self::channels`] wide) with the next audio. The callback.
    pub fn render(&mut self, out: &mut [f32]) {
        let ch = self.channels;
        let frames = out.len() / ch;
        self.shared
            .device_frames
            .fetch_add(frames as u64, Ordering::Relaxed);
        let want = self.shared.requested_gen.load(Ordering::Acquire);
        let paused = self.shared.paused.load(Ordering::Acquire);
        let target = f32::from_bits(self.shared.wet_target.load(Ordering::Relaxed)).clamp(0.0, 1.0);
        // Nobody hears a glide while the output is silent: start from the target.
        let gain_target = 10f32.powf(
            f32::from_bits(self.shared.gain_db_bits.load(Ordering::Relaxed))
                .clamp(-GAIN_DB_LIMIT, GAIN_DB_LIMIT)
                / 20.0,
        );
        if self.state != State::Playing || self.ramp == 0 {
            self.mix = target;
            self.gain = gain_target;
        }
        let mut i = 0;
        let mut underran = false;
        while i < frames {
            match self.state {
                State::Flushing => {
                    if want == 0 || !self.flush_step(want) {
                        out[i * ch..frames * ch].fill(0.0);
                        break;
                    }
                }
                State::Ended => {
                    if want != self.r#gen {
                        self.state = State::Flushing;
                        continue;
                    }
                    out[i * ch..frames * ch].fill(0.0);
                    break;
                }
                State::Playing => {
                    let up = want == self.r#gen && !paused;
                    if !up && self.ramp == 0 {
                        if want != self.r#gen {
                            self.state = State::Flushing;
                            continue;
                        }
                        // Paused: hold, consume nothing.
                        out[i * ch..frames * ch].fill(0.0);
                        break;
                    }
                    self.see_end();
                    let mut n = frames - i;
                    if let Some(end) = self.end_at {
                        let left = (end - self.consumed) as usize;
                        if left == 0 {
                            self.state = State::Ended;
                            self.ramp = 0;
                            self.shared.ended_gen.store(self.r#gen, Ordering::Release);
                            continue;
                        }
                        n = n.min(left);
                    }
                    if !up {
                        n = n.min(self.ramp);
                    }
                    let avail = self.data.occupied_len() / (ch * self.layers);
                    if avail == 0 {
                        underran = true;
                        self.ramp = 0;
                        out[i * ch..frames * ch].fill(0.0);
                        break;
                    }
                    n = n.min(avail);
                    if self.layers == 2 {
                        n = n.min(MAX_MIX_FRAMES);
                    }
                    let dst = &mut out[i * ch..(i + n) * ch];
                    if self.layers == 2 {
                        let got = self.data.pop_slice(&mut self.scratch[..n * ch * 2]);
                        debug_assert_eq!(got, n * ch * 2);
                        let step = self.mix_step;
                        let mut mix = self.mix;
                        let mut gain = self.gain;
                        let coef = self.gain_coef;
                        let (mut lim, la, lr) = (self.lim, self.lim_attack, self.lim_release);
                        for (frame, pair) in dst
                            .chunks_exact_mut(ch)
                            .zip(self.scratch.chunks_exact(ch * 2))
                        {
                            // Glide toward the target; smoothstep keeps the two gains summing to 1.
                            if mix < target {
                                mix = (mix + step).min(target);
                            } else if mix > target {
                                mix = (mix - step).max(target);
                            }
                            let wet = mix * mix * (3.0 - 2.0 * mix);
                            let dry = 1.0 - wet;
                            // The live level glides to its target (one pole, snapped when
                            // close), and acts on the processed layer only: «Før» stays as it was
                            // recorded.
                            gain += (gain_target - gain) * coef;
                            if (gain_target - gain).abs() < 1e-5 {
                                gain = gain_target;
                            }
                            // The processed layer, at the live level, under the ceiling (the
                            // export limits there; a boost must not hard-clip instead).
                            let peak = pair[ch..]
                                .iter()
                                .fold(0.0f32, |m, v| m.max((v * gain).abs()));
                            let wl = gain * limit_step(&mut lim, peak, la, lr);
                            for (c, s) in frame.iter_mut().enumerate() {
                                let w = (pair[ch + c] * wl).clamp(-LIVE_CEILING, LIVE_CEILING);
                                *s = pair[c] * dry + w * wet;
                            }
                        }
                        self.mix = mix;
                        self.gain = gain;
                        self.lim = lim;
                    } else {
                        let got = self.data.pop_slice(dst);
                        debug_assert_eq!(got, dst.len());
                        // One layer = the finished signal: the live level acts on all of it.
                        if self.gain != 1.0 || gain_target != 1.0 {
                            let (mut gain, coef) = (self.gain, self.gain_coef);
                            let (mut lim, la, lr) = (self.lim, self.lim_attack, self.lim_release);
                            for frame in dst.chunks_exact_mut(ch) {
                                gain += (gain_target - gain) * coef;
                                if (gain_target - gain).abs() < 1e-5 {
                                    gain = gain_target;
                                }
                                let peak =
                                    frame.iter().fold(0.0f32, |m, v| m.max((v * gain).abs()));
                                let wl = gain * limit_step(&mut lim, peak, la, lr);
                                for s in frame {
                                    *s = (*s * wl).clamp(-LIVE_CEILING, LIVE_CEILING);
                                }
                            }
                            self.gain = gain;
                            self.lim = lim;
                        } else {
                            self.lim = 1.0;
                        }
                    }
                    for frame in dst.chunks_exact_mut(ch) {
                        if up {
                            if self.ramp < self.fade.len() - 1 {
                                self.ramp += 1;
                            }
                        } else {
                            self.ramp -= 1;
                        }
                        let g = self.fade[self.ramp];
                        for s in frame {
                            *s *= g;
                        }
                    }
                    let (pl, pr, clips) =
                        block_peaks(&out[i * ch..(i + n) * ch], ch, &mut self.in_clip);
                    self.shared
                        .peak_l_bits
                        .fetch_max(pl.to_bits(), Ordering::Relaxed);
                    self.shared
                        .peak_r_bits
                        .fetch_max(pr.to_bits(), Ordering::Relaxed);
                    if clips > 0 {
                        self.shared.clips.fetch_add(clips, Ordering::Relaxed);
                    }
                    self.consumed += n as u64;
                    i += n;
                    self.publish_position();
                }
            }
        }
        if underran {
            self.shared.underruns.fetch_add(1, Ordering::Relaxed);
        }
        let silent = self.state != State::Playing || self.ramp == 0;
        self.shared.silent.store(silent, Ordering::Release);
    }

    /// Discard what belongs to older generations and look for `want`'s start. `true` once the
    /// start is reached and enough of the new generation is buffered (or it ends before that).
    fn flush_step(&mut self, want: u64) -> bool {
        let ch = self.channels * self.layers;
        // FIRST the fill level: everything counted here was pushed before any marker we have not
        // seen yet, so it is safe to discard up to the matching start. (`ch` is the frame's
        // width in samples here, both layers.)
        let avail = self.data.occupied_len() / ch;
        if self.pending.is_some_and(|m| m.r#gen != want) {
            self.pending = None;
        }
        while self.pending.is_none() {
            match self.marks.try_peek().copied() {
                Some(m) if m.r#gen < want => {
                    self.marks.try_pop();
                }
                Some(m) if m.r#gen == want && matches!(m.kind, MarkKind::Start { .. }) => {
                    self.marks.try_pop();
                    self.pending = Some(m);
                }
                _ => break,
            }
        }
        let Some(start) = self.pending else {
            self.consumed += self.data.skip(avail * ch) as u64 / ch as u64;
            return false;
        };
        if self.consumed < start.at {
            let skip = ((start.at - self.consumed) as usize).min(avail);
            self.consumed += self.data.skip(skip * ch) as u64 / ch as u64;
            if self.consumed < start.at {
                return false;
            }
        }
        // At the start. Begin once primed, or once the generation's end is known (a short tail).
        self.end_at = None;
        self.see_end_of(want);
        let ready = self.data.occupied_len() / ch >= self.prime || self.end_at.is_some();
        if !ready {
            return false;
        }
        self.pending = None;
        self.state = State::Playing;
        self.r#gen = want;
        self.start = start;
        self.ramp = 0;
        // A new generation (start or seek) is a new run: an overload that was cut off by the
        // seek must not swallow the first clip after it.
        self.in_clip = false;
        self.shared.playing_gen.store(want, Ordering::Release);
        self.publish_position();
        true
    }

    fn see_end(&mut self) {
        if self.end_at.is_none() {
            self.see_end_of(self.r#gen);
        }
    }

    fn see_end_of(&mut self, r#gen: u64) {
        if let Some(m) = self.marks.try_peek().copied()
            && m.r#gen == r#gen
            && m.kind == MarkKind::End
        {
            self.marks.try_pop();
            self.end_at = Some(m.at);
        }
    }

    fn publish_position(&self) {
        let MarkKind::Start { program_frame } = self.start.kind else {
            return;
        };
        let secs = program_frame as f64 / self.source_rate
            + (self.consumed - self.start.at) as f64 / self.device_rate;
        self.shared
            .position_bits
            .store(secs.to_bits(), Ordering::Release);
    }

    // RT-END
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use ringbuf::traits::{Producer, Split};
    use ringbuf::{HeapProd, HeapRb};

    pub(crate) const RATE: u32 = 48_000;

    pub(crate) struct Rig {
        pub r: RtRenderer,
        pub data: HeapProd<f32>,
        pub marks: HeapProd<Marker>,
        pub shared: Arc<Shared>,
        pub pushed: u64,
    }

    impl Rig {
        pub fn new(channels: usize) -> Rig {
            Self::with_layers(channels, 1)
        }

        /// A rig whose ring carries `layers` layers per frame (2 = `[dry | wet]`).
        pub fn with_layers(channels: usize, layers: usize) -> Rig {
            let (data, dc) = HeapRb::<f32>::new(RATE as usize * channels * layers).split();
            let (marks, mc) = HeapRb::<Marker>::new(64).split();
            let shared = Arc::new(Shared::default());
            let r = RtRenderer::with_layers(dc, mc, shared.clone(), channels, RATE, RATE, layers);
            Rig {
                r,
                data,
                marks,
                shared,
                pushed: 0,
            }
        }

        /// Start generation `gen` at programme frame `program_frame` (as a seek would).
        pub fn start(&mut self, r#gen: u64, program_frame: u64) {
            self.marks
                .try_push(Marker {
                    r#gen,
                    at: self.pushed,
                    kind: MarkKind::Start { program_frame },
                })
                .unwrap();
            self.shared.requested_gen.store(r#gen, Ordering::Release);
        }

        pub fn push(&mut self, f: impl Fn(u64) -> f32, frames: usize) {
            let ch = self.r.channels();
            for i in 0..frames as u64 {
                let v = f(self.pushed + i);
                for _ in 0..ch {
                    self.data.try_push(v).unwrap();
                }
            }
            self.pushed += frames as u64;
        }

        /// Push `frames` frames of a two-layer ring: `dry(i)` then `wet(i)` in every channel.
        pub fn push2(&mut self, dry: impl Fn(u64) -> f32, wet: impl Fn(u64) -> f32, frames: usize) {
            let ch = self.r.channels();
            for i in 0..frames as u64 {
                let (d, w) = (dry(self.pushed + i), wet(self.pushed + i));
                for _ in 0..ch {
                    self.data.try_push(d).unwrap();
                }
                for _ in 0..ch {
                    self.data.try_push(w).unwrap();
                }
            }
            self.pushed += frames as u64;
        }

        pub fn set_wet(&self, wet: bool) {
            let v: f32 = if wet { 1.0 } else { 0.0 };
            self.shared.wet_target.store(v.to_bits(), Ordering::Release);
        }

        pub fn end(&mut self, r#gen: u64) {
            self.marks
                .try_push(Marker {
                    r#gen,
                    at: self.pushed,
                    kind: MarkKind::End,
                })
                .unwrap();
        }

        /// Run the callback over `frames` frames in blocks of 512; channel 0 back.
        pub fn run(&mut self, frames: usize) -> Vec<f32> {
            let ch = self.r.channels();
            let mut out = Vec::new();
            let mut buf = vec![0.0f32; 512 * ch];
            let mut left = frames;
            while left > 0 {
                let n = left.min(512);
                self.r.render(&mut buf[..n * ch]);
                out.extend(buf[..n * ch].iter().step_by(ch));
                left -= n;
            }
            out
        }
    }

    fn sine(phase: f64) -> impl Fn(u64) -> f32 {
        move |i| {
            (0.5 * (2.0 * std::f64::consts::PI * 440.0 * i as f64 / f64::from(RATE) + phase).sin())
                as f32
        }
    }

    fn worst_step(s: &[f32]) -> f32 {
        s.windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0, f32::max)
    }

    const NATURAL: f32 = 0.5 * 2.0 * std::f32::consts::PI * 440.0 / RATE as f32;

    #[test]
    fn nothing_plays_before_a_start_and_the_start_fades_in() {
        let mut rig = Rig::new(2);
        assert!(rig.run(1000).iter().all(|x| *x == 0.0));
        rig.start(1, 0);
        rig.push(|_| 0.5, 2000); // under the prime: still waiting
        assert!(rig.run(512).iter().all(|x| *x == 0.0));
        rig.push(|_| 0.5, 6000);
        let out = rig.run(1000);
        assert!(
            out[0] < 0.01 && out[0] > 0.0,
            "fades in from silence: {}",
            out[0]
        );
        assert_eq!(out[999], 0.5);
        // The raised-sine fade's steepest step: 0.5 · (π/2) / fade length.
        assert!(worst_step(&out) < 0.5 * 1.6 / (FADE_SEC * f64::from(RATE)) as f32);
    }

    #[test]
    fn a_seek_fades_out_discards_the_old_generation_and_fades_in() {
        let mut rig = Rig::new(2);
        rig.start(1, 0);
        rig.push(sine(0.0), 20_000);
        let a = rig.run(4000);
        // Seek: the old audio still has 16 000 frames in the ring; the new one is a sine 2 rad
        // out of phase, starting at programme frame 96 000 (2 s).
        rig.start(2, 96_000);
        rig.push(sine(2.0), 20_000);
        let b = rig.run(12_000);
        let joined: Vec<f32> = a.iter().chain(&b).copied().collect();
        let worst = worst_step(&joined);
        assert!(
            worst < 1.5 * NATURAL,
            "worst step {worst} vs natural {NATURAL}"
        );
        // The old generation was cut short (fade = 384 frames), not played out.
        assert_eq!(rig.shared.playing_gen.load(Ordering::Acquire), 2);
        let played_new = 12_000 - 384;
        let pos = rig.shared.position_secs();
        assert!(
            (pos - (2.0 + played_new as f64 / f64::from(RATE))).abs() < 1e-9,
            "{pos}"
        );
    }

    #[test]
    fn pause_holds_without_consuming_and_resume_fades_in() {
        let mut rig = Rig::new(1);
        rig.start(1, 0);
        rig.push(sine(0.0), 40_000);
        let a = rig.run(4000);
        rig.shared.paused.store(true, Ordering::Release);
        let p = rig.run(4000);
        let held = rig.shared.position_secs();
        assert!(rig.shared.silent.load(Ordering::Acquire));
        let still = rig.run(4000);
        assert_eq!(
            rig.shared.position_secs(),
            held,
            "nothing consumed while paused"
        );
        assert!(still.iter().all(|x| *x == 0.0));
        rig.shared.paused.store(false, Ordering::Release);
        let b = rig.run(4000);
        for s in [&a, &p, &b] {
            assert!(worst_step(s) < 1.5 * NATURAL);
        }
        assert!(worst_step(&[*p.last().unwrap(), 0.0, b[0]]) < 1.5 * NATURAL);
    }

    #[test]
    fn the_end_marker_ends_and_an_empty_ring_counts_an_underrun() {
        let mut rig = Rig::new(2);
        rig.start(1, 0);
        rig.push(|_| 0.25, 6000);
        let _ = rig.run(6000 + 1000);
        let under = rig.shared.underruns.load(Ordering::Relaxed);
        assert!(under >= 1, "the ring ran dry while playing");
        rig.push(|_| 0.25, 100);
        rig.end(1);
        let out = rig.run(2000);
        assert_eq!(rig.shared.ended_gen.load(Ordering::Acquire), 1);
        assert_eq!(
            rig.shared.underruns.load(Ordering::Relaxed),
            under,
            "the end is not an underrun"
        );
        assert!(out[100..].iter().all(|x| *x == 0.0));
    }

    #[test]
    fn the_device_clock_alone_moves_the_position() {
        let mut rig = Rig::new(2);
        rig.start(1, 48_000); // programme 1.0 s
        rig.push(|_| 0.1, 30_000);
        assert_eq!(
            rig.shared.position_secs(),
            0.0,
            "no device frames, no position"
        );
        let _ = rig.run(4_800);
        assert!((rig.shared.position_secs() - 1.1).abs() < 1e-12);
        std::thread::sleep(std::time::Duration::from_millis(30));
        assert!(
            (rig.shared.position_secs() - 1.1).abs() < 1e-12,
            "wall time does not move it"
        );
        let _ = rig.run(9_600);
        assert!((rig.shared.position_secs() - 1.3).abs() < 1e-12);
        assert_eq!(rig.shared.device_frames.load(Ordering::Relaxed), 14_400);
    }

    /// B5b: with two layers in the ring, «Før»/«Etter» is the callback's own crossfade: the
    /// output is the dry layer, then the wet layer within `MIX_FADE_SEC`, with no step larger
    /// than the signals' own plus the crossfade's slope, and nothing is consumed twice.
    #[test]
    fn the_before_after_switch_is_a_crossfade_in_the_callback() {
        let mut rig = Rig::with_layers(2, 2);
        rig.set_wet(false);
        rig.start(1, 0);
        // dry and wet are different signals, 2 rad apart, so the step between them is the worst case.
        rig.push2(sine(0.0), sine(2.0), 40_000);
        let a = rig.run(8_000);
        // A at the start, after the fade-in: exactly the dry layer.
        let dry_at = |i: usize| sine(0.0)(i as u64);
        assert!(
            (a[7_999] - dry_at(7_999)).abs() < 1e-6,
            "dry before the switch"
        );
        rig.set_wet(true);
        let b = rig.run(4_000);
        let joined: Vec<f32> = a.iter().chain(&b).copied().collect();
        let fade = (MIX_FADE_SEC * f64::from(RATE)).round() as usize;
        // The crossfade's own slope: smoothstep, steepest 1.5/fade, over at most |dry − wet| ≤ 1.
        let allowed = 1.5 * NATURAL + 1.5 / fade as f32;
        assert!(
            worst_step(&joined) < allowed,
            "{} vs {allowed}",
            worst_step(&joined)
        );
        // After `fade` frames the ear has the wet layer exactly.
        let wet_at = |i: usize| sine(2.0)((8_000 + i) as u64);
        for (i, v) in b.iter().enumerate().skip(fade + 2) {
            assert!(
                (v - wet_at(i)).abs() < 1e-6,
                "frame {i} is not the wet layer"
            );
        }
        assert_eq!(rig.r.mix(), 1.0);
        // …and back.
        rig.set_wet(false);
        let c = rig.run(2_000);
        let dry_c = |i: usize| sine(0.0)((12_000 + i) as u64);
        assert!((c[1_999] - dry_c(1_999)).abs() < 1e-6);
        assert_eq!(rig.shared.underruns.load(Ordering::Relaxed), 0);
    }

    /// The two layers are the same signal, so the crossfade sums gains to one: identical layers
    /// stay identical through the switch (a constant-power curve would bulge by 3 dB).
    #[test]
    fn a_switch_between_identical_layers_changes_nothing() {
        let mut rig = Rig::with_layers(1, 2);
        rig.set_wet(false);
        rig.start(1, 0);
        rig.push2(|_| 0.5, |_| 0.5, 30_000);
        let a = rig.run(4_000);
        rig.set_wet(true);
        let b = rig.run(4_000);
        rig.set_wet(false);
        let c = rig.run(4_000);
        for s in [&a[400..], &b[..], &c[..]] {
            assert!(s.iter().all(|x| (x - 0.5).abs() < 1e-6), "no dip, no bump");
        }
    }

    /// A glide nobody hears: while paused (or between generations) the mix snaps to the target,
    /// so the resume does not start with a crossfade through the fade-in.
    #[test]
    fn the_mix_snaps_while_the_output_is_silent() {
        let mut rig = Rig::with_layers(1, 2);
        rig.set_wet(false);
        rig.start(1, 0);
        rig.push2(|_| 0.25, |_| 0.75, 30_000);
        let _ = rig.run(4_000);
        rig.shared.paused.store(true, Ordering::Release);
        let _ = rig.run(2_000);
        rig.set_wet(true);
        let _ = rig.run(512); // silent: snaps
        assert_eq!(rig.r.mix(), 1.0);
        rig.shared.paused.store(false, Ordering::Release);
        let b = rig.run(2_000);
        // The fade-in is the 8 ms gain on the wet layer only: it ends exactly on 0.75.
        assert!((b[1_999] - 0.75).abs() < 1e-6, "{}", b[1_999]);
    }

    /// A seek on a two-layer ring discards both layers of the old generation.
    #[test]
    fn a_seek_on_a_two_layer_ring_keeps_the_frames_whole() {
        let mut rig = Rig::with_layers(2, 2);
        rig.set_wet(true);
        rig.start(1, 0);
        rig.push2(|_| 0.1, |_| 0.2, 20_000);
        let _ = rig.run(4_000);
        rig.start(2, 96_000);
        rig.push2(|_| 0.3, |_| 0.6, 20_000);
        let _ = rig.run(4_000);
        let out = rig.run(4_000);
        assert_eq!(rig.shared.playing_gen.load(Ordering::Acquire), 2);
        // Wet layer of the new generation, whole frames: 0.6, not a half-frame mixture.
        assert!(out.iter().all(|x| (x - 0.6).abs() < 1e-6), "{}", out[0]);
    }

    /// No allocation on the audio thread: the callback is driven through every state (silence,
    /// prime, play, seek fade + flush, pause, resume, underrun, end) with a counting global
    /// allocator armed for this thread. One allocation anywhere in `render` fails it.
    #[test]
    fn render_never_allocates() {
        let mut rig = Rig::new(2);
        let mut buf = vec![0.0f32; 1024];
        let mut drive = |rig: &mut Rig, blocks: usize| -> usize {
            crate::playback::alloc_probe::count(|| {
                for _ in 0..blocks {
                    rig.r.render(&mut buf);
                }
            })
        };
        let mut allocs = drive(&mut rig, 4); // nothing requested
        rig.start(1, 0);
        rig.push(sine(0.0), 20_000);
        allocs += drive(&mut rig, 20); // prime + play
        rig.start(2, 1000);
        rig.push(sine(1.0), 20_000);
        allocs += drive(&mut rig, 20); // fade out, flush 1, prime 2, fade in
        rig.shared.paused.store(true, Ordering::Release);
        allocs += drive(&mut rig, 4);
        rig.shared.paused.store(false, Ordering::Release);
        allocs += drive(&mut rig, 60); // play out, then underrun
        rig.push(sine(0.0), 1000);
        rig.end(2);
        allocs += drive(&mut rig, 6); // end
        assert!(rig.shared.underruns.load(Ordering::Relaxed) > 0);
        assert_eq!(rig.shared.ended_gen.load(Ordering::Acquire), 2);
        // The same states on a two-layer ring, with the Før/Etter switch flipped throughout.
        let mut rig = Rig::with_layers(2, 2);
        rig.start(1, 0);
        rig.push2(sine(0.0), sine(1.0), 30_000);
        allocs += drive(&mut rig, 6);
        for flip in 0..6 {
            rig.set_wet(flip % 2 == 0);
            allocs += drive(&mut rig, 3);
        }
        rig.start(2, 500);
        rig.push2(sine(0.0), sine(1.0), 20_000);
        allocs += drive(&mut rig, 20);
        rig.shared.paused.store(true, Ordering::Release);
        rig.set_wet(false);
        allocs += drive(&mut rig, 4);
        rig.shared.paused.store(false, Ordering::Release);
        allocs += drive(&mut rig, 60);
        assert!(
            crate::playback::alloc_probe::armed_works(),
            "the probe must see allocations"
        );
        assert_eq!(allocs, 0, "the audio callback allocated");
    }

    /// The RT section of this file, read as source: no allocation, no lock, no I/O, no logging.
    /// A ratchet over what the counting allocator cannot see (a lock that happened not to be
    /// contended during the test still waits on the church PC).
    #[test]
    fn rt_section_has_no_allocation_or_lock() {
        let src = include_str!("rt.rs");
        let begin = src.find("// RT-BEGIN").unwrap();
        let end = src.find("// RT-END").unwrap();
        let rt = &src[begin..end];
        let code: String = rt
            .lines()
            .map(|l| l.split("//").next().unwrap_or(""))
            .collect::<Vec<_>>()
            .join("\n");
        for banned in [
            "Mutex",
            "RwLock",
            ".lock(",
            "Condvar",
            "try_lock",
            "Vec::",
            "vec!",
            "Box::",
            "String",
            "format!",
            "to_string",
            "to_vec",
            "collect",
            "tracing::",
            "println!",
            "eprintln!",
            "Arc::new",
            "clone()",
            "sleep",
            "recv",
            "send(",
            "std::fs",
            "std::io",
        ] {
            assert!(!code.contains(banned), "`{banned}` in the audio callback");
        }
    }

    /// The callback never waits for the producer: with the ring empty and the producer gone
    /// quiet, a render returns at once with silence and counts the underrun.
    #[test]
    fn a_stalled_producer_is_silence_not_a_wait() {
        let mut rig = Rig::new(2);
        rig.start(1, 0);
        rig.push(sine(0.0), 5000);
        rig.end(1); // known end, so it starts below the prime
        // Replace: a new generation whose data never comes.
        rig.start(2, 0);
        let t = std::time::Instant::now();
        let out = rig.run(48_000);
        assert!(t.elapsed() < std::time::Duration::from_secs(1));
        assert!(out.iter().skip(400).all(|x| *x == 0.0));
    }
    // ---- the live gain (the editor's trim slider) ----

    /// Unity by default, and the gain acts on «Etter» only: «Før» stays as recorded.
    #[test]
    fn the_live_gain_acts_on_etter_only() {
        let mut rig = Rig::with_layers(1, 2);
        assert_eq!(rig.shared.gain_db(), 0.0, "the default is unity");
        rig.set_wet(false);
        rig.start(1, 0);
        rig.push2(|_| 0.1, |_| 0.2, 30_000);
        let _ = rig.run(4_000);
        rig.shared.set_gain_db(6.0);
        let dry = rig.run(4_000);
        assert!(dry.iter().all(|v| (v - 0.1).abs() < 1e-6), "Før untouched");
        rig.set_wet(true);
        let _ = rig.run(4_000);
        let wet = rig.run(2_000);
        let want = 0.2 * 10f32.powf(6.0 / 20.0);
        assert!((wet[1_999] - want).abs() < 1e-4, "{} vs {want}", wet[1_999]);
    }

    /// A slider move is a glide, not a step: no zipper noise, and it lands exactly.
    #[test]
    fn a_gain_change_is_a_smoothed_ramp() {
        let mut rig = Rig::with_layers(1, 2);
        rig.set_wet(true);
        rig.start(1, 0);
        rig.push2(|_| 0.0, |_| 0.1, 40_000);
        let a = rig.run(4_000);
        rig.shared.set_gain_db(12.0);
        let b = rig.run(6_000);
        let joined: Vec<f32> = a.iter().chain(&b).copied().collect();
        let full_jump = 0.1 * (10f32.powf(12.0 / 20.0) - 1.0);
        assert!(
            worst_step(&joined) < full_jump / 20.0,
            "step {} vs a {full_jump} jump",
            worst_step(&joined)
        );
        let end = 0.1 * 10f32.powf(12.0 / 20.0);
        assert!(
            (b[5_999] - end).abs() < 1e-5,
            "lands on {end}: {}",
            b[5_999]
        );
        // …and back down the same way.
        rig.shared.set_gain_db(0.0);
        let c = rig.run(6_000);
        assert!(worst_step(&c) < full_jump / 20.0);
        assert!((c[5_999] - 0.1).abs() < 1e-5);
        assert_eq!(rig.shared.underruns.load(Ordering::Relaxed), 0);
    }

    /// The offset is clamped to ±24 dB, a boost past full scale is clipped, not wrapped, and
    /// a non-finite value is unity.
    #[test]
    fn the_live_gain_is_clamped_and_clipped() {
        let mut rig = Rig::with_layers(1, 2);
        rig.shared.set_gain_db(100.0);
        assert_eq!(rig.shared.gain_db(), GAIN_DB_LIMIT);
        rig.shared.set_gain_db(-100.0);
        assert_eq!(rig.shared.gain_db(), -GAIN_DB_LIMIT);
        rig.shared.set_gain_db(f32::NAN);
        assert_eq!(rig.shared.gain_db(), 0.0);
        rig.set_wet(true);
        rig.start(1, 0);
        rig.push2(|_| 0.0, |_| 0.5, 20_000);
        rig.shared.set_gain_db(12.0);
        let out = rig.run(10_000);
        assert!(out.iter().all(|v| v.abs() <= 1.0));
        assert!(
            (out[9_999] - LIVE_CEILING).abs() < 1e-4,
            "0.5 × 4 is held at the −1 dBFS ceiling: {}",
            out[9_999]
        );
    }

    /// S1: a boost past the ceiling is limited at −1 dBFS (smoothly), never a hard clip at 0.
    #[test]
    fn a_boost_is_limited_at_the_ceiling_without_zipper() {
        let mut rig = Rig::with_layers(1, 2);
        rig.set_wet(true);
        rig.start(1, 0);
        rig.push2(|_| 0.0, sine(0.0), 40_000);
        let _ = rig.run(4_000);
        rig.shared.set_gain_db(12.0); // 0.5 → peaks of 2.0 without the limiter
        let out = rig.run(30_000);
        assert!(
            out.iter().all(|v| v.abs() <= LIVE_CEILING + 1e-6),
            "no sample above the ceiling"
        );
        // Settled: the limiter holds the peaks at the ceiling, not far below it.
        let settled = &out[15_000..];
        let top = settled.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!(top > 0.8 && top <= LIVE_CEILING + 1e-6, "top {top}");
        // No zipper: once settled the steps are those of a sine of that amplitude (a few ×).
        let natural = LIVE_CEILING * 2.0 * std::f32::consts::PI * 440.0 / RATE as f32;
        assert!(
            worst_step(settled) < natural * 2.5,
            "step {} vs natural {natural}",
            worst_step(settled)
        );
    }

    /// S1: below the ceiling the limiter is unity — the live gain stays exact.
    #[test]
    fn the_limiter_is_unity_below_the_ceiling() {
        let mut rig = Rig::with_layers(1, 2);
        rig.set_wet(true);
        rig.start(1, 0);
        rig.push2(|_| 0.0, sine(0.0), 40_000);
        rig.shared.set_gain_db(-3.0);
        let _ = rig.run(8_000);
        let out = rig.run(4_000);
        let want = 0.5 * 10f32.powf(-3.0 / 20.0);
        let top = out.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!((top - want).abs() < 1e-3, "top {top} vs {want}");
        assert_eq!(rig.r.lim, 1.0);
    }

    /// A one-layer ring (the finished signal) takes the gain on all of it.
    #[test]
    fn the_live_gain_acts_on_a_one_layer_ring() {
        let mut rig = Rig::new(1);
        rig.start(1, 0);
        rig.push(|_| 0.1, 20_000);
        rig.shared.set_gain_db(-6.0);
        let _ = rig.run(8_000);
        let out = rig.run(2_000);
        assert!((out[1_999] - 0.1 * 10f32.powf(-6.0 / 20.0)).abs() < 1e-5);
    }
    /// The meter: peaks are measured on what is handed to the device, per channel, and a run
    /// of hot frames is ONE clip event, however long.
    #[test]
    fn block_peaks_tracks_channels_and_counts_clip_runs() {
        let mut in_clip = false;
        // frames: (0.5, 0.1) (1.0, 0.2) (1.0, 0.0) (0.3, 0.9) (1.0, 1.0)
        let b = [0.5, 0.1, -1.0, 0.2, 1.0, 0.0, 0.3, -0.9, 1.0, -1.0];
        let (l, r, c) = block_peaks(&b, 2, &mut in_clip);
        assert_eq!((l, r), (1.0, 1.0));
        assert_eq!(c, 2, "frames 2-3 are one run, frame 5 another");
        assert!(in_clip, "the run goes on into the next block");
        let (_, _, c) = block_peaks(&[1.0, 1.0, 0.1, 0.1], 2, &mut in_clip);
        assert_eq!(c, 0, "still the same overload");
        let (l, r, c) = block_peaks(&[0.998, 0.5], 2, &mut in_clip);
        assert_eq!(
            (l, r, c),
            (0.998, 0.5, 0),
            "just under the line is not a clip"
        );
        let (l, r, _) = block_peaks(&[0.4], 1, &mut in_clip);
        assert_eq!((l, r), (0.4, 0.4), "mono feeds both bars");
    }

    #[test]
    fn the_callback_publishes_post_gain_peaks() {
        let mut rig = Rig::new(2);
        rig.start(1, 0);
        rig.push(|_| 0.25, 4800);
        rig.end(1);
        rig.shared.set_gain_db(6.0); // 0.25 × 2 ≈ 0.5
        let _ = rig.run(4800);
        let l = f32::from_bits(rig.shared.peak_l_bits.swap(0, Ordering::Relaxed));
        assert!(l > 0.45 && l < 0.55, "peak after gain, got {l}");
        assert_eq!(rig.shared.peak_l_bits.load(Ordering::Relaxed), 0, "drained");
        assert_eq!(rig.shared.clips.load(Ordering::Relaxed), 0);
    }

    /// A seek mid-overload starts a new run: the first clip of the new generation counts.
    #[test]
    fn a_new_generation_starts_a_new_clip_run() {
        let mut rig = Rig::new(2);
        rig.start(1, 0);
        rig.push(|_| 1.0, 12_000);
        let _ = rig.run(6_000);
        let first = rig.shared.clips.load(Ordering::Relaxed);
        assert!(first >= 1, "the overload counted, got {first}");
        rig.start(2, 0);
        rig.push(|_| 1.0, 12_000);
        let _ = rig.run(10_000);
        assert!(
            rig.shared.clips.load(Ordering::Relaxed) > first,
            "the overload after the seek is a run of its own"
        );
    }
}
