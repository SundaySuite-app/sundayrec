//! Scheduler engine (Fase 5.1) — the impure timer/trigger shell over the pure
//! [`sundayrec_core::schedule`] decision core.
//!
//! Replaces the Electron `src/main/scheduler.ts` + node-schedule. The *decisions*
//! (which weekday/time fires, the reminder/preflight lead offsets, what counts as
//! "active now", which past occurrences are missed) all live in the core and
//! carry the tests. This module owns only what can't be pure:
//!   - reading `Local::now()` and converting it to the core's `NaiveDateTime`
//!     local-wall frame,
//!   - one supervisor task that enumerates upcoming events
//!     ([`sundayrec_core::schedule::upcoming_events`]), sleeps until the nearest,
//!     fires it, then recomputes — woken early by [`SchedulerEngine::reschedule`]
//!     whenever settings change,
//!   - asking [`crate::recorder::opts::build_opts`] for the [`RecordingOpts`]
//!     of a scheduled start and calling the recorder engine directly (so a
//!     scheduled recording runs even when the window is hidden in the tray) —
//!     the opts composition itself is NOT the scheduler's (v0.15 moved it next
//!     to the engine, so the manual path no longer depends on this module),
//!   - firing native reminder/preflight notifications.
//!
//! ## ⚠️ TIMING/HARDWARE-UNVERIFIED
//!
//! The supervisor's wall-clock timing and the recorder hand-off can only be
//! validated on a real run (a clock ticking to a slot time, a mic attached). The
//! logic it delegates to is fully unit-tested; the orchestration here is wired
//! and compiles but has NOT been exercised against a live clock/device. Mac
//! permission prompts (mic/notification) are also a runtime concern.
//!
//! ## Honest gaps
//!
//! - **Missed occurrences are not history rows.** [`check_missed`] emits them,
//!   notifies once per occurrence (the `notify_seen` ledger) and, when a wake
//!   was due, logs them to the wake-failure ring — but the `recording` table
//!   has no `status` column, so a missed Sunday never appears in the library.

use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration as StdDuration;

use chrono::{Local, NaiveDateTime, TimeZone};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::Notify;
use ts_rs::TS;

use sundayrec_core::alerts::AlertText;
use sundayrec_core::lang::Lang;
use sundayrec_core::plan_guard::{
    AttemptDevice, GapVerdict, RetryDecision, SILENCE_CHECK_AFTER_MS, START_ATTEMPTS,
    START_RETRY_GAP_MS, SoundProbe, StartFailure, WAKE_POLL_MS, WatchdogGuard, WatchdogVerdict,
    classify_start_error, gap_verdict, next_sleep_cap_ms, post_sleep, resume_needs_keep_awake,
    retry_decision, silence_alert, wake_jump_detected, watchdog_verdict,
};
use sundayrec_core::plan_report::{
    MissedReason, TakeOutcome, infer_missed_reason, outcome_for_start,
};
use sundayrec_core::schedule::SlotOptions;
use sundayrec_core::schedule::{
    ActiveTrigger, CoveredWindow, MISSED_WINDOW_MS, STOP_SETTLE_MS, ScheduledEvent,
    ScheduledEventKind, TriggerKind, active_within, enumeration_base, events_due,
    fire_after_missed_net, late_start_already_covered, late_start_choice, minutes_until_stop,
    missed_recordings, next_recording, planned_duration_minutes, scheduled_max_minutes,
    upcoming_dates, upcoming_events,
};
use sundayrec_core::settings::Settings;
use sundayrec_core::wake::{background_wake_log_action, should_block, wake_failure_notice_key};

use crate::db::Db;
use crate::error::AppResult;
use crate::notify::APP_TITLE;
use crate::power::KeepAwake;
use crate::recorder::engine::RecorderEngine;
use crate::settings;
use crate::util::lock_recover;

mod test_plan;

/// How far ahead the supervisor enumerates events before sleeping. A weekly slot
/// recurs at most every 7 days, so 8 always captures the next occurrence of
/// every active timer.
const HORIZON_DAYS: i64 = 8;

/// How many days of upcoming starts the status command reports.
const UPCOMING_DAYS: i64 = 14;

/// How many days of upcoming starts wake scheduling considers (8 weeks, A3).
const WAKE_HORIZON_DAYS: i64 = sundayrec_core::wake_layout::WAKE_HORIZON_DAYS;

/// How long the supervisor waits before reading the settings again after a
/// failed read (a transient db error), keeping the last good plan meanwhile.
const SETTINGS_RETRY: StdDuration = StdDuration::from_secs(30);

/// How long the supervisor parks when no event is scheduled at all. A
/// reschedule signal wakes it sooner; this is the safety net for a signal that
/// never comes (a settings write that did not call `reschedule()`).
const IDLE_RECHECK: StdDuration = StdDuration::from_secs(5 * 60);

/// How long a scheduled Start waits for a Stop fired just before it (same
/// instant, back-to-back recordings) to release the recorder.
const STOP_SETTLE: StdDuration = StdDuration::from_millis(STOP_SETTLE_MS);

/// How many EXPECTED background wake failures (needs-admin / disabled / the
/// prompt dismissed) this process has already reported.
///
/// The supervisor re-runs on every settings change and every timer, so the
/// choice is between one log line per pass and none at all — and "none at all"
/// is what shipped: `permission`, the failure that means this machine will sleep
/// through the service, was filtered to silence. One report per launch, the rest
/// counted. It re-arms on the next start, which is also the next time the
/// answer can have changed.
static QUIET_WAKE_REPORTS: AtomicU32 = AtomicU32::new(0);

/// Emitted whenever the next scheduled start changes — payload is an ISO-like
/// local string (`YYYY-MM-DDTHH:MM:SS`) or `null`. Drives the tray tooltip / UI.
pub const NEXT_EVENT: &str = "scheduler://next";
/// Emitted when [`check_missed`] finds scheduled recordings that never ran.
pub const MISSED_EVENT: &str = "scheduler://missed";
/// Emitted when a scheduled recording could not be started or prepared —
/// payload is the stable failure code. The native notification is said once;
/// this is what keeps the menu-bar icon amber afterwards.
pub const FAILURE_EVENT: &str = "scheduler://failure";

// ─────────────────────────────────────────────────────────────────────────────
//   Engine (Tauri-managed state)
// ─────────────────────────────────────────────────────────────────────────────

/// Managed-state handle for the scheduler supervisor. At most one supervisor
/// task runs; [`reschedule`](Self::reschedule) wakes it to recompute.
pub struct SchedulerEngine {
    /// Wakes the supervisor to recompute (settings changed / manual reschedule).
    notify: Arc<Notify>,
    /// Guards against spawning the supervisor twice.
    started: Mutex<bool>,
    /// Cached nearest future start, for synchronous status reads.
    next: Arc<Mutex<Option<NaiveDateTime>>>,
    /// A4: the wake detector saw the machine resume (or the clock jump) since the
    /// supervisor last looked. Read-and-cleared by the supervisor, which then
    /// ALWAYS runs the missed-recording net.
    resumed: Arc<AtomicBool>,
    /// A6: the watchdog's way of ending a hung supervisor. The supervisor's
    /// future is dropped on this signal and [`crate::supervise`] re-spawns it.
    cancel: Arc<Notify>,
}

impl Default for SchedulerEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl SchedulerEngine {
    pub fn new() -> Self {
        Self {
            notify: Arc::new(Notify::new()),
            started: Mutex::new(false),
            next: Arc::new(Mutex::new(None)),
            resumed: Arc::new(AtomicBool::new(false)),
            cancel: Arc::new(Notify::new()),
        }
    }

    /// Spawn the supervisor loop (idempotent). Called once at setup with the app
    /// handle, through which the supervisor reaches the db pool + recorder engine.
    ///
    /// SAFEGUARD: the supervisor runs inside a SUPERVISING wrapper that re-spawns
    /// it if it ever ends — a panic unwinds the inner task and its `JoinHandle`
    /// resolves, so we restart it after a short delay. A silently-dead scheduler
    /// would miss EVERY future recording, which for a church recorder is the worst
    /// possible failure; this makes that self-healing.
    ///
    /// E2.2: that wrapper used to live here, inline, and was the only one in the
    /// app. It now lives in [`crate::supervise`] — same 300 s healthy threshold,
    /// same 5 s → 30 s backoff, same escalate-once-at-three, same wording — so
    /// every other long-lived task gets it too and there is one implementation
    /// to fix rather than seven to remember.
    pub fn start(&self, app: AppHandle) {
        {
            let mut started = lock_recover(&self.started);
            if *started {
                return;
            }
            *started = true;
        }
        test_plan::spawn_leftover_sweep(app.clone());
        let notify = self.notify.clone();
        let next = self.next.clone();
        let resumed = self.resumed.clone();
        let cancel = self.cancel.clone();
        let sup_app = app.clone();
        let alert = crate::supervise::TaskAlert {
            title: Some(AlertText::SchedulerTaskTitle),
            body: AlertText::SchedulerTaskBody,
        };
        crate::supervise::supervised_spawn(app.clone(), "scheduler::supervisor", alert, {
            let cancel = cancel.clone();
            move || {
                let (app, notify, next, resumed, cancel) = (
                    sup_app.clone(),
                    notify.clone(),
                    next.clone(),
                    resumed.clone(),
                    cancel.clone(),
                );
                async move {
                    // A6: the watchdog ends a HUNG supervisor by dropping its
                    // future here; the wrapper above sees it end and re-spawns it.
                    tokio::select! {
                        _ = supervisor(app, notify, next, resumed) => {}
                        _ = cancel.notified() => {
                            tracing::error!(
                                "scheduler: the supervisor was stopped by the watchdog (it hung)"
                            );
                        }
                    }
                }
            }
        });
        // A6: the watchdog itself is supervised too — a dead watchdog would be
        // the same silent failure one level up.
        let wd_app = app.clone();
        crate::supervise::supervised_spawn(
            app.clone(),
            "scheduler::watchdog",
            crate::supervise::TaskAlert {
                title: Some(AlertText::SchedulerTaskTitle),
                body: AlertText::SchedulerTaskBody,
            },
            move || watchdog(wd_app.clone(), cancel.clone()),
        );
        // A4: notice the machine waking up. Plain thread, no runtime: it must
        // keep ticking when the async runtime is what is stuck.
        spawn_wake_watch(self.resumed.clone(), self.notify.clone());
    }

    /// A4: the machine resumed from sleep (or the clock jumped). Wakes the
    /// supervisor with a signal that ALWAYS runs the missed-recording net — it
    /// cannot rely on its own oversleep arithmetic, which a short nap defeats.
    pub fn notify_resume(&self) {
        self.resumed.store(true, Ordering::SeqCst);
        self.notify.notify_one();
    }

    /// Wake the supervisor to recompute its timers (e.g. after settings save).
    pub fn reschedule(&self) {
        self.notify.notify_one();
    }

    /// The cached nearest future start, if any.
    pub fn next_recording(&self) -> Option<NaiveDateTime> {
        *lock_recover(&self.next)
    }
}

// ─────────────────────────────────────────────────────────────────────────────
//   Supervisor loop
// ─────────────────────────────────────────────────────────────────────────────

// ─────────────────────────────────────────────────────────────────────────────
//   Heartbeat, watchdog and the wake detector (A4, A6)
// ─────────────────────────────────────────────────────────────────────────────

/// The supervisor's pulse, for the watchdog (A6).
///
/// Two atomics and nothing else: when to worry (`awaiting`: the start the
/// supervisor is working towards) and whether it is alive (`last`). A hung
/// supervisor stops beating but keeps `awaiting` — so a start that came and went
/// during the hang reads as OVERDUE, which is exactly what the watchdog needs
/// and `next_recording` (forward-looking) cannot say.
struct Heartbeat {
    last_ms: AtomicU64,
    awaiting: AtomicI64,
}

/// `awaiting` value for «no start ahead».
const NO_START: i64 = i64::MIN;

impl Heartbeat {
    const fn new() -> Self {
        Self {
            last_ms: AtomicU64::new(0),
            awaiting: AtomicI64::new(NO_START),
        }
    }

    fn beat(&self) {
        self.last_ms.store(mono_ms(), Ordering::SeqCst);
    }

    fn set_awaiting(&self, at: Option<NaiveDateTime>) {
        let v = at.map_or(NO_START, |a| a.and_utc().timestamp_millis());
        self.awaiting.store(v, Ordering::SeqCst);
    }

    /// Age of the last beat on the MONOTONIC clock (`now_mono_ms` from
    /// [`mono_ms`]); `None` until the supervisor has beaten once (a supervisor
    /// that has not started yet is not a hung one). The wall clock would read a
    /// whole night's sleep as a hung supervisor on the first tick after wake.
    fn age_ms(&self, now_mono_ms: u64) -> Option<u64> {
        match self.last_ms.load(Ordering::SeqCst) {
            0 => None,
            last => Some(now_mono_ms.saturating_sub(last)),
        }
    }

    /// Milliseconds from `now` to the start being awaited (negative = overdue).
    fn ms_to_awaited(&self, now: NaiveDateTime) -> Option<i64> {
        match self.awaiting.load(Ordering::SeqCst) {
            NO_START => None,
            at => Some(at - now.and_utc().timestamp_millis()),
        }
    }
}

static HEARTBEAT: Heartbeat = Heartbeat::new();

/// Milliseconds on the monotonic clock since the first call, plus one (so it is
/// never 0, which means «no beat yet»).
fn mono_ms() -> u64 {
    static ANCHOR: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    ANCHOR
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_millis() as u64
        + 1
}

/// How often the watchdog looks.
const WATCHDOG_TICK: StdDuration = StdDuration::from_secs(30);

/// A6: if the supervisor has not beaten for two minutes while a start is within
/// ten minutes (or already overdue), tell the operator natively and end the
/// supervisor so [`crate::supervise`] re-spawns it.
///
/// Never twice within five minutes: a restart that does not cure the hang must
/// not become a notification storm in the middle of a service.
async fn watchdog(app: AppHandle, cancel: Arc<Notify>) {
    let mut last_action: Option<std::time::Instant> = None;
    let mut guard = WatchdogGuard::default();
    let mut last_wall = crate::util::now_ms();
    let mut last_mono = std::time::Instant::now();
    loop {
        tokio::time::sleep(WATCHDOG_TICK).await;
        let wall_delta = crate::util::now_ms() - last_wall;
        let mono_delta = last_mono.elapsed().as_millis() as i64;
        last_wall = crate::util::now_ms();
        last_mono = std::time::Instant::now();
        // B2: the «app was running» pulse the next launch reads to tell a closed
        // app from a sleeping machine. Same tick, so it adds no task of its own.
        if let Some(db) = app.try_state::<Db>() {
            crate::plan_health::pulse(&db.pool).await;
        }
        let now = Local::now().naive_local();
        let Some(age) = HEARTBEAT.age_ms(mono_ms()) else {
            continue;
        };
        let raw = watchdog_verdict(age, HEARTBEAT.ms_to_awaited(now));
        // A wake from sleep must not read as a hung supervisor: skip the tick
        // that saw the clock jump and ask for two stale ticks after it.
        let jumped = wake_jump_detected(wall_delta, mono_delta);
        if guard.judge(raw, jumped) != WatchdogVerdict::Hung {
            continue;
        }
        if last_action.is_some_and(|t| t.elapsed() < StdDuration::from_secs(300)) {
            continue;
        }
        last_action = Some(std::time::Instant::now());
        tracing::error!(
            age_ms = age,
            "scheduler: NO HEARTBEAT while a start is near or overdue — restarting the supervisor"
        );
        dispatch_scheduler_failure(
            &app,
            "scheduler_hung",
            AlertText::SchedulerHung.text(crate::ui_lang::current()),
        );
        // Re-arm the pulse so the fresh supervisor starts from «alive».
        HEARTBEAT.beat();
        cancel.notify_one();
    }
}

/// A4: a thread that notices the machine waking up.
///
/// Every [`WAKE_POLL_MS`] it reads the WALL clock and compares the advance with
/// the nominal period ([`wake_jump_detected`]). A sleeping machine freezes the
/// thread's own sleep, so after the resume the wall clock is hours ahead of what
/// five seconds should have been. That works the same on macOS and Windows and
/// needs no native dependency — an `NSWorkspaceDidWakeNotification` /
/// `WM_POWERBROADCAST` listener was the alternative and was left out on
/// purpose: a jump detector also catches a manual clock change, which is just as
/// good a reason to re-read the plan, and it cannot be broken by an event the OS
/// forgot to deliver. (It cannot see a nap shorter than its threshold either —
/// the supervisor's own oversleep check and the 20 s sleep cap cover those.)
fn spawn_wake_watch(resumed: Arc<AtomicBool>, notify: Arc<Notify>) {
    let spawned = std::thread::Builder::new()
        .name("wake-watch".into())
        .spawn(move || {
            let mut last_wall = crate::util::now_ms();
            loop {
                std::thread::sleep(StdDuration::from_millis(WAKE_POLL_MS));
                let wall = crate::util::now_ms();
                if wake_jump_detected(wall - last_wall, WAKE_POLL_MS as i64) {
                    tracing::info!(
                        jump_ms = wall - last_wall,
                        "scheduler: the machine resumed (or the clock jumped) — waking the supervisor"
                    );
                    resumed.store(true, Ordering::SeqCst);
                    notify.notify_one();
                }
                last_wall = wall;
            }
        });
    if let Err(e) = spawned {
        tracing::warn!("scheduler: could not start the wake detector: {e}");
    }
}

