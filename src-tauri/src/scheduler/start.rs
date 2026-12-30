//! Starting and stopping a planned recording: whose it is, handing the devices
//! over, and trying again when a start fails.

use super::*;

/// How long a scheduled Start waits for a Stop fired just before it (same
/// instant, back-to-back recordings) to release the recorder.
const STOP_SETTLE: StdDuration = StdDuration::from_millis(STOP_SETTLE_MS);

// ─────────────────────────────────────────────────────────────────────────────
//   Who owns the running recording
// ─────────────────────────────────────────────────────────────────────────────
//
// A slot's Stop event used to stop WHATEVER was recording. That stopped a
// manual take started before the slot ended, and it overrode the volunteer who
// pressed «+15 min» / «Avbryt auto-stop» because the service ran long. The
// slot's stop is now the engine's own auto-stop deadline (`start_plan`), which
// those buttons move, and the Stop event is the backstop for that deadline:
// it applies only to the session its own trigger started, and only while the
// deadline is still where the start put it.

/// The recording a scheduled start began: which engine session, and from which
/// slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ScheduledSession {
    pub(super) generation: u64,
    pub(super) source: TriggerKind,
    /// When it was claimed (local wall clock) — a claim at or after an
    /// occurrence's start is THAT occurrence's, a week-old one is not.
    pub(super) at: NaiveDateTime,
}

pub(super) static SCHEDULED_SESSION: Mutex<Option<ScheduledSession>> = Mutex::new(None);

/// Remember that the session `engine` just started belongs to `source`.
pub(super) fn claim_session(engine: &RecorderEngine, source: TriggerKind) {
    *lock_recover(&SCHEDULED_SESSION) = Some(ScheduledSession {
        generation: engine.session_generation(),
        source,
        at: Local::now().naive_local(),
    });
}

/// How far past «now» the deadline may sit and still count as the one the start
/// armed. The start rounds the remaining time UP to a whole minute, so the
/// untouched deadline is up to 60 s after the slot's stop; the smallest
/// «+15 min» is far beyond this.
const UNTOUCHED_DEADLINE_SLACK_MS: u64 = 90_000;

/// What a slot's Stop event should do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StopVerdict {
    /// Nothing is recording.
    Nothing,
    /// The recording is not the one this trigger started (a manual take, or
    /// another slot's): leave it.
    NotOurs,
    /// The operator moved or cancelled the auto-stop (+15 min / Avbryt): the
    /// engine's own deadline ends the recording, when they said.
    Moved,
    /// Ours, deadline untouched: stop it.
    Stop,
}

pub(super) fn stop_verdict(
    owned: Option<ScheduledSession>,
    source: TriggerKind,
    state: sundayrec_core::recorder::RecorderState,
    generation: u64,
    deadline_ms: Option<u64>,
    now_ms: u64,
) -> StopVerdict {
    if !state.is_active() {
        return StopVerdict::Nothing;
    }
    match owned {
        Some(o) if o.generation == generation && o.source == source => {}
        _ => return StopVerdict::NotOurs,
    }
    match deadline_ms {
        Some(d) if d <= now_ms.saturating_add(UNTOUCHED_DEADLINE_SLACK_MS) => StopVerdict::Stop,
        _ => StopVerdict::Moved,
    }
}

/// Whether the plan's own Start, finding a recording already running, takes it
/// over: a take nobody scheduled (not claimed by an earlier start in this
/// session) that has no deadline of its own. A manual take with its own
/// auto-stop is the operator's choice and is left alone; so is a session an
/// earlier slot owns. Only the Start event asks — a take begun AFTER the plan's
/// start is never adopted.
pub(super) fn should_adopt(
    owned: Option<ScheduledSession>,
    state: sundayrec_core::recorder::RecorderState,
    generation: u64,
    deadline_ms: Option<u64>,
) -> bool {
    state.is_active()
        && deadline_ms.is_none()
        && !matches!(owned, Some(o) if o.generation == generation)
}

