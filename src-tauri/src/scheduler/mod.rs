//! Scheduler engine — the impure timer/trigger shell over the pure
//! [`sundayrec_core::schedule`] decision core. The *decisions*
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
//! ## Only a real machine can prove
//!
//! That the machine wakes, that the clock reaches the slot, and that the sound
//! card is there when it does. The steps are in `docs/RIG-DAY.md`.
//!
//! ## Honest gaps
//!
//! - **Missed occurrences are not history rows.** [`check_missed`] emits them,
//!   notifies once per occurrence (the `notify_seen` ledger) and, when a wake
//!   was due, logs them to the wake-failure ring — but the `recording` table
//!   has no `status` column, so a missed Sunday never appears in the library.

use chrono::{Local, NaiveDateTime, TimeZone};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration as StdDuration;
use sundayrec_core::alerts::AlertText;
use sundayrec_core::lang::Lang;
use sundayrec_core::plan_guard::{
    AttemptDevice, GapVerdict, RetryDecision, SILENCE_CHECK_AFTER_MS, START_ATTEMPTS,
    START_RETRY_GAP_MS, SoundProbe, StartFailure, WAKE_POLL_MS, WatchdogGuard, WatchdogVerdict,
    classify_start_error, gap_verdict, next_sleep_cap_ms, post_sleep, resume_needs_keep_awake,
    retry_decision, silence_alert, wake_jump_detected, watchdog_verdict,
};
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::Notify;
use ts_rs::TS;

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

use crate::db::Db;
use crate::error::AppResult;
use crate::notify::APP_TITLE;
use crate::power::KeepAwake;
use crate::recorder::engine::RecorderEngine;
use crate::settings;
use crate::util::lock_recover;
use sundayrec_core::settings::Settings;
use sundayrec_core::wake::{background_wake_log_action, should_block, wake_failure_notice_key};

mod missed;
mod notices;
mod preflight;
mod start;
mod supervisor;
mod test_plan;
mod watchdog;

pub use missed::*;
use notices::*;
pub use preflight::*;
pub(crate) use start::*;
use supervisor::*;
use watchdog::*;

/// How far ahead the supervisor enumerates events before sleeping. A weekly slot
/// recurs at most every 7 days, so 8 always captures the next occurrence of
/// every active timer.
const HORIZON_DAYS: i64 = 8;

/// How many days of upcoming starts the status command reports.
const UPCOMING_DAYS: i64 = 14;

/// How many days of upcoming starts wake scheduling considers (8 weeks, A3).
const WAKE_HORIZON_DAYS: i64 = sundayrec_core::wake_layout::WAKE_HORIZON_DAYS;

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
mod tests;