/// Open or close the supervisor's keep-awake window for this pass (F2-W5).
///
/// One line, but its own function for two reasons: the supervisor cannot be
/// unit-tested (it needs an `AppHandle` and a db pool), and a copy of this
/// expression written in a test would be free to drift from the one that ships.
/// The tests below call exactly this.
///
/// The decision is [`should_block`] — "is any upcoming start within
/// [`BLOCKER_SOON_MS`](sundayrec_core::wake::BLOCKER_SOON_MS)" — and it is
/// re-asked every pass, so the window closes on its own when the start passes
/// without one (the app was hidden, the slot was deleted, the machine came back
/// late) rather than needing a matching release somewhere.
fn drive_keep_awake(keep: &mut KeepAwake, upcoming: &[NaiveDateTime], now: NaiveDateTime) {
    keep.set(should_block(upcoming, now));
}

async fn supervisor(
    app: AppHandle,
    notify: Arc<Notify>,
    next_cache: Arc<Mutex<Option<NaiveDateTime>>>,
    resumed: Arc<AtomicBool>,
) {
    // The late-start safety net (`check_missed`) fires once at startup — an
    // app (re)launched at 11:20 for an 11:00 service must still start the
    // recording (Electron recovered up to 60 min in). It ALSO fires after a
    // suspected system sleep / clock jump (see the oversleep check below):
    // `next_occurrence` only looks FORWARD, so a start that passed while the
    // lid was closed would otherwise wait a whole week.
    //
    // `owed` until a pass has really run: a check that could not read the plan
    // proves nothing, so it is asked again soon instead of being ticked off.
    let mut missed_check_owed = true;
    // F2-W5: the supervisor's own keep-awake block, opened and closed by
    // [`drive_keep_awake`] once per pass. It lives OUTSIDE the loop because it
    // has to survive from one pass to the next — a block re-taken every pass
    // would be a stack, and one dropped at the end of every pass would leave
    // the machine free to sleep between two ticks. If this task dies, its
    // `Drop` releases and the re-spawned supervisor re-opens the window on its
    // first pass.
    let mut keep_awake = KeepAwake::new(crate::power::blocker(), "scheduled recording is due");
    // The last settings that read cleanly. A failed read must not become an
    // empty plan (the supervisor would then park with nothing to fire).
    let mut last_good: Option<Settings> = None;
    // When the last group of events fired. The next enumeration starts from
    // here, not from «now», so events that share that instant are not
    // mistaken for the past (see `enumeration_base`).
    let mut fired_through: Option<NaiveDateTime> = None;
    // A3: the armed wake layout is loaded (and read back) once per process.
    let mut wake_restored = false;
    loop {
        HEARTBEAT.beat();
        let pool = match app.try_state::<Db>() {
            Some(db) => db.pool.clone(),
            None => {
                // DB not ready yet — wait for a reschedule signal and retry.
                HEARTBEAT.set_awaiting(None);
                notify.notified().await;
                continue;
            }
        };

        if missed_check_owed {
            match check_missed(&app, &pool).await {
                Ok(missed) => {
                    missed_check_owed = false;
                    if !missed.is_empty() {
                        tracing::info!("scheduler: missed-check reported {}", missed.len());
                    }
                }
                Err(e) => tracing::warn!("scheduler: missed-check failed, asking again: {e}"),
            }
        }

        let (settings, load_failed) = match settings::load(&pool).await {
            Ok(s) => {
                last_good = Some(s.clone());
                (s, false)
            }
            Err(e) => match &last_good {
                Some(prev) => {
                    tracing::warn!(
                        "scheduler: settings read failed ({e}) — keeping the last good plan, \
                         retrying in {}s",
                        SETTINGS_RETRY.as_secs()
                    );
                    (prev.clone(), true)
                }
                None => {
                    tracing::warn!(
                        "scheduler: settings read failed ({e}) — no plan yet, retrying in {}s",
                        SETTINGS_RETRY.as_secs()
                    );
                    tokio::select! {
                        _ = tokio::time::sleep(SETTINGS_RETRY) => {}
                        _ = notify.notified() => {}
                    }
                    continue;
                }
            },
        };

        let now = Local::now().naive_local();

        // Cache + broadcast the next start.
        // `active_slots()` and not `slots`: the level-1 switch «Ta opp
        // automatisk» is a flag now, not an empty list. See
        // `Settings::active_slots`.
        let nxt = next_recording(settings.active_slots(), now);
        *lock_recover(&next_cache) = nxt;
        let _ = app.emit(NEXT_EVENT, nxt.map(fmt_dt));

        let upcoming = upcoming_dates(settings.active_slots(), now, WAKE_HORIZON_DAYS);

        // F2-W5: keep the machine awake while a start is imminent. Deliberately
        // NOT inside the `wake_from_sleep` branch below — the two answer
        // different questions. Waking a sleeping machine is opt-in and can need
        // an admin prompt; *not falling asleep* in the half hour before a start
        // the operator has scheduled is unconditional, and it is the leg the
        // wake mechanism itself depends on: a Windows box our timer resumes at
        // T−10 min is subject to the 2-minute unattended-sleep timeout, so
        // without this it can be asleep again before the recording is due.
        drive_keep_awake(&mut keep_awake, &upcoming, now);

        // Schedule OS wake-from-sleep timers for upcoming recordings (Fase 5.2).
        // Non-admin (no prompt) from the supervisor — the WakeEngine dedups so an
        // unchanged schedule is a cheap no-op. A user-initiated reschedule (which
        // may prompt for admin) goes through the `wake_reschedule` command.
        // With «Vekk maskinen» OFF the engine still runs, to take down what an
        // earlier run armed (a Task Scheduler task, a pmset repeat) — and says
        // nothing about it.
        if let Some(wake) = app.try_state::<crate::wake::WakeEngine>() {
            // A3: the first pass of the process loads what the last run armed
            // (so a restart with an unchanged plan neither re-fails nor
            // re-notifies) and reads the OS back once — if what we persisted is
            // not what the OS holds (`pmset repeat cancel`, a deleted task), the
            // state is dropped and this pass re-applies it.
            if !wake_restored {
                wake_restored = true;
                wake.restore(&pool, now).await;
                let expected = sundayrec_core::wake::wake_points(
                    &upcoming,
                    now,
                    sundayrec_core::wake::WAKE_LEAD_MINUTES,
                );
                if settings.wake_from_sleep
                    && !expected.is_empty()
                    && crate::wake::verify_scheduled_wakes(&expected)
                        .await
                        .has_mismatch
                {
                    tracing::info!(
                        "scheduler: the OS does not hold the wakes the last run armed — re-arming"
                    );
                    wake.invalidate();
                }
            }
            let res = wake
                .reschedule(&upcoming, now, settings.wake_from_sleep, false)
                .await;
            if !settings.wake_from_sleep {
                // Taking an old wake down is housekeeping, never a notice.
                if !res.ok && res.reason.as_deref() != Some("disabled") {
                    tracing::debug!(reason = ?res.reason, "scheduler: could not take down the old wake");
                }
            } else {
                // Best-effort from the supervisor (non-admin, no prompt) — but
                // "best-effort" used to mean `permission`/`disabled`/`cancelled`
                // were filtered to SILENCE, and `permission` is the failure that
                // matters most: this pass may not prompt, the interactive
                // `wake_reschedule` is the only path that can, and if nobody
                // presses it the machine sleeps through the service. Filtered to
                // nothing, the first evidence was a missing recording.
                //
                // The supervisor re-runs on every settings change and every
                // timer, so the expected failures are reported ONCE per launch
                // and silently counted after that
                // (`background_wake_log_action`). A real failure still logs
                // every time, and never spends that one report.
                let quiet_so_far = QUIET_WAKE_REPORTS.load(Ordering::Relaxed);
                let action =
                    background_wake_log_action(res.ok, res.reason.as_deref(), quiet_so_far);
                if action.logs() {
                    tracing::warn!(
                        reason = ?res.reason,
                        message = ?res.message,
                        "scheduler: background wake reschedule failed — the machine may not \
                         wake for the next recording. An admin-capable retry is the «Registrer \
                         vekkinger» button (`wake_reschedule`); further notices of this kind \
                         are counted, not logged, until the next launch"
                    );
                }
                if action.counts() {
                    QUIET_WAKE_REPORTS.fetch_add(1, Ordering::Relaxed);
                }
                // …and the operator, once per launch per kind. The log answers
                // "was the wake ever armed?" for whoever debugs; this is the
                // volunteer's only chance to hear it before the service.
                // Never about a plan that has no wake points: there is nothing to
                // be «not armed» for, and an old wake that cannot be cancelled
                // without a password is told calmly in the plan health instead.
                let has_points = !sundayrec_core::wake::wake_points(
                    &upcoming,
                    now,
                    sundayrec_core::wake::WAKE_LEAD_MINUTES,
                )
                .is_empty();
                if has_points
                    && let Some(key) = wake_failure_notice_key(res.ok, res.reason.as_deref())
                    && first_wake_notice(key)
                {
                    notify_user(
                        &app,
                        APP_TITLE,
                        &AlertText::WakeNotArmed.text(lang_of(&settings)),
                    );
                }
            }
        }

        let mut events = upcoming_events(
            settings.active_slots(),
            enumeration_base(now, fired_through),
            settings.reminder_minutes,
            HORIZON_DAYS,
        );
        // B3: a pending «Test planen» take joins the queue as two more events.
        events.extend(test_plan::pending_events());
        events.sort_by_key(|e| (e.at, e.kind.fire_rank()));

        // A6: what the watchdog measures «overdue» against — the next START.
        let next_start = events
            .iter()
            .find(|e| e.kind == ScheduledEventKind::Start)
            .map(|e| e.at);
        HEARTBEAT.set_awaiting(next_start);

        let Some(ev) = events.first().cloned() else {
            // Nothing scheduled ahead — sleep until a reschedule wakes us, but
            // never for good: re-read the plan every few minutes (and sooner
            // after a failed read).
            let park = if load_failed || missed_check_owed {
                SETTINGS_RETRY
            } else {
                IDLE_RECHECK
            };
            tokio::select! {
                _ = tokio::time::sleep(park) => {}
                _ = notify.notified() => {}
            }
            continue;
        };

        let wait_ms = (ev.at - Local::now().naive_local())
            .num_milliseconds()
            .max(0) as u64;
        // SAFEGUARD: never `sleep` a multi-day wait in one go — a tokio timer can
        // drift / under-count across macOS system-sleep, and a clock change (NTP /
        // DST) mid-wait would make the recording fire late or never. Cap the sleep
        // so we re-evaluate against the real wall clock at least every few minutes;
        // only FIRE when this sleep covers the WHOLE remaining wait (otherwise it's
        // a periodic re-check → loop + recompute).
        //
        // A4: near an event the cap drops from five minutes to 20 s
        // (`next_sleep_cap_ms`), so a machine that resumes and dozes off again
        // within Windows' two-minute unattended-sleep timeout is caught by the
        // next tick. The sleep covers the whole wait exactly when it IS the wait.
        let mut sleep_ms = next_sleep_cap_ms(wait_ms);
        let mut fire_now = wait_ms <= sleep_ms;
        if (load_failed || missed_check_owed) && sleep_ms > SETTINGS_RETRY.as_millis() as u64 {
            // Re-read the settings (or ask the net again) soon; fire only when this sleep reaches the event.
            sleep_ms = SETTINGS_RETRY.as_millis() as u64;
            fire_now = false;
        }

        let slept_from = Local::now().naive_local();
        let timer_won = tokio::select! {
            _ = tokio::time::sleep(StdDuration::from_millis(sleep_ms)) => true,
            // Settings changed / a resume signal — fall through to recompute.
            _ = notify.notified() => false,
        };
        HEARTBEAT.beat();

        // A5: the oversleep check runs WHICHEVER branch won. Oversleep = the wall
        // clock advanced far beyond the requested sleep → the machine slept (or
        // the clock jumped). A start that passed during that gap is invisible to
        // the forward-only `next_occurrence`, so run the late-start net before the
        // normal recompute. It used to sit inside the timer arm only: a `notify`
        // that won the `select!` right after a wake skipped it, the loop
        // recomputed from «now», and the start that had just passed was dropped.
        // `resumed` (A4) forces the net even after a nap too short for the
        // arithmetic.
        let wall_elapsed_ms = (Local::now().naive_local() - slept_from).num_milliseconds();
        let resumed_now = resumed.swap(false, Ordering::SeqCst);
        let post = post_sleep(wall_elapsed_ms, sleep_ms, resumed_now, timer_won, fire_now);
        if resumed_now {
            // A4: the keep-awake block FIRST, before anything slow — a machine
            // that resumes 10 minutes before a start must not get the chance to
            // doze off again while the net below runs.
            let to_next = next_start.map(|at| (at - Local::now().naive_local()).num_milliseconds());
            if resume_needs_keep_awake(to_next) {
                keep_awake.set(true);
            }
        }
        let mut net_ran = false;
        if post.run_net {
            tracing::info!(
                wall_elapsed_ms,
                sleep_ms,
                resumed = resumed_now,
                timer_won,
                "scheduler: overslept or resumed — running the missed-recording net"
            );
            match check_missed(&app, &pool).await {
                Ok(_) => net_ran = true,
                Err(e) => {
                    // Not run: whatever is due fires as usual (`net_ran` stays
                    // false), and a start that passed in the gap is asked for again
                    // at the top of the next pass.
                    missed_check_owed = true;
                    tracing::warn!("scheduler: post-sleep missed-check failed, asking again: {e}");
                }
            }
            HEARTBEAT.beat();
        }
        if post.fire {
            // Fire EVERYTHING that is due, not just `ev`: a recording
            // that starts the moment another ends shares its instant,
            // and re-enumerating from «now» would drop it as past.
            // `fire_at` is `ev.at`, not the clock: after an oversleep
            // the clock is hours past a queue of stale events that the
            // missed-net has just dealt with, and what came due while
            // firing is picked up by `enumeration_base`.
            let fire_at = ev.at;
            let mut stopped = false;
            for due in events_due(&events, fire_at) {
                if !fire_after_missed_net(due.kind, net_ran) {
                    continue;
                }
                if due.kind == ScheduledEventKind::Start && stopped {
                    // `stop()` only dispatches; give the recorder a
                    // moment to let go before the next Start asks.
                    settle_after_stop(&app).await;
                }
                stopped |= due.kind == ScheduledEventKind::Stop;
                fire(&app, &pool, &settings, &due).await;
                HEARTBEAT.beat();
            }
            // Replaces the old 1 s FIRE_GUARD: nothing at or before
            // `fire_at` is enumerated again.
            fired_through = Some(fire_at);
        }
        // else: periodic re-check — recompute against the fresh clock.
    }
}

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
struct ScheduledSession {
    generation: u64,
    source: TriggerKind,
    /// When it was claimed (local wall clock) — a claim at or after an
    /// occurrence's start is THAT occurrence's, a week-old one is not.
    at: NaiveDateTime,
}

static SCHEDULED_SESSION: Mutex<Option<ScheduledSession>> = Mutex::new(None);

