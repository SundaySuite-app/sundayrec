//! The sound step's listening, and (B5c) the cut step's playback, on the playback engine.
//!
//! «Før/Etter» used to render a 20-second mp3 through ffmpeg for every choice (the wait the
//! step's «Gjengir …» text was about). Now the engine ([`crate::playback`]) plays the
//! recording itself, on the sound card, with the cuts: the programme as it is (Før) and the
//! programme through the chain (Etter) are both in its ring, and the choice between them is a
//! switch the audio callback crossfades in 20 ms. No file is written.
//!
//! One session at a time, kept in [`ListenEngine`] (managed Tauri state):
//!
//! * [`open`] — the recording and its cuts, paused, «Før» chosen, with an EMPTY chain. It does
//!   not wait for anything: the programme measure «Etter» needs can take a minute the first
//!   time, and «Før» does not need it.
//! * [`set_chain`] — the export's chain for a choice (profile or mixer, channel repair, «Tale»'s
//!   decision, and the programme's level plan) from [`super::listen_plan`], the same function
//!   the preview and the export use, installed in the running engine. A newer ask wins over an
//!   older one that finishes later. The engine crossfades to it; the ear gets it after at most
//!   half a second of what is already buffered.
//! * [`transport`] — play, pause, jump (source seconds, as a click on the waveform would give),
//!   the Før/Etter switch, and (B5c) new cuts: the cut step edits them while it plays, and the
//!   engine continues from the same place in the source under the new plan.
//! * [`close`] — stop and let go of the device.
//!
//! What the engine tells (position, end, underrun, xrun, error) goes to the window as
//! `editor://listen`, ~30 times a second for the position.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use sundayrec_core::editor::{CutRegion, build_keeps};
use sundayrec_core::playback::CutPlan;

use super::EditorCutRegion;
use crate::error::{AppError, AppResult};
use crate::playback::{PlaybackEvent, Player};

/// Where the engine's events go: `editor://listen`.
pub(crate) const LISTEN_EVENT: &str = "editor://listen";

/// What `editor_listen_open` answers.
#[derive(Debug, Clone, Serialize, Deserialize, TS, PartialEq)]
#[ts(export, export_to = "EditorListenOpened.ts")]
#[serde(rename_all = "camelCase")]
pub struct EditorListenOpened {
    /// Length of the programme (the recording minus its cuts), seconds.
    pub program_secs: f64,
}

/// What the engine tells the window (`editor://listen`).
#[derive(Debug, Clone, Serialize, TS, PartialEq)]
#[ts(export, export_to = "EditorListenEvent.ts")]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum EditorListenEvent {
    /// The device has been handed audio up to here. `gen` rises with every jump: a position of
    /// an older generation than one already seen is stale.
    Position {
        r#gen: u32,
        #[serde(rename = "programSecs")]
        program_secs: f64,
        #[serde(rename = "sourceSecs")]
        source_secs: f64,
    },
    /// The programme played to its end.
    Ended { r#gen: u32 },
    /// The ring ran dry while playing: a gap you can hear.
    Underrun { total: u32 },
    /// The sound card reported a glitch.
    Xrun { total: u32 },
    /// The device or the file failed; the listening has stopped.
    Error { message: String },
    /// What reaches the sound card, per channel (linear peak since the last event, after gain
    /// and limiter) and how many times the output clipped since the session opened. ~30 a
    /// second while there is sound.
    Meter {
        #[serde(rename = "peakL")]
        peak_l: f32,
        #[serde(rename = "peakR")]
        peak_r: f32,
        clips: u32,
    },
    /// The processed copy is being prepared (the programme is measured through the chain):
    /// `pct` 0–100. Playing goes on «dry» meanwhile; the engine crossfades to the processed
    /// sound when `ChainReady` follows.
    ChainProgress { pct: f32 },
    /// The chain went into the engine: the ear crossfades from the dry programme to the
    /// processed one (when «Etter» is chosen, which is the default).
    ChainReady,
    /// The backend ended the session because a recording started (M4R #8): the recording is
    /// the one that cannot be redone, and it needs the sound card. The window shows the
    /// listening as stopped; the next «spill» opens a new session.
    Stopped,
}

