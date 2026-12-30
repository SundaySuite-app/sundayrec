//! What the sound needs: measured once per file and choice, shared by listening
//! and export.

use super::*;

/// No level plan without the editor.
#[cfg(not(feature = "editor"))]
pub async fn level_plan<P>(
    _req: &EditorMasterPreviewRequest,
    _input_path: &str,
    _on_progress: &P,
) -> AppResult<LevelPlan>
where
    P: Fn(f32, &str),
{
    disabled("levelPlan")
}

/// Nothing to prepare without the editor: not ready, and not an error.
#[cfg(not(feature = "editor"))]
pub async fn prepare_listen(
    _req: &EditorMasterPreviewRequest,
    _input_path: &str,
) -> AppResult<bool> {
    Ok(false)
}

/// B3b: what «Tale» takes along for this recording, for the explanation in the sound step.
/// It is the SAME decision the preview, the loudness figure and the export read
/// ([`tale_clean_for`], cached per file), so the sentence on screen is the chain that runs.
#[cfg(feature = "editor")]
///
/// M2R #10: the analysis can be ended. A newer ask (another recording opened in the sound
/// step), an export and a starting recording all supersede it; it then answers «not analysed»,
/// which the page shows as nothing, and its ffmpeg dies with the dropped future. An analysis
/// the preview or the export is waiting on is taken over by them ([`open::OPEN_BOOK`]).
pub async fn tale_said(input_path: &str) -> AppResult<EditorTaleSaid> {
    let work = async {
        let engine = ExportEngine::new();
        let clean = tale_clean_for(&engine, input_path).await?;
        Ok::<_, AppError>(tale_said_from(clean.as_ref()))
    };
    match until_superseded(tale_epoch(), work).await {
        Some(r) => r,
        None => {
            tracing::info!("tale sentence superseded");
            Ok(tale_said_from(None))
        }
    }
}

#[cfg(not(feature = "editor"))]
pub async fn tale_said(_input_path: &str) -> AppResult<EditorTaleSaid> {
    disabled("taleSaid")
}

/// The DTO for a decision (or for none). Pure.
#[cfg_attr(not(feature = "editor"), allow(dead_code))]
pub(super) fn tale_said_from(clean: Option<&sundayrec_core::tale::SpeechClean>) -> EditorTaleSaid {
    EditorTaleSaid {
        analysed: clean.is_some(),
        said: clean
            .map(|c| c.said().into_iter().map(String::from).collect())
            .unwrap_or_default(),
    }
}

/// What a listen request resolves to: the export's chain and the programme's level plan.
#[cfg(feature = "editor")]
pub(super) struct ListenPlan {
    pub(super) chain: sundayrec_core::chain::Chain,
    pub(super) plan: sundayrec_core::loudness::GainPlan,
}

/// What a listening or level request needs before it can measure: the chain, the cuts, the
/// length of the whole recording and the PCM format the measure runs in.
#[cfg(feature = "editor")]
struct ListenSetup {
    params: AudioParams,
    pub(super) chain: sundayrec_core::chain::Chain,
    cuts: Vec<sundayrec_core::editor::CutRegion>,
    source_duration: f64,
    fmt: sundayrec_core::pcm_stream::PcmFormat,
}

#[cfg(feature = "editor")]
async fn listen_setup(
    engine: &ExportEngine,
    req: &EditorMasterPreviewRequest,
    input_path: &str,
) -> AppResult<ListenSetup> {
    if !std::path::Path::new(input_path).exists() {
        return Err(AppError::Validation("file_not_found".into()));
    }
    let info = load_recording(input_path).await.ok();
    let channels = info.as_ref().and_then(|i| i.channels);
    let params = req.audio_params();
    let fmt = pcm::pcm_format(info.as_ref().and_then(|i| i.sample_rate), channels);
    let chain = pre_chain_for(engine, input_path, &params).await?;
    let cuts: Vec<sundayrec_core::editor::CutRegion> = req
        .cut_regions
        .iter()
        .map(|c| sundayrec_core::editor::CutRegion {
            start: c.start,
            end: c.end,
        })
        .collect();
    let source_duration = req
        .full_length_sec
        .filter(|d| d.is_finite() && *d > 0.0)
        .or(info.as_ref().map(|i| i.duration_sec))
        .filter(|d| d.is_finite() && *d > 0.0)
        .ok_or_else(|| AppError::Validation("invalid_duration".into()))?;
    Ok(ListenSetup {
        params,
        chain,
        cuts,
        source_duration,
        fmt,
    })
}