/// Take over the manual recording that is running when the plan's Start fires:
/// arm the slot's own stop as its deadline (so the countdown, «+15 min» and
/// «Avbryt auto-stop» work as on a scheduled start) and claim it, so the plan's
/// Stop ends it. `false` = not adoptable, nothing touched.
///
/// **The slot's own choices (`SlotOptions`) are NOT applied to an adopted
/// take.** It is already recording with the operator's settings — name, device,
/// camera, quality, split — and changing those mid-take would mean stopping and
/// reopening the very device the volunteer started a minute ago. Only the stop
/// is the slot's. (A slot that wanted video, started by hand without it, stays
/// audio-only: the take that exists beats the take the plan would have made.)
pub(super) fn adopt_running_take(
    engine: &RecorderEngine,
    settings: &Settings,
    source: TriggerKind,
) -> bool {
    if !should_adopt(
        *lock_recover(&SCHEDULED_SESSION),
        engine.current_state(),
        engine.session_generation(),
        engine.scheduled_stop_ms(),
    ) {
        return false;
    }
    let (_, minutes) = start_plan(settings, source, Local::now().naive_local());
    engine.extend_autostop(minutes);
    claim_session(engine, source);
    true
}

/// The name and auto-stop (minutes) a scheduled start of `kind` begins with.
///
/// The auto-stop runs to the slot's own stop (`minutes_until_stop`),
/// capped by the slot's max when set, else by the slot's real length (24 h
/// ceiling) — the stop IS the deadline, so a long block is never cut short.
/// A vanished source falls back to the 240-min backstop. `Slot(i)` indexes `active_slots()` — the SAME slice `upcoming_events`
/// indexed — so it keeps meaning what it meant when it was made.
pub(super) fn start_plan(
    settings: &Settings,
    kind: TriggerKind,
    now: NaiveDateTime,
) -> (Option<String>, u32) {
    match kind {
        TriggerKind::Slot(i) => match settings.active_slots().get(i) {
            Some(slot) => (
                None,
                minutes_until_stop(&slot.stop, now, slot.max.unwrap_or(0).max(0) as u32),
            ),
            None => (None, scheduled_max_minutes(0)),
        },
        // B3: the test take is named so its file can be told apart (and
        // deleted), and lasts exactly its minute.
        TriggerKind::Test => (
            Some(sundayrec_core::plan_report::TEST_FILE_MARKER.to_string()),
            (sundayrec_core::plan_report::TEST_LEN_SECS / 60) as u32,
        ),
    }
}

/// The slot's own choices for a trigger — `None` for the test take, a vanished
/// source, or a slot that overrides nothing. `Slot(i)` indexes
/// `active_slots()`, like everywhere else.
pub(crate) fn slot_options(settings: &Settings, kind: TriggerKind) -> Option<SlotOptions> {
    match kind {
        TriggerKind::Slot(i) => settings
            .active_slots()
            .get(i)
            .map(|s| s.options.clone())
            .filter(|o| !o.is_default()),
        TriggerKind::Test => None,
    }
}

/// The settings a take of `kind` runs with: the global settings with the
/// slot's own choices laid over ([`Settings::with_slot_options`]). What the
/// preflight, the plan health and the fallback message read, so a slot's own
/// microphone or camera is the one that is checked and named.
pub(crate) fn settings_for(settings: &Settings, kind: TriggerKind) -> Settings {
    match slot_options(settings, kind) {
        Some(o) => settings.with_slot_options(&o),
        None => settings.clone(),
    }
}

/// Wait (briefly) until the recorder is no longer active — used between a Stop
/// and a Start fired at the same instant.
pub(super) async fn settle_after_stop(app: &AppHandle) {
    let engine = app.state::<RecorderEngine>();
    let deadline = tokio::time::Instant::now() + STOP_SETTLE;
    while engine.current_state().is_active() && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(StdDuration::from_millis(100)).await;
    }
}