impl From<PlaybackEvent> for EditorListenEvent {
    fn from(e: PlaybackEvent) -> Self {
        match e {
            PlaybackEvent::Position {
                r#gen,
                program_secs,
                source_secs,
            } => Self::Position {
                r#gen: r#gen as u32,
                program_secs,
                source_secs,
            },
            PlaybackEvent::Ended { r#gen } => Self::Ended {
                r#gen: r#gen as u32,
            },
            PlaybackEvent::Underrun { total } => Self::Underrun {
                total: total as u32,
            },
            PlaybackEvent::Xrun { total } => Self::Xrun {
                total: total as u32,
            },
            PlaybackEvent::Error { message } => Self::Error { message },
            PlaybackEvent::Meter {
                peak_l,
                peak_r,
                clips,
            } => Self::Meter {
                peak_l,
                peak_r,
                clips: clips as u32,
            },
        }
    }
}

/// What the sound step asks the transport to do.
#[derive(Debug, Clone, Deserialize, TS, PartialEq)]
#[ts(export, export_to = "EditorListenAction.ts")]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum EditorListenAction {
    Play,
    Pause,
    /// Jump to this many seconds of SOURCE time (inside a cut: the next part that stays).
    SeekSource {
        secs: f64,
    },
    /// «Etter» (`true`, through the chain) or «Før» (`false`, the programme as it is).
    Side {
        after: bool,
    },
    /// The cuts were edited (B5c): the programme is now these cuts, and playing goes on from
    /// `at_secs` of source time as a jump. Cuts that would leave nothing are ignored.
    Cuts {
        #[serde(rename = "cutRegions")]
        cut_regions: Vec<EditorCutRegion>,
        #[serde(rename = "fullLengthSec")]
        full_length_sec: f64,
        #[serde(rename = "atSecs")]
        at_secs: f64,
    },
}

/// The plan for these cuts, or `None` when nothing would be left (or the length is not one).
fn plan_for(cuts: &[EditorCutRegion], duration: f64, rate: u32) -> Option<CutPlan> {
    if !duration.is_finite() || duration <= 0.0 {
        return None;
    }
    let cuts: Vec<CutRegion> = cuts
        .iter()
        .map(|c| CutRegion {
            start: c.start,
            end: c.end,
        })
        .collect();
    let keeps = build_keeps(&cuts, duration);
    if keeps.is_empty() {
        return None;
    }
    Some(CutPlan::new(&keeps, duration, rate))
}

struct Session {
    player: Player,
    /// The source's sample rate: a new cut plan is made in it.
    rate: u32,
    /// Chain asks handed out, and the newest one installed: a slow ask that finishes after a
    /// newer one must not put its older chain over it.
    #[cfg_attr(not(feature = "editor"), allow(dead_code))]
    asked: AtomicU64,
    #[cfg_attr(not(feature = "editor"), allow(dead_code))]
    installed: u64,
}

/// A session that has been taken out of the engine and is yet to be stopped.
pub struct Detached(Session);

impl Detached {
    /// Fade out, stop every thread and release the sound card. Blocking.
    pub fn close(self) {
        self.0.player.close();
    }
}

/// The one listening session, if there is one.
#[derive(Default)]
pub struct ListenEngine {
    session: Mutex<Option<Session>>,
    /// Bumped by every open and close, so an ask made for a session that is gone is dropped.
    epoch: AtomicU64,
}

impl ListenEngine {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Option<Session>> {
        self.session.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Whether a session is open (for tests and diagnosis).
    #[cfg(test)]
    pub fn is_open(&self) -> bool {
        self.lock().is_some()
    }