/// The slow, shared half of a listen request: «Tale»'s analysis and the programme measure.
/// [`listen::set_chain`] installs it; [`prepare_listen`] stops here, which
/// is what leaves the measure in [`LOUD_BOOK`] for the «Etter» that follows. The plan is
/// `req`'s level stage ([`sundayrec_core::loudness::LevelSpec::plan`]) over that measure — the
/// function the export plans with.
#[cfg(feature = "editor")]
pub(super) async fn listen_plan<P>(
    engine: &ExportEngine,
    req: &EditorMasterPreviewRequest,
    input_path: &str,
    on_progress: &P,
) -> AppResult<ListenPlan>
where
    P: Fn(f32, &str),
{
    let setup = listen_setup(engine, req, input_path).await?;
    let plan = if setup.params.level.is_identity() {
        pcm::unity_plan()
    } else {
        let loud = program_loudness(engine, input_path, &setup, on_progress).await?;
        let plan = setup.params.level.plan(&loud);
        // Silence has no loudness to normalise: the export skips the gain, so the preview
        // does too.
        if plan.measurable {
            plan
        } else {
            pcm::unity_plan()
        }
    };
    Ok(ListenPlan {
        chain: setup.chain,
        plan,
    })
}

/// [`LevelPlan`] from a measurement. Pure.
#[cfg(any(feature = "editor", test))]
pub(super) fn level_plan_from(loud: &sundayrec_core::loudness::Loudness) -> LevelPlan {
    let plan = sundayrec_core::loudness::LevelSpec::default().plan(loud);
    if !plan.measurable {
        return LevelPlan {
            integrated_lufs: 0.0,
            planned_gain_db: 0.0,
            true_peak_db: 0.0,
            limiter_needed: false,
            measurable: false,
        };
    }
    LevelPlan {
        integrated_lufs: loud.integrated_lufs,
        planned_gain_db: plan.gain_db,
        true_peak_db: loud.true_peak_dbtp,
        limiter_needed: plan.limiter.is_some(),
        measurable: true,
    }
}

/// The level plan of a recording with the cuts and the clean-up choice of `req`. Shares the
/// programme measure with the listening and the export plan ([`LOUD_BOOK`]), so it is one pass
/// over the file per source + chain choice + cuts, streamed (no whole-file buffer).
#[cfg(feature = "editor")]
pub async fn level_plan<P>(
    req: &EditorMasterPreviewRequest,
    input_path: &str,
    on_progress: &P,
) -> AppResult<LevelPlan>
where
    P: Fn(f32, &str),
{
    let work = async {
        let engine = ExportEngine::new();
        let setup = listen_setup(&engine, req, input_path).await?;
        let loud = program_loudness(&engine, input_path, &setup, on_progress).await?;
        Ok(level_plan_from(&loud))
    };
    superseding_level_plan(level_epoch(), work).await
}

/// Race a level-plan pass against a newer one (or an export / a starting recording, which bump
/// the same epoch through [`cancel_listen_prepare`]). A superseded pass is dropped (its ffmpeg
/// dies with the future) and answers `level_plan_superseded`, which the page treats like
/// «busy»: the caller that still wants the plan asks again.
#[cfg(any(feature = "editor", test))]
pub(super) async fn superseding_level_plan<F>(
    tx: &tokio::sync::watch::Sender<u64>,
    work: F,
) -> AppResult<LevelPlan>
where
    F: std::future::Future<Output = AppResult<LevelPlan>>,
{
    until_superseded(tx, work)
        .await
        .unwrap_or_else(|| Err(AppError::Validation("level_plan_superseded".into())))
}