/// The ONE way the scheduler starts a recording (planned, late start):
/// the same device hand-off the manual Start does (stop pre-roll and meters,
/// settle) in Rust, so it does not depend on a webview that is hidden in the
/// tray at 11:00, and THEN the engine opens the device. A ratchet test holds
/// that `engine.start(` is called nowhere else in this file.
async fn start_with_handoff(
    app: &AppHandle,
    engine: &RecorderEngine,
    pool: &SqlitePool,
    opts: crate::recorder::engine::RecordingOpts,
    pre_roll_seconds: Option<u32>,
) -> AppResult<()> {
    // A slot that asks for pre-roll gets the rolling buffer's clip prepended,
    // as a manual start does. Planned starts took none before slots had
    // options; a slot without the choice still takes none. The harvest also
    // frees the mic, and is bounded: a wedged buffer must not wedge the start.
    let clip = match pre_roll_seconds {
        Some(secs) if secs > 0 => harvest_slot_preroll(app, secs, &opts).await,
        _ => None,
    };
    crate::commands::recorder::release_devices_for_start(&crate::commands::recorder::AppHandoff(
        app,
    ))
    .await;
    engine
        .start(app.clone(), Some(pool.clone()), opts, clip)
        .await
}

/// The pre-roll clip for a slot that asked for `secs` seconds — `None` when no
/// buffer runs (the global pre-roll is off or the device was busy), the take
/// has video (the clip is audio-only), or the harvest outlived its bound.
async fn harvest_slot_preroll(
    app: &AppHandle,
    secs: u32,
    opts: &crate::recorder::engine::RecordingOpts,
) -> Option<crate::recorder::native_capture::preroll::PrerollClip> {
    let preroll =
        app.try_state::<crate::recorder::native_capture::preroll::NativePrerollEngine>()?;
    let plan = crate::commands::recorder::plan_preroll_harvest(
        secs.min(i32::MAX as u32) as i32,
        preroll.is_active(),
        opts,
    )?;
    tokio::time::timeout(
        StdDuration::from_secs(20),
        preroll.harvest_in_format(plan.seconds, plan.audio_codec, plan.container_ext),
    )
    .await
    .ok()
    .flatten()
}

/// How a scheduled start ended, after the retries.
#[derive(Debug)]
pub(super) enum StartOutcome {
    /// Recording. `fallback`: it only worked from the system default
    /// microphone because the configured device was missing. `attempts`: how
    /// many tries it took (B4's «retried»).
    Started { fallback: bool, attempts: u32 },
    /// The start outlived its 30 s bound but the recording runs: kept.
    KeptSlow,
    /// A recording began while the retries were waiting: not ours to override.
    Preempted,
    /// Every attempt failed (or the cause was permanent). The LAST failure.
    Failed(FailInfo),
}

/// The last failure of a start, in the terms the dispatch needs.
#[derive(Debug)]
pub(super) enum FailInfo {
    /// The engine refused (the error text).
    Start(String),
    /// The 30 s bound ran out and nothing was recording.
    Timeout,
    /// The recording options could not be built (the error text).
    Prepare(String),
}

impl FailInfo {
    /// The one-line detail for the sentences that carry `{detail}`.
    pub(super) fn detail(&self) -> String {
        match self {
            FailInfo::Start(d) | FailInfo::Prepare(d) => d.clone(),
            FailInfo::Timeout => "timed out after 30 s".to_string(),
        }
    }
}