    /// The live level offset (dB, on «Etter» only): the trim slider or the raw gain, heard at
    /// once through the engine's smoothed ramp. No session is not an error.
    pub fn set_gain(&self, db: f64) {
        if !db.is_finite() {
            return;
        }
        if let Some(s) = self.lock().as_ref() {
            s.player.set_gain_db(db);
        }
    }

    /// The live level offset the open session is at, if one is open (for tests).
    #[cfg(test)]
    pub fn gain_db(&self) -> Option<f64> {
        self.lock().as_ref().map(|s| s.player.gain_db())
    }

    /// Take the session out, so no more asks reach it. [`Detached::close`] then stops it, which
    /// blocks (the engine fades out and joins its threads): do that off the async runtime.
    pub fn detach(&self) -> Option<Detached> {
        self.epoch.fetch_add(1, Ordering::AcqRel);
        self.lock().take().map(Detached)
    }

    /// Run the transport action. No session is not an error: the step may be left as the
    /// click arrives.
    pub fn transport(&self, action: &EditorListenAction) {
        let guard = self.lock();
        let Some(s) = guard.as_ref() else {
            return;
        };
        match action {
            EditorListenAction::Play => s.player.play(),
            EditorListenAction::Pause => s.player.pause(),
            EditorListenAction::SeekSource { secs } => {
                if secs.is_finite() {
                    s.player.seek_source(*secs);
                }
            }
            EditorListenAction::Side { after } => s.player.set_wet(*after),
            EditorListenAction::Cuts {
                cut_regions,
                full_length_sec,
                at_secs,
            } => {
                if !at_secs.is_finite() {
                    return;
                }
                if let Some(plan) = plan_for(cut_regions, *full_length_sec, s.rate) {
                    s.player.set_plan(plan, *at_secs);
                }
            }
        }
    }
}

/// How long a starting recording waits for the listening session to close.
pub const CLOSE_FOR_RECORDING_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(1500);

/// A recording is starting: close the listening session, if one is open, and tell the window.
///
/// Done in the backend (not by the window), so it also holds when the window is hidden, which
/// a scheduled recording usually finds it. Like the export, the session is work beside the
/// recording on the same CPU, and its output holds a device the recording may want (a
/// mixer's USB card is both). Best effort: a recording must start whatever this finds.
/// Returns whether a session was closed.
pub async fn stop_for_recording<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> bool {
    use tauri::{Emitter, Manager};
    let Some(engine) = app.try_state::<ListenEngine>() else {
        return false;
    };
    let Some(session) = engine.detach() else {
        return false;
    };
    // The engine fades out and joins its threads: not on the async runtime, and
    // not without a limit (S6-A): a producer stuck in a read (a share that went
    // to sleep) or a wedged output driver must not hold the recording's start.
    // Past the bound the close carries on by itself on its own thread.
    if tokio::time::timeout(
        CLOSE_FOR_RECORDING_TIMEOUT,
        crate::util::off_runtime(move || session.close()),
    )
    .await
    .is_err()
    {
        tracing::warn!(
            "a recording is starting: the listening session did not close in {:?} — starting anyway",
            CLOSE_FOR_RECORDING_TIMEOUT
        );
    }
    let _ = app.emit(LISTEN_EVENT, EditorListenEvent::Stopped);
    tracing::warn!("a recording is starting: the open listening session was closed");
    true
}

#[cfg(feature = "editor")]
pub use real::{open, set_chain};

#[cfg(not(feature = "editor"))]
pub async fn open(
    _engine: &ListenEngine,
    _emit: impl Fn(EditorListenEvent) + Send + Sync + 'static,
    _req: &super::EditorMasterPreviewRequest,
    _source: &str,
) -> AppResult<EditorListenOpened> {
    Err(AppError::Validation(
        "feature_disabled: editor.listen requires a build with `--features editor`".into(),
    ))
}

#[cfg(not(feature = "editor"))]
pub async fn set_chain(
    _engine: &ListenEngine,
    _export: &super::ExportEngine,
    _emit: impl Fn(EditorListenEvent) + Send + Sync + 'static,
    _req: &super::EditorMasterPreviewRequest,
    _source: &str,
) -> AppResult<bool> {
    Ok(false)
}

/// The live offset a chain of this request wants: the trim with Auto-nivå (0 when the
/// recording is silent: the backend applies no gain then, so a trim would be a gain from
/// nothing), the raw gain without it. Pure.
#[cfg_attr(not(feature = "editor"), allow(dead_code))]
fn live_offset_db(auto_level: bool, trim_db: f64, gain_db: f64, measurable: bool) -> f64 {
    let db = if auto_level {
        if measurable { trim_db } else { 0.0 }
    } else {
        gain_db
    };
    if db.is_finite() { db } else { 0.0 }
}

#[cfg(feature = "editor")]
mod real {
    use super::*;
    use crate::editor::{EditorMasterPreviewRequest, listen_plan, load_recording, pcm};
    use crate::editor::{ExportEngine, ListenPlan};
    use crate::playback::Programme;
    use crate::playback::source::FfmpegOpener;
    use sundayrec_core::chain::Chain;