/// Remember that the session `engine` just started belongs to `source`.
fn claim_session(engine: &RecorderEngine, source: TriggerKind) {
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
enum StopVerdict {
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

fn stop_verdict(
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
fn should_adopt(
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
fn adopt_running_take(engine: &RecorderEngine, settings: &Settings, source: TriggerKind) -> bool {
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
fn start_plan(settings: &Settings, kind: TriggerKind, now: NaiveDateTime) -> (Option<String>, u32) {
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
async fn settle_after_stop(app: &AppHandle) {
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
enum StartOutcome {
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
enum FailInfo {
    /// The engine refused (the error text).
    Start(String),
    /// The 30 s bound ran out and nothing was recording.
    Timeout,
    /// The recording options could not be built (the error text).
    Prepare(String),
}

impl FailInfo {
    /// The one-line detail for the sentences that carry `{detail}`.
    fn detail(&self) -> String {
        match self {
            FailInfo::Start(d) | FailInfo::Prepare(d) => d.clone(),
            FailInfo::Timeout => "timed out after 30 s".to_string(),
        }
    }
}

/// Sleep `ms` in short steps, beating the watchdog's pulse — a retry wait is
/// long enough that the supervisor would otherwise look hung.
async fn sleep_beating(ms: u64) {
    let deadline = tokio::time::Instant::now() + StdDuration::from_millis(ms);
    while tokio::time::Instant::now() < deadline {
        HEARTBEAT.beat();
        let left = deadline - tokio::time::Instant::now();
        tokio::time::sleep(left.min(StdDuration::from_secs(5))).await;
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
async fn start_scheduled(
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
fn notify_fallback_mic(app: &AppHandle, settings: &Settings, kind: TriggerKind) {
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
enum SoundCheck {
    /// A planned take; `take_id` is its line in the take log, if one was written.
    Real { take_id: Option<String> },
    /// The test take.
    Test,
}

fn spawn_sound_check(app: &AppHandle, lang: Lang, mode: SoundCheck) {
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
async fn fire(app: &AppHandle, pool: &SqlitePool, settings: &Settings, ev: &ScheduledEvent) {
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
fn notify_skipped_busy(app: &AppHandle, settings: &Settings) {
    if should_notify(SchedulerNotice::SkippedBusy, settings) {
        notify_user(
            app,
            APP_TITLE,
            &AlertText::ScheduledSkippedBusy.text(lang_of(settings)),
        );
    }
}

// ─────────────────────────────────────────────────────────────────────────────
//   Preflight + missed-check
// ─────────────────────────────────────────────────────────────────────────────

/// B4: add a line to the scheduled-take log and tell the renderer the health
/// picture may have changed. Best-effort: a log that cannot be written must
/// never get in the way of the recording itself. Returns the row id.
async fn log_take(
    app: &AppHandle,
    scheduled_at: &str,
    outcome: TakeOutcome,
    detail: Option<&str>,
) -> Option<String> {
    let db = app.try_state::<Db>()?;
    let id = match crate::db::store::insert_scheduled_take(
        &db.pool,
        crate::util::now_ms(),
        scheduled_at,
        outcome,
        detail,
    )
    .await
    {
        Ok(id) => Some(id),
        Err(e) => {
            tracing::warn!("scheduler: could not write the take log: {e}");
            None
        }
    };
    notify_health_changed(app);
    id
}

/// The renderer re-reads the plan health when it hears this.
pub const HEALTH_EVENT: &str = "plan://health";

fn notify_health_changed(app: &AppHandle) {
    let _ = app.emit(HEALTH_EVENT, ());
}

/// [`planned_minutes_for`] for the plan-health report.
pub(crate) fn planned_minutes(settings: &Settings, kind: TriggerKind) -> Option<u32> {
    planned_minutes_for(settings, kind)
}

/// When the pending test take starts, if one is planned.
pub(crate) fn test_plan_start_at() -> Option<NaiveDateTime> {
    test_plan::start_at()
}

/// B3: plan the test take. See [`test_plan::start`].
pub(crate) fn test_plan_start(
    app: &AppHandle,
    engine: &SchedulerEngine,
    settings: &Settings,
) -> Result<NaiveDateTime, sundayrec_core::plan_report::TestRefusal> {
    test_plan::start(app, engine, settings)
}

/// B3: drop a pending test take (before it started).
pub(crate) fn test_plan_cancel(engine: &SchedulerEngine) -> bool {
    test_plan::cancel(engine)
}

/// How long the slot `kind` is planned to record — what the preflight
/// sizes the free disk against. `None` when the source is gone or degenerate.
fn planned_minutes_for(settings: &Settings, kind: TriggerKind) -> Option<u32> {
    match kind {
        TriggerKind::Slot(i) => {
            let slot = settings.active_slots().get(i)?;
            planned_duration_minutes(&slot.start, &slot.stop, slot.max.unwrap_or(0).max(0) as u32)
        }
        TriggerKind::Test => Some((sundayrec_core::plan_report::TEST_LEN_SECS / 60) as u32),
    }
}

async fn run_scheduled_preflight(
    app: &AppHandle,
    pool: &SqlitePool,
    settings: &Settings,
    kind: TriggerKind,
) {
    use sundayrec_core::preflight::PreflightSeverity;
    let documents = crate::save_folder::documents_dir(app);
    let planned = planned_minutes_for(settings, kind);
    // C2: the slot's own microphone and camera are the ones checked.
    let outcome = crate::preflight::run_preflight_for(
        pool,
        documents.as_deref(),
        planned,
        slot_options(settings, kind).as_ref(),
    )
    .await;
    // B2: keep the plan-health reading current right when it matters.
    crate::plan_health::remember_preflight(app, &settings_for(settings, kind), &outcome).await;
    let findings = outcome.findings;
    let errors: Vec<_> = findings
        .iter()
        .filter(|f| f.severity == PreflightSeverity::Error)
        .collect();
    if let Some(first) = errors.first() {
        // ALWAYS fires — a preflight ERROR half an hour before a service is a
        // problem report: should_notify pins PreflightFinding on regardless of
        // the notify_start/notify_stop comfort toggles.
        if should_notify(SchedulerNotice::PreflightFinding, settings) {
            // F2-I18N-R2: BOTH halves are localized now. The finding carries a
            // `PreflightCode`, and the code names its own `AlertText` arm — so
            // the notification is written in the volunteer's language rather
            // than in the engine's. `message` (English) remains the reserve
            // for a finding with no code, which is only ever one the SHELL
            // built; the scheduler never sees those, so in practice this is
            // the total-function branch and not a fallback anybody hits.
            let lang = lang_of(settings);
            let body = preflight_notification_body(first, lang);
            notify_user(app, &AlertText::PreflightTitle.text(lang), &body);
        }
    }

    // The preflight card only appears if someone opens the app. A configured
    // mixer that is not plugged in, half an hour before a scheduled recording,
    // is the single most common and most preventable cause of a lost service —
    // so it also goes out as a live warning, carrying the device NAME so the
    // operator knows what to go and find.
    if !outcome.facts.device_present {
        let name = outcome.device_name.unwrap_or_default();
        crate::notify::warn(
            app,
            sundayrec_core::notify::BackendWarning::error(
                sundayrec_core::notify::code::DEVICE_MISSING,
            )
            .msg(format!("The audio device \"{name}\" is not connected."))
            .param("device", name),
        );
    }

    // B2: say it when the machine is not set to wake for this recording. No
    // toggle governs it: a recording the machine sleeps through is the failure
    // this whole phase exists to catch.
    if matches!(
        crate::plan_health::wake_state_for_next(app, settings),
        sundayrec_core::plan_report::WakeFact::NotArmed
    ) {
        notify_user(
            app,
            APP_TITLE,
            &AlertText::PreflightWakeNotArmed.text(lang_of(settings)),
        );
    }

    let _ = app.emit("scheduler://preflight", &findings);
}

/// The native preflight sentence for the first ERROR finding.
///
/// Every sentence comes from the finding's own code and params. The Record
/// page's card looks the same code up in its own catalogue, and
/// `the_card_and_the_notification_say_the_same_words` (`sundayrec-core`) holds
/// the two to the same words. (The `device_missing` warning banner is a
/// separate surface with its own code and sentence — it is not this one.)
fn preflight_notification_body(
    first: &sundayrec_core::preflight::PreflightFinding,
    lang: Lang,
) -> String {
    match first.code {
        Some(code) => {
            let vars: Vec<(&str, &str)> = code
                .alert()
                .params()
                .iter()
                .map(|p| (*p, first.params.get(*p).map(String::as_str).unwrap_or("?")))
                .collect();
            code.alert().fill(lang, &vars)
        }
        None => first.message.clone(),
    }
}

/// A missed scheduled recording, surfaced to the UI.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "MissedRecordingInfo.ts")]
#[serde(rename_all = "camelCase")]
pub struct MissedRecordingInfo {
    /// ISO-like local start time the recording was supposed to begin.
    pub at: String,
    /// Human-readable label.
    pub label: String,
}

/// On-demand missed-recording check (call at startup / resume). Late-starts ONE
/// slot currently inside the 60-min window, then returns + emits the
/// older occurrences that were missed. See the module header for the
/// persistence gap.
///
/// The two halves pull in opposite directions after a crash, and both are right:
/// late-starting a service already in progress is WANTED (the second half of the
/// sermon is better than nothing), while reporting that same service as missed is
/// the bug — the recording exists, in fragments the recovery task is still
/// finalising. `covered_windows_local` is what tells the second half about work
/// the first half's own subsystem has not finished writing down.
pub async fn check_missed(
    app: &AppHandle,
    pool: &SqlitePool,
) -> AppResult<Vec<MissedRecordingInfo>> {
    // An unreadable plan is an ERROR, never an empty one: an empty plan answers
    // «nothing was missed», the caller believes the net ran, and the start it
    // should have made is skipped with nobody told.
    let settings = settings::load(pool).await?;
    let now = Local::now().naive_local();

    // Late-start what is active right now. EVERY active trigger counts as
    // handled by this pass (its key goes into the dedup set below, so the missed
    // report does not also claim it), but at most ONE may reach the recorder:
    // `RecorderEngine::start` stops whatever is running before it starts, so a
    // second start does not add a recording — it kills the one that began
    // 200 ms ago. `late_start_choice` makes "one pass, one start" a property of
    // the core rather than a discipline this loop had to keep, and it is handed
    // an engine reading taken one statement earlier. The old code read the
    // engine ONCE, above a `for`, and every iteration after the first acted on a
    // fact the first had already invalidated (F1 finding A4).
    let triggers = active_within(settings.active_slots(), now, MISSED_WINDOW_MS);
    let triggered_keys: std::collections::HashSet<String> =
        triggers.iter().map(|t| t.key.clone()).collect();
    // `is_active()`, the same predicate `fire()` uses — not "anything but
    // `Idle`". `Idle` is the never-yet-started engine; a machine that recorded
    // this morning sits in `Stopped` forever after, and the old test therefore
    // switched the late-start net OFF for the rest of the day. That included the
    // post-oversleep pass, which is exactly when an evening service that passed
    // while the lid was shut needs it.
    let busy = app.state::<RecorderEngine>().current_state().is_active();
    // An occurrence something already accounts for — the operator's own take
    // (stopped at 11:25), a take-log line of one that ran, a session this slot
    // claimed — is NOT late-started again while the 60-minute window is open.
    // An unreadable history or take log is no evidence: then the start goes
    // ahead, because a duplicate is a smaller failure than a missing service.
    let startable: Vec<ActiveTrigger> = if triggers.is_empty() || busy {
        triggers.clone()
    } else {
        let history = recording_history_local(pool).await.unwrap_or_default();
        let covered = covered_windows_local(crate::recorder::recovery::pending_windows(app));
        let started_takes = crate::db::store::list_scheduled_takes(pool)
            .await
            .map(|t| sundayrec_core::plan_report::started_take_times(&t))
            .unwrap_or_default();
        let claimed = *lock_recover(&SCHEDULED_SESSION);
        triggers
            .iter()
            .filter(|t| {
                let claimed_at = claimed.filter(|c| c.source == t.kind).map(|c| c.at);
                let done = late_start_already_covered(
                    t.when,
                    &history,
                    &covered,
                    &started_takes,
                    claimed_at,
                );
                if done {
                    tracing::info!(
                        when = %t.when,
                        "scheduler: this occurrence already ran — not late-starting it again"
                    );
                }
                !done
            })
            .cloned()
            .collect()
    };
    if let Some(t) = late_start_choice(&startable, busy) {
        // A6/A7: the SAME bounded, retrying start as the planned one — the old
        // late-start awaited `start_with_handoff` with no timeout at all, so a
        // wedged device-open here froze the whole supervisor.
        let engine = app.state::<RecorderEngine>();
        let scheduled_at = fmt_dt(now);
        match start_scheduled(app, &engine, pool, &settings, t.kind).await {
            StartOutcome::Started { fallback, attempts } => {
                claim_session(&engine, t.kind);
                crate::telemetry::counters::count(
                    sundayrec_core::telemetry::CounterName::RecordingStartedScheduled,
                );
                if fallback {
                    notify_fallback_mic(app, &settings, t.kind);
                }
                let take_id = log_take(
                    app,
                    &scheduled_at,
                    outcome_for_start(attempts, fallback),
                    Some("late_start"),
                )
                .await;
                spawn_sound_check(app, lang_of(&settings), SoundCheck::Real { take_id });
            }
            StartOutcome::KeptSlow => {
                claim_session(&engine, t.kind);
                crate::telemetry::counters::count(
                    sundayrec_core::telemetry::CounterName::RecordingStartedScheduled,
                );
                let take_id =
                    log_take(app, &scheduled_at, TakeOutcome::Retried, Some("late_start")).await;
                spawn_sound_check(app, lang_of(&settings), SoundCheck::Real { take_id });
            }
            StartOutcome::Preempted => {
                // Same answer as the planned start: adopt a manual take, else say
                // that the start was skipped — never silently.
                if adopt_running_take(&engine, &settings, t.kind) {
                    tracing::info!(
                        "scheduler: a recording began during the late-start retries — adopted it"
                    );
                } else {
                    tracing::warn!(
                        "scheduler: a recording began during the late-start retries — skipping"
                    );
                    notify_skipped_busy(app, &settings);
                }
            }
            StartOutcome::Failed(info) => {
                tracing::error!("scheduler: late-start of missed recording failed: {info:?}");
                log_take(
                    app,
                    &scheduled_at,
                    TakeOutcome::Failed,
                    Some(&info.detail()),
                )
                .await;
                // The recovery attempt for an already-missed recording
                // just failed too — the operator hears it natively. This trigger
                // is in `triggered_keys`, so the missed report below will NOT claim
                // it: without this dispatch a late start that could not be made
                // was said nowhere at all.
                dispatch_scheduler_failure(
                    app,
                    "scheduled_late_start_failed",
                    AlertText::ScheduledLateStartFailed
                        .fill(lang_of(&settings), &[("detail", &info.detail())]),
                );
            }
        }
    }

    // History start times → local naive, for the dedup window.
    // An unreadable history is NOT an empty one: with no rows every past
    // occurrence looks unrecorded and the volunteer is told, loudly, that a
    // recorded service was missed. Skip the report; the next pass asks again.
    let Some(history) = recording_history_local(pool).await else {
        tracing::warn!("scheduler: recording history unreadable — skipping the missed report");
        return Ok(Vec::new());
    };
    // …and the recordings the database does not know about YET: a crash leaves a
    // session manifest behind, and startup recovery is still concatenating it
    // into a history row while this runs. Without these windows the sweep
    // reports a service that is being salvaged one task over as never recorded
    // (F1 finding A10) — which, with the missed dispatch behind it, is a desktop
    // notification saying so.
    let covered = covered_windows_local(crate::recorder::recovery::pending_windows(app));
    let missed = missed_recordings(
        settings.active_slots(),
        now,
        &history,
        &covered,
        &triggered_keys,
    );
    let out: Vec<MissedRecordingInfo> = missed
        .iter()
        .map(|m| MissedRecordingInfo {
            at: fmt_dt(m.when),
            label: m.label.clone(),
        })
        .collect();
    if !out.is_empty() {
        let _ = app.emit(MISSED_EVENT, &out);
        let slots: Vec<crate::notify::MissedSlot> = missed
            .iter()
            .map(crate::notify::MissedSlot::from_missed)
            .collect();
        report_missed(app, pool, &settings, &slots).await;
    }
    Ok(out)
}

/// An epoch-ms instant in the local-wall frame the core compares in.
fn local_naive(ms: u64) -> Option<NaiveDateTime> {
    Local
        .timestamp_millis_opt(ms as i64)
        .single()
        .map(|dt| dt.naive_local())
}

/// Unfinalised crash-recovery manifests → the local-wall windows
/// [`missed_recordings`] treats as evidence that something DID record.
///
/// The same conversion [`recording_history_local`] performs on stored history,
/// for the same reason: the decision core is tz-free by construction, and this
/// is the seam where wall time is chosen.
///
/// A pair that cannot be represented at all (a nonsense timestamp in a manifest
/// somebody hand-edited) is dropped rather than guessed. Dropping one costs a
/// missed-report that may be false — exactly where the app already was — while
/// guessing could silence a genuine one.
pub(crate) fn covered_windows_local(pending: Vec<(u64, u64)>) -> Vec<CoveredWindow> {
    pending
        .into_iter()
        .filter_map(|(start_ms, last_seen_ms)| {
            Some(CoveredWindow {
                start: local_naive(start_ms)?,
                last_seen: local_naive(last_seen_ms)?,
            })
        })
        .collect()
}

/// Tell the operator about the Sundays that were not recorded.
///
/// ## The hole this closes
///
/// [`check_missed`] used to emit an event to a renderer that may not be running
/// and stop there. A church whose machine slept through Sunday morning learned
/// about it when somebody asked for the recording. Now the same sweep raises a
/// native notification.
///
/// ## Once per occurrence, durably
///
/// [`check_missed`] runs at startup AND after every wake, so the same Sunday is
/// rediscovered every time the app launches for as long as it stays inside the
/// 24-hour window. The `notify_seen` ledger ([`crate::notify::seen`]) is what
/// makes that one notification instead of five, and it is a TABLE rather than a
/// flag in RAM for exactly that reason: the repeats are separated by restarts,
/// which is precisely what RAM does not survive.
///
/// The ledger is stamped AFTER the notification: failing to stamp it costs one
/// possible repeat on the next launch, which is a great deal better than a
/// stamped Sunday nobody was ever told about.
async fn report_missed(
    app: &AppHandle,
    pool: &SqlitePool,
    settings: &Settings,
    missed: &[crate::notify::MissedSlot],
) {
    use sundayrec_core::notify::SeenScope;

    let lang = lang_of(settings);
    let now = crate::util::now_ms();

    let fresh = unreported_missed(pool, missed, now).await;
    if fresh.is_empty() {
        tracing::debug!("scheduler: every missed occurrence had already been reported");
        return;
    }

    let reasons: Vec<MissedReason> = fresh.iter().map(|m| missed_reason_for(app, m)).collect();
    let mut message = missed_summary(&fresh, lang);
    // B2: say WHY when it is knowable — and the same for every occurrence in the
    // notice (a mixed bag gets no reason rather than a wrong one).
    if let Some(why) = shared_reason(&reasons) {
        message.push(' ');
        message.push_str(&why.text(lang));
    }
    tracing::warn!(
        count = fresh.len(),
        "scheduler: reporting missed scheduled recording(s)"
    );
    crate::notify::dispatch_failure(
        app,
        crate::notify::FailureCtx::now(
            crate::notify::CODE_SCHEDULED_MISSED,
            message,
            sundayrec_core::notify::FailureSource::Missed,
        ),
    );

    // «Vekkehistorikk» — the log under Avansert → Test vekking — was written by
    // nothing: `insert_wake_failure` had tests and no caller, so the list was
    // empty on every machine. A missed occurrence belongs in it exactly when a
    // wake was supposed to get the machine up for it; with «Vekk maskinen fra
    // dvale» off, nothing was going to wake it, and the entry («Gikk glipp av en
    // planlagt vekking») would blame the wrong thing. `fresh` is already the
    // once-per-occurrence set, so the log gets one line per missed Sunday.
    // B4: the take log gets one line per missed occurrence, with the reason.
    for (slot, reason) in fresh.iter().zip(&reasons) {
        log_take(app, &slot.at, TakeOutcome::Missed, reason.code()).await;
    }

    if settings.wake_from_sleep {
        for slot in &fresh {
            if let Err(e) =
                crate::db::store::insert_wake_failure(pool, &missed_wake_entry(slot, now)).await
            {
                tracing::warn!("scheduler: could not log the missed wake: {e}");
            }
        }
    }

    for slot in &fresh {
        if let Err(e) =
            crate::notify::seen::seen_mark(pool, SeenScope::Missed, &slot.seen_key(), now).await
        {
            // The alert HAS gone out; failing to record that means one possible
            // repeat on the next launch, which is a great deal better than
            // refusing to send it in the first place.
            tracing::warn!("scheduler: could not stamp the missed ledger: {e}");
        }
    }
}

/// B2: why was this occurrence missed — from when this process started and the
/// last pulse the previous one wrote (see [`infer_missed_reason`]).
fn missed_reason_for(app: &AppHandle, slot: &crate::notify::MissedSlot) -> MissedReason {
    let Some(health) = app.try_state::<crate::plan_health::PlanHealth>() else {
        return MissedReason::Unknown;
    };
    let Some(due_ms) = NaiveDateTime::parse_from_str(&slot.at, "%Y-%m-%dT%H:%M:%S")
        .ok()
        .and_then(|dt| Local.from_local_datetime(&dt).single())
        .map(|dt| dt.timestamp_millis())
    else {
        return MissedReason::Unknown;
    };
    infer_missed_reason(due_ms, health.boot_ms(), health.prev_alive_ms())
}

/// The one reason every occurrence shares, as the sentence to append; `None`
/// when it is unknown or the occurrences disagree.
fn shared_reason(reasons: &[MissedReason]) -> Option<AlertText> {
    let first = *reasons.first()?;
    if reasons.iter().any(|r| *r != first) {
        return None;
    }
    match first {
        MissedReason::AppClosed => Some(AlertText::MissedWhyAppClosed),
        MissedReason::Asleep => Some(AlertText::MissedWhyAsleep),
        MissedReason::Unknown => None,
    }
}

/// The occurrences that have NOT been reported yet, oldest first.
///
/// Separate from [`report_missed`] because this half is the whole once-guarantee
/// and the other half needs an `AppHandle` — the filter can be run twice against
/// one ledger in a test, which is exactly the sequence a machine that restarts
/// twice on a Sunday afternoon performs.
async fn unreported_missed(
    pool: &SqlitePool,
    missed: &[crate::notify::MissedSlot],
    now_ms: i64,
) -> Vec<crate::notify::MissedSlot> {
    use sundayrec_core::notify::{SeenScope, seen_decision};

    let mut fresh = Vec::new();
    for slot in missed {
        let slot = slot.clone();
        let last = crate::notify::seen::seen_get(pool, SeenScope::Missed, &slot.seen_key())
            .await
            .unwrap_or_else(|e| {
                tracing::warn!("scheduler: could not read the missed ledger: {e}");
                None
            });
        if seen_decision(SeenScope::Missed, last, now_ms) {
            continue;
        }
        fresh.push(slot);
    }
    // OLDEST FIRST, and this sort is load-bearing: `missed_recordings` walks the
    // weekly slots, so its output is in settings order, not clock order — and [`missed_summary`] headlines `missed[0]` as
    // the oldest ("…Det eldste: …"), which would then name whichever slot
    // happened to be typed in first.
    //
    // The `at` strings sort lexicographically because `fmt_dt` is
    // `%Y-%m-%dT%H:%M:%S` — fixed-width, most significant first. That is a
    // property of the format, not a coincidence, and the tests pin it.
    fresh.sort_by(|a, b| a.at.cmp(&b.at).then_with(|| a.label.cmp(&b.label)));
    fresh
}

/// The one sentence the native notification shows.
///
/// F1 A8 made the sentence itself speak the volunteer's language; the two
/// things inside it did not. The slot's name was the canonical Norwegian label
/// (it is hashed into the durable `notify_seen` key, so it cannot follow the
/// language) and the time was the raw `2026-09-06T11:00:00` the ledger stores.
/// Both are now WORDS built beside the key: [`alerts::missed_label`] from the
/// slot's kind, and the tray's own weekday + clock («søn. 11:00») for the time.
/// The key underneath is unchanged — a volunteer who switches language is not
/// told about the same Sunday twice.
///
/// [`alerts::missed_label`]: sundayrec_core::alerts::missed_label
fn missed_summary(missed: &[crate::notify::MissedSlot], lang: Lang) -> String {
    let words = |slot: &crate::notify::MissedSlot| {
        (
            sundayrec_core::alerts::missed_label(&slot.kind, lang),
            sundayrec_core::tray::format_next_label(Some(&slot.at), lang)
                .unwrap_or_else(|| slot.at.clone()),
        )
    };
    match missed {
        [one] => {
            let (label, at) = words(one);
            AlertText::MissedOne.fill(lang, &[("label", &label), ("at", &at)])
        }
        many => {
            let (label, at) = words(&many[0]);
            AlertText::MissedMany.fill(
                lang,
                &[
                    ("count", &many.len().to_string()),
                    ("label", &label),
                    ("at", &at),
                ],
            )
        }
    }
}

/// The «Vekkehistorikk» line for a missed occurrence: stamped `now`, keyed on
/// the time the recording (and so the wake before it) was due. The canonical
/// label goes in, as it does for every other row: the list renders the kind
/// and the time, and telemetry drops the label before anything leaves.
fn missed_wake_entry(
    slot: &crate::notify::MissedSlot,
    now_ms: i64,
) -> sundayrec_core::wake::WakeFailureEntry {
    sundayrec_core::wake::WakeFailureEntry {
        timestamp: now_ms,
        scheduled_at: slot.at.clone(),
        kind: sundayrec_core::wake::WakeFailureKind::Missed,
        label: slot.label.clone(),
        reason: None,
        delta_sec: None,
    }
}

/// Recording start times converted to the local-wall `NaiveDateTime` frame the
/// core compares in. `None` when the history could not be READ — which must
/// never be mistaken for «no recordings».
async fn recording_history_local(pool: &SqlitePool) -> Option<Vec<NaiveDateTime>> {
    let rows = crate::db::store::list_recordings(pool).await.ok()?;
    Some(
        rows.into_iter()
            .filter_map(|r| local_naive(r.started_at as u64))
            .collect(),
    )
}

// ─────────────────────────────────────────────────────────────────────────────
//   Status (for commands)
// ─────────────────────────────────────────────────────────────────────────────

/// The scheduler snapshot the UI renders: the next start and the next 14 days
/// of starts (ISO-like local strings).
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "ScheduleStatus.ts")]
#[serde(rename_all = "camelCase")]
pub struct ScheduleStatus {
    pub next: Option<String>,
    pub upcoming: Vec<String>,
    /// B1: can the plan be trusted? Filled in by the commands (it needs the app
    /// handle); `None` from the bare [`status`].
    #[serde(default)]
    pub health: Option<crate::plan_health::PlanHealthReport>,
}

/// Compute the current [`ScheduleStatus`] from persisted settings.
pub async fn status(pool: &SqlitePool) -> AppResult<ScheduleStatus> {
    let settings = settings::load(pool).await?;
    let now = Local::now().naive_local();
    let next = next_recording(settings.active_slots(), now).map(fmt_dt);
    let upcoming = upcoming_dates(settings.active_slots(), now, UPCOMING_DAYS)
        .into_iter()
        .map(fmt_dt)
        .collect();
    Ok(ScheduleStatus {
        next,
        upcoming,
        health: None,
    })
}

// ─────────────────────────────────────────────────────────────────────────────
//   Helpers
// ─────────────────────────────────────────────────────────────────────────────

/// Format a wall-clock datetime as `YYYY-MM-DDTHH:MM:SS` (no zone — it's already
/// local). The UI parses it with `new Date(...)`, which treats a zone-less
/// string as local time, matching the frame it was produced in.
fn fmt_dt(dt: NaiveDateTime) -> String {
    dt.format("%Y-%m-%dT%H:%M:%S").to_string()
}

/// Fire a native OS notification. Now a one-line delegation to
/// [`crate::notify::native`]: the helper used to be private here, which is part
/// of why the recorder's failures never produced one — there was nothing shared
/// to call. The reminder + preflight call sites below are unchanged.
fn notify_user(app: &AppHandle, title: &str, body: &str) {
    crate::notify::native(app, title, body);
}

/// The scheduler's notification classes, for [`should_notify`]. Only the two
/// SUCCESS notices are operator-silenceable; everything else is a problem
/// report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SchedulerNotice {
    /// «Planlagt opptak startet.» — governed by `notify_start`.
    StartedScheduled,
    /// «Planlagt opptak avsluttet.» — governed by `notify_stop`.
    StoppedScheduled,
    /// A scheduled start was skipped because a recording is already active.
    SkippedBusy,
    /// The pre-service reminder («Opptak starter om N minutter»). Part of the one
    /// «Varsel» switch, like the start and stop notices; `reminder_minutes` (0 =
    /// never scheduled) says WHEN, and is kept while the switch is off.
    Reminder,
    /// A scheduled-preflight ERROR finding («sjekk før opptak»).
    PreflightFinding,
}

/// Whether the operator's «Varsle når opptak starter/stopper» toggles
/// (`notify_start`/`notify_stop` — R3-H, the first thing that ever READ them)
/// allow this notice.
///
/// INVARIANT, pinned by `failure_notices_ignore_the_toggles` below: only the
/// two success notices and the reminder are gated. Every failure/problem class — the skipped
/// start, preflight findings, and everything routed through
/// [`dispatch_scheduler_failure`]/[`crate::notify::dispatch_failure`] (which
/// deliberately never consults this function) — ALWAYS fires: a failed
/// recording mid-service must never be silenced by a comfort toggle.
fn should_notify(notice: SchedulerNotice, settings: &Settings) -> bool {
    match notice {
        SchedulerNotice::StartedScheduled => settings.notify_start,
        SchedulerNotice::StoppedScheduled => settings.notify_stop,
        // The strip's «Varsel» writes both keys; either one on means it is on.
        SchedulerNotice::Reminder => settings.notify_start || settings.notify_stop,
        SchedulerNotice::SkippedBusy | SchedulerNotice::PreflightFinding => true,
    }
}

/// Whether the «Planlagt opptak avsluttet» notice is due for a scheduled stop.
///
/// Only when something was actually recording when the stop fired — and then
/// still only if the operator's `notify_stop` toggle allows it.
fn stopped_notice_due(was_active: bool, settings: &Settings) -> bool {
    was_active && should_notify(SchedulerNotice::StoppedScheduled, settings)
}

/// The wake-failure kinds already told to the operator in this process.
static WAKE_NOTICES: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

/// `true` the first time `key` is seen in this process — the once-per-launch
/// gate for [`AlertText::WakeNotArmed`]. The supervisor re-runs on every
/// settings change and timer, and a permission problem does not go away
/// between passes.
fn first_wake_notice(key: &'static str) -> bool {
    let mut seen = lock_recover(&WAKE_NOTICES);
    if seen.contains(&key) {
        false
    } else {
        seen.push(key);
        true
    }
}

/// A scheduled recording did not happen. Routes the sentence through the one
/// failure dispatch, which shows it as a native notification no setting can
/// silence.
///
/// `code` is the stable machine code, logged with the dispatch; `message` is
/// the localized sentence, passed through verbatim.
fn dispatch_scheduler_failure(app: &AppHandle, code: &str, message: String) {
    if let Err(e) = app.emit(FAILURE_EVENT, code) {
        tracing::warn!("scheduler: could not emit {FAILURE_EVENT}: {e}");
    }
    crate::notify::dispatch_failure(
        app,
        crate::notify::FailureCtx::now(
            code,
            message,
            sundayrec_core::notify::FailureSource::Scheduler,
        ),
    );
}

/// The volunteer's language, from the settings this pass already loaded.
///
/// Every scheduler site that says something to a person goes through here — and
/// through the SETTINGS, not through [`crate::ui_lang`]'s cache: this module
/// always has a freshly-loaded `Settings` in hand, so it can use the source
/// rather than the cache. (The recorder's capture loop cannot, which is what
/// the cache exists for.)
fn lang_of(settings: &Settings) -> Lang {
    Lang::from_code(settings.language.as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missed_notice_names_a_reason_only_when_every_occurrence_agrees() {
        use MissedReason::*;
        assert_eq!(shared_reason(&[]), None);
        assert_eq!(shared_reason(&[Unknown]), None);
        assert_eq!(
            shared_reason(&[AppClosed]),
            Some(AlertText::MissedWhyAppClosed)
        );
        assert_eq!(
            shared_reason(&[Asleep, Asleep]),
            Some(AlertText::MissedWhyAsleep)
        );
        assert_eq!(
            shared_reason(&[Asleep, AppClosed]),
            None,
            "a mixed bag gets no reason"
        );
    }

    #[test]
    fn the_test_take_is_named_and_one_minute_long() {
        let settings = Settings::default();
        let (name, minutes) = start_plan(&settings, TriggerKind::Test, dt("2026-06-07 11:00"));
        assert_eq!(
            name.as_deref(),
            Some(sundayrec_core::plan_report::TEST_FILE_MARKER)
        );
        assert_eq!(minutes, 1);
        assert_eq!(planned_minutes_for(&settings, TriggerKind::Test), Some(1));
    }

    // ── R3-H: the notify_start/notify_stop gate ──────────────────────────────

    #[test]
    fn the_toggles_silence_exactly_their_own_success_notice() {
        // «Varsle når opptak starter/stopper» OFF → that notice is suppressed.
        // Before R3-H nothing read these settings at all (the toggles saved and
        // changed nothing).
        let mut s = Settings {
            notify_start: false,
            notify_stop: true,
            ..Settings::default()
        };
        assert!(!should_notify(SchedulerNotice::StartedScheduled, &s));
        assert!(should_notify(SchedulerNotice::StoppedScheduled, &s));

        s.notify_start = true;
        s.notify_stop = false;
        assert!(should_notify(SchedulerNotice::StartedScheduled, &s));
        assert!(!should_notify(SchedulerNotice::StoppedScheduled, &s));
    }

    #[test]
    fn failure_notices_ignore_the_toggles() {
        // THE invariant: with BOTH comfort toggles off, every problem-report
        // class still fires. A failed or skipped recording mid-service must
        // never be silenced — the failure dispatch path
        // (dispatch_scheduler_failure → notify::dispatch_failure) never even
        // consults should_notify, and the classes it and the direct sites use
        // are pinned always-on here.
        let s = Settings {
            notify_start: false,
            notify_stop: false,
            ..Settings::default()
        };
        assert!(should_notify(SchedulerNotice::SkippedBusy, &s));
        assert!(should_notify(SchedulerNotice::PreflightFinding, &s));
    }

    #[test]
    fn the_reminder_follows_the_one_notify_switch() {
        // The strip's «Varsel» writes notify_start and notify_stop together and
        // leaves reminder_minutes alone. Off used to leave the reminder coming.
        let with = |start, stop| Settings {
            notify_start: start,
            notify_stop: stop,
            reminder_minutes: 15,
            ..Settings::default()
        };
        assert!(!should_notify(
            SchedulerNotice::Reminder,
            &with(false, false)
        ));
        assert!(should_notify(SchedulerNotice::Reminder, &with(true, true)));
        // An older profile with only one of them on still counts as on.
        assert!(should_notify(SchedulerNotice::Reminder, &with(true, false)));
        assert!(should_notify(SchedulerNotice::Reminder, &with(false, true)));
    }

    #[test]
    fn a_stop_with_nothing_recording_is_not_announced() {
        let on = Settings::default();
        assert!(stopped_notice_due(true, &on));
        assert!(
            !stopped_notice_due(false, &on),
            "«Planlagt opptak avsluttet» about a recording that never ran"
        );
        let off = Settings {
            notify_stop: false,
            ..Settings::default()
        };
        assert!(!stopped_notice_due(true, &off), "the toggle still decides");
    }

    #[test]
    fn a_wake_failure_is_told_once_per_kind() {
        // Process-wide state: use keys no other test touches.
        assert!(first_wake_notice("test-kind-a"));
        assert!(!first_wake_notice("test-kind-a"));
        assert!(first_wake_notice("test-kind-b"));
    }

    #[test]
    fn fmt_dt_is_zoneless_local_iso() {
        let dt = NaiveDateTime::parse_from_str("2026-06-07 11:00", "%Y-%m-%d %H:%M").unwrap();
        assert_eq!(fmt_dt(dt), "2026-06-07T11:00:00");
    }

    /// The reminder moved to `sundayrec_core::alerts` (F1 A8), which pins the
    /// seven wordings and their `{min}` placeholder. What is still THIS
    /// module's to prove is the seam: that `settings.language` reaches the
    /// catalog, and that the minutes reach the placeholder. A `lang_of` that
    /// returned a constant would pass the core's tests and fail here.
    #[test]
    fn the_reminder_speaks_the_settings_language() {
        let en = Settings {
            language: Some("en".into()),
            reminder_minutes: 15,
            ..Settings::default()
        };
        assert_eq!(
            AlertText::Reminder.fill(lang_of(&en), &[("min", &en.reminder_minutes.to_string())]),
            "Recording starts in 15 minutes"
        );

        let no = Settings {
            language: Some("no".into()),
            reminder_minutes: 10,
            ..Settings::default()
        };
        assert_eq!(
            AlertText::Reminder.fill(lang_of(&no), &[("min", &no.reminder_minutes.to_string())]),
            "Opptak starter om 10 minutter"
        );

        // Unknown language, and "follow the OS" (None) → Norwegian.
        for code in [Some("xx".to_string()), None] {
            let s = Settings {
                language: code,
                reminder_minutes: 5,
                ..Settings::default()
            };
            assert_eq!(
                AlertText::Reminder.fill(lang_of(&s), &[("min", &s.reminder_minutes.to_string())]),
                "Opptak starter om 5 minutter"
            );
        }
    }

    /// Every scheduler sentence goes through `lang_of`, so a settings language
    /// the catalog knows must produce a NON-Norwegian sentence. This is the
    /// test that would fail if somebody re-hardcoded a literal at a call site:
    /// the English church in finding A8 would be back to Norwegian alerts.
    #[test]
    fn an_english_church_gets_english_scheduler_alerts() {
        let en = Settings {
            language: Some("en".into()),
            ..Settings::default()
        };
        assert_eq!(lang_of(&en), Lang::En);
        for a in [
            AlertText::ScheduledSkippedBusy,
            AlertText::ScheduledStarted,
            AlertText::ScheduledStopped,
            AlertText::ScheduledStartTimeout,
            AlertText::PreflightTitle,
            AlertText::SchedulerTaskTitle,
            AlertText::SchedulerTaskBody,
        ] {
            assert_ne!(
                a.text(lang_of(&en)),
                a.text(Lang::No),
                "{a:?} came out Norwegian for an English church"
            );
        }
    }

    // ── Scheduler decision contract (time-injected) ─────────────────────────
    //
    // The supervisor (`fire`) + `check_missed` thread these pure core decisions
    // to pick the next start, late-start an active slot/special, and surface what
    // was missed. The supervisor itself needs an `AppHandle` (a live recorder +
    // notifier), so these exercise the SAME decisions the shell threads, with an
    // injected `now` — no clock, no app, no device.
    use std::collections::HashSet;
    use sundayrec_core::schedule::{
        MISSED_WINDOW_MS, ScheduleSlot, ScheduledEventKind, TriggerKind, active_within,
        missed_recordings, next_recording, upcoming_events,
    };

    fn dt(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
    }

    /// A Sunday 11:00–12:00 weekly slot (weekday 6 = Sunday in the Mon=0 frame).
    fn sunday_slot() -> ScheduleSlot {
        ScheduleSlot {
            days: vec![6],
            start: "11:00".into(),
            stop: "12:00".into(),
            max: None,
            ..Default::default()
        }
    }

    // ── F2-W5: the keep-awake window ────────────────────────────────────────
    //
    // Driven through `drive_keep_awake` — the very expression the supervisor
    // runs — over a counting fake blocker, with `now` injected. What the OS
    // does with the block is riggpunkt (w5); what is asserted here is that the
    // window opens once, stays one block wide, and closes.

    /// The supervisor's own `upcoming_dates(...)` call, for a Sunday-11:00
    /// church, evaluated at `now`.
    fn upcoming_at(now: NaiveDateTime) -> Vec<NaiveDateTime> {
        upcoming_dates(&[sunday_slot()], now, WAKE_HORIZON_DAYS)
    }

    fn keep_awake_for(fake: &Arc<crate::power::FakeBlocker>) -> KeepAwake {
        KeepAwake::new(
            Arc::clone(fake) as Arc<dyn crate::power::PowerBlocker>,
            "scheduled recording is due",
        )
    }

    #[test]
    fn a_start_five_minutes_out_opens_the_keep_awake_window() {
        // The gap this whole finding is about: the machine has been woken (or
        // never slept), the recording is minutes away, and nothing is holding a
        // power request because no ffmpeg has started yet.
        let fake = crate::power::FakeBlocker::new();
        let mut keep = keep_awake_for(&fake);
        let now = dt("2026-06-07 10:55");
        drive_keep_awake(&mut keep, &upcoming_at(now), now);
        assert!(keep.is_held());
        assert_eq!(fake.active(), 1);
        assert_eq!(
            fake.reasons(),
            vec!["scheduled recording is due"],
            "the log line has to say which owner is keeping the machine up"
        );
    }

    #[test]
    fn a_start_beyond_the_window_holds_nothing() {
        // BLOCKER_SOON_MS is 30 minutes; 50 minutes out the machine is free to
        // sleep — the wake timer, not this block, is what brings it back.
        let fake = crate::power::FakeBlocker::new();
        let mut keep = keep_awake_for(&fake);
        let now = dt("2026-06-07 10:10");
        drive_keep_awake(&mut keep, &upcoming_at(now), now);
        assert!(!keep.is_held());
        assert_eq!(fake.acquired(), 0);
    }

    #[test]
    fn two_ticks_inside_the_window_still_hold_exactly_one_block() {
        // The supervisor re-evaluates every MAX_SUPERVISOR_SLEEP_MS (5 min) and
        // on every settings save, so one 30-minute window is at least six
        // passes. Six blocks would be six OS assertions / six holder threads,
        // released to the wrong depth.
        let fake = crate::power::FakeBlocker::new();
        let mut keep = keep_awake_for(&fake);
        for t in ["2026-06-07 10:35", "2026-06-07 10:40", "2026-06-07 10:55"] {
            let now = dt(t);
            drive_keep_awake(&mut keep, &upcoming_at(now), now);
        }
        assert!(keep.is_held());
        assert_eq!(fake.acquired(), 1, "three passes, one block");
        assert_eq!(fake.active(), 1);
    }

    #[test]
    fn the_window_closes_once_the_start_has_passed() {
        // A start that came and went (fired, or missed) must not leave the
        // machine pinned awake — the next Sunday is 7 days out, which is well
        // outside the window.
        let fake = crate::power::FakeBlocker::new();
        let mut keep = keep_awake_for(&fake);
        let before = dt("2026-06-07 10:55");
        drive_keep_awake(&mut keep, &upcoming_at(before), before);
        assert!(keep.is_held());

        let after = dt("2026-06-07 11:05");
        drive_keep_awake(&mut keep, &upcoming_at(after), after);
        assert!(!keep.is_held(), "the block must not outlive its window");
        assert_eq!(fake.active(), 0);
        assert_eq!(fake.acquired(), 1, "closing must not have re-acquired");
    }

    #[test]
    fn an_empty_schedule_never_opens_the_window() {
        // «Ta opp automatisk» off ⇒ `active_slots()` is empty ⇒ nothing
        // upcoming ⇒ a laptop the volunteer took home still sleeps.
        let fake = crate::power::FakeBlocker::new();
        let mut keep = keep_awake_for(&fake);
        let now = dt("2026-06-07 10:55");
        drive_keep_awake(&mut keep, &[], now);
        assert!(!keep.is_held());
        assert_eq!(fake.acquired(), 0);
    }

    #[test]
    fn next_start_picks_the_nearest_future_occurrence() {
        // 2026-06-03 is a Wednesday at 09:00 → the next Sunday 11:00 start is
        // 2026-06-07 11:00.
        let now = dt("2026-06-03 09:00");
        let next = next_recording(&[sunday_slot()], now).unwrap();
        assert_eq!(fmt_dt(next), "2026-06-07T11:00:00");
    }

    #[test]
    fn late_start_triggers_a_slot_inside_the_missed_window() {
        // 30 min past the Sunday 11:00 start (window is 60 min) → still triggerable.
        let now = dt("2026-06-07 11:30");
        let triggers = active_within(&[sunday_slot()], now, MISSED_WINDOW_MS);
        assert_eq!(triggers.len(), 1);
        assert_eq!(triggers[0].kind, TriggerKind::Slot(0));
    }

    #[test]
    fn no_late_start_once_past_the_missed_window() {
        // 90 min past start → beyond the 60-min late-start window, so the
        // supervisor would NOT late-start it (it becomes a missed candidate).
        let now = dt("2026-06-07 12:30");
        assert!(active_within(&[sunday_slot()], now, MISSED_WINDOW_MS).is_empty());
    }

    #[test]
    fn missed_check_reports_a_stale_uncovered_occurrence() {
        // 2 h past the Sunday start: outside the late-start window, recent enough
        // to matter, no history covering it, not currently triggered → missed.
        let now = dt("2026-06-07 13:00");
        let missed = missed_recordings(&[sunday_slot()], now, &[], &[], &HashSet::new());
        assert_eq!(missed.len(), 1);
        assert_eq!(missed[0].when, dt("2026-06-07 11:00"));
    }

    #[test]
    fn missed_check_suppressed_when_history_covers_the_occurrence() {
        // A recording within ±30 min of the scheduled start means it DID run.
        let now = dt("2026-06-07 13:00");
        let history = [dt("2026-06-07 11:05")];
        let missed = missed_recordings(&[sunday_slot()], now, &history, &[], &HashSet::new());
        assert!(missed.is_empty(), "covered by history → not missed");
    }

    #[test]
    fn missed_check_suppressed_when_already_triggered() {
        // If the supervisor already late-started this occurrence (its key is in the
        // triggered set), it must not ALSO be logged as missed (no double-count).
        let now = dt("2026-06-07 13:00");
        let triggers = active_within(&[sunday_slot()], dt("2026-06-07 11:30"), MISSED_WINDOW_MS);
        let keys: HashSet<String> = triggers.into_iter().map(|t| t.key).collect();
        assert!(!keys.is_empty(), "precondition: the slot was triggerable");
        let missed = missed_recordings(&[sunday_slot()], now, &[], &[], &keys);
        assert!(missed.is_empty(), "already triggered → not missed");
    }

    #[test]
    fn upcoming_events_emit_a_reminder_lead_before_the_start() {
        // With a 15-min reminder lead the supervisor fires a Reminder event 15 min
        // before the Sunday 11:00 Start.
        let now = dt("2026-06-03 09:00");
        let events = upcoming_events(&[sunday_slot()], now, 15, 8);
        let reminder = events
            .iter()
            .find(|e| e.kind == ScheduledEventKind::Reminder)
            .expect("a reminder event");
        assert_eq!(fmt_dt(reminder.at), "2026-06-07T10:45:00");
        // The Start fires at the slot time itself.
        let start = events
            .iter()
            .find(|e| e.kind == ScheduledEventKind::Start)
            .expect("a start event");
        assert_eq!(fmt_dt(start.at), "2026-06-07T11:00:00");
        // The reminder precedes the start.
        assert!(reminder.at < start.at);
    }

    // ── «Ta opp automatisk» as a FLAG (P1b) ────────────────────────────────
    //
    // Before `auto_record_enabled` the only spelling of "off" was an empty
    // `slots` list, so the UI's switch had to delete the time. These three pin
    // the flag at exactly the composition `status()`, the supervisor and
    // `check_missed` use — `settings.active_slots()` in, the core decision out.

    #[test]
    fn auto_record_off_removes_the_weekly_plan_from_the_next_start() {
        // The scheduler_status journey: a stored Sunday slot, the switch off.
        // `status()` computes exactly this, so `next` comes back null.
        let now = dt("2026-06-03 09:00");
        let mut settings = Settings {
            slots: vec![sunday_slot()],
            ..Settings::default()
        };

        // On (the default) → unchanged behaviour.
        assert!(settings.auto_record_enabled, "a fresh profile is armed");
        let on = next_recording(settings.active_slots(), now);
        assert_eq!(
            fmt_dt(on.expect("armed → a next start")),
            "2026-06-07T11:00:00"
        );

        // Off → nothing planned, and the TIME IS STILL THERE.
        settings.auto_record_enabled = false;
        assert!(
            next_recording(settings.active_slots(), now).is_none(),
            "disarmed → no next start"
        );
        assert_eq!(
            settings.slots.len(),
            1,
            "the switch must not delete the plan"
        );
    }

    #[test]
    fn auto_record_off_also_silences_the_late_start_and_the_missed_report() {
        // The half a `next == null` assertion alone would miss: the machine must
        // not late-start a slot it has been told not to plan, and must not report
        // it as missed either — "you missed a recording you switched off" is a
        // warning that teaches people to ignore warnings.
        let now = dt("2026-06-07 11:03");
        let mut settings = Settings {
            slots: vec![sunday_slot()],
            ..Settings::default()
        };
        assert_eq!(
            active_within(settings.active_slots(), now, MISSED_WINDOW_MS).len(),
            1,
            "armed → inside the window"
        );

        settings.auto_record_enabled = false;
        assert!(active_within(settings.active_slots(), now, MISSED_WINDOW_MS).is_empty());
        assert!(
            missed_recordings(
                settings.active_slots(),
                dt("2026-06-07 11:30"),
                &[],
                &[],
                &HashSet::new()
            )
            .is_empty()
        );
    }

    #[test]
    fn missed_check_looks_back_a_week_and_no_further() {
        // A machine switched off from Sunday to Wednesday used to say nothing:
        // the window was 24 h. It is 7 days now — Sunday 11:00 is reported on
        // Wednesday…
        let wednesday = dt("2026-06-10 09:00");
        let missed = missed_recordings(&[sunday_slot()], wednesday, &[], &[], &HashSet::new());
        assert_eq!(missed.len(), 1, "three days old → still reported");
        // …but an occurrence older than a week is not, so a machine that was
        // off for a month does not open with a month of notifications. The
        // Sunday 31 May slot is 10 days old on the 10th.
        let missed = missed_recordings(
            &[sunday_slot()],
            dt("2026-06-14 09:00"),
            &[],
            &[],
            &HashSet::new(),
        );
        assert_eq!(missed.len(), 1, "only the latest Sunday is reported");
    }

    // ── A10: 11:50, after a crash ───────────────────────────────────────────

    #[test]
    fn a_recovery_manifest_on_disk_stops_the_false_missed_report() {
        use chrono::{Datelike, Duration as ChronoDuration};
        use sundayrec_core::recovery::{DeliverableManifest, SessionManifest};

        // A service that started five hours ago: past the 60-min late-start
        // window, so it is a missed CANDIDATE, and well inside the 24 h log
        // window. Real clock on purpose — this is the seam between the recovery
        // directory's epoch-ms and the core's local-wall frame, and a fixed
        // `dt()` would test neither side of it.
        //
        // Five hours rather than the 90 minutes the scenario actually describes,
        // for one reason: on the autumn DST night a wall-clock time repeats, and
        // `most_recent_occurrence` would resolve the later repeat — turning a
        // 90-minute-old occurrence into a 30-minute-old one and quietly moving it
        // back inside the late-start window. An hour of slack either way cannot
        // change the verdict. (CI runs in UTC and never sees it; a developer's
        // Mac would, once a year, for an hour.)
        let now_local = Local::now();
        let started = now_local - ChronoDuration::hours(5);
        let now = now_local.naive_local();
        let slot = ScheduleSlot {
            days: vec![started.naive_local().weekday().num_days_from_monday()],
            start: started.format("%H:%M").to_string(),
            stop: (started + ChronoDuration::hours(2))
                .format("%H:%M")
                .to_string(),
            max: None,
            ..Default::default()
        };

        // Nothing in history: the crash means the row is still being concatenated.
        assert_eq!(
            missed_recordings(std::slice::from_ref(&slot), now, &[], &[], &HashSet::new()).len(),
            1,
            "precondition: with an empty database this reads as a missed service"
        );

        // The evidence the database does not have: one unfinalised manifest,
        // written exactly as the engine writes it.
        let dir = tempfile::tempdir().unwrap();
        let save = tempfile::tempdir().unwrap();
        let primary = save
            .path()
            .join("gudstjeneste.m4a")
            .to_string_lossy()
            .into_owned();
        let manifest = SessionManifest {
            recovery_attempts: 0,
            session_id: started.timestamp_millis().to_string(),
            device_name: "Soundcraft USB".into(),
            session_start_ms: started.timestamp_millis() as u64,
            preroll_clip_path: None,
            delivery_encode: None,
            deliverables: vec![DeliverableManifest {
                primary_path: primary.clone(),
                fragments: vec![primary],
                started_at_ms: started.timestamp_millis() as u64,
                video_fragments: Vec::new(),
            }],
        };
        std::fs::write(
            dir.path()
                .join(crate::recorder::recovery::manifest_file_name(
                    &manifest.session_id,
                )),
            manifest.to_json().unwrap(),
        )
        .unwrap();

        // The exact composition `check_missed` performs, minus the `AppHandle`
        // that only locates the directory.
        let covered =
            covered_windows_local(crate::recorder::recovery::pending_windows_in(dir.path()));
        assert_eq!(covered.len(), 1, "one interrupted session");
        assert!(
            covered[0].last_seen >= covered[0].start,
            "the window spans forward in time"
        );

        assert!(
            missed_recordings(
                std::slice::from_ref(&slot),
                now,
                &[],
                &covered,
                &HashSet::new()
            )
            .is_empty(),
            "a manifest on disk IS the recording — reporting it missed is what told \
             a volunteer about a lost service that was being salvaged"
        );
    }

    #[test]
    fn an_empty_recovery_directory_covers_nothing() {
        // The ordinary case — nothing has ever crashed — must not accidentally
        // amnesty a genuinely missed service.
        let dir = tempfile::tempdir().unwrap();
        let covered =
            covered_windows_local(crate::recorder::recovery::pending_windows_in(dir.path()));
        assert!(covered.is_empty());
        let now = dt("2026-06-07 13:00");
        assert_eq!(
            missed_recordings(&[sunday_slot()], now, &[], &covered, &HashSet::new()).len(),
            1,
            "no manifest, no excuse"
        );
    }

    // ── A3: the missed hole ──────────────────────────────────────────────────

    use sundayrec_core::notify::SeenScope;

    async fn temp_pool() -> (SqlitePool, tempfile::TempDir) {
        let dir = tempfile::tempdir().expect("tempdir");
        let pool = crate::db::store::open_pool(&dir.path().join("test.sqlite"))
            .await
            .expect("open_pool");
        (pool, dir)
    }

    /// A swept slot as `check_missed` hands it over. The kind only matters to
    /// the sentence; the ledger keys on `at` + `label`.
    fn info(at: &str, label: &str) -> crate::notify::MissedSlot {
        crate::notify::MissedSlot {
            at: at.into(),
            label: label.into(),
            kind: sundayrec_core::schedule::MissedKind::Weekly {
                start: "11:00".into(),
                stop: "13:00".into(),
            },
        }
    }

    fn weekly_sunday() -> crate::notify::MissedSlot {
        crate::notify::MissedSlot {
            at: "2026-09-06T11:00:00".into(),
            label: "Ukentlig opptak (11:00–13:00)".into(),
            kind: sundayrec_core::schedule::MissedKind::Weekly {
                start: "11:00".into(),
                stop: "13:00".into(),
            },
        }
    }

    /// THE test the missed hole is worth: two sweeps over the same history
    /// report the Sunday ONCE.
    ///
    /// `check_missed` runs at startup and after every wake. A machine restarted
    /// three times on a Sunday afternoon rediscovers the same missed slot three
    /// times, and before the ledger existed each rediscovery would have been a
    /// notification. The second sweep here is that second launch.
    #[tokio::test]
    async fn a_missed_sunday_is_reported_once_and_never_twice() {
        let (pool, _d) = temp_pool().await;
        let history = [
            info("2026-09-06T11:00:00", "Ukentlig opptak (11:00–13:00)"),
            info("2026-09-06T19:00:00", "Kveldsmesse"),
        ];
        let now = crate::util::now_ms();

        let first = unreported_missed(&pool, &history, now).await;
        assert_eq!(first.len(), 2, "nothing has been said yet");

        // What `report_missed` does after the dispatch returns.
        for slot in &first {
            crate::notify::seen::seen_mark(&pool, SeenScope::Missed, &slot.seen_key(), now)
                .await
                .unwrap();
        }

        // The next launch, minutes later — and a year later, because "once" for
        // an occurrence is a full stop, not a window.
        for later in [now + 60_000, now + 365 * 24 * 60 * 60 * 1_000] {
            assert!(
                unreported_missed(&pool, &history, later).await.is_empty(),
                "the same Sunday must not be reported again at {later}"
            );
        }
    }

    /// A sweep that finds a NEW occurrence beside a reported one reports only
    /// the new one. The filter is per occurrence, not per sweep — otherwise one
    /// remembered Sunday would silence the next.
    #[tokio::test]
    async fn a_second_missed_occurrence_is_still_news() {
        let (pool, _d) = temp_pool().await;
        let now = crate::util::now_ms();
        let first = [info("2026-09-06T11:00:00", "Ukentlig opptak (11:00–13:00)")];
        for slot in unreported_missed(&pool, &first, now).await {
            crate::notify::seen::seen_mark(&pool, SeenScope::Missed, &slot.seen_key(), now)
                .await
                .unwrap();
        }

        let both = [
            info("2026-09-06T11:00:00", "Ukentlig opptak (11:00–13:00)"),
            info("2026-09-13T11:00:00", "Ukentlig opptak (11:00–13:00)"),
        ];
        let fresh = unreported_missed(&pool, &both, now).await;
        assert_eq!(fresh.len(), 1);
        assert_eq!(fresh[0].at, "2026-09-13T11:00:00");
    }

    /// The sweep is handed back OLDEST FIRST, whatever order the settings put
    /// the slots in.
    ///
    /// `missed_recordings` walks the weekly slots in settings order, so a
    /// slot that was missed on Saturday evening can arrive after one that was
    /// missed on Sunday morning. The summary headlines the first element as
    /// the oldest, so an unsorted list would mis-name it.
    #[tokio::test]
    async fn the_sweep_is_handed_over_oldest_first() {
        let (pool, _d) = temp_pool().await;
        let settings_order = [
            info("2026-09-06T11:00:00", "Ukentlig opptak (11:00–13:00)"),
            info("2026-09-05T19:00:00", "Konsert"),
        ];
        let fresh = unreported_missed(&pool, &settings_order, crate::util::now_ms()).await;
        assert_eq!(
            fresh.iter().map(|s| s.at.as_str()).collect::<Vec<_>>(),
            vec!["2026-09-05T19:00:00", "2026-09-06T11:00:00"],
            "the summary headlines the first element as the oldest"
        );
    }

    /// The sentence the native notification shows, singular and plural.
    #[test]
    fn the_missed_summary_counts_what_it_names() {
        let one = weekly_sunday();
        let many = vec![one.clone(), one.clone(), one.clone()];
        let s1 = missed_summary(std::slice::from_ref(&one), Lang::No);
        assert_eq!(
            s1, "Planlagt opptak ble ikke gjort: Ukentlig opptak (11:00–13:00) (søn. 11:00).",
            "a Norwegian volunteer reads the canonical label, and a time — not an ISO string"
        );
        assert!(
            !s1.starts_with('1') && !s1.contains("eldste"),
            "a single occurrence is named, not counted and not ranked: {s1}"
        );
        let s3 = missed_summary(&many, Lang::No);
        assert!(s3.starts_with('3'), "{s3}");
        assert!(s3.contains("eldste"), "the headline names the oldest: {s3}");

        // …and the SAME two shapes in the volunteer's own language (F1 A8).
        // The Sunday a church lost is the one sentence that must never arrive
        // in a language nobody in the building reads.
        let p1 = missed_summary(std::slice::from_ref(&one), Lang::En);
        assert!(
            p1.starts_with("A scheduled recording was not made:"),
            "{p1}"
        );
        let p3 = missed_summary(&many, Lang::En);
        assert!(
            p3.starts_with("3 scheduled recordings were not made"),
            "{p3}"
        );
        // The slot's NAME and TIME are English too now — the words are built
        // from the kind; the Norwegian label stays underneath, as the key.
        assert!(p1.contains("Weekly recording (11:00–13:00)"), "{p1}");
        assert!(p1.contains("Sun 11:00"), "{p1}");
        assert!(
            !p1.contains("Ukentlig") && !p1.contains("2026-09-06T"),
            "{p1}"
        );
        assert!(p3.contains("Weekly recording"), "{p3}");
        assert_eq!(
            one.seen_key(),
            crate::notify::MissedSlot {
                kind: sundayrec_core::schedule::MissedKind::Weekly {
                    start: "12:00".into(),
                    stop: "14:00".into(),
                },
                ..one.clone()
            }
            .seen_key(),
            "the key is at + canonical label — the words never reach it"
        );
    }

    /// «Vekkehistorikk» gets one line per missed occurrence, and only when a
    /// wake was supposed to happen. The row is what `wake_failure_history`
    /// hands the list: kind `missed`, due at the slot's time.
    #[tokio::test]
    async fn a_missed_sunday_lands_in_the_wake_history() {
        let (pool, _d) = temp_pool().await;
        let slot = weekly_sunday();
        crate::db::store::insert_wake_failure(&pool, &missed_wake_entry(&slot, 1_000))
            .await
            .unwrap();
        let rows = crate::db::store::list_wake_failures(&pool).await.unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].kind, sundayrec_core::wake::WakeFailureKind::Missed);
        assert_eq!(rows[0].scheduled_at, "2026-09-06T11:00:00");
        assert_eq!(rows[0].timestamp, 1_000);
        assert_eq!(rows[0].reason, None);
    }

    // ── The seam: what A3 reports is what M4 already filtered ────────────────

    /// A crash recovery still in flight is neither dispatched NOR stamped.
    ///
    /// Neither half owns this test. F1-M4 taught `missed_recordings` that an
    /// occurrence overlapping an unfinalised manifest is not missed; A3 gave
    /// whatever survives that filter a dispatch and a durable `notify_seen` row.
    /// What only the two together have is the ORDER — `check_missed` filters,
    /// and `if !out.is_empty()` is the gate the dispatch sits behind, so the
    /// list A3 reports on is the list M4 has already thinned.
    ///
    /// The other order is the whole reason #204 waited for M4. A Sunday being
    /// salvaged one task over would go out as a desktop notification telling a
    /// volunteer it was never recorded — and, because the
    /// ledger row makes "once" a full stop rather than a window, no later
    /// correction could take it back.
    ///
    /// Both halves of the claim are asserted, and the counterfactual first:
    /// without the manifest this occurrence IS fresh news, so an empty ledger at
    /// the end is the filter's doing and not an inert test.
    #[tokio::test]
    async fn a_recovery_in_flight_is_neither_dispatched_nor_stamped() {
        use chrono::{Datelike, Duration as ChronoDuration};
        use sundayrec_core::recovery::{DeliverableManifest, SessionManifest};

        let (pool, _d) = temp_pool().await;

        // Five hours back, on the real clock, for the reason the A10 test states:
        // this is the seam between the recovery directory's epoch-ms and the
        // core's local-wall frame, and on the autumn DST night a nearer wall time
        // would resolve to the later repeat and drift back inside the late-start
        // window.
        let now_local = Local::now();
        let started = now_local - ChronoDuration::hours(5);
        let now = now_local.naive_local();
        let slot = ScheduleSlot {
            days: vec![started.naive_local().weekday().num_days_from_monday()],
            start: started.format("%H:%M").to_string(),
            stop: (started + ChronoDuration::hours(2))
                .format("%H:%M")
                .to_string(),
            max: None,
            ..Default::default()
        };

        // `check_missed`'s own conversion from the core's verdict to the shape
        // `report_missed` consumes.
        let sweep = |covered: &[CoveredWindow]| -> Vec<crate::notify::MissedSlot> {
            missed_recordings(
                std::slice::from_ref(&slot),
                now,
                &[],
                covered,
                &HashSet::new(),
            )
            .iter()
            .map(crate::notify::MissedSlot::from_missed)
            .collect()
        };

        // COUNTERFACTUAL — the database alone still reads this as a lost service,
        // and A3's filter agrees it has never been reported. Without M4 this is
        // the notification that goes out.
        let unfiltered = sweep(&[]);
        assert_eq!(unfiltered.len(), 1, "precondition: a missed candidate");
        let would_send = unreported_missed(&pool, &unfiltered, crate::util::now_ms()).await;
        assert_eq!(
            would_send.len(),
            1,
            "precondition: nothing has stamped this occurrence, so it IS fresh news"
        );
        let key = would_send[0].seen_key();
        // `unreported_missed` only reads; the stamping is `report_missed`'s, and
        // that is exactly what must not happen below.
        assert!(
            crate::notify::seen::seen_get(&pool, SeenScope::Missed, &key)
                .await
                .unwrap()
                .is_none(),
            "reading the ledger must not write to it"
        );

        // The evidence the database does not have yet: one unfinalised manifest,
        // written the way the engine writes it.
        let dir = tempfile::tempdir().unwrap();
        let save = tempfile::tempdir().unwrap();
        let primary = save
            .path()
            .join("gudstjeneste.m4a")
            .to_string_lossy()
            .into_owned();
        let manifest = SessionManifest {
            recovery_attempts: 0,
            session_id: started.timestamp_millis().to_string(),
            device_name: "Soundcraft USB".into(),
            session_start_ms: started.timestamp_millis() as u64,
            preroll_clip_path: None,
            delivery_encode: None,
            deliverables: vec![DeliverableManifest {
                primary_path: primary.clone(),
                fragments: vec![primary],
                started_at_ms: started.timestamp_millis() as u64,
                video_fragments: Vec::new(),
            }],
        };
        std::fs::write(
            dir.path()
                .join(crate::recorder::recovery::manifest_file_name(
                    &manifest.session_id,
                )),
            manifest.to_json().unwrap(),
        )
        .unwrap();

        // The composition `check_missed` performs, minus the `AppHandle` that
        // only locates the directory and carries the dispatch.
        let covered =
            covered_windows_local(crate::recorder::recovery::pending_windows_in(dir.path()));
        assert_eq!(covered.len(), 1, "one interrupted session");
        let out = sweep(&covered);

        // NO DISPATCH: `report_missed` sits behind `if !out.is_empty()`, and the
        // gate is shut.
        assert!(
            out.is_empty(),
            "the recovery covers the window, so nothing reaches the dispatch"
        );

        // NO STAMP: the ledger is written only by `report_missed`, one statement
        // after the dispatch it never made. The occurrence stays reportable, so
        // if the recovery later fails for real, that news can still be sent.
        assert!(
            crate::notify::seen::seen_get(&pool, SeenScope::Missed, &key)
                .await
                .unwrap()
                .is_none(),
            "a filtered occurrence must not be recorded as reported — a stamp \
             here is permanent, and would silence a genuine bom for good"
        );
    }

    // ── Audit 2026-10-05: stop ownership, history, prune ─────────────────────

    use sundayrec_core::recorder::RecorderState;

    fn owned(generation: u64, source: TriggerKind) -> Option<ScheduledSession> {
        Some(ScheduledSession {
            generation,
            source,
            at: Local::now().naive_local(),
        })
    }

    const T0: u64 = 1_700_000_000_000;

    #[test]
    fn a_slots_stop_ends_only_the_session_its_own_start_began() {
        let slot = TriggerKind::Slot(0);
        // Ours, deadline where the start put it (a few seconds off): stop.
        assert_eq!(
            stop_verdict(
                owned(7, slot),
                slot,
                RecorderState::Recording,
                7,
                Some(T0 + 20_000),
                T0
            ),
            StopVerdict::Stop
        );
        // A manual take started before the slot ended: never ours.
        assert_eq!(
            stop_verdict(None, slot, RecorderState::Recording, 8, Some(T0), T0),
            StopVerdict::NotOurs
        );
        // …or a newer session than the one this slot started.
        assert_eq!(
            stop_verdict(
                owned(7, slot),
                slot,
                RecorderState::Recording,
                8,
                Some(T0),
                T0
            ),
            StopVerdict::NotOurs
        );
        // …or another trigger's session (overlapping slots).
        assert_eq!(
            stop_verdict(
                owned(7, TriggerKind::Slot(1)),
                slot,
                RecorderState::Recording,
                7,
                Some(T0),
                T0
            ),
            StopVerdict::NotOurs
        );
        // Nothing recording: nothing to say about it.
        assert_eq!(
            stop_verdict(owned(7, slot), slot, RecorderState::Stopped, 7, None, T0),
            StopVerdict::Nothing
        );
    }

    #[test]
    fn a_slots_stop_respects_plus_fifteen_and_cancel_autostop() {
        let slot = TriggerKind::Slot(0);
        let run = |deadline| {
            stop_verdict(
                owned(7, slot),
                slot,
                RecorderState::Recording,
                7,
                deadline,
                T0,
            )
        };
        // «+15 min»: the deadline now sits 15 min ahead.
        assert_eq!(run(Some(T0 + 15 * 60_000)), StopVerdict::Moved);
        // «Avbryt auto-stop»: no deadline at all.
        assert_eq!(run(None), StopVerdict::Moved);
        // The deadline the start armed, rounded up to the minute, is still ours.
        assert_eq!(run(Some(T0 + 59_000)), StopVerdict::Stop);
        assert_eq!(run(Some(T0.saturating_sub(5_000))), StopVerdict::Stop);
    }

    #[test]
    fn a_scheduled_start_arms_the_slots_own_stop_as_its_deadline() {
        let settings = Settings {
            slots: vec![sunday_slot()],
            ..Settings::default()
        };
        let at = |t: &str| {
            NaiveDateTime::parse_from_str(&format!("2026-06-07 {t}"), "%Y-%m-%d %H:%M:%S").unwrap()
        };
        // On time: the whole slot — NOT the 240-min backstop.
        assert_eq!(
            start_plan(&settings, TriggerKind::Slot(0), at("11:00:00")),
            (None, 60)
        );
        // Started 20 min late: what is left.
        assert_eq!(
            start_plan(&settings, TriggerKind::Slot(0), at("11:20:00")).1,
            40
        );
        // A source that has vanished falls back to the backstop, never to «no limit».
        assert_eq!(
            start_plan(&settings, TriggerKind::Slot(9), at("11:00:00")).1,
            sundayrec_core::schedule::SCHEDULED_MAX_BACKSTOP_MINUTES
        );
    }

    #[test]
    fn the_plan_adopts_a_manual_take_that_has_no_end_of_its_own() {
        let slot = TriggerKind::Slot(0);
        let adopt = |owned, state, r#gen, deadline| should_adopt(owned, state, r#gen, deadline);
        // A manual take, no deadline, nobody's claim: adopted.
        assert!(adopt(None, RecorderState::Recording, 5, None));
        assert!(
            adopt(owned(4, slot), RecorderState::Recording, 5, None),
            "an OLD claim is not this session"
        );
        // A manual take with its own auto-stop is the operator's choice.
        assert!(!adopt(None, RecorderState::Recording, 5, Some(T0)));
        // A session an earlier slot owns is not up for grabs.
        assert!(!adopt(
            owned(5, TriggerKind::Slot(1)),
            RecorderState::Recording,
            5,
            None
        ));
        // Nothing running (or only finalising): nothing to adopt.
        assert!(!adopt(None, RecorderState::Stopping, 5, None));
        assert!(!adopt(None, RecorderState::Stopped, 5, None));
        // Once adopted (claim + deadline) the stop and the buttons behave as for
        // a scheduled start: the stop ends it at the deadline, «+15» defers it.
        let claimed = owned(5, slot);
        assert_eq!(
            stop_verdict(
                claimed,
                slot,
                RecorderState::Recording,
                5,
                Some(T0 + 20_000),
                T0
            ),
            StopVerdict::Stop
        );
        assert_eq!(
            stop_verdict(
                claimed,
                slot,
                RecorderState::Recording,
                5,
                Some(T0 + 15 * 60_000),
                T0
            ),
            StopVerdict::Moved
        );
        // A take begun AFTER the plan's start (a later session) stays NotOurs.
        assert_eq!(
            stop_verdict(claimed, slot, RecorderState::Recording, 6, None, T0),
            StopVerdict::NotOurs
        );
    }

    #[tokio::test]
    async fn an_unreadable_history_is_not_an_empty_one() {
        let (pool, _dir) = temp_pool().await;
        assert_eq!(recording_history_local(&pool).await, Some(Vec::new()));
        sqlx::query("DROP TABLE recording")
            .execute(&pool)
            .await
            .unwrap();
        assert!(
            recording_history_local(&pool).await.is_none(),
            "a failed read must not read as «nothing was recorded»"
        );
    }

    // ── RIG-DAY «(c, fortsettelse)»: samme minutt, ÉTT opptak ────────────────
    //
    // `fire` and `supervisor` take a `tauri::AppHandle<Wry>` (no seam, as
    // `recorder::longrun` explains), so the supervisor's pass is replayed here
    // over a virtual clock: the REAL `upcoming_events` / `enumeration_base` /
    // `events_due` / `fire_after_missed_net` / `start_plan` / `should_adopt` /
    // `stop_verdict` decide, and a fake engine only records what it was asked.
    // What stays outside the proof is `fire`'s own `is_active()` branch and the
    // real engine's start; the branch is mirrored line for line below.

    /// A recorder that counts. `deadline` is the engine's auto-stop, armed by
    /// the start exactly as the real one is (`minutes_until_stop`, whole
    /// minutes), on the virtual clock.
    #[derive(Default)]
    struct SimEngine {
        active: bool,
        generation: u64,
        deadline: Option<NaiveDateTime>,
        owner: Option<ScheduledSession>,
        /// (when, who) of every recording that really began.
        started: Vec<(NaiveDateTime, TriggerKind)>,
        /// (when, who) of every Stop event that ended a recording.
        stopped: Vec<(NaiveDateTime, TriggerKind)>,
        /// Starts that found the recorder busy and stood down.
        skipped: Vec<(NaiveDateTime, TriggerKind)>,
    }

    impl SimEngine {
        /// `fire(Start)`, branch for branch.
        fn fire_start(&mut self, settings: &Settings, ev: &ScheduledEvent) {
            let deadline_ms = self.deadline.map(ms);
            if self.active {
                if should_adopt(
                    self.owner,
                    RecorderState::Recording,
                    self.generation,
                    deadline_ms,
                ) {
                    panic!("a plan start must not adopt a session an earlier start owns");
                }
                self.skipped.push((ev.at, ev.source));
                return;
            }
            let (_, minutes) = start_plan(settings, ev.source, ev.at);
            self.generation += 1;
            self.active = true;
            self.deadline = Some(ev.at + chrono::Duration::minutes(i64::from(minutes)));
            self.owner = Some(ScheduledSession {
                generation: self.generation,
                source: ev.source,
                at: ev.at,
            });
            self.started.push((ev.at, ev.source));
        }

        /// `fire(Stop)`, branch for branch.
        fn fire_stop(&mut self, ev: &ScheduledEvent) {
            let state = if self.active {
                RecorderState::Recording
            } else {
                RecorderState::Stopped
            };
            let verdict = stop_verdict(
                self.owner,
                ev.source,
                state,
                self.generation,
                self.deadline.map(ms),
                ms(ev.at),
            );
            if verdict == StopVerdict::Stop {
                self.active = false;
                self.stopped.push((ev.at, ev.source));
            }
        }
    }

    fn ms(t: NaiveDateTime) -> u64 {
        t.and_utc().timestamp_millis() as u64
    }

    /// The supervisor's passes from `from` until nothing is left before
    /// `until`, on a virtual clock: sleep to the first event, fire everything
    /// due at that instant (a Start behind a Stop first lets the recorder
    /// settle), remember `fired_through`, enumerate again.
    ///
    /// `autostop_wins`: the engine's own deadline ends the recording BEFORE the
    /// slot's Stop event arrives (both land in the same minute in real life).
    fn run_supervisor(
        settings: &Settings,
        from: NaiveDateTime,
        until: NaiveDateTime,
        autostop_wins: bool,
    ) -> SimEngine {
        let mut sim = SimEngine::default();
        let mut now = from;
        let mut fired_through = None;
        loop {
            let events = upcoming_events(
                settings.active_slots(),
                enumeration_base(now, fired_through),
                settings.reminder_minutes,
                HORIZON_DAYS,
            );
            let Some(first) = events.first().cloned() else {
                break;
            };
            if first.at > until {
                break;
            }
            now = first.at;
            if autostop_wins && sim.deadline.is_some_and(|d| d <= now) {
                sim.active = false;
            }
            let mut stopped = false;
            for due in events_due(&events, first.at) {
                if !fire_after_missed_net(due.kind, false) {
                    continue;
                }
                if due.kind == ScheduledEventKind::Start && stopped {
                    // `settle_after_stop`: the stop has finished by the time
                    // the next Start looks for a free recorder.
                    assert!(
                        !sim.active,
                        "a Start fired behind a Stop while the recorder was still busy"
                    );
                }
                stopped |= due.kind == ScheduledEventKind::Stop;
                match due.kind {
                    ScheduledEventKind::Start => sim.fire_start(settings, &due),
                    ScheduledEventKind::Stop => sim.fire_stop(&due),
                    ScheduledEventKind::Reminder | ScheduledEventKind::Preflight => {}
                }
            }
            fired_through = Some(first.at);
        }
        sim
    }

    // ── planlegger-tillit A4/A5: the post-sleep step ─────────────────────────

    /// The post-`select!` step of one supervisor pass on the virtual clock:
    /// the REAL [`post_sleep`] decides, and when it says «run the net» the
    /// late-start half of `check_missed` runs through the sim engine with the
    /// REAL `active_within` / `late_start_choice`.
    fn sim_post_sleep(
        sim: &mut SimEngine,
        settings: &Settings,
        now: NaiveDateTime,
        wall_elapsed_ms: i64,
        sleep_ms: u64,
        resumed: bool,
        timer_won: bool,
    ) -> sundayrec_core::plan_guard::PostSleep {
        let post = post_sleep(wall_elapsed_ms, sleep_ms, resumed, timer_won, false);
        if post.run_net {
            let triggers = active_within(settings.active_slots(), now, MISSED_WINDOW_MS);
            if let Some(t) = late_start_choice(&triggers, sim.active) {
                sim.fire_start(
                    settings,
                    &ScheduledEvent {
                        at: now,
                        kind: ScheduledEventKind::Start,
                        source: t.kind,
                    },
                );
            }
        }
        post
    }

    /// THE A5 race: the machine sleeps through Sunday 11:00 inside a 5-minute
    /// supervisor sleep; on waking, the reschedule `notify` (not the timer) wins
    /// the `select!`. The start that just passed must still be late-started —
    /// before the fix the net lived in the timer arm only and the service was
    /// dropped without a word.
    #[test]
    fn a_notify_that_wins_right_after_an_oversleep_still_late_starts_the_recording() {
        let settings = Settings {
            slots: vec![sunday_slot()],
            ..Settings::default()
        };
        let mut sim = SimEngine::default();
        // Slept from Sunday 10:52 (a 5-min sleep), woke at 11:20.
        let woke = dt("2026-06-07 11:20");
        let post = sim_post_sleep(
            &mut sim,
            &settings,
            woke,
            28 * 60_000,
            5 * 60_000,
            false,
            /* timer_won */ false,
        );
        assert!(post.run_net);
        assert!(
            !post.fire,
            "a notify win never fires the stale event itself"
        );
        assert_eq!(
            sim.started,
            vec![(woke, TriggerKind::Slot(0))],
            "the Sunday recording was not late-started"
        );
        // …and an ordinary early notify (settings saved) starts nothing.
        let mut calm = SimEngine::default();
        let post = sim_post_sleep(
            &mut calm,
            &settings,
            dt("2026-06-07 11:01"),
            10_000,
            300_000,
            false,
            false,
        );
        assert!(!post.run_net);
        assert!(calm.started.is_empty());
    }

    /// A4: a short nap (so short the oversleep arithmetic misses it) that the
    /// wake detector flagged still runs the net.
    #[test]
    fn a_flagged_resume_runs_the_net_even_after_a_nap_the_arithmetic_misses() {
        let settings = Settings {
            slots: vec![sunday_slot()],
            ..Settings::default()
        };
        let mut sim = SimEngine::default();
        // 45 s of wall time against a 20 s sleep: under the 120 s slack.
        let at = dt("2026-06-07 11:00");
        let p = sim_post_sleep(&mut sim, &settings, at, 45_000, 20_000, false, true);
        assert!(!p.run_net, "without the flag the nap goes unnoticed");
        let p = sim_post_sleep(&mut sim, &settings, at, 45_000, 20_000, true, true);
        assert!(p.run_net);
        assert_eq!(sim.started.len(), 1);
    }

    #[test]
    fn the_heartbeat_reads_overdue_starts_that_next_recording_cannot() {
        let hb = Heartbeat::new();
        // Not started yet is not hung.
        assert_eq!(hb.age_ms(1_000_000), None);
        assert_eq!(hb.ms_to_awaited(dt("2026-06-07 11:00")), None);
        hb.beat();
        assert!(hb.age_ms(mono_ms() + 150_000).unwrap() >= 150_000);
        // Awaiting 11:00; at 11:03 it is three minutes OVERDUE.
        hb.set_awaiting(Some(dt("2026-06-07 11:00")));
        assert_eq!(hb.ms_to_awaited(dt("2026-06-07 11:03")), Some(-180_000));
        assert_eq!(hb.ms_to_awaited(dt("2026-06-07 10:50")), Some(600_000));
        // The two feed the watchdog's verdict.
        assert_eq!(
            watchdog_verdict(150_000, hb.ms_to_awaited(dt("2026-06-07 11:03"))),
            WatchdogVerdict::Hung
        );
        hb.set_awaiting(None);
        assert_eq!(hb.ms_to_awaited(dt("2026-06-07 11:03")), None);
    }

    /// Two slots at the same minute: the order is the fixed `(at, rank)` sort,
    /// and still exactly one recording.
    #[test]
    fn two_starts_at_one_instant_never_start_two_recordings_whatever_they_are() {
        let settings = Settings {
            slots: vec![
                sunday_slot(),
                ScheduleSlot {
                    days: vec![6],
                    start: "11:00".into(),
                    stop: "11:45".into(),
                    max: None,
                    ..Default::default()
                },
            ],
            ..Settings::default()
        };
        let sim = run_supervisor(
            &settings,
            dt("2026-06-06 20:00"),
            dt("2026-06-08 08:00"),
            false,
        );
        assert_eq!(sim.started.len(), 1, "{:?}", sim.started);
        assert_eq!(sim.skipped.len(), 1, "{:?}", sim.skipped);
        // The recording belongs to ONE trigger; the other's Stop never touches it.
        let owner = sim.started[0].1;
        assert_eq!(sim.stopped.len(), 1);
        assert_eq!(sim.stopped[0].1, owner);
    }

    /// RIG-DAY (c, fortsettelse), back to back: slot A ends 11:00 and slot B
    /// begins 11:00. Stop and Start in the SAME minute — both must happen, the
    /// Stop first, otherwise B finds A's recording running and never starts.
    #[test]
    fn back_to_back_slots_stop_one_and_start_the_next_in_the_same_minute() {
        let settings = Settings {
            slots: vec![
                ScheduleSlot {
                    days: vec![6],
                    start: "10:00".into(),
                    stop: "11:00".into(),
                    max: None,
                    ..Default::default()
                },
                ScheduleSlot {
                    days: vec![6],
                    start: "11:00".into(),
                    stop: "12:00".into(),
                    max: None,
                    ..Default::default()
                },
            ],
            ..Settings::default()
        };
        // Both ways the minute can go: the slot's Stop event ends A, or A's own
        // auto-stop deadline got there first.
        for autostop_wins in [false, true] {
            let sim = run_supervisor(
                &settings,
                dt("2026-06-06 20:00"),
                dt("2026-06-08 08:00"),
                autostop_wins,
            );
            assert_eq!(
                sim.started,
                vec![
                    (dt("2026-06-07 10:00"), TriggerKind::Slot(0)),
                    (dt("2026-06-07 11:00"), TriggerKind::Slot(1)),
                ],
                "both slots record (autostop_wins={autostop_wins})"
            );
            assert!(
                sim.skipped.is_empty(),
                "B must not find A still running: {:?}",
                sim.skipped
            );
            // Who the Stop EVENTS ended: both slots when they did the job, none
            // when the engine's own deadlines had already ended each take.
            let want = if autostop_wins {
                vec![]
            } else {
                vec![
                    (dt("2026-06-07 11:00"), TriggerKind::Slot(0)),
                    (dt("2026-06-07 12:00"), TriggerKind::Slot(1)),
                ]
            };
            assert_eq!(sim.stopped, want, "autostop_wins={autostop_wins}");
            assert!(!sim.active);
        }
    }

    /// A's Stop event must end A only: B, begun in the same minute, is a
    /// different generation and is left running to its own 12:00.
    #[test]
    fn the_stop_of_the_first_slot_does_not_end_the_second_slots_recording() {
        let a = TriggerKind::Slot(0);
        let b = TriggerKind::Slot(1);
        // B started at 11:00; the late-arriving A Stop finds B's session.
        let verdict = stop_verdict(
            owned(2, b),
            a,
            RecorderState::Recording,
            2,
            Some(T0 + 3_600_000),
            T0,
        );
        assert_eq!(verdict, StopVerdict::NotOurs);
    }

    // ── Planlegger → opptaker med VIDEO på ───────────────────────────────────
    //
    // Every test above ran with video off. This is the composition `fire`
    // performs — `start_plan`, then `build_opts` (here its clock/folder-injected
    // `build_opts_in`, `video_override: None` exactly as the scheduler passes
    // it) — with a camera in the settings. What the engine
    // is handed is what is asserted; the engine itself needs a window runtime.

    const CAMERA: &str = "Logitech BRIO";

    /// A frozen clock for the composition, so two calls name the same file.
    fn sunday_eleven() -> NaiveDateTime {
        dt("2026-06-07 11:00")
    }

    /// A profile with a mixer selected and one weekly slot.
    fn base_settings(save: &std::path::Path) -> Settings {
        Settings {
            save_folder: Some(save.to_string_lossy().into_owned()),
            device_id: Some("Behringer X32".into()),
            device_name: Some("Behringer X32".into()),
            slots: vec![sunday_slot()],
            ..Settings::default()
        }
    }

    fn video_settings(save: &std::path::Path) -> Settings {
        Settings {
            video_enabled: true,
            video_device_name: Some(CAMERA.into()),
            video_device_index: Some(1),
            video_flip: true,
            ..base_settings(save)
        }
    }

    /// The opts a scheduled start of `kind` hands the engine.
    fn scheduled_opts(
        folder: &std::path::Path,
        settings: &Settings,
        kind: TriggerKind,
    ) -> crate::recorder::engine::RecordingOpts {
        let (name, max) = start_plan(settings, kind, sunday_eleven());
        crate::recorder::opts::build_opts_in(
            folder,
            settings,
            slot_options(settings, kind).as_ref(),
            name.as_deref(),
            max,
            None,
            sunday_eleven(),
        )
        .expect("opts compose")
    }

    /// Everything about the SOUND the engine is told — the part a camera must
    /// not move.
    fn audio_side(o: &crate::recorder::engine::RecordingOpts) -> String {
        format!(
            "{:?}",
            (
                &o.audio_device_name,
                o.channel_mode,
                o.input_channel_l,
                o.input_channel_r,
                o.sample_rate,
                o.bitrate_kbps,
                o.split_minutes,
                o.manual_max_minutes,
                o.stop_on_silence,
                o.silence_timeout_minutes,
                o.keep_separate_audio,
                &o.separate_audio_format,
            )
        )
    }

    /// Video on + a configured camera: the scheduler's recording is a VIDEO
    /// recording — the camera by name, in an mp4 (an audio container would make
    /// ffmpeg drop the picture), mirrored as set — and the audio is exactly the
    /// audio of the same start with the camera off.
    #[tokio::test]
    async fn a_scheduled_start_with_video_on_hands_the_engine_the_camera_and_an_mp4() {
        let save = tempfile::tempdir().unwrap();
        let with = scheduled_opts(
            save.path(),
            &video_settings(save.path()),
            TriggerKind::Slot(0),
        );
        assert_eq!(with.video_device_name.as_deref(), Some(CAMERA));
        assert!(
            with.video_flip,
            "the mirror setting travels with the camera"
        );
        assert!(
            with.output_path.ends_with(".mp4"),
            "a video recording needs the video container: {}",
            with.output_path
        );
        // The mic is the Lyd-side device, untouched by the camera.
        assert_eq!(with.audio_device_name, "Behringer X32");

        let without = scheduled_opts(
            save.path(),
            &Settings {
                video_enabled: false,
                ..video_settings(save.path())
            },
            TriggerKind::Slot(0),
        );
        assert_eq!(
            audio_side(&with),
            audio_side(&without),
            "turning the camera on moved the audio"
        );
    }

    /// `video_enabled = false` beats a configured camera: no camera is named,
    /// the file is the chosen AUDIO format.
    #[tokio::test]
    async fn a_scheduled_start_with_video_off_ignores_the_configured_camera() {
        let save = tempfile::tempdir().unwrap();
        let settings = Settings {
            video_enabled: false,
            ..video_settings(save.path())
        };
        let ext = crate::recorder::opts::format_ext(settings.format);
        let o = scheduled_opts(save.path(), &settings, TriggerKind::Slot(0));
        assert_eq!(o.video_device_name, None);
        assert!(
            o.output_path.ends_with(&format!(".{ext}")),
            "audio recording keeps the audio format: {}",
            o.output_path
        );
        assert!(!o.output_path.ends_with(".mp4") || ext == "mp4");
    }

    /// Video wanted but NO camera configured: the recording is audio-only in
    /// the audio format — never an `.mp4` with nothing to put in it.
    #[tokio::test]
    async fn video_on_without_a_configured_camera_records_audio_only() {
        let save = tempfile::tempdir().unwrap();
        let settings = Settings {
            video_device_name: None,
            video_device_index: None,
            ..video_settings(save.path())
        };
        let ext = crate::recorder::opts::format_ext(settings.format);
        let o = scheduled_opts(save.path(), &settings, TriggerKind::Slot(0));
        assert_eq!(o.video_device_name, None);
        assert!(
            o.output_path.ends_with(&format!(".{ext}")),
            "{}",
            o.output_path
        );
    }

    /// A configured camera that is not plugged in tonight is NOT the
    /// scheduler's to judge — `build_opts` has no device knowledge — so the
    /// engine still gets the name (it resolves it at start and reports
    /// «kamera ikke åpnet», `video.rs`' `CameraNotOpened`). What this pins is
    /// that the name is passed through as stored, not dropped or rewritten.
    #[tokio::test]
    async fn a_configured_camera_is_passed_on_by_name_whether_or_not_it_is_plugged_in() {
        let save = tempfile::tempdir().unwrap();
        let settings = Settings {
            video_device_name: Some("Kamera som er koblet fra".into()),
            video_device_index: None,
            ..video_settings(save.path())
        };
        let o = scheduled_opts(save.path(), &settings, TriggerKind::Slot(0));
        assert_eq!(
            o.video_device_name.as_deref(),
            Some("Kamera som er koblet fra")
        );
        assert!(o.output_path.ends_with(".mp4"));
    }

    // ── C2: the slot's own choices reach the recording ───────────────────────

    use sundayrec_core::capture::VideoQuality;
    use sundayrec_core::schedule::{AudioQuality, SlotAudioDevice, SlotCamera};

    fn with_options(save: &std::path::Path, settings: Settings, o: SlotOptions) -> Settings {
        let mut slot = sunday_slot();
        slot.options = o;
        Settings {
            slots: vec![slot],
            save_folder: Some(save.to_string_lossy().into_owned()),
            ..settings
        }
    }

    /// A slot that overrides nothing composes BYTE-IDENTICAL opts to a slot
    /// from before options existed.
    #[tokio::test]
    async fn a_slot_without_options_composes_the_same_opts_as_before() {
        let save = tempfile::tempdir().unwrap();
        let plain = video_settings(save.path());
        let explicit = with_options(save.path(), plain.clone(), SlotOptions::default());
        let a = scheduled_opts(save.path(), &plain, TriggerKind::Slot(0));
        let b = scheduled_opts(save.path(), &explicit, TriggerKind::Slot(0));
        assert_eq!(format!("{a:?}"), format!("{b:?}"));
        assert_eq!(a.video_quality, VideoQuality::P1080_30);
    }

    /// Precedence: the slot over the settings, for every field it names; what
    /// it leaves alone stays the settings'. Name → the file name.
    #[tokio::test]
    async fn the_slots_choices_win_over_the_settings_and_the_name_names_the_file() {
        let save = tempfile::tempdir().unwrap();
        let o = SlotOptions {
            name: Some("Kveldsmøte".into()),
            video: Some(true),
            camera: Some(SlotCamera {
                name: "Kor-kamera".into(),
                index: Some(3),
            }),
            video_quality: Some(VideoQuality::P1080_60),
            audio_quality: Some(AudioQuality::Flac),
            audio_device: Some(SlotAudioDevice {
                id: None,
                name: "Allen & Heath Qu-24".into(),
            }),
            stop_on_silence: Some(true),
            split_minutes: Some(45),
            pre_roll_seconds: Some(30),
        };
        // The settings say: audio-only, the X32, mp3, no split.
        let settings = with_options(save.path(), base_settings(save.path()), o);
        let opts = scheduled_opts(save.path(), &settings, TriggerKind::Slot(0));
        assert_eq!(opts.audio_device_name, "Allen & Heath Qu-24");
        assert_eq!(opts.video_device_name.as_deref(), Some("Kor-kamera"));
        assert_eq!(opts.video_quality, VideoQuality::P1080_60);
        assert!(opts.output_path.ends_with(".mp4"), "{}", opts.output_path);
        assert!(
            opts.output_path.contains("Kveldsmøte"),
            "{}",
            opts.output_path
        );
        assert!(opts.stop_on_silence);
        assert_eq!(opts.split_minutes, 45);
        assert_eq!(opts.separate_audio_format, "flac");
        // …and the same slot with video «Av» is audio-only whatever the camera.
        let mut off = settings.clone();
        off.slots[0].options.video = Some(false);
        let opts = scheduled_opts(save.path(), &off, TriggerKind::Slot(0));
        assert_eq!(opts.video_device_name, None);
        assert!(opts.output_path.ends_with(".flac"), "{}", opts.output_path);
    }

    /// «Video På» without any camera anywhere is audio-only (nothing to open).
    #[tokio::test]
    async fn video_on_in_a_slot_without_a_camera_anywhere_stays_audio_only() {
        let save = tempfile::tempdir().unwrap();
        let o = SlotOptions {
            video: Some(true),
            ..SlotOptions::default()
        };
        let settings = with_options(save.path(), base_settings(save.path()), o);
        let opts = scheduled_opts(save.path(), &settings, TriggerKind::Slot(0));
        assert_eq!(opts.video_device_name, None);
        assert!(!opts.output_path.ends_with(".mp4"));
    }

    /// The global quality is the default; a settings-level 720p reaches the
    /// engine for a slot that names none.
    #[tokio::test]
    async fn the_global_video_quality_applies_to_a_slot_that_names_none() {
        let save = tempfile::tempdir().unwrap();
        let settings = Settings {
            video_quality: VideoQuality::P720_30,
            ..video_settings(save.path())
        };
        let opts = scheduled_opts(save.path(), &settings, TriggerKind::Slot(0));
        assert_eq!(opts.video_quality, VideoQuality::P720_30);
    }

    /// What the preflight, the plan health and the fallback message read: the
    /// slot's microphone and camera, not the settings'. The test take and a
    /// vanished source follow the settings.
    #[test]
    fn settings_for_a_slot_carry_its_own_microphone_and_camera() {
        let save = tempfile::tempdir().unwrap();
        let o = SlotOptions {
            video: Some(true),
            camera: Some(SlotCamera {
                name: "Kor-kamera".into(),
                index: None,
            }),
            audio_device: Some(SlotAudioDevice {
                id: None,
                name: "Scene-mikser".into(),
            }),
            ..SlotOptions::default()
        };
        let settings = with_options(save.path(), base_settings(save.path()), o);
        let eff = settings_for(&settings, TriggerKind::Slot(0));
        assert_eq!(eff.device_name.as_deref(), Some("Scene-mikser"));
        assert_eq!(eff.video_device_name.as_deref(), Some("Kor-kamera"));
        assert!(eff.video_enabled);
        assert_eq!(
            settings_for(&settings, TriggerKind::Test).device_name,
            settings.device_name
        );
        assert_eq!(
            settings_for(&settings, TriggerKind::Slot(9)).device_name,
            settings.device_name
        );
        // A slot with nothing set is the settings themselves.
        let plain = base_settings(save.path());
        assert_eq!(settings_for(&plain, TriggerKind::Slot(0)), plain);
        assert!(slot_options(&plain, TriggerKind::Slot(0)).is_none());
    }

    /// A7: the fallback replaces the SLOT's microphone by the system default
    /// (the same empty name), and only after the retries named the device
    /// missing — the slot's device changes nothing about when.
    #[test]
    fn the_fallback_decision_does_not_depend_on_which_device_the_slot_uses() {
        use sundayrec_core::plan_guard::{
            AttemptDevice, RetryDecision, StartFailure, retry_decision,
        };
        assert_eq!(
            retry_decision(2, StartFailure::DeviceMissing, true),
            RetryDecision::Retry {
                device: AttemptDevice::SystemDefault
            }
        );
        // The overlay is what names the missing device in the notice.
        let save = tempfile::tempdir().unwrap();
        let o = SlotOptions {
            audio_device: Some(SlotAudioDevice {
                id: None,
                name: "Scene-mikser".into(),
            }),
            ..SlotOptions::default()
        };
        let settings = with_options(save.path(), base_settings(save.path()), o);
        assert_eq!(
            settings_for(&settings, TriggerKind::Slot(0))
                .device_name
                .as_deref(),
            Some("Scene-mikser")
        );
    }

    /// The upcoming enumeration the supervisor runs honours the slot's one-off
    /// date and skipped dates (`upcoming_events` is the SAME function).
    #[test]
    fn the_supervisors_enumeration_skips_skipped_dates_and_runs_one_offs_once() {
        let mut weekly = sunday_slot();
        weekly.skip_dates = vec![chrono::NaiveDate::from_ymd_opt(2026, 6, 7).unwrap()];
        let mut once = sunday_slot();
        once.start = "19:00".into();
        once.stop = "20:00".into();
        once.date = chrono::NaiveDate::from_ymd_opt(2026, 6, 9);
        let settings = Settings {
            slots: vec![weekly, once],
            ..Settings::default()
        };
        let ev = upcoming_events(settings.active_slots(), dt("2026-06-06 09:00"), 15, 10);
        let starts: Vec<_> = ev
            .iter()
            .filter(|e| e.kind == ScheduledEventKind::Start)
            .map(|e| (e.source, e.at))
            .collect();
        assert_eq!(
            starts,
            vec![
                (TriggerKind::Slot(1), dt("2026-06-09 19:00")),
                (TriggerKind::Slot(0), dt("2026-06-14 11:00")),
            ]
        );
        assert_eq!(
            planned_minutes_for(&settings, TriggerKind::Slot(1)),
            Some(60)
        );
    }
}