/// A7: start the recording of slot `kind`, trying again when it fails.
///
/// The decisions — how many attempts, which device the last one uses, what is
/// never retried — are [`retry_decision`]'s (pure, tested). This is the loop
/// around it: each attempt rebuilds the opts (a fresh unique file name), is
/// bounded to 30 s like the old single attempt, and the wait between attempts
/// beats the watchdog. The configured device is replaced by the system default
/// input (empty name) only on the last attempt and only when a device-missing
/// error was seen — a mixer that is merely slow to enumerate gets two more
/// chances first.
pub(super) async fn start_scheduled(
    app: &AppHandle,
    engine: &RecorderEngine,
    pool: &SqlitePool,
    settings: &Settings,
    kind: TriggerKind,
) -> StartOutcome {
    let mut attempt = 0u32;
    let mut device = AttemptDevice::Configured;
    let mut missing_seen = false;
    loop {
        attempt += 1;
        HEARTBEAT.beat();
        let (custom_name, max_minutes) = start_plan(settings, kind, Local::now().naive_local());
        // C2: the slot's own choices, from the STORED plan, laid over the settings.
        let slot = slot_options(settings, kind);
        let (failure, info) = match crate::recorder::opts::build_opts(
            app,
            settings,
            slot.as_ref(),
            custom_name.as_deref(),
            max_minutes,
            None,
        ) {
            Ok(mut opts) => {
                if device == AttemptDevice::SystemDefault {
                    // An empty name is «the OS default input» all the way down.
                    opts.audio_device_name = String::new();
                }
                // SAFEGUARD: bound the start. A stuck device-open must not wedge
                // the supervisor (which would then miss EVERY later recording).
                match tokio::time::timeout(
                    StdDuration::from_secs(30),
                    start_with_handoff(
                        app,
                        engine,
                        pool,
                        opts,
                        slot.as_ref().and_then(|o| o.pre_roll_seconds),
                    ),
                )
                .await
                {
                    Ok(Ok(())) => {
                        return StartOutcome::Started {
                            fallback: device == AttemptDevice::SystemDefault,
                            attempts: attempt,
                        };
                    }
                    Ok(Err(e)) => {
                        let text = e.to_string();
                        (classify_start_error(&text), FailInfo::Start(text))
                    }
                    Err(_)
                        if crate::recorder::engine::late_start_verdict(engine.current_state())
                            == crate::recorder::engine::LateStart::Keep =>
                    {
                        return StartOutcome::KeptSlow;
                    }
                    Err(_) => {
                        tracing::error!("scheduler: scheduled start TIMED OUT after 30s");
                        // Not recording: do not leave a start behind that
                        // begins on its own, minutes after we reported it lost.
                        engine.stop();
                        (StartFailure::Other, FailInfo::Timeout)
                    }
                }
            }
            Err(e) => {
                tracing::error!("scheduler: could not build opts: {e}");
                (StartFailure::Other, FailInfo::Prepare(e.to_string()))
            }
        };
        // The generation OUR attempt produced (a start bumps it even when it
        // fails). Whatever is active in the gap with this generation is the
        // wreck of our own timed-out attempt, not somebody else's recording.
        let ours = engine.session_generation();
        missing_seen |= failure == StartFailure::DeviceMissing;
        tracing::warn!(
            attempt,
            of = START_ATTEMPTS,
            ?failure,
            "scheduler: start attempt failed"
        );
        match retry_decision(attempt, failure, missing_seen) {
            RetryDecision::GiveUp | RetryDecision::GiveUpNow => {
                return StartOutcome::Failed(info);
            }
            RetryDecision::Retry { device: next } => {
                device = next;
                sleep_beating(START_RETRY_GAP_MS).await;
                // Let our own stopped-but-still-opening session settle before
                // the next attempt takes the device again (bounded).
                let settle_until = tokio::time::Instant::now() + StdDuration::from_secs(15);
                loop {
                    let active = engine.current_state().is_active();
                    if gap_verdict(active, engine.session_generation(), ours)
                        == GapVerdict::Preempted
                    {
                        return StartOutcome::Preempted;
                    }
                    if !active || tokio::time::Instant::now() >= settle_until {
                        break;
                    }
                    HEARTBEAT.beat();
                    tokio::time::sleep(StdDuration::from_millis(500)).await;
                }
            }
        }
    }
}

/// «tar opp fra standardmikrofon fordi X manglet» — the last attempt used the
/// system default input. A problem report, so it ignores the toggles.
pub(super) fn notify_fallback_mic(app: &AppHandle, settings: &Settings, kind: TriggerKind) {
    // The microphone that was MISSING is the slot's own when it picked one.
    let name = settings_for(settings, kind).device_name.unwrap_or_default();
    notify_user(
        app,
        APP_TITLE,
        &AlertText::ScheduledStartFallbackMic.fill(lang_of(settings), &[("name", &name)]),
    );
}