    /// Open the session for `source` with the cuts of `req`: paused, at `req.start_sec` (source
    /// seconds), «Etter» chosen (dry until a chain is installed), no chain yet. Replaces a session that is open.
    pub async fn open(
        engine: &ListenEngine,
        emit: impl Fn(EditorListenEvent) + Send + Sync + 'static,
        req: &EditorMasterPreviewRequest,
        source: &str,
    ) -> AppResult<EditorListenOpened> {
        if !std::path::Path::new(source).exists() {
            return Err(AppError::Validation("file_not_found".into()));
        }
        let info = load_recording(source).await?;
        if !info.has_audio {
            return Err(AppError::Validation("no_audio_remaining".into()));
        }
        let fmt = pcm::pcm_format(info.sample_rate, info.channels);
        let duration = req
            .full_length_sec
            .filter(|d| d.is_finite() && *d > 0.0)
            .unwrap_or(info.duration_sec);
        if !duration.is_finite() || duration <= 0.0 {
            return Err(AppError::Validation("invalid_duration".into()));
        }
        let plan = plan_for(&req.cut_regions, duration, fmt.sample_rate)
            .ok_or_else(|| AppError::Validation("no_audio_remaining".into()))?;
        let program_secs = plan.program_secs();
        let programme = Programme {
            plan,
            chain: Chain::default(),
            opener: FfmpegOpener {
                ffmpeg: crate::media::ffmpeg::ffmpeg_path().into(),
                input: source.into(),
                sample_rate: fmt.sample_rate,
                channels: fmt.channels,
            },
            source_channels: fmt.channels,
        };
        // The old session goes first: two streams on one device is a fight, and the old one's
        // ask for a chain must not land in the new.
        let old = engine.detach();
        let start = req.start_sec.max(0.0);
        let player = crate::util::off_runtime(move || {
            if let Some(s) = old {
                s.close();
            }
            let player = Player::open(
                programme,
                Box::new(move |e| emit(EditorListenEvent::from(e))),
            )?;
            // «Etter» is the default: with no chain yet it is the dry programme (the layers are
            // the same signal), and the engine crossfades to the processed one the moment the
            // chain is installed — the cut view plays the finished sound without being asked.
            player.set_wet(true);
            if start > 0.0 {
                player.seek_source(start);
            }
            Ok::<_, String>(player)
        })
        .await?
        .map_err(|e| AppError::Recording(format!("listen: {e}")))?;
        engine.epoch.fetch_add(1, Ordering::AcqRel);
        *engine.lock() = Some(Session {
            player,
            rate: fmt.sample_rate,
            asked: AtomicU64::new(0),
            installed: 0,
        });
        Ok(EditorListenOpened { program_secs })
    }