/// Which level-plan pass is the latest (see [`level_plan`]). Its own epoch, so a listen
/// preparation and a level plan of the same programme do not end each other (they share the
/// measurement through [`LOUD_BOOK`]); bumped by a newer plan and by [`cancel_listen_prepare`].
#[cfg(any(feature = "editor", test))]
pub(super) fn level_epoch() -> &'static tokio::sync::watch::Sender<u64> {
    static EPOCH: std::sync::OnceLock<tokio::sync::watch::Sender<u64>> = std::sync::OnceLock::new();
    EPOCH.get_or_init(|| tokio::sync::watch::channel(0).0)
}

/// Which preparation is the latest. A new one, an export and a starting recording all bump it;
/// a preparation that sees it move on ends (its ffmpeg dies with the dropped future).
#[cfg(any(feature = "editor", test))]
fn prepare_epoch() -> &'static tokio::sync::watch::Sender<u64> {
    static EPOCH: std::sync::OnceLock<tokio::sync::watch::Sender<u64>> = std::sync::OnceLock::new();
    EPOCH.get_or_init(|| tokio::sync::watch::channel(0).0)
}

/// Which «Tale» sentence analysis is the latest (see [`tale_said`]). Bumped by a newer ask and
/// by [`cancel_listen_prepare`]; NOT by a listen preparation, which runs next to it.
#[cfg(any(feature = "editor", test))]
fn tale_epoch() -> &'static tokio::sync::watch::Sender<u64> {
    static EPOCH: std::sync::OnceLock<tokio::sync::watch::Sender<u64>> = std::sync::OnceLock::new();
    EPOCH.get_or_init(|| tokio::sync::watch::channel(0).0)
}

/// End every background listen preparation and sentence analysis (an export or a recording
/// wants the CPU).
pub fn cancel_listen_prepare() {
    #[cfg(any(feature = "editor", test))]
    {
        prepare_epoch().send_modify(|v| *v += 1);
        tale_epoch().send_modify(|v| *v += 1);
        level_epoch().send_modify(|v| *v += 1);
        clip_epoch().send_modify(|v| *v += 1);
    }
}

/// Race `work` against a newer epoch; `None` = superseded, `work` dropped.
#[cfg(any(feature = "editor", test))]
pub(super) async fn until_superseded<F: std::future::Future>(
    tx: &tokio::sync::watch::Sender<u64>,
    work: F,
) -> Option<F::Output> {
    let mut mine = 0;
    tx.send_modify(|v| {
        *v += 1;
        mine = *v;
    });
    let mut rx = tx.subscribe();
    tokio::select! {
        out = work => Some(out),
        _ = rx.wait_for(|v| *v != mine) => None,
    }
}

/// Measure the programme of a listen request in the background and keep the plan, so the
/// «Etter» that follows finds it ([`LOUD_BOOK`]). Same request, same key as
/// [`listen::set_chain`], and the same single measurement if «Etter» is already waiting on it.
///
/// Returns whether the plan is ready. `false` = not prepared: this preparation was superseded
/// by a newer one (the choice or the cuts changed) or ended by an export or a recording.
/// A real failure is an error, and «Etter» will meet it itself.
#[cfg(feature = "editor")]
pub async fn prepare_listen(req: &EditorMasterPreviewRequest, input_path: &str) -> AppResult<bool> {
    let engine = ExportEngine::new();
    match until_superseded(
        prepare_epoch(),
        listen_plan(&engine, req, input_path, &|_, _| {}),
    )
    .await
    {
        Some(Ok(_)) => Ok(true),
        Some(Err(e)) => Err(e),
        None => {
            tracing::info!("listen preparation superseded");
            Ok(false)
        }
    }
}