/// A8: 60 s after a scheduled start, is the recording that «runs» really
/// recording? Listens to the engine's own heartbeat and level events for the
/// minute, then asks [`SoundProbe`]. A silent or stuck recording is told
/// natively and NEVER stopped — a quiet service is still a service, and the
/// operator is the one who can tell.
///
/// B3/B4: the SAME probe also serves the «Test planen» take (a shorter window —
/// the whole test is one minute — and the verdict goes into the receipt instead
/// of a notification) and writes a silent verdict into the take log.
pub(super) enum SoundCheck {
    /// A planned take; `take_id` is its line in the take log, if one was written.
    Real { take_id: Option<String> },
    /// The test take.
    Test,
}

pub(super) fn spawn_sound_check(app: &AppHandle, lang: Lang, mode: SoundCheck) {
    use crate::recorder::engine::{
        LEVELS_EVENT, PROGRESS_EVENT, RecordingLevels, RecordingProgress,
    };
    use tauri::Listener;

    let generation = app.state::<RecorderEngine>().session_generation();
    let probe = Arc::new(Mutex::new(SoundProbe::new()));
    let p = probe.clone();
    let progress_id = app.listen(PROGRESS_EVENT, move |ev| {
        if let Ok(pr) = serde_json::from_str::<RecordingProgress>(ev.payload()) {
            lock_recover(&p).observe_bytes(pr.bytes_written);
        }
    });
    let p = probe.clone();
    let levels_id = app.listen(LEVELS_EVENT, move |ev| {
        if let Ok(l) = serde_json::from_str::<RecordingLevels>(ev.payload()) {
            let peak = l
                .peak_db_right
                .map_or(l.peak_db_left, |r| r.max(l.peak_db_left));
            lock_recover(&p).observe_peak_db(peak);
        }
    });
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let after = match mode {
            SoundCheck::Real { .. } => SILENCE_CHECK_AFTER_MS,
            SoundCheck::Test => sundayrec_core::plan_report::TEST_SOUND_CHECK_AFTER_MS,
        };
        tokio::time::sleep(StdDuration::from_millis(after)).await;
        app.unlisten(progress_id);
        app.unlisten(levels_id);
        let engine = app.state::<RecorderEngine>();
        // The SAME session, still capturing: a stop, a replacement or a
        // reconnect inside the minute leaves nothing to judge.
        let still = engine.session_generation() == generation
            && engine.current_state() == sundayrec_core::recorder::RecorderState::Recording;
        let verdict = lock_recover(&probe).verdict(still);
        let take_id = match mode {
            SoundCheck::Test => {
                test_plan::note_sound(verdict);
                return;
            }
            SoundCheck::Real { take_id } => take_id,
        };
        if let Some(alert) = silence_alert(verdict) {
            tracing::warn!(?verdict, "scheduler: the 60 s sound check failed");
            dispatch_scheduler_failure(&app, "scheduled_recording_silent", alert.text(lang));
            if let (Some(id), Some(db)) = (take_id, app.try_state::<Db>()) {
                let detail = format!("{verdict:?}");
                if let Err(e) = crate::db::store::update_scheduled_take(
                    &db.pool,
                    &id,
                    TakeOutcome::Silent,
                    Some(&detail),
                )
                .await
                {
                    tracing::warn!("scheduler: could not log the silent take: {e}");
                }
                notify_health_changed(&app);
            }
        } else {
            tracing::info!(?verdict, "scheduler: the 60 s sound check passed");
        }
    });
}