    /// Install the chain of `req` in the open session. Measures the programme first if that has
    /// not been done for this choice and these cuts (shared with the preview, the preparation
    /// and the export: [`listen_plan`]). `false` = nothing to install it in, or a newer ask
    /// came in while this one measured.
    pub async fn set_chain(
        engine: &ListenEngine,
        export: &ExportEngine,
        emit: impl Fn(EditorListenEvent) + Send + Sync + 'static,
        req: &EditorMasterPreviewRequest,
        source: &str,
    ) -> AppResult<bool> {
        let (ticket, epoch) = {
            let g = engine.lock();
            let Some(s) = g.as_ref() else {
                return Ok(false);
            };
            (
                s.asked.fetch_add(1, Ordering::AcqRel) + 1,
                engine.epoch.load(Ordering::Acquire),
            )
        };
        // The level is baked at its neutral point; the slider moves the live gain afterwards.
        let neutral = req.for_listening();
        let ListenPlan { chain, plan, .. } = listen_plan(export, &neutral, source, &|pct, _| {
            emit(EditorListenEvent::ChainProgress { pct })
        })
        .await?;
        // The export's order: the chain, then the loudness plan's gain and limiter.
        let chain = chain.with_gain_plan(&plan);
        let mut g = engine.lock();
        let Some(s) = g.as_mut() else {
            return Ok(false);
        };
        if engine.epoch.load(Ordering::Acquire) != epoch || ticket <= s.installed {
            return Ok(false);
        }
        s.installed = ticket;
        // The new chain is baked at ITS neutral point: the offset for it goes out WITH the
        // install, so the old mode's offset never rides on the new neutral point (a blip on
        // an Auto-nivå / Podkastklar switch). The window sends the same number after.
        s.player.set_gain_db(live_offset_db(
            req.auto_level,
            req.trim_db,
            req.gain_db,
            plan.measurable,
        ));
        s.player.set_chain(chain);
        drop(g);
        emit(EditorListenEvent::ChainReady);
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use crate::playback::Programme;

    #[test]
    fn a_chain_install_carries_its_own_live_offset() {
        assert_eq!(live_offset_db(true, 2.0, 9.0, true), 2.0);
        assert_eq!(
            live_offset_db(true, 2.0, 9.0, false),
            0.0,
            "silent: no trim"
        );
        assert_eq!(
            live_offset_db(false, 2.0, 9.0, false),
            9.0,
            "raw gain stays"
        );
        assert_eq!(live_offset_db(false, 0.0, f64::NAN, true), 0.0);
    }

    #[test]
    fn engine_events_reach_the_window_in_their_own_words() {
        let e = EditorListenEvent::from(PlaybackEvent::Position {
            r#gen: 3,
            program_secs: 1.5,
            source_secs: 61.5,
        });
        assert_eq!(
            serde_json::to_value(&e).unwrap(),
            serde_json::json!({
                "kind": "position", "gen": 3, "programSecs": 1.5, "sourceSecs": 61.5
            })
        );
        assert_eq!(
            serde_json::to_value(EditorListenEvent::from(PlaybackEvent::Underrun {
                total: 2
            }))
            .unwrap(),
            serde_json::json!({ "kind": "underrun", "total": 2 })
        );
    }

    #[test]
    fn new_cuts_make_a_plan_unless_nothing_is_left() {
        let cut = |start, end| EditorCutRegion { start, end };
        let plan = plan_for(&[cut(10.0, 20.0)], 60.0, 48_000).unwrap();
        assert!((plan.program_secs() - 50.0).abs() < 1e-6);
        assert!(plan_for(&[], 60.0, 48_000).is_some());
        assert!(plan_for(&[cut(0.0, 60.0)], 60.0, 48_000).is_none());
        assert!(plan_for(&[], f64::NAN, 48_000).is_none());
        assert!(plan_for(&[], 0.0, 48_000).is_none());
    }

    #[test]
    fn the_transport_takes_its_actions_as_the_window_writes_them() {
        let a: EditorListenAction =
            serde_json::from_str(r#"{"kind":"seekSource","secs":12.5}"#).unwrap();
        assert_eq!(a, EditorListenAction::SeekSource { secs: 12.5 });
        let a: EditorListenAction =
            serde_json::from_str(r#"{"kind":"side","after":true}"#).unwrap();
        assert_eq!(a, EditorListenAction::Side { after: true });
        let a: EditorListenAction = serde_json::from_str(
            r#"{"kind":"cuts","cutRegions":[{"start":1.0,"end":2.0}],"fullLengthSec":60.0,"atSecs":5.5}"#,
        )
        .unwrap();
        assert_eq!(
            a,
            EditorListenAction::Cuts {
                cut_regions: vec![EditorCutRegion {
                    start: 1.0,
                    end: 2.0
                }],
                full_length_sec: 60.0,
                at_secs: 5.5
            }
        );
        assert!(serde_json::from_str::<EditorListenAction>(r#"{"kind":"burn"}"#).is_err());
    }

    // Only the unix-gated recording test below drives a session (`mock_app` is not built on
    // Windows), so the helpers are unix-only too, or Windows CI fails on dead code.
    #[cfg(unix)]
    #[derive(Clone)]
    struct Silence;
    #[cfg(unix)]
    struct SilenceStream;
    #[cfg(unix)]
    impl sundayrec_core::playback::PcmStream for SilenceStream {
        fn read_planar(
            &mut self,
            dst: &mut [Vec<f32>],
            at: usize,
            frames: usize,
        ) -> std::io::Result<usize> {
            for d in dst.iter_mut() {
                d[at..at + frames].fill(0.0);
            }
            Ok(frames)
        }
    }
    #[cfg(unix)]
    impl sundayrec_core::playback::PcmOpener for Silence {
        type Stream = SilenceStream;
        fn open(&mut self, _source_frame: u64) -> std::io::Result<SilenceStream> {
            Ok(SilenceStream)
        }
    }

    /// A headless session (no sound card, as in CI) that is playing.
    #[cfg(unix)]
    fn playing_session(engine: &ListenEngine) -> std::sync::mpsc::Receiver<PlaybackEvent> {
        use sundayrec_core::editor::KeepSegment;
        let rate = 48_000;
        let plan = CutPlan::new(
            &[KeepSegment {
                start: 0.0,
                end: 60.0,
            }],
            60.0,
            rate,
        );
        let (tx, rx) = std::sync::mpsc::channel();
        let (player, _renderer) = Player::headless(
            Programme {
                plan,
                chain: sundayrec_core::chain::Chain::default(),
                opener: Silence,
                source_channels: 1,
            },
            rate,
            2,
            Box::new(move |e| {
                let _ = tx.send(e);
            }),
        )
        .unwrap();
        player.play();
        *engine.lock() = Some(Session {
            player,
            rate,
            asked: AtomicU64::new(0),
            installed: 0,
        });
        rx
    }

    /// M4R #8: a recording starting closes a playing session and tells the window, whether or
    /// not the window is there to ask. `mock_app` is not built on Windows (see Cargo.toml).
    #[cfg(unix)]
    #[tokio::test]
    async fn a_starting_recording_closes_the_listening_session() {
        use tauri::{Listener, Manager};
        let app = tauri::test::mock_app();
        let handle = app.handle();
        // No engine managed, or nothing open: a quiet no-op.
        assert!(!stop_for_recording(handle).await);
        handle.manage(ListenEngine::new());
        assert!(!stop_for_recording(handle).await);

        let told = std::sync::Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = told.clone();
        handle.listen(LISTEN_EVENT, move |e| {
            sink.lock().unwrap().push(e.payload().to_string());
        });
        let engine = handle.state::<ListenEngine>();
        let _events = playing_session(&engine);
        assert!(engine.is_open());

        assert!(stop_for_recording(handle).await);
        assert!(
            !engine.is_open(),
            "the session is gone, the device released"
        );
        // A late ask for the gone session is dropped, not an error.
        engine.transport(&EditorListenAction::Play);
        // The window is told, in the words the UI reads.
        for _ in 0..200 {
            if !told.lock().unwrap().is_empty() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(*told.lock().unwrap(), vec![r#"{"kind":"stopped"}"#]);
        // Second call: nothing left to close.
        assert!(!stop_for_recording(handle).await);
    }

    // ── SOMMER-2026-11 PoC (sømgjennomgang, S6) ─────────────────────────────────────────
    //
    // `RecorderEngine::start` awaits `cancel_export_for_recording` → `stop_for_recording`
    // before anything else, with no time limit. `Player::shutdown` joins the producer (and
    // the device thread) without one. A producer that is stuck in a read (ffmpeg reading a
    // recording on a stalled network share, a wedged output driver for the device thread)
    // therefore holds the recording's start: the scheduler's 30 s bound fires and the
    // scheduled recording is lost. Fixed (S6-A): the close is bounded.
    #[cfg(unix)]
    #[derive(Clone)]
    struct Stalled;
    #[cfg(unix)]
    struct StalledStream;
    #[cfg(unix)]
    impl sundayrec_core::playback::PcmStream for StalledStream {
        fn read_planar(
            &mut self,
            _dst: &mut [Vec<f32>],
            _at: usize,
            _frames: usize,
        ) -> std::io::Result<usize> {
            // A read that does not come back (bounded here so the test binary ends).
            std::thread::sleep(std::time::Duration::from_secs(12));
            Ok(0)
        }
    }
    #[cfg(unix)]
    impl sundayrec_core::playback::PcmOpener for Stalled {
        type Stream = StalledStream;
        fn open(&mut self, _source_frame: u64) -> std::io::Result<StalledStream> {
            Ok(StalledStream)
        }
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn sommer_poc_s6_a_stuck_listening_session_holds_the_recording_start() {
        use sundayrec_core::editor::KeepSegment;
        use tauri::Manager;
        let app = tauri::test::mock_app();
        let handle = app.handle();
        handle.manage(ListenEngine::new());
        let engine = handle.state::<ListenEngine>();
        let rate = 48_000;
        let plan = CutPlan::new(
            &[KeepSegment {
                start: 0.0,
                end: 60.0,
            }],
            60.0,
            rate,
        );
        let (player, _renderer) = Player::headless(
            Programme {
                plan,
                chain: sundayrec_core::chain::Chain::default(),
                opener: Stalled,
                source_channels: 1,
            },
            rate,
            2,
            Box::new(|_| {}),
        )
        .unwrap();
        player.play();
        *engine.lock() = Some(Session {
            player,
            rate,
            asked: AtomicU64::new(0),
            installed: 0,
        });
        // Let the producer enter its read.
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;

        let started = std::time::Instant::now();
        let done = tokio::time::timeout(
            std::time::Duration::from_secs(3),
            stop_for_recording(handle),
        )
        .await;
        assert!(
            done.is_ok(),
            "stop_for_recording (the first await in RecorderEngine::start) did not return in 3 s \
             ({:?} so far): a stuck listening session holds the recording's start",
            started.elapsed()
        );
    }

    #[test]
    fn stopped_reaches_the_window_as_a_kind() {
        assert_eq!(
            serde_json::to_value(EditorListenEvent::Stopped).unwrap(),
            serde_json::json!({ "kind": "stopped" })
        );
    }

    /// The step may be left as the click arrives: nothing open is neither an error nor a panic.
    #[test]
    fn a_transport_action_with_nothing_open_does_nothing() {
        let engine = ListenEngine::new();
        engine.transport(&EditorListenAction::Play);
        engine.transport(&EditorListenAction::Side { after: false });
        engine.transport(&EditorListenAction::SeekSource { secs: f64::NAN });
        engine.transport(&EditorListenAction::Cuts {
            cut_regions: vec![],
            full_length_sec: 60.0,
            at_secs: 1.0,
        });
        assert!(!engine.is_open());
        assert!(engine.detach().is_none());
    }
}