/// What the preview needs to know about the programme: how loud the export's chain makes it.
/// Measured once per recording + chain + cuts (the level stage is NOT part of the key: a trim
/// or a gain change plans over the same measure), then kept — a second profile tab, or the same
/// window at another start, costs nothing. The first measure is one full pass of the chain over
/// the cut programme (≈ 42× realtime on an M1 Pro, so ~1 min for 45 min of programme),
/// streamed, so a 90-minute file is never held in memory.
///
/// Not [`pcm::measure_and_plan`]: that stages the whole processed signal on disk and settles the
/// limiter against it, which a preview must not do. The plan is therefore the first-round plan
/// (one gain, plus the limiter where the programme's peaks need it); the export's limiter
/// correction (`pcm_stream::settle`) can lift the gain a little further, only when the programme
/// peaks past the ceiling.
#[cfg(feature = "editor")]
async fn program_loudness<P>(
    engine: &ExportEngine,
    source: &str,
    setup: &ListenSetup,
    on_progress: &P,
) -> AppResult<sundayrec_core::loudness::Loudness>
where
    P: Fn(f32, &str),
{
    let keeps = sundayrec_core::editor::build_keeps(&setup.cuts, setup.source_duration);
    if keeps.is_empty() {
        return Err(AppError::Validation("no_audio_remaining".into()));
    }
    // The chain choice, not the level: `tale` and the preset id decide the chain.
    let chain_key = format!(
        "{}|{}|{:?}",
        setup.params.preset.as_ref().map_or("", |p| p.id.as_str()),
        setup.params.tale,
        setup
            .cuts
            .iter()
            .map(|c| (c.start.to_bits(), c.end.to_bits()))
            .collect::<Vec<_>>()
    );
    let key =
        tale_cache_key(source).map(|k| format!("{k:?}|{}|{chain_key}", setup.source_duration));
    LOUD_BOOK
        .get_or_measure(key, || async {
            pcm::measure_program(
                engine,
                source,
                &setup.chain,
                &keeps,
                setup.source_duration,
                setup.fmt,
                export_stall_ms(),
                on_progress,
            )
            .await
        })
        .await
}

/// Results already computed, and the computations under way (M2R #3 follow-up, #10).
///
/// One computation per key, however many callers ask: «Etter» and the background
/// preparation ([`prepare_listen`]) both come to [`LOUD_BOOK`], and the sound step's
/// sentence, the preview and the export all come to [`open::OPEN_BOOK`]; whoever arrives second
/// waits for the first instead of running a second full pass over the same file. If the
/// computing caller goes away (a superseded preparation is dropped), a waiter takes over and
/// computes itself — the cell is only ever filled by a computation that finished.
#[cfg(any(feature = "editor", test))]
pub(super) struct Book<V, const CAP: usize> {
    done: std::sync::Mutex<Vec<(String, V)>>,
    pub(super) flights: std::sync::Mutex<Vec<(String, std::sync::Arc<tokio::sync::OnceCell<V>>)>>,
    /// Whether a finished value is worth keeping (a failed analysis is shared with those
    /// already waiting, but asked again next time).
    keep: fn(&V) -> bool,
}

/// The programme plans: one per recording + choice + cuts.
#[cfg(any(feature = "editor", test))]
#[cfg_attr(not(test), allow(dead_code))]
pub(super) type PlanBook = Book<sundayrec_core::loudness::GainPlan, 8>;

/// The shape «Tale»'s decision was kept in before the open round (B4a) took over its reading
/// ([`open::OPEN_BOOK`]). The book's rules do not depend on what it holds, so the tests of its
/// dedupe and of its «not kept» predicate keep using this instantiation.
#[cfg(any(feature = "editor", test))]
#[cfg_attr(not(test), allow(dead_code))]
pub(super) type TaleBook = Book<Option<sundayrec_core::tale::SpeechClean>, 4>;