/// Perform a single scheduled event.
pub(super) async fn fire(
    app: &AppHandle,
    pool: &SqlitePool,
    settings: &Settings,
    ev: &ScheduledEvent,
) {
    match ev.kind {
        ScheduledEventKind::Start => {
            let engine = app.state::<RecorderEngine>();
            // B3: the test take goes through the same start (retries, sound
            // check, stop) but never adopts or interrupts anything and says its
            // result as a receipt, not as notifications.
            if ev.source == TriggerKind::Test {
                test_plan::fire_start(app, pool, settings, &engine).await;
                return;
            }
            // SAFEGUARD: never clobber a recording already in progress (a manual
            // take, or an earlier scheduled one still finalising). Skip + tell the
            // user, leaving the running recording untouched.
            if engine.current_state().is_active() {
                // A manual take begun just before the service has no end of its
                // own: the plan takes it over rather than leave it to run until
                // somebody presses Stop or the disk is full.
                if adopt_running_take(&engine, settings, ev.source) {
                    tracing::info!(
                        "scheduler: a manual recording is already running — adopted it, \
                         the slot's stop ends it"
                    );
                    return;
                }
                tracing::warn!(
                    "scheduler: a recording is already active — skipping the scheduled start"
                );
                notify_skipped_busy(app, settings);
                return;
            }
            // A7: up to three attempts, 20 s apart, the last one from the system
            // default microphone when the configured device was missing. Only
            // when ALL have failed is the failure said (below) — and a denied
            // microphone is said at once, because retrying cannot change it.
            let scheduled_at = fmt_dt(ev.at);
            match start_scheduled(app, &engine, pool, settings, ev.source).await {
                StartOutcome::Started { fallback, attempts } => {
                    // SCHEDULED, as opposed to the manual `start_recording`
                    // command: whether churches actually rely on the
                    // scheduler is the single most useful thing this
                    // counter set can answer.
                    crate::telemetry::counters::count(
                        sundayrec_core::telemetry::CounterName::RecordingStartedScheduled,
                    );
                    claim_session(&engine, ev.source);
                    tracing::info!("scheduler: started scheduled recording");
                    if fallback {
                        notify_fallback_mic(app, settings, ev.source);
                    }
                    // R3-H: «Varsel på PC når opptak starter» — the
                    // unattended case is exactly when this is useful (a
                    // manual start needs no notification; the operator
                    // just pressed the button). Gated; the FAILURE arms
                    // below are not.
                    if should_notify(SchedulerNotice::StartedScheduled, settings) {
                        notify_user(
                            app,
                            APP_TITLE,
                            &AlertText::ScheduledStarted.text(lang_of(settings)),
                        );
                    }
                    let take_id = log_take(
                        app,
                        &scheduled_at,
                        outcome_for_start(attempts, fallback),
                        None,
                    )
                    .await;
                    spawn_sound_check(app, lang_of(settings), SoundCheck::Real { take_id });
                }
                StartOutcome::KeptSlow => {
                    // The start was slow, not broken: the sound IS being
                    // captured. Keep it (and let the slot's stop end it).
                    tracing::warn!(
                        "scheduler: the start outlived 30s but the recording runs — kept"
                    );
                    crate::telemetry::counters::count(
                        sundayrec_core::telemetry::CounterName::RecordingStartedScheduled,
                    );
                    claim_session(&engine, ev.source);
                    let take_id = log_take(app, &scheduled_at, TakeOutcome::Retried, None).await;
                    spawn_sound_check(app, lang_of(settings), SoundCheck::Real { take_id });
                }
                StartOutcome::Preempted => {
                    // Somebody began a recording while we waited to retry: the
                    // same question the top of this arm asked, answered the same way.
                    if adopt_running_take(&engine, settings, ev.source) {
                        tracing::info!(
                            "scheduler: a recording began during the start retries — adopted it"
                        );
                    } else {
                        tracing::warn!(
                            "scheduler: a recording began during the start retries — skipping"
                        );
                        notify_skipped_busy(app, settings);
                    }
                }
                // A scheduled recording that does not start is the single
                // worst thing this app can do quietly: nobody is watching
                // the screen at 11:00, and the service is not repeatable.
                // All of them go through `crate::notify::dispatch_failure`,
                // which no setting can silence.
                StartOutcome::Failed(info) => {
                    tracing::error!("scheduler: scheduled start FAILED after retries: {info:?}");
                    log_take(
                        app,
                        &scheduled_at,
                        TakeOutcome::Failed,
                        Some(&info.detail()),
                    )
                    .await;
                    let lang = lang_of(settings);
                    match info {
                        FailInfo::Start(detail) => dispatch_scheduler_failure(
                            app,
                            "scheduled_start_failed",
                            AlertText::ScheduledStartFailed.fill(lang, &[("detail", &detail)]),
                        ),
                        FailInfo::Timeout => dispatch_scheduler_failure(
                            app,
                            "scheduled_start_timeout",
                            AlertText::ScheduledStartTimeout.text(lang),
                        ),
                        FailInfo::Prepare(detail) => dispatch_scheduler_failure(
                            app,
                            "scheduled_prepare_failed",
                            AlertText::ScheduledPrepareFailed.fill(lang, &[("detail", &detail)]),
                        ),
                    }
                }
            }
        }
        ScheduledEventKind::Stop => {
            let engine = app.state::<RecorderEngine>();
            let is_test = ev.source == TriggerKind::Test;
            // Read BEFORE the stop: a scheduled stop with nothing recording
            // (the start failed, or someone already pressed Stop) used to say
            // «Planlagt opptak avsluttet» about a recording that never ran.
            let verdict = stop_verdict(
                *lock_recover(&SCHEDULED_SESSION),
                ev.source,
                engine.current_state(),
                engine.session_generation(),
                engine.scheduled_stop_ms(),
                crate::util::now_ms() as u64,
            );
            match verdict {
                StopVerdict::Nothing => {
                    tracing::info!("scheduler: stop fired with nothing recording");
                }
                StopVerdict::NotOurs => tracing::info!(
                    "scheduler: stop fired, but the running recording was not started by \
                     this slot — left running"
                ),
                StopVerdict::Moved => tracing::info!(
                    "scheduler: stop fired, but the auto-stop was moved or cancelled — \
                     the recording ends on the operator's deadline"
                ),
                StopVerdict::Stop if is_test => {
                    engine.stop();
                    tracing::info!("scheduler: the test take was stopped");
                }
                StopVerdict::Stop => {
                    engine.stop();
                    tracing::info!("scheduler: stop fired");
                    // R3-H: «Varsel på PC når opptak avsluttes». Fires when the
                    // scheduled stop is DISPATCHED (finalisation continues in
                    // the engine); a stop that later fails to finalise reaches
                    // the operator through the failure dispatch, which is never
                    // gated.
                    if stopped_notice_due(true, settings) {
                        notify_user(
                            app,
                            APP_TITLE,
                            &AlertText::ScheduledStopped.text(lang_of(settings)),
                        );
                    }
                }
            }
            if is_test {
                test_plan::complete(app).await;
            }
        }
        ScheduledEventKind::Reminder => {
            let body = AlertText::Reminder.fill(
                lang_of(settings),
                &[("min", &settings.reminder_minutes.to_string())],
            );
            // Follows the «Varsel» switch; `reminder_minutes` = 0 means the event
            // is never scheduled at all.
            if should_notify(SchedulerNotice::Reminder, settings) {
                notify_user(app, APP_TITLE, &body);
            }
        }
        ScheduledEventKind::Preflight => {
            run_scheduled_preflight(app, pool, settings, ev.source).await;
        }
    }
}

/// «Planlagt opptak hoppet over» — a scheduled start found the recorder busy.
///
/// ALWAYS fires — a skipped scheduled start is a problem report: should_notify
/// pins SkippedBusy on regardless of the notify_start/notify_stop comfort
/// toggles.
pub(super) fn notify_skipped_busy(app: &AppHandle, settings: &Settings) {
    if should_notify(SchedulerNotice::SkippedBusy, settings) {
        notify_user(
            app,
            APP_TITLE,
            &AlertText::ScheduledSkippedBusy.text(lang_of(settings)),
        );
    }
}