/// The programme measures: one per recording + chain choice + cuts.
#[cfg(feature = "editor")]
type LoudBook = Book<sundayrec_core::loudness::Loudness, 8>;

#[cfg(feature = "editor")]
static LOUD_BOOK: LoudBook = LoudBook::with_keep(|_| true);

#[cfg(any(feature = "editor", test))]
#[cfg_attr(not(test), allow(dead_code))]
impl PlanBook {
    pub(super) const fn new() -> Self {
        Self::with_keep(|_| true)
    }
}

#[cfg(any(feature = "editor", test))]
impl<V: Clone, const CAP: usize> Book<V, CAP> {
    pub(super) const fn with_keep(keep: fn(&V) -> bool) -> Self {
        Self {
            done: std::sync::Mutex::new(Vec::new()),
            flights: std::sync::Mutex::new(Vec::new()),
            keep,
        }
    }

    /// The finished value for `key`, if there is one.
    pub(super) fn cached(&self, key: &str) -> Option<V> {
        let done = self.done.lock().unwrap_or_else(|e| e.into_inner());
        done.iter().find(|(k, _)| k == key).map(|(_, p)| p.clone())
    }

    /// Drop the finished value for `key`, so the next ask computes it again (a test stands in
    /// for a new process).
    #[cfg(all(test, feature = "editor"))]
    pub(super) fn forget(&self, key: &str) {
        let mut done = self.done.lock().unwrap_or_else(|e| e.into_inner());
        done.retain(|(k, _)| k != key);
    }

    /// The value for `key`: from the cache, from the computation already running, or from
    /// `measure`. `None` (the file is gone) is never shared or kept.
    pub(super) async fn get_or_measure<F, Fut>(
        &self,
        key: Option<String>,
        measure: F,
    ) -> AppResult<V>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = AppResult<V>>,
    {
        let Some(key) = key else {
            return measure().await;
        };
        if let Some(p) = self.cached(&key) {
            return Ok(p);
        }
        let flight = {
            let mut flights = self.flights.lock().unwrap_or_else(|e| e.into_inner());
            match flights.iter().find(|(k, _)| k == &key) {
                Some((_, f)) => f.clone(),
                None => {
                    let f = std::sync::Arc::<tokio::sync::OnceCell<V>>::default();
                    flights.push((key.clone(), f.clone()));
                    f
                }
            }
        };
        let res = flight
            .get_or_try_init(|| async {
                let value = measure().await?;
                if (self.keep)(&value) {
                    let mut done = self.done.lock().unwrap_or_else(|e| e.into_inner());
                    done.retain(|(k, _)| k != &key);
                    if done.len() >= CAP {
                        done.remove(0);
                    }
                    done.push((key.clone(), value.clone()));
                }
                Ok(value)
            })
            .await
            .cloned();
        // Finished or failed: the flight is over (a waiter that took over a dropped
        // computation finds the cell empty and computes; a later caller starts afresh).
        if res.is_ok() || flight.get().is_none() {
            let mut flights = self.flights.lock().unwrap_or_else(|e| e.into_inner());
            flights.retain(|(k, f)| !(k == &key && std::sync::Arc::ptr_eq(f, &flight)));
        }
        res
    }
}

/// The whole-file reads of a recording that exist to MEASURE it, by what they are. The counter
/// ([`analysis_decodes_of`]) counts every one of them, so a test (and the bench) can say how many
/// times a file is decoded instead of assuming it. A new whole-file read that measures must say
/// which of these it is, or add one; a read that only plays or encodes is not counted.
#[cfg(feature = "editor")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Decode {
    /// The open round ([`open`]): waveform, channel levels and «Tale»'s analysis, in ONE read.
    Open,
    /// The export's measuring pass ([`pcm::measure_and_plan`]): the kept parts of the source,
    /// through the chain, measured and staged. Needs the cuts and the chain, so it cannot be part
    /// of the open round.
    Staging,
    /// The programme loudness ([`pcm::measure_program`]): the same, measured and thrown away; what
    /// the preview levels against. Cached per request ([`LOUD_BOOK`]).
    Programme,
}

/// How many times each recording has been read for ANALYSIS in this process, by path and kind.
/// The tests read it to prove that opening a recording reads the file once, not once per
/// consumer. The preview's window (at most 60 s of the file) and the export's encode (which reads
/// the staged copy, not the recording) are not whole-file reads of the recording and are not
/// counted.
#[cfg(feature = "editor")]
static ANALYSIS_DECODES: std::sync::Mutex<Vec<(String, Decode, u64)>> =
    std::sync::Mutex::new(Vec::new());

#[cfg(feature = "editor")]
pub(super) fn count_analysis_decode(path: &str, kind: Decode) {
    let mut all = ANALYSIS_DECODES.lock().unwrap_or_else(|e| e.into_inner());
    match all.iter_mut().find(|(p, k, _)| p == path && *k == kind) {
        Some((_, _, n)) => *n += 1,
        None => all.push((path.to_string(), kind, 1)),
    }
}

/// Whole-file analysis reads of `path` so far in this process, of every kind.
#[cfg(feature = "editor")]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn analysis_decodes_of(path: &str) -> u64 {
    let all = ANALYSIS_DECODES.lock().unwrap_or_else(|e| e.into_inner());
    all.iter()
        .filter(|(p, _, _)| p == path)
        .map(|(_, _, n)| n)
        .sum()
}

/// The same, of one kind.
#[cfg(feature = "editor")]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn analysis_decodes_by(path: &str, kind: Decode) -> u64 {
    let all = ANALYSIS_DECODES.lock().unwrap_or_else(|e| e.into_inner());
    all.iter()
        .find(|(p, k, _)| p == path && *k == kind)
        .map_or(0, |(_, _, n)| *n)
}

/// What the analysis decided, kept per file ([`open::OPEN_BOOK`]) so the preview, the loudness
/// figure, the sentence in the sound step and the export of the same recording read the
/// file once, not once each, and not twice at once (M2R #10). Keyed on path, size and mtime,
/// so an edited or replaced file is read again.
#[cfg(feature = "editor")]
type TaleKey = (String, u64, u128);

#[cfg(feature = "editor")]
pub(super) fn tale_cache_key(path: &str) -> Option<TaleKey> {
    let m = std::fs::metadata(path).ok()?;
    let mtime = m
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_millis();
    Some((path.to_string(), m.len(), mtime))
}

/// B3a: what «Tale» takes along ([`sundayrec_core::tale`]), decided from the measurements of the
/// open round (B4a: the recording is read once for the waveform, the
/// channel diagnosis and this, see [`open`]). `None` when the file cannot be analysed: the
/// profile then runs as before, and the export is never lost to an analysis that failed. A cancel
/// or a stall still ends the export.
///
/// Asked by several callers at once (the sentence and the «Etter» preview open together), the
/// file is still read once: the second waits for the first ([`open::OPEN_BOOK`]).
#[cfg(feature = "editor")]
pub(super) async fn tale_clean_for(
    engine: &ExportEngine,
    input_path: &str,
) -> AppResult<Option<sundayrec_core::tale::SpeechClean>> {
    match open::opened(engine, input_path, &|_| {}).await {
        Ok(opened) => Ok(Some(opened.analysis.decide())),
        Err(AppError::Recording(code)) if code == "cancelled" || code == "timeout" => {
            Err(AppError::Recording(code))
        }
        Err(e) => {
            tracing::warn!(error = %e, "tale analysis failed — the profile runs without it");
            Ok(None)
        }
    }
}

/// The decisions behind the audio chain, made once for the export AND the windowed preview
/// (M2R #3: «det du hører er det du får»).
#[cfg(feature = "editor")]
#[derive(Debug, Clone, PartialEq)]
pub(super) struct AudioParams {
    /// `speech-clear` when «Podkastklar lyd» is on, `None` for the file as recorded. It sets the
    /// speech chain only; the level is [`AudioParams::level`].
    pub(super) preset: Option<sundayrec_core::mastering::MasterPreset>,
    /// The ONE level stage («Auto-nivå» or a raw gain), independent of the preset.
    pub(super) level: sundayrec_core::loudness::LevelSpec,
    /// «Podkastklar lyd» is on: the chain takes along what the analysis of the file finds
    /// («Tale»: hum, noise, a long room, clicks) in front of the preset's own chain.
    pub(super) tale: bool,
}

/// How the intro/outro jingles are levelled (S3): `None` = exactly as on disk.
/// - Auto-nivå on: like the sermon (−16 LUFS + the same trim).
/// - Auto-nivå off, «Podkastklar lyd» on: still −16 LUFS (trim 0), so a jingle is never wildly
///   off from a podcast-levelled programme (the behaviour before the one level stage).
/// - Both off: raw, untouched.
#[cfg(feature = "editor")]
pub(super) fn jingle_level(params: &AudioParams) -> Option<sundayrec_core::loudness::LevelSpec> {
    if params.level.auto_level {
        Some(params.level)
    } else if params.tale {
        Some(sundayrec_core::loudness::LevelSpec::default())
    } else {
        None
    }
}

/// The audio decisions of an export or a preview: `podcast_audio` (clean-up + speech chain, or
/// nothing) and the level stage (`auto_level`/`trim_db`/`gain_db`). Pure; unit-tested without
/// ffmpeg.
#[cfg(feature = "editor")]
pub(super) fn resolve_audio_params(
    podcast_audio: bool,
    auto_level: bool,
    trim_db: f64,
    gain_db: f64,
) -> AudioParams {
    AudioParams {
        preset: podcast_audio.then(sundayrec_core::mastering::podcast_preset),
        level: sundayrec_core::loudness::LevelSpec {
            auto_level,
            trim_db,
            gain_db,
        }
        .sanitized(),
        tale: podcast_audio,
    }
}

/// The pre-level chain for `params` — with «Tale»'s decision from the shared cache
/// ([`tale_clean_for`]) when `params.tale`. Export and preview both build the chain here.
#[cfg(feature = "editor")]
pub(super) async fn pre_chain_for(
    engine: &ExportEngine,
    source: &str,
    params: &AudioParams,
) -> AppResult<sundayrec_core::chain::Chain> {
    let clean = if params.tale {
        tale_clean_for(engine, source).await?
    } else {
        None
    };
    build_pre_chain(params.preset.as_ref(), clean.as_ref())
}

/// Build the pre-level audio chain, in order: what «Tale» found, THEN the mastering preset's own
/// chain (a Rust [`Chain`], run by `sundayrec_core::chain::ChainReader` over the decoded PCM —
/// ffmpeg gets no `-af`).
///
/// The level is NOT here: it is the one level stage after the chain
/// ([`sundayrec_core::loudness::LevelSpec`]), measured on this chain's output. Pure;
/// unit-tested without ffmpeg.
#[cfg(feature = "editor")]
pub(super) fn build_pre_chain(
    preset: Option<&sundayrec_core::mastering::MasterPreset>,
    clean: Option<&sundayrec_core::tale::SpeechClean>,
) -> AppResult<sundayrec_core::chain::Chain> {
    use sundayrec_core::chain::Chain;
    let mastering = match preset {
        Some(p) => Chain::from_master_preset(p)
            .map_err(|e| AppError::Validation(format!("unknown_preset_chain: {e}")))?,
        None => Chain::default(),
    };
    // B3a: what the analysis found wrong with this recording goes in front of the preset's own
    // chain.
    let clean = clean.map(Chain::speech_clean).unwrap_or_default();
    Ok(clean.then(mastering))
}
