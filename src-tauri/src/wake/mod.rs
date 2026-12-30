//! Wake-from-sleep plumbing (Fase 5.2) — the impure OS shell over the pure
//! [`sundayrec_core::wake`] decision core.
//!
//! Ported from the Electron `src/main/wake.ts` + `wake-verification.ts`. The
//! *decisions* — which wake points to register, how to format a `pmset` time,
//! classifying errors, parsing the power tools' output, matching expected vs
//! observed wakes, platform capabilities — live in the core and carry the tests.
//! This module owns the OS side of it, split into four seams so the OS side is
//! testable too:
//!
//!   - [`plan`] — pure command PLANS (program + argv) for every invocation,
//!     including the two-layer quoting the elevated macOS path needs;
//!   - [`shell`] — the `Shell` trait that runs them, with a `FakeShell` the tests
//!     drive the escalation ladders through;
//!   - [`win_timer`] — the Windows mechanism, `SetWaitableTimer(fResume = TRUE)`;
//!   - [`mac_read`] — the unprivileged IOKit read of scheduled power events.
//!
//! ## Platform mechanisms, honestly
//!
//! **macOS.** Writing a scheduled wake means `IOPMSchedulePowerEvent`, which
//! requires root — `pmset` is itself just a shell over it. So there is no binding
//! that avoids the privilege: we run `pmset` unelevated first (it succeeds when
//! the user already holds the right) and escalate to ONE `osascript … with
//! administrator privileges` prompt only when that fails. Reading, by contrast,
//! is unprivileged, so verification goes through IOKit ([`mac_read`]) and falls
//! back to `pmset -g sched` text only when IOKit reports nothing.
//!
//! **Windows.** The wake is an in-process `SetWaitableTimer` with `fResume =
//! TRUE`. No elevation, no UAC ladder, no scheduled task left behind on the
//! machine — **and no wake at all if SundayRec is not running**. That is the
//! owner-approved model: the app autostarts and lives in the tray, and a machine
//! that woke with SundayRec closed would not have recorded anyway. Neither
//! mechanism can start a machine from S5 (full shutdown). See [`win_timer`].
//!
//! ## ⚠️ HARDWARE-UNVERIFIED
//!
//! Argument shaping, the escalation ladders and the output parsing are unit-tested
//! here and in the core, and the macOS IOKit read runs for real in the gate. What
//! remains unproven without a real box: whether the admin prompt behaves, whether
//! `SetWaitableTimer` truly resumes a sleeping Windows machine, and whether the
//! Windows code even compiles here (the host build does not touch it — that is
//! the `windows-check` CI lane's job). A local approximation of that lane exists
//! and is worth using before pushing a change to the `#[cfg(windows)]` halves:
//! `cargo check -p sundayrec --target x86_64-pc-windows-gnu --all-targets`
//! type-checks them on this Mac (gnu, not the lane's msvc — same Win32 surface,
//! different linker, and `cargo check` never links). Empty
//! `src-tauri/binaries/{ffmpeg,ffprobe}-x86_64-pc-windows-gnu.exe` stubs satisfy
//! `tauri-build`'s existence check, exactly as the CI lane's stubs do.
//!
//! ## Honestly deferred
//!
//! The Electron `testWake` (schedule a near-future wake, *sleep the machine*, and
//! measure the resume via `powerMonitor`) is NOT ported: Tauri has no built-in
//! power-resume event, and sleeping the user's machine without a reliable resume
//! signal is worse than not offering it. The pure verdict
//! ([`sundayrec_core::wake::classify_test_wake_delta`]) is ready for when a
//! power-monitor capability lands.

pub mod mac_read;
pub mod plan;
pub mod shell;
pub mod win_timer;

use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use chrono::{Datelike, NaiveDateTime, Utc};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use sundayrec_core::wake::{
    SleepConfig, VerifiedWake, WAKE_LEAD_MINUTES, WAKE_MATCH_TOLERANCE_MS, WakeErrorReason,
    WakeIdleReason, WakePlatform, WakeRescheduleAction, WinErrorKind, classify_win_error,
    compare_expected_to_observed, decide_reschedule, key_of, parse_mac_sleep_config,
    parse_pmset_batt, parse_pmset_sched, parse_pmset_standby, parse_powercfg_waketimers,
    parse_win_wake_timers, parse_wmic_battery_status, wake_points,
};
use sundayrec_core::wake_layout::{
    SCHEDULED_ARG, WAKE_HORIZON_DAYS, WIN_TASK_NAME_LEGACY, WakeLayout, coverage_end,
    expand_weekly, layout_key, needs_renewal, parse_pmset_repeating, parse_pmset_repeating_events,
    plan_wake_layout, repeat_is_safe, utf16le_with_bom, win_wake_task_xml,
};

use crate::util::lock_recover;
use plan::{
    MacWake, WAKE_OWNER, WAKE_OWNER_TEST, plan_mac_batt, plan_mac_cancel_all, plan_mac_cancel_one,
    plan_mac_elevated_layout, plan_mac_fix_sleep, plan_mac_sched, plan_mac_sleep_config,
    plan_mac_wake, plan_win_battery_cim, plan_win_battery_wmic, plan_win_fix_wake_timers,
    plan_win_task_create, plan_win_task_delete, plan_win_wake_timers_query, plan_win_waketimers,
};
use shell::{RealShell, Shell, run_text};
use win_timer::{TimerSlot, WaitableTimers, plan_wake_timers};

/// The outcome of an OS wake-scheduling attempt. Mirrors the Electron `WakeResult`.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "WakeResult.ts")]
#[serde(rename_all = "camelCase")]
pub struct WakeResult {
    pub ok: bool,
    pub count: Option<u32>,
    /// ISO-like local string of the first/next scheduled wake, or `None`.
    pub next_wake: Option<String>,
    /// Why it failed: `disabled | cancelled | permission | unsupported | error`.
    pub reason: Option<String>,
    pub message: Option<String>,
    /// Why a SUCCESSFUL reschedule armed nothing (`ok: true, count: 0`).
    ///
    /// The engine never sets this — it does not know about the level-1 switch,
    /// only about the points it was handed. `commands::wake::wake_reschedule`
    /// fills it in, because "nothing to arm" and "why nothing to arm" are the
    /// difference between a button that looks broken and one that explains
    /// itself. `#[serde(default)]` so an older stored/queued payload still
    /// deserialises.
    #[serde(default)]
    pub idle_reason: Option<WakeIdleReason>,
}

impl WakeResult {
    fn ok(count: u32, next_wake: Option<String>) -> Self {
        Self {
            ok: true,
            count: Some(count),
            next_wake,
            reason: None,
            message: None,
            idle_reason: None,
        }
    }
    fn fail(reason: WakeErrorReason, message: Option<String>) -> Self {
        Self {
            ok: false,
            count: None,
            next_wake: None,
            reason: Some(reason.as_str().to_string()),
            message,
            idle_reason: None,
        }
    }
}

/// One OS-observed wake, for the verification panel.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "ObservedWake.ts")]
#[serde(rename_all = "camelCase")]
pub struct ObservedWake {
    pub scheduled_at: String,
    pub owner_label: String,
}

/// The verification snapshot: what we asked the OS to schedule vs what it
/// reports, plus power facts. Mirrors the Electron `WakeStatus` minus the
/// `capabilities` field — the UI reads those from the separate
/// `wake_capabilities` command, so this src-tauri type doesn't embed the
/// core-crate [`sundayrec_core::wake::WakeCapabilities`] (a cross-crate ts-rs
/// embed produces a broken relative import path; commands returning core types
/// separately are the codebase convention).
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "WakeStatus.ts")]
#[serde(rename_all = "camelCase")]
pub struct WakeStatus {
    pub expected_wakes: Vec<String>,
    pub observed_wakes: Vec<ObservedWake>,
    pub has_mismatch: bool,
    pub on_battery: Option<bool>,
    pub standby_enabled: Option<bool>,
    /// Did the OS accept the layout the CURRENT plan needs? `None` = nothing to
    /// wake for. From [`WakeEngine::armed_for`], filled in by the `wake_verify`
    /// command: `expected_wakes` is only what the plan WANTS, and the strip
    /// promised «the machine wakes at 10:50» off that alone.
    pub armed: Option<bool>,
}

/// Result of a "fix sleep settings" action.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "WakeFixResult.ts")]
#[serde(rename_all = "camelCase")]
pub struct WakeFixResult {
    pub ok: bool,
    pub message: Option<String>,
}

// ─────────────────────────────────────────────────────────────────────────────
//   The process-wide OS handles
// ─────────────────────────────────────────────────────────────────────────────

/// The real shell. A unit struct, so one shared instance is free.
fn real_shell() -> Arc<dyn Shell> {
    static SHELL: LazyLock<Arc<dyn Shell>> = LazyLock::new(|| Arc::new(RealShell));
    SHELL.clone()
}

/// The process's wake timers. Deliberately ONE instance for the whole process:
/// a waitable timer belongs to whoever armed it, so the engine's reschedule and
/// the manual test-wake have to work through the same handles. Same instance,
/// separate [`TimerSlot`]s — sharing the handles is what makes a cancel possible
/// at all; sharing the SET is what made a test-wake delete Sunday (F2-W3).
fn global_timers() -> Arc<dyn WaitableTimers> {
    static TIMERS: LazyLock<Arc<dyn WaitableTimers>> = LazyLock::new(win_timer::real_timers);
    TIMERS.clone()
}

// ─────────────────────────────────────────────────────────────────────────────
//   Engine (Tauri-managed state) — dedups repeated scheduling
// ─────────────────────────────────────────────────────────────────────────────

/// What the Windows wake task needs from the machine: where the app lives (the
/// task's action) and where the XML is staged for `schtasks /XML`.
#[derive(Debug, Clone)]
pub struct TaskEnv {
    /// The running executable — what the task launches, with `--scheduled`.
    pub exe: String,
    /// The staged task definition.
    pub xml_path: std::path::PathBuf,
    /// This user's task name (`SundayRec\Wake-<user>`).
    pub task_name: String,
}

impl TaskEnv {
    fn detect() -> Self {
        Self {
            exe: std::env::current_exe()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default(),
            xml_path: std::env::temp_dir().join("sundayrec-wake-task.xml"),
            task_name: sundayrec_core::wake_layout::win_task_name(
                &std::env::var("USERNAME")
                    .or_else(|_| std::env::var("USER"))
                    .unwrap_or_default(),
            ),
        }
    }
}

/// What the engine remembers about the layout the OS holds. Persisted
/// ([`ArmedState`]) so a restart does not forget it.
#[derive(Debug, Clone, Default)]
struct Armed {
    key: Option<String>,
    /// When the layout's ABSOLUTE events run out (`None` = never: it is all
    /// repeating events).
    valid_until: Option<NaiveDateTime>,
    /// macOS: a `pmset repeat` event of ours is installed, so a plan with no
    /// weekly slot has to cancel it.
    has_repeat: bool,
    /// macOS: our `pmset repeat` event should come down but cancelling it needs
    /// root, and this pass may not ask. Kept (and persisted) until an
    /// admin-capable reschedule can do it; the plan health says so calmly.
    cancel_pending: bool,
    /// macOS: somebody else's `pmset repeat` event exists (a nightly shutdown, a
    /// foreign wake), and `pmset repeat` would replace it — so the layout is
    /// absolute `schedule wake` events only.
    repeat_blocked: bool,
}

/// The `app_setting` key the armed state is persisted under.
const ARMED_SETTING_KEY: &str = "wakeArmed";

/// The persisted armed state — «what the OS was last told, and until when».
///
/// In memory only (the old `last_key`), every launch started from «nothing
/// armed»: the background pass re-tried `pmset`, failed for lack of root, and
/// told the volunteer «Vekking ikke armert» on each start although the wake was
/// fine. Persisted, a restart with an unchanged plan finds the key it already
/// armed and stays quiet; a CHANGED plan has a different key and (rightly)
/// asks again.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct ArmedState {
    /// `WakePlatform` kebab string — a state armed for another OS is not ours.
    platform: String,
    key: String,
    /// ISO local time the absolute events run out; `None` = never.
    valid_until: Option<String>,
    has_repeat: bool,
    /// See [`Armed::cancel_pending`]. Absent in states an older build wrote.
    #[serde(default)]
    cancel_pending: bool,
    /// See [`Armed::repeat_blocked`]. Absent in states an older build wrote.
    #[serde(default)]
    repeat_blocked: bool,
    armed_at: String,
}

/// Managed-state handle. Holds the layout last successfully handed to the OS
/// (persisted — see [`ArmedState`]) so an unchanged reschedule (the common case —
/// the supervisor recomputes often) is a cheap no-op. Mirrors the Electron
/// `lastScheduledByPlatform` dedup.
pub struct WakeEngine {
    armed: Mutex<Armed>,
    /// The wall clock of the manual test-wake this process filed and has not
    /// cancelled, if any — the ONE event [`Self::cancel_test`] is allowed to
    /// remove on macOS. In memory only: after a restart we no longer know the
    /// minute, so an uncancelled test wake is left to fire (it wakes the machine
    /// once and nothing else). The alternative — sweeping a `pmset` label to be
    /// sure — is precisely the F2-W3 bug.
    pending_test: Mutex<Option<NaiveDateTime>>,
    /// Where the armed state is persisted, once the db is up.
    pool: std::sync::OnceLock<sqlx::SqlitePool>,
    shell: Arc<dyn Shell>,
    timers: Arc<dyn WaitableTimers>,
    platform: WakePlatform,
    task_env: TaskEnv,
}

impl Default for WakeEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl WakeEngine {
    pub fn new() -> Self {
        Self {
            armed: Mutex::new(Armed::default()),
            pending_test: Mutex::new(None),
            pool: std::sync::OnceLock::new(),
            shell: real_shell(),
            timers: global_timers(),
            platform: current_platform(),
            task_env: TaskEnv::detect(),
        }
    }

    /// Build an engine over substituted OS handles — the seam the ladder tests
    /// drive.
    #[cfg(test)]
    fn with(
        shell: Arc<dyn Shell>,
        timers: Arc<dyn WaitableTimers>,
        platform: WakePlatform,
    ) -> Self {
        Self {
            armed: Mutex::new(Armed::default()),
            pending_test: Mutex::new(None),
            pool: std::sync::OnceLock::new(),
            shell,
            timers,
            platform,
            task_env: TaskEnv {
                exe: r"C:\Program Files\SundayRec\SundayRec.exe".to_string(),
                xml_path: std::env::temp_dir()
                    .join(format!("sundayrec-wake-test-{}.xml", std::process::id())),
                task_name: "SundayRec\\Wake-tester".to_string(),
            },
        }
    }

    /// Attach the database the armed state is persisted in, and load what an
    /// earlier run armed. Idempotent; the first call wins. A stored state for
    /// another platform, or whose absolute events have run out, is ignored.
    pub async fn restore(&self, pool: &sqlx::SqlitePool, now: NaiveDateTime) {
        if self.pool.set(pool.clone()).is_err() {
            return;
        }
        let raw = match crate::db::store::get_setting(pool, ARMED_SETTING_KEY).await {
            Ok(Some(raw)) => raw,
            Ok(None) => return,
            Err(e) => {
                tracing::warn!("wake: could not read the armed state: {e}");
                return;
            }
        };
        let Ok(state) = serde_json::from_str::<ArmedState>(&raw) else {
            tracing::warn!("wake: the stored armed state is unreadable — ignoring it");
            return;
        };
        if let Some(armed) = armed_from_state(&state, self.platform, now) {
            tracing::info!(key = %state.key, "wake: restored the armed layout from the last run");
            *lock_recover(&self.armed) = armed;
        }
    }

    /// B1: does the OS hold the layout the CURRENT plan needs (`Some(true)`), and
    /// until when do its absolute events last? `(None, None)` = no wake points
    /// at all, so nothing to be armed for. Reads the engine's (persisted)
    /// record, not the OS — `wake_verify` is the read-back, and it spawns
    /// `pmset`; this is cheap enough for a once-a-minute status.
    pub fn armed_for(
        &self,
        upcoming: &[NaiveDateTime],
        now: NaiveDateTime,
    ) -> (Option<bool>, Option<NaiveDateTime>) {
        let points = wake_points(upcoming, now, WAKE_LEAD_MINUTES);
        if points.is_empty() {
            return (None, None);
        }
        let armed = lock_recover(&self.armed).clone();
        let key = layout_key(&layout_for(self.platform, &points, armed.repeat_blocked));
        (
            Some(armed.key.as_deref() == Some(key.as_str())),
            armed.valid_until,
        )
    }

    /// Forget what was armed — the next [`Self::reschedule`] re-applies. Used when
    /// a read-back shows the OS no longer holds what we persisted (someone ran
    /// `pmset repeat cancel`, a Windows task was deleted).
    pub fn invalidate(&self) {
        let mut armed = lock_recover(&self.armed);
        // A cancel still owed is not something the OS «forgot».
        *armed = Armed {
            cancel_pending: armed.cancel_pending,
            has_repeat: armed.cancel_pending && armed.has_repeat,
            ..Armed::default()
        };
    }

    /// An old wake of ours still sits in the OS because taking it down needs an
    /// admin password nobody was there to give. The plan health shows it.
    pub fn cancel_pending(&self) -> bool {
        lock_recover(&self.armed).cancel_pending
    }

    async fn persist(&self, armed: &Armed, now: NaiveDateTime) {
        let Some(pool) = self.pool.get() else {
            return;
        };
        let state = ArmedState {
            platform: platform_tag(self.platform).to_string(),
            key: armed.key.clone().unwrap_or_default(),
            valid_until: armed.valid_until.as_ref().map(fmt_local),
            has_repeat: armed.has_repeat,
            cancel_pending: armed.cancel_pending,
            repeat_blocked: armed.repeat_blocked,
            armed_at: fmt_local(&now),
        };
        let Ok(json) = serde_json::to_string(&state) else {
            return;
        };
        if let Err(e) = crate::db::store::set_setting(pool, ARMED_SETTING_KEY, &json).await {
            tracing::warn!("wake: could not persist the armed state: {e}");
        }
    }

    /// Schedule OS wakes for the `upcoming` recording starts (the lead is
    /// subtracted here). De-dupes against the last call unless `allow_admin`
    /// (a user-initiated reschedule always runs). Returns `disabled` when the
    /// user has turned wake off. Port of `wake.ts` `reschedule` + `scheduleOsWakes`.
    ///
    /// ## Layout, not occurrences (A3)
    ///
    /// The points are laid out as repeating OS events plus a few absolute ones
    /// ([`plan_wake_layout`]), and the dedup key is the LAYOUT's — which does
    /// not move when the 8-week window slides, so an unchanged plan does not ask
    /// for a password every day. Absolute events run out; [`needs_renewal`]
    /// re-applies a week before they do.
    pub async fn reschedule(
        &self,
        upcoming: &[NaiveDateTime],
        now: NaiveDateTime,
        wake_from_sleep: bool,
        allow_admin: bool,
    ) -> WakeResult {
        // Wake OFF is «no points», not «touch nothing»: whatever an earlier run
        // armed (the Windows task, the pmset repeat) comes down. The answer to the
        // caller stays `Disabled`.
        let points = if wake_from_sleep {
            wake_points(upcoming, now, WAKE_LEAD_MINUTES)
        } else {
            Vec::new()
        };
        // Dedup / stale-clear decision (pure, tested in core). We read the last
        // applied key, then decide; a poisoned lock is recovered rather than
        // panicking the supervisor thread that calls this.
        let armed = lock_recover(&self.armed).clone();
        let mut repeat_blocked = armed.repeat_blocked;
        let mut layout = layout_for(self.platform, &points, repeat_blocked);
        let mut key = layout_key(&layout);
        if !wake_from_sleep
            && armed.key.as_deref().is_none_or(str::is_empty)
            && !armed.has_repeat
            && !armed.cancel_pending
        {
            // Off, and nothing of ours is armed: there is nothing to take down.
            return WakeResult::fail(WakeErrorReason::Disabled, None);
        }
        if let WakeRescheduleAction::SkipUnchanged =
            decide_reschedule(armed.key.as_deref(), &key, points.is_empty(), allow_admin)
            && !(armed.key.as_deref() == Some(key.as_str())
                && needs_renewal(&layout, armed.valid_until, now))
        {
            return if wake_from_sleep {
                WakeResult::ok(points.len() as u32, points.first().map(fmt_local))
            } else {
                WakeResult::fail(WakeErrorReason::Disabled, None)
            };
        }

        // About to hand the OS a `pmset repeat`: it replaces EVERYTHING in the
        // repeating set, so look first. Somebody else's event there (an IT
        // shutdown, a foreign wake) and the layout becomes absolute events only.
        let mac = matches!(self.platform, WakePlatform::MacArm | WakePlatform::MacIntel);
        if mac && let Some(ours) = layout_for(self.platform, &points, false).weekly.first() {
            let blocked = match run_text(self.shell.as_ref(), &plan_mac_sched()).await {
                Ok(text) => {
                    !repeat_is_safe(&parse_pmset_repeating_events(&text), ours, armed.has_repeat)
                }
                // Cannot read it: behave as before rather than lose the repeat.
                Err(_) => false,
            };
            if blocked != repeat_blocked {
                repeat_blocked = blocked;
                layout = layout_for(self.platform, &points, repeat_blocked);
                key = layout_key(&layout);
                if blocked {
                    tracing::warn!(
                        "wake: another repeating power event exists — not touching `pmset \
                         repeat`, using absolute wake events only"
                    );
                }
            }
        }

        let result = schedule_os_wakes(
            self.shell.as_ref(),
            self.timers.as_ref(),
            self.platform,
            &points,
            now,
            allow_admin,
            armed.has_repeat,
            repeat_blocked,
            &self.task_env,
        )
        .await;
        // A cancel that needs root, asked of a pass that may not ask: nothing
        // is wrong with any WAKE (there are none to arm) — remember that the
        // old one is still there, and do not retry on every pass.
        if points.is_empty()
            && mac
            && !allow_admin
            && !result.ok
            && result.reason.as_deref() == Some("permission")
        {
            let owed = Armed {
                key: Some(key),
                valid_until: None,
                has_repeat: armed.has_repeat,
                cancel_pending: true,
                repeat_blocked: false,
            };
            *lock_recover(&self.armed) = owed.clone();
            self.persist(&owed, now).await;
            return if wake_from_sleep {
                WakeResult::ok(0, None)
            } else {
                WakeResult::fail(WakeErrorReason::Disabled, None)
            };
        }
        if result.ok {
            // Record the applied set — INCLUDING the empty key after a clear, so a
            // later re-add of the same time is recognised as a real change and
            // re-registers (rather than dedup'ing against a now-cancelled timer).
            let now_armed = Armed {
                key: Some(key),
                valid_until: coverage_end(&layout, now),
                // Blocked: our repeat (if any) was left alone, not replaced.
                has_repeat: if repeat_blocked {
                    armed.has_repeat
                } else {
                    mac && !layout.weekly.is_empty()
                },
                cancel_pending: false,
                repeat_blocked,
            };
            *lock_recover(&self.armed) = now_armed.clone();
            self.persist(&now_armed, now).await;
        }
        if wake_from_sleep {
            result
        } else {
            WakeResult::fail(WakeErrorReason::Disabled, None)
        }
    }

    /// Schedule the manual test-wake `seconds_ahead` from `now` — **beside** the
    /// real schedule, never instead of it (F2-W3).
    ///
    /// It runs through the engine, and not on its own copy of the OS handles, for
    /// two reasons. The Windows timers are process-owned state, so the test has to
    /// arm the same `WaitableTimers` the schedule uses (in its own
    /// [`TimerSlot`]). And `last_key` must stay TRUE: the test used to cancel the
    /// real wakes without telling the engine, so the supervisor's dedup then
    /// answered `SkipUnchanged` forever and the real schedule was never
    /// re-registered — the machine slept through Sunday, and the only cure was
    /// restarting the app. Leaving the real set alone is what keeps that key
    /// honest; there is nothing to invalidate.
    pub async fn schedule_test(&self, seconds_ahead: i64, now: NaiveDateTime) -> TestWakeResult {
        let secs = seconds_ahead.clamp(5, 3600);
        let target = now + chrono::Duration::seconds(secs);
        // Taken (not read) before the await: an earlier test event is being
        // replaced, so it stops being pending whether or not the new one lands.
        let previous = lock_recover(&self.pending_test).take();
        let result = schedule_os_test_wake(
            self.shell.as_ref(),
            self.timers.as_ref(),
            self.platform,
            target,
            previous,
            now,
        )
        .await;
        if result.ok {
            *lock_recover(&self.pending_test) = Some(target);
            TestWakeResult {
                ok: true,
                job_id: Some(format!("test-wake-{}", target.and_utc().timestamp_millis())),
                scheduled_at: Some(fmt_local(&target)),
                reason: None,
            }
        } else {
            TestWakeResult {
                ok: false,
                job_id: None,
                scheduled_at: None,
                reason: result.reason,
            }
        }
    }

    /// Cancel the pending test-wake (best-effort). Touches ONLY the test wake:
    /// macOS cancels the single event we filed, Windows closes the test slot's
    /// handles. The real schedule is not consulted and not disturbed.
    ///
    /// No admin escalation: `pmset` may refuse the cancel unelevated, and a
    /// password dialog for "never mind" is worse than a stray wake that fires and
    /// records nothing. A failed cancel stays pending, so the next test (or
    /// cancel) retries it instead of stacking a second event.
    pub async fn cancel_test(&self) -> bool {
        let pending = lock_recover(&self.pending_test).take();
        match self.platform {
            WakePlatform::MacArm | WakePlatform::MacIntel => {
                // Nothing filed (or nothing we still know the minute of) is a
                // cancel with nothing to do, not a failure.
                let Some(at) = pending else { return true };
                let ok = run_text(
                    self.shell.as_ref(),
                    &plan_mac_cancel_one(at, WAKE_OWNER_TEST),
                )
                .await
                .is_ok();
                if !ok {
                    *lock_recover(&self.pending_test) = Some(at);
                }
                ok
            }
            WakePlatform::Win => {
                // Closing the handles IS the cancel; there is nothing to fail.
                self.timers.clear(TimerSlot::Test);
                true
            }
            _ => false,
        }
    }
}

// ─────────────────────────────────────────────────────────────────────────────
//   Scheduling
// ─────────────────────────────────────────────────────────────────────────────

/// The layout `platform` can hold: macOS has ONE repeating wake event, Windows
/// a task with any number of weekly triggers.
fn layout_for(
    platform: WakePlatform,
    points: &[NaiveDateTime],
    repeat_blocked: bool,
) -> WakeLayout {
    match platform {
        WakePlatform::MacArm | WakePlatform::MacIntel => {
            plan_wake_layout(points, if repeat_blocked { 0 } else { 1 })
        }
        _ => plan_wake_layout(points, usize::MAX),
    }
}

/// The stable tag a persisted state carries for its platform.
fn platform_tag(platform: WakePlatform) -> &'static str {
    match platform {
        WakePlatform::MacArm => "mac-arm",
        WakePlatform::MacIntel => "mac-intel",
        WakePlatform::Win => "win",
        WakePlatform::Linux => "linux",
        WakePlatform::Other => "other",
    }
}

/// A persisted state back to the in-memory one — `None` when it is not ours
/// (another platform) or its absolute events have already run out.
fn armed_from_state(
    state: &ArmedState,
    platform: WakePlatform,
    now: NaiveDateTime,
) -> Option<Armed> {
    if state.platform != platform_tag(platform) {
        return None;
    }
    let valid_until = match &state.valid_until {
        Some(iso) => Some(NaiveDateTime::parse_from_str(iso, "%Y-%m-%dT%H:%M:%S").ok()?),
        None => None,
    };
    if valid_until.is_some_and(|v| v <= now) {
        return None;
    }
    Some(Armed {
        key: Some(state.key.clone()),
        valid_until,
        has_repeat: state.has_repeat,
        cancel_pending: state.cancel_pending,
        repeat_blocked: state.repeat_blocked,
    })
}

#[allow(clippy::too_many_arguments)]
async fn schedule_os_wakes(
    shell: &dyn Shell,
    timers: &dyn WaitableTimers,
    platform: WakePlatform,
    points: &[NaiveDateTime],
    now: NaiveDateTime,
    allow_admin: bool,
    had_repeat: bool,
    repeat_blocked: bool,
    task_env: &TaskEnv,
) -> WakeResult {
    match platform {
        WakePlatform::MacArm | WakePlatform::MacIntel => {
            schedule_mac(shell, points, allow_admin, had_repeat, repeat_blocked).await
        }
        WakePlatform::Win => schedule_windows_task(shell, timers, points, now, task_env).await,
        _ => WakeResult::fail(WakeErrorReason::Unsupported, None),
    }
}

/// macOS ladder: cancel ours, try each `pmset` unelevated, and only if some
/// failed escalate to ONE admin prompt covering the whole layout.
///
/// The layout (A3): ONE `pmset repeat wakeorpoweron` event for the most common
/// weekly time — installed once, valid until somebody removes it — plus absolute
/// `schedule wake` events for everything the repeating event does not cover.
/// `had_repeat` says a repeating event of ours is installed, so a plan that no
/// longer has a weekly slot cancels it.
async fn schedule_mac(
    shell: &dyn Shell,
    points: &[NaiveDateTime],
    allow_admin: bool,
    had_repeat: bool,
    repeat_blocked: bool,
) -> WakeResult {
    // Clear our previously-scheduled wakes (best-effort). Scoped to
    // `WAKE_OWNER`, which the manual test-wake deliberately does NOT share: a
    // reschedule replaces the SCHEDULE's wakes, not every wake in the app.
    let _ = run_text(shell, &plan_mac_cancel_all(WAKE_OWNER)).await;

    // Blocked (somebody else's repeating event): no weekly part at all, and no
    // `repeat cancel` either — it would clear THEIR event as well.
    let layout = plan_wake_layout(points, if repeat_blocked { 0 } else { 1 });
    let mut cmds: Vec<MacWake> = Vec::new();
    match layout.weekly.first() {
        Some(w) => cmds.push(MacWake::Repeat(w.clone())),
        None if had_repeat && !repeat_blocked => cmds.push(MacWake::CancelRepeat),
        None => {}
    }
    cmds.extend(layout.one_offs.iter().map(|d| MacWake::At(*d)));
    if cmds.is_empty() {
        return WakeResult::ok(0, None);
    }
    file_mac_cmds(
        shell,
        &cmds,
        points.len() as u32,
        points.first().map(fmt_local),
        allow_admin,
        WAKE_OWNER,
    )
    .await
}

/// File absolute `points` under `owner` (the test-wake's path): each `pmset`
/// unelevated first, and only if some failed escalate to ONE admin prompt
/// covering the whole set.
///
/// Clearing whatever was there before is the CALLER's job, because the two owners
/// clear differently — the real schedule sweeps its whole label, the test-wake
/// cancels the single event it filed — and that difference is the F2-W3 fix.
async fn file_mac_wakes(
    shell: &dyn Shell,
    points: &[NaiveDateTime],
    allow_admin: bool,
    owner: &str,
) -> WakeResult {
    let cmds: Vec<MacWake> = points.iter().map(|d| MacWake::At(*d)).collect();
    file_mac_cmds(
        shell,
        &cmds,
        points.len() as u32,
        points.first().map(fmt_local),
        allow_admin,
        owner,
    )
    .await
}

/// Run `cmds` unelevated one by one; if every one worked, report `count`/`next`.
/// Otherwise — and only when `allow_admin` — escalate to ONE `osascript` prompt
/// that runs the whole list.
async fn file_mac_cmds(
    shell: &dyn Shell,
    cmds: &[MacWake],
    count: u32,
    next: Option<String>,
    allow_admin: bool,
    owner: &str,
) -> WakeResult {
    let mut done = 0usize;
    for c in cmds {
        if run_text(shell, &plan_mac_wake(c, owner)).await.is_ok() {
            done += 1;
        }
    }
    if done == cmds.len() {
        return WakeResult::ok(count, next);
    }

    if !allow_admin {
        // A background reschedule must never raise a modal password prompt on a
        // machine nobody is sitting at; the UI surfaces this as "click Planlegg".
        return WakeResult::fail(WakeErrorReason::Permission, None);
    }

    match run_text(shell, &plan_mac_elevated_layout(cmds, owner)).await {
        Ok(_) => WakeResult::ok(count, next),
        Err(msg) => {
            if is_admin_prompt_cancel(&msg) {
                WakeResult::fail(WakeErrorReason::Cancelled, None)
            } else {
                WakeResult::fail(WakeErrorReason::Permission, Some(msg))
            }
        }
    }
}

/// True when an `osascript … with administrator privileges` failure is the user
/// dismissing the prompt rather than something being wrong.
///
/// osascript reports this as `User canceled.` with AppleScript error `-128`. Both
/// spellings and the numeric code are accepted: the wording is localisable, the
/// code is not, and telling "you clicked Avbryt" apart from "your password is
/// wrong" is the difference between a calm UI message and a scary one.
fn is_admin_prompt_cancel(msg: &str) -> bool {
    let lower = msg.to_lowercase();
    lower.contains("user canceled") || lower.contains("user cancelled") || lower.contains("-128")
}

/// Windows: cancel whatever we armed IN `slot`, then arm one `SetWaitableTimer`
/// per point in that same slot. Synchronous — there is no process to spawn any
/// more.
///
/// The slot is the F2-W3 fix on this platform: the clear below is unavoidable (a
/// reschedule replaces its set rather than adding to it), so the only way the
/// manual test-wake can stop deleting Sunday's timers is for the two to live in
/// different sets.
fn schedule_windows(
    timers: &dyn WaitableTimers,
    points: &[NaiveDateTime],
    now: NaiveDateTime,
    slot: TimerSlot,
) -> WakeResult {
    // Always cancel first: the timers are ours, and a reschedule replaces the
    // whole set rather than adding to it.
    timers.clear(slot);

    if points.is_empty() {
        return WakeResult::ok(0, None);
    }
    let plans = plan_wake_timers(points, now);
    if plans.is_empty() {
        // Every point was already past by the time we got here.
        return WakeResult::ok(0, None);
    }
    let next = plans.first().map(|p| fmt_local(&p.at));
    match timers.arm(slot, &plans) {
        Ok(count) => WakeResult::ok(count, next),
        Err(msg) => WakeResult::fail(WakeErrorReason::Error, Some(msg)),
    }
}

/// Windows (A3): the wake is a per-user Task Scheduler task — `WakeToRun`, one
/// weekly trigger per distinct time, action «start SundayRec `--scheduled`». It
/// outlives the app, wakes the machine and relaunches SundayRec, and needs no
/// admin. Replaces the in-process relative `SetWaitableTimer`, which died with
/// the process and with the 2-minute unattended-sleep timeout.
///
/// `/Create /F` replaces the task, so a changed plan is delete-and-recreate in
/// one call. An empty plan deletes the task. If the task cannot be created
/// (policy, a missing `schtasks`), the in-process timers are armed as before
/// rather than leaving the machine with nothing — the message says so.
///
/// ⚠️ HARDWARE-UNVERIFIED: compiled on every host (it is plain `std` + the
/// `schtasks` plan), run only on Windows.
async fn schedule_windows_task(
    shell: &dyn Shell,
    timers: &dyn WaitableTimers,
    points: &[NaiveDateTime],
    now: NaiveDateTime,
    env: &TaskEnv,
) -> WakeResult {
    if points.is_empty() {
        // Nothing to wake for: remove the task (and any in-process timer). A
        // missing task is not an error.
        let _ = run_text(shell, &plan_win_task_delete(&env.task_name)).await;
        let _ = run_text(shell, &plan_win_task_delete(WIN_TASK_NAME_LEGACY)).await;
        timers.clear(TimerSlot::Schedule);
        return WakeResult::ok(0, None);
    }
    let layout = plan_wake_layout(points, usize::MAX);
    let xml = win_wake_task_xml(&layout, &env.exe, SCHEDULED_ARG, now);
    let staged = std::fs::write(&env.xml_path, utf16le_with_bom(&xml))
        .map_err(|e| format!("could not stage the task XML: {e}"));
    let created = match staged {
        Ok(()) => {
            run_text(
                shell,
                &plan_win_task_create(&env.task_name, &env.xml_path.to_string_lossy()),
            )
            .await
        }
        Err(e) => Err(e),
    };
    let _ = std::fs::remove_file(&env.xml_path);
    match created {
        Ok(_) => {
            // The task owns the wake now; an in-process timer from an older
            // build or an earlier fallback would only double it.
            timers.clear(TimerSlot::Schedule);
            // The first build's machine-wide name: this user's task replaces it.
            let _ = run_text(shell, &plan_win_task_delete(WIN_TASK_NAME_LEGACY)).await;
            WakeResult::ok(points.len() as u32, points.first().map(fmt_local))
        }
        Err(msg) => {
            tracing::warn!(
                "wake: the Task Scheduler task could not be created ({msg}) — arming the in-process timers instead"
            );
            let mut res = schedule_windows(timers, points, now, TimerSlot::Schedule);
            if res.ok {
                res.message = Some(format!("task_failed: {msg}"));
            }
            res
        }
    }
}

// ─────────────────────────────────────────────────────────────────────────────
//   Test-wake (manual diagnostic)
// ─────────────────────────────────────────────────────────────────────────────

/// The outcome of scheduling a manual test-wake. Mirrors the Electron
/// `testWake`'s return: on success a `jobId` the renderer can cancel, plus the
/// scheduled wall-clock time the resume handler will compare against.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "TestWakeResult.ts")]
#[serde(rename_all = "camelCase")]
pub struct TestWakeResult {
    pub ok: bool,
    /// Opaque id the renderer passes to `wake_cancel_test`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub job_id: Option<String>,
    /// ISO-like local string of the scheduled wake.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scheduled_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Route a test-wake to the platform mechanism — into the TEST slot / TEST owner,
/// beside the real schedule rather than on top of it (F2-W3).
async fn schedule_os_test_wake(
    shell: &dyn Shell,
    timers: &dyn WaitableTimers,
    platform: WakePlatform,
    target: NaiveDateTime,
    previous: Option<NaiveDateTime>,
    now: NaiveDateTime,
) -> WakeResult {
    match platform {
        WakePlatform::MacArm | WakePlatform::MacIntel => {
            schedule_mac_test(shell, target, previous).await
        }
        WakePlatform::Win => {
            schedule_windows(timers, std::slice::from_ref(&target), now, TimerSlot::Test)
        }
        _ => WakeResult::fail(WakeErrorReason::Unsupported, None),
    }
}

/// macOS test-wake: cancel the ONE test event we know we filed (if any), then
/// file the new one under [`WAKE_OWNER_TEST`].
///
/// No `cancelall` anywhere on this path — not even of the test's own label. A
/// label sweep is what deleted Sunday's wake, and a `cancel` naming type, minute
/// and owner cannot reach an event we did not file at that minute whichever way
/// `pmset` reads its optional owner argument.
///
/// `allow_admin` is always true here: this runs because somebody pressed a
/// button, so the one password prompt has an audience.
async fn schedule_mac_test(
    shell: &dyn Shell,
    target: NaiveDateTime,
    previous: Option<NaiveDateTime>,
) -> WakeResult {
    if let Some(prev) = previous {
        let _ = run_text(shell, &plan_mac_cancel_one(prev, WAKE_OWNER_TEST)).await;
    }
    file_mac_wakes(shell, std::slice::from_ref(&target), true, WAKE_OWNER_TEST).await
}

// ─────────────────────────────────────────────────────────────────────────────
//   Sleep config + fixes
// ─────────────────────────────────────────────────────────────────────────────

/// Read the OS sleep/power configuration. Port of `getSleepConfig`.
pub async fn get_sleep_config() -> SleepConfig {
    read_sleep_config(real_shell().as_ref(), current_platform()).await
}

async fn read_sleep_config(shell: &dyn Shell, platform: WakePlatform) -> SleepConfig {
    match platform {
        WakePlatform::MacArm | WakePlatform::MacIntel => {
            match run_text(shell, &plan_mac_sleep_config()).await {
                Ok(out) => parse_mac_sleep_config(&out),
                Err(e) => SleepConfig {
                    error: Some(e),
                    ..Default::default()
                },
            }
        }
        WakePlatform::Win => match run_text(shell, &plan_win_wake_timers_query()).await {
            Ok(out) => SleepConfig {
                wake_timers_enabled: parse_win_wake_timers(&out),
                ..Default::default()
            },
            Err(e) => SleepConfig {
                error: Some(e),
                ..Default::default()
            },
        },
        _ => SleepConfig::default(),
    }
}

/// Disable autopoweroff + raise standbydelay so a Mac stays in (wakeable) sleep.
/// Port of `fixMacSleep`. Requires an admin prompt.
pub async fn fix_mac_sleep() -> WakeFixResult {
    match run_text(real_shell().as_ref(), &plan_mac_fix_sleep()).await {
        Ok(_) => WakeFixResult {
            ok: true,
            message: None,
        },
        Err(msg) => WakeFixResult {
            ok: false,
            message: Some(if is_admin_prompt_cancel(&msg) {
                "cancelled".to_string()
            } else {
                msg
            }),
        },
    }
}

/// Enable wake timers (AC + DC) in the active power scheme. Port of `fixWinWakeTimers`.
///
/// This is the ONE Windows path that can still need elevation — the wake itself
/// no longer does — so the permission classification lives here and nowhere else.
pub async fn fix_win_wake_timers() -> WakeFixResult {
    match run_text(real_shell().as_ref(), &plan_win_fix_wake_timers()).await {
        Ok(_) => WakeFixResult {
            ok: true,
            message: None,
        },
        Err(msg) => WakeFixResult {
            ok: false,
            message: Some(match classify_win_error(&msg) {
                WinErrorKind::Permission => "admin_required".to_string(),
                WinErrorKind::Error => msg,
            }),
        },
    }
}

// ─────────────────────────────────────────────────────────────────────────────
//   Verification
// ─────────────────────────────────────────────────────────────────────────────

/// How long a `verify_scheduled_wakes` answer stays valid for an UNCHANGED
/// `expected` set (R3, optional half).
///
/// The renderer already gates its OWN call sites down to four legitimate
/// reasons (`shouldRefreshWake` in `app/lib/status/next-recording-core.ts`),
/// each rare by construction — no more 60 s reserve-poll tick riding along
/// unconditionally, ~120 `pmset` spawns per two-hour service. This is the
/// floor under that on the backend side, for whatever else ends up calling
/// this crate: a second window, a rig probe, a retry loop.
///
/// Keyed on `expected` (via `key_of`, the same hash `WakeEngine::reschedule`
/// dedups on) and NOT blind: a genuine schedule change must never read back a
/// mismatch verdict computed against the OLD schedule. That would undo
/// exactly the freshness R3's four triggers exist to ask for — a settings
/// change is one of them precisely because the cache below would otherwise
/// serve a stale answer for up to five minutes after it.
const WAKE_VERIFY_CACHE_TTL: Duration = Duration::from_secs(300);

struct WakeVerifyCacheEntry {
    key: String,
    at: Instant,
    status: WakeStatus,
}

static WAKE_VERIFY_CACHE: LazyLock<Mutex<Option<WakeVerifyCacheEntry>>> =
    LazyLock::new(|| Mutex::new(None));

/// The cached answer for `key`, if one exists and is still inside the TTL.
fn cached_wake_status(key: &str) -> Option<WakeStatus> {
    let entry = lock_recover(&WAKE_VERIFY_CACHE);
    let entry = entry.as_ref()?;
    (entry.key == key && entry.at.elapsed() < WAKE_VERIFY_CACHE_TTL).then(|| entry.status.clone())
}

/// Compare what we expect the OS to have scheduled (from `expected`) against
/// what it actually reports, plus power facts. Port of `verifyScheduledWakes`.
///
/// `pmset -g batt` + `pmset -g sched`/`-g custom` (mac) are spawned fresh only
/// on a cache miss — see `WAKE_VERIFY_CACHE_TTL` above for why an unchanged
/// `expected` set answers from cache instead.
pub async fn verify_scheduled_wakes(expected: &[NaiveDateTime]) -> WakeStatus {
    let key = key_of(expected);
    if let Some(cached) = cached_wake_status(&key) {
        return cached;
    }
    let platform = current_platform();
    // The IOKit read happens here (it is synchronous and privilege-free) and is
    // handed in, so the fallback ladder below stays testable.
    let iokit = mac_read::read_scheduled_wakes(local_utc_offset_secs());
    let status = verify_with(real_shell().as_ref(), platform, iokit, expected).await;
    *lock_recover(&WAKE_VERIFY_CACHE) = Some(WakeVerifyCacheEntry {
        key,
        at: Instant::now(),
        status: status.clone(),
    });
    status
}

async fn verify_with(
    shell: &dyn Shell,
    platform: WakePlatform,
    iokit: Option<Vec<VerifiedWake>>,
    expected: &[NaiveDateTime],
) -> WakeStatus {
    let now = chrono::Local::now().naive_local();
    let observed = observed_wakes(shell, platform, iokit, now).await;
    let on_battery = check_power_source(shell, platform).await;
    let standby_enabled = check_standby(shell, platform).await;
    // Windows: the Task Scheduler task holds its NEXT trigger as the OS wake
    // timer, not all eight weeks of them — so only the next expected wake can be
    // found in `powercfg -waketimers`. (macOS expands its repeating event into
    // the whole window, see `observed_wakes`.)
    let compared: &[NaiveDateTime] = match platform {
        WakePlatform::Win => &expected[..expected.len().min(1)],
        _ => expected,
    };
    let (has_mismatch, _missing) =
        compare_expected_to_observed(compared, &observed, WAKE_MATCH_TOLERANCE_MS);

    // The lists are verdict inputs over the whole 8-week window; the panel shows
    // the next two weeks, as it always did.
    let shown_until = now + chrono::Duration::days(14);
    WakeStatus {
        expected_wakes: expected
            .iter()
            .filter(|d| **d <= shown_until)
            .map(fmt_local)
            .collect(),
        observed_wakes: observed
            .into_iter()
            .filter(|o| o.scheduled_at <= shown_until)
            .map(|o| ObservedWake {
                scheduled_at: fmt_local(&o.scheduled_at),
                owner_label: o.owner_label,
            })
            .collect(),
        has_mismatch,
        on_battery,
        standby_enabled,
        armed: None,
    }
}

/// What the OS says it has scheduled.
///
/// On macOS the IOKit answer wins for the ABSOLUTE events when it has anything to
/// say; an EMPTY IOKit answer still falls through to `pmset -g sched`, because
/// the two sources are known to disagree on Apple Silicon and reporting
/// "nothing scheduled" would make the UI tell the user to re-register a wake
/// that already exists. The REPEATING event (A3) is only in the `pmset -g sched`
/// text, so that is read either way and expanded into concrete instants over the
/// wake horizon — the same list of points the expected side is held against.
async fn observed_wakes(
    shell: &dyn Shell,
    platform: WakePlatform,
    iokit: Option<Vec<VerifiedWake>>,
    now: NaiveDateTime,
) -> Vec<VerifiedWake> {
    match platform {
        WakePlatform::MacArm | WakePlatform::MacIntel => {
            let text = run_text(shell, &plan_mac_sched()).await.ok();
            let mut observed = match iokit {
                Some(wakes) if !wakes.is_empty() => wakes,
                _ => text
                    .as_deref()
                    .map(|t| parse_pmset_sched(t, Some(Utc::now().year_ce().1 as i32)))
                    .unwrap_or_default(),
            };
            if let Some(t) = text.as_deref() {
                observed.extend(expand_weekly(
                    &parse_pmset_repeating(t),
                    now - chrono::Duration::minutes(1),
                    now + chrono::Duration::days(WAKE_HORIZON_DAYS),
                    "pmset repeat",
                ));
            }
            observed
        }
        WakePlatform::Win => match run_text(shell, &plan_win_waketimers()).await {
            Ok(out) => parse_powercfg_waketimers(&out),
            Err(_) => Vec::new(),
        },
        _ => Vec::new(),
    }
}

async fn check_power_source(shell: &dyn Shell, platform: WakePlatform) -> Option<bool> {
    match platform {
        WakePlatform::MacArm | WakePlatform::MacIntel => run_text(shell, &plan_mac_batt())
            .await
            .ok()
            .and_then(|o| parse_pmset_batt(&o)),
        WakePlatform::Win => {
            if let Ok(o) = run_text(shell, &plan_win_battery_wmic()).await {
                return parse_wmic_battery_status(&o);
            }
            // Newer Windows may lack wmic — fall back to PowerShell CIM.
            run_text(shell, &plan_win_battery_cim())
                .await
                .ok()
                .and_then(|o| o.trim().parse::<i32>().ok().map(|s| s == 1))
        }
        _ => None,
    }
}

async fn check_standby(shell: &dyn Shell, platform: WakePlatform) -> Option<bool> {
    match platform {
        WakePlatform::MacArm | WakePlatform::MacIntel => run_text(shell, &plan_mac_sleep_config())
            .await
            .ok()
            .and_then(|o| parse_pmset_standby(&o)),
        _ => None,
    }
}

// ─────────────────────────────────────────────────────────────────────────────
//   Helpers
// ─────────────────────────────────────────────────────────────────────────────

/// The host class for wake purposes, from the running OS + arch.
pub fn current_platform() -> WakePlatform {
    match std::env::consts::OS {
        "macos" => {
            if std::env::consts::ARCH == "aarch64" {
                WakePlatform::MacArm
            } else {
                WakePlatform::MacIntel
            }
        }
        "windows" => WakePlatform::Win,
        "linux" => WakePlatform::Linux,
        _ => WakePlatform::Other,
    }
}

/// This machine's current UTC offset in seconds — the one impure input
/// [`mac_read::cf_absolute_to_local`] needs.
fn local_utc_offset_secs() -> i32 {
    use chrono::Offset;
    chrono::Local::now().offset().fix().local_minus_utc()
}

/// Format a wall-clock datetime as a zone-less local ISO string for the UI.
fn fmt_local(d: &NaiveDateTime) -> String {
    d.format("%Y-%m-%dT%H:%M:%S").to_string()
}

#[cfg(test)]
mod tests {
    use super::shell::{CmdOutput, FakeShell};
    use super::*;
    use std::sync::Mutex as StdMutex;

    fn dtm(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
    }

    /// A [`WaitableTimers`] that models what the real one holds: which wall clocks
    /// are armed in which [`TimerSlot`], and how often each slot was cleared.
    ///
    /// It is a STATE model and not just a call log, because the F2-W3 question is
    /// not "was a scary function called" but "is Sunday's timer still armed after
    /// the test-wake came and went". A clear drops that slot's entries, exactly as
    /// closing the handles does on Windows.
    #[derive(Default)]
    struct FakeTimers {
        clears: StdMutex<Vec<TimerSlot>>,
        armed: StdMutex<Vec<(TimerSlot, String)>>,
        fail_with: Option<String>,
    }

    impl FakeTimers {
        fn failing(msg: &str) -> Self {
            Self {
                fail_with: Some(msg.to_string()),
                ..Default::default()
            }
        }
        fn clears(&self, slot: TimerSlot) -> usize {
            lock_recover(&self.clears)
                .iter()
                .filter(|s| **s == slot)
                .count()
        }
        fn armed_in(&self, slot: TimerSlot) -> Vec<String> {
            lock_recover(&self.armed)
                .iter()
                .filter(|(s, _)| *s == slot)
                .map(|(_, label)| label.clone())
                .collect()
        }
    }

    impl WaitableTimers for FakeTimers {
        fn clear(&self, slot: TimerSlot) {
            lock_recover(&self.clears).push(slot);
            lock_recover(&self.armed).retain(|(s, _)| *s != slot);
        }
        fn arm(&self, slot: TimerSlot, plans: &[win_timer::WinTimerPlan]) -> Result<u32, String> {
            if let Some(msg) = &self.fail_with {
                return Err(msg.clone());
            }
            let mut log = lock_recover(&self.armed);
            for p in plans {
                log.push((slot, p.label()));
            }
            Ok(plans.len() as u32)
        }
    }

    fn test_task_env() -> TaskEnv {
        TaskEnv {
            exe: r"C:\Program Files\SundayRec\SundayRec.exe".to_string(),
            xml_path: std::env::temp_dir().join("sundayrec-wake-test-env.xml"),
            task_name: "SundayRec\\Wake-tester".to_string(),
        }
    }

    fn no_timers() -> Arc<dyn WaitableTimers> {
        Arc::new(FakeTimers::default())
    }

    /// The `pmset` schedule a command log implies: the `(wall clock, owner)` wake
    /// events still on the machine after replaying every command the
    /// [`FakeShell`] was asked to run.
    ///
    /// Modelled PESSIMISTICALLY on purpose. `cancelall` drops EVERY event
    /// whatever owner we passed it, and `cancel` matches on the wall clock alone,
    /// because `man pmset` documents the owner as the optional tail of
    /// `type date+time` while we pass it alone — no test on this Mac can prove
    /// which reading the real tool takes (⚠️ HARDWARE-UNVERIFIED). An assertion
    /// that survives the pessimistic model survives the generous one too, and
    /// that is the property the F2-W3 fix needs: the test-wake path must be safe
    /// even if `pmset` ignores the owner argument entirely.
    ///
    /// Only the unelevated `pmset` calls are interpreted; the tests below assert
    /// separately that the `osascript` ladder was never reached.
    fn pmset_state(log: &[String]) -> Vec<(String, String)> {
        let mut events: Vec<(String, String)> = Vec::new();
        for line in log {
            if let Some(rest) = line.strip_prefix("pmset schedule wake ") {
                let (at, owner) = rest.rsplit_once(' ').expect("wake plan carries an owner");
                events.push((at.to_string(), owner.to_string()));
            } else if let Some(rest) = line.strip_prefix("pmset schedule cancel wake ") {
                let (at, _owner) = rest.rsplit_once(' ').expect("cancel plan carries an owner");
                events.retain(|(when, _)| when != at);
            } else if line.starts_with("pmset schedule cancelall") {
                events.clear();
            }
        }
        events
    }

    // ── macOS ladder ────────────────────────────────────────────────────────

    #[tokio::test]
    async fn mac_cancels_first_then_schedules_each_point_unelevated() {
        let shell = Arc::new(FakeShell::new());
        let res = schedule_mac(
            shell.as_ref(),
            &[dtm("2026-05-31 10:20"), dtm("2026-06-10 10:20")],
            false,
            false,
            false,
        )
        .await;
        assert!(res.ok);
        assert_eq!(res.count, Some(2));
        assert_eq!(res.next_wake.as_deref(), Some("2026-05-31T10:20:00"));
        let log = shell.log();
        // Cancel-then-register, in that order — the reverse would delete the
        // wakes we had just filed.
        assert_eq!(log[0], "pmset schedule cancelall SundayRec");
        assert_eq!(log.len(), 3);
        assert!(log[1].contains("05/31/26 10:20:00"));
        assert!(log[2].contains("06/10/26 10:20:00"));
        // The happy path must NOT raise an admin prompt.
        assert_eq!(shell.count("osascript"), 0);
    }

    #[tokio::test]
    async fn mac_partial_failure_without_admin_reports_permission_and_stays_silent() {
        // One of two `pmset` calls fails and this is a BACKGROUND reschedule:
        // a modal password prompt on an unattended machine is worse than a
        // reported failure the UI can surface.
        let shell = Arc::new(
            FakeShell::new()
                .on("06/10/26", Ok(CmdOutput::failed(1, "not authorized")))
                .otherwise(Ok(CmdOutput::ok(""))),
        );
        let res = schedule_mac(
            shell.as_ref(),
            &[dtm("2026-05-31 10:20"), dtm("2026-06-10 10:20")],
            false,
            false,
            false,
        )
        .await;
        assert!(!res.ok);
        assert_eq!(res.reason.as_deref(), Some("permission"));
        assert_eq!(shell.count("osascript"), 0);
    }

    #[tokio::test]
    async fn mac_partial_failure_escalates_to_one_admin_prompt_for_the_whole_set() {
        let shell = Arc::new(
            FakeShell::new()
                .on("osascript", Ok(CmdOutput::ok("")))
                .on("schedule wake", Ok(CmdOutput::failed(1, "not authorized")))
                .otherwise(Ok(CmdOutput::ok(""))),
        );
        let points = [dtm("2026-05-31 10:20"), dtm("2026-06-10 10:20")];
        let res = schedule_mac(shell.as_ref(), &points, true, false, false).await;
        assert!(res.ok);
        assert_eq!(res.count, Some(2));
        // ONE prompt, not one per wake point — two password dialogs in a row is
        // how a volunteer decides the feature is broken.
        assert_eq!(shell.count("osascript"), 1);
        let script = shell
            .log()
            .into_iter()
            .find(|l| l.contains("osascript"))
            .unwrap();
        assert!(script.contains("05/31/26 10:20:00"));
        assert!(script.contains("06/10/26 10:20:00"));
    }

    #[tokio::test]
    async fn mac_admin_prompt_dismissal_is_cancelled_not_permission() {
        let shell = Arc::new(
            FakeShell::new()
                .on(
                    "osascript",
                    Ok(CmdOutput::failed(
                        1,
                        "execution error: User canceled. (-128)",
                    )),
                )
                .otherwise(Ok(CmdOutput::failed(1, "not authorized"))),
        );
        let res = schedule_mac(
            shell.as_ref(),
            &[dtm("2026-05-31 10:20")],
            true,
            false,
            false,
        )
        .await;
        assert!(!res.ok);
        assert_eq!(res.reason.as_deref(), Some("cancelled"));
        assert!(res.message.is_none());
    }

    #[tokio::test]
    async fn mac_admin_prompt_real_failure_is_permission_and_keeps_the_message() {
        let shell = Arc::new(
            FakeShell::new()
                .on(
                    "osascript",
                    Ok(CmdOutput::failed(1, "pmset: Operation not permitted")),
                )
                .otherwise(Ok(CmdOutput::failed(1, "not authorized"))),
        );
        let res = schedule_mac(
            shell.as_ref(),
            &[dtm("2026-05-31 10:20")],
            true,
            false,
            false,
        )
        .await;
        assert_eq!(res.reason.as_deref(), Some("permission"));
        assert!(res.message.unwrap().contains("Operation not permitted"));
    }

    #[tokio::test]
    async fn mac_empty_schedule_cancels_and_registers_nothing() {
        let shell = Arc::new(FakeShell::new());
        let res = schedule_mac(shell.as_ref(), &[], true, false, false).await;
        assert!(res.ok);
        assert_eq!(res.count, Some(0));
        assert_eq!(shell.log(), vec!["pmset schedule cancelall SundayRec"]);
    }

    // ── Windows mechanism ───────────────────────────────────────────────────

    #[test]
    fn windows_clears_then_arms_one_waitable_timer_per_point() {
        let timers = FakeTimers::default();
        let now = dtm("2026-05-31 10:00");
        let res = schedule_windows(
            &timers,
            &[dtm("2026-05-31 10:20"), dtm("2026-06-07 10:20")],
            now,
            TimerSlot::Schedule,
        );
        assert!(res.ok);
        assert_eq!(res.count, Some(2));
        assert_eq!(res.next_wake.as_deref(), Some("2026-05-31T10:20:00"));
        assert_eq!(timers.clears(TimerSlot::Schedule), 1);
        assert_eq!(
            timers.armed_in(TimerSlot::Schedule),
            vec!["2026-05-31T10:20:00", "2026-06-07T10:20:00"]
        );
        // The schedule's clear-then-arm is scoped to its own slot — it must not
        // reach into the test-wake's.
        assert_eq!(timers.clears(TimerSlot::Test), 0);
    }

    #[test]
    fn windows_empty_schedule_clears_without_arming() {
        let timers = FakeTimers::default();
        let res = schedule_windows(&timers, &[], dtm("2026-05-31 10:00"), TimerSlot::Schedule);
        assert!(res.ok);
        assert_eq!(res.count, Some(0));
        // The clear still has to happen — that is how a removed slot's wake
        // stops firing.
        assert_eq!(timers.clears(TimerSlot::Schedule), 1);
        assert!(timers.armed_in(TimerSlot::Schedule).is_empty());
    }

    #[test]
    fn windows_arm_failure_surfaces_an_error_not_a_silent_success() {
        let timers = FakeTimers::failing("SetWaitableTimer failed (error 5)");
        let res = schedule_windows(
            &timers,
            &[dtm("2026-05-31 10:20")],
            dtm("2026-05-31 10:00"),
            TimerSlot::Schedule,
        );
        assert!(!res.ok);
        assert_eq!(res.reason.as_deref(), Some("error"));
        assert!(res.message.unwrap().contains("error 5"));
    }

    #[test]
    fn windows_reports_the_next_armed_wake_not_the_first_requested() {
        // The first point is already past, so it is never armed; reporting it as
        // "next wake" would show the user a time that will never happen.
        let timers = FakeTimers::default();
        let now = dtm("2026-05-31 10:00");
        let res = schedule_windows(
            &timers,
            &[dtm("2026-05-31 09:00"), dtm("2026-05-31 11:00")],
            now,
            TimerSlot::Schedule,
        );
        assert_eq!(res.count, Some(1));
        assert_eq!(res.next_wake.as_deref(), Some("2026-05-31T11:00:00"));
    }

    // ── Platform routing + dedup ────────────────────────────────────────────

    #[tokio::test]
    async fn unsupported_platform_reports_unsupported_without_touching_the_os() {
        let shell = Arc::new(FakeShell::new());
        let timers = FakeTimers::default();
        let res = schedule_os_wakes(
            shell.as_ref(),
            &timers,
            WakePlatform::Linux,
            &[dtm("2026-05-31 10:20")],
            dtm("2026-05-31 10:00"),
            true,
            false,
            false,
            &test_task_env(),
        )
        .await;
        assert_eq!(res.reason.as_deref(), Some("unsupported"));
        assert!(shell.log().is_empty());
        assert_eq!(timers.clears(TimerSlot::Schedule), 0);
    }

    #[tokio::test]
    async fn engine_dedups_an_unchanged_schedule() {
        let shell = Arc::new(FakeShell::new());
        let engine = WakeEngine::with(shell.clone(), no_timers(), WakePlatform::MacArm);
        let now = dtm("2026-05-31 10:00");
        let upcoming = [dtm("2026-05-31 11:00")];

        let first = engine.reschedule(&upcoming, now, true, false).await;
        assert!(first.ok);
        let after_first = shell.log().len();
        assert!(after_first > 0);

        // Same set, not user-initiated → no OS work at all, no second prompt.
        let second = engine.reschedule(&upcoming, now, true, false).await;
        assert!(second.ok);
        assert_eq!(shell.log().len(), after_first);

        // User-initiated ALWAYS re-runs, even unchanged.
        let forced = engine.reschedule(&upcoming, now, true, true).await;
        assert!(forced.ok);
        assert!(shell.log().len() > after_first);
    }

    #[tokio::test]
    async fn engine_records_the_empty_key_so_a_re_add_re_registers() {
        // The invariant the dedup nearly loses: after the schedule empties out we
        // cancel the OS timers AND store the empty key. If we stored nothing, the
        // old key would still be current, and re-adding the same time would look
        // "unchanged" — dedup'd away against timers that no longer exist.
        let shell = Arc::new(FakeShell::new());
        let engine = WakeEngine::with(shell.clone(), no_timers(), WakePlatform::MacArm);
        let now = dtm("2026-05-31 10:00");
        let upcoming = [dtm("2026-05-31 11:00")];

        assert!(engine.reschedule(&upcoming, now, true, false).await.ok);
        // Schedule emptied → cancel, and the empty key is recorded.
        assert!(engine.reschedule(&[], now, true, false).await.ok);
        assert_eq!(lock_recover(&engine.armed).key.as_deref(), Some(""));

        let before = shell.count("schedule wake");
        // Re-add the very same time: this MUST reach the OS again.
        assert!(engine.reschedule(&upcoming, now, true, false).await.ok);
        assert!(
            shell.count("schedule wake") > before,
            "re-add after a clear was silently dedup'd"
        );
    }

    #[tokio::test]
    async fn engine_reports_disabled_without_touching_the_os() {
        let shell = Arc::new(FakeShell::new());
        let engine = WakeEngine::with(shell.clone(), no_timers(), WakePlatform::MacArm);
        let res = engine
            .reschedule(
                &[dtm("2026-05-31 11:00")],
                dtm("2026-05-31 10:00"),
                false,
                true,
            )
            .await;
        assert_eq!(res.reason.as_deref(), Some("disabled"));
        assert!(shell.log().is_empty());
    }

    // ── An emptied plan and a switched-off wake take the OS wake down (3, 4) ──

    /// A mac shell that refuses every `pmset repeat` (no root) but not the rest.
    fn no_root_for_repeat() -> Arc<FakeShell> {
        Arc::new(FakeShell::new().otherwise(Ok(CmdOutput::failed(1, "not authorized"))))
    }

    #[tokio::test]
    async fn an_emptied_plan_that_cannot_cancel_the_repeat_is_not_a_wake_failure() {
        let now = dtm("2026-05-30 12:00");
        let ok = Arc::new(FakeShell::new());
        let engine = WakeEngine::with(ok.clone(), no_timers(), WakePlatform::MacArm);
        assert!(
            engine
                .reschedule(&eight_sundays(), now, true, false)
                .await
                .ok
        );
        assert!(!engine.cancel_pending());

        // The plan is emptied; the background pass has no root.
        let refusing = no_root_for_repeat();
        let engine2 = WakeEngine::with(refusing.clone(), no_timers(), WakePlatform::MacArm);
        *lock_recover(&engine2.armed) = lock_recover(&engine.armed).clone();
        assert!(lock_recover(&engine2.armed).has_repeat);
        let res = engine2.reschedule(&[], now, true, false).await;
        assert!(res.ok, "no wake points: nothing is «not armed»: {res:?}");
        assert!(engine2.cancel_pending(), "the owed cancel is remembered");

        // …and the next pass does not try (and fail) again.
        let tried = refusing.log().len();
        let res = engine2.reschedule(&[], now, true, false).await;
        assert!(res.ok);
        assert_eq!(refusing.log().len(), tried, "retried on every pass");

        // An admin-capable reschedule takes it down and clears the debt.
        let admin = Arc::new(FakeShell::new());
        let engine3 = WakeEngine::with(admin.clone(), no_timers(), WakePlatform::MacArm);
        *lock_recover(&engine3.armed) = lock_recover(&engine2.armed).clone();
        let res = engine3.reschedule(&[], now, true, true).await;
        assert!(res.ok);
        assert!(!engine3.cancel_pending());
        assert!(admin.count("repeat cancel") >= 1, "{:?}", admin.log());
    }

    #[tokio::test]
    async fn turning_wake_off_takes_the_windows_task_down() {
        let now = dtm("2026-05-30 12:00");
        let shell = Arc::new(FakeShell::new());
        let engine = WakeEngine::with(shell.clone(), no_timers(), WakePlatform::Win);
        assert!(
            engine
                .reschedule(&eight_sundays(), now, true, false)
                .await
                .ok
        );
        let own = "schtasks /Delete /TN SundayRec\\Wake-tester";
        assert_eq!(shell.count(own), 0);

        let res = engine.reschedule(&eight_sundays(), now, false, false).await;
        assert_eq!(res.reason.as_deref(), Some("disabled"));
        assert_eq!(shell.count(own), 1, "{:?}", shell.log());
        // Off and cleared: further passes touch nothing.
        let n = shell.log().len();
        let _ = engine.reschedule(&eight_sundays(), now, false, false).await;
        assert_eq!(shell.log().len(), n);
    }

    #[tokio::test]
    async fn turning_wake_off_cancels_the_mac_repeat_when_it_can() {
        let now = dtm("2026-05-30 12:00");
        let shell = Arc::new(FakeShell::new());
        let engine = WakeEngine::with(shell.clone(), no_timers(), WakePlatform::MacArm);
        assert!(
            engine
                .reschedule(&eight_sundays(), now, true, false)
                .await
                .ok
        );
        let res = engine.reschedule(&eight_sundays(), now, false, false).await;
        assert_eq!(res.reason.as_deref(), Some("disabled"));
        assert!(shell.count("repeat cancel") >= 1, "{:?}", shell.log());
    }

    // ── The test-wake lives BESIDE the schedule (F2-W3) ─────────────────────
    //
    // The bug these pin: «Test vekking om 2 min» went to the OS on its own,
    // outside the engine, and REPLACED the wake set — `pmset schedule cancelall
    // SundayRec` on a Mac, `timers.clear()` on Windows. Sunday's wake was gone,
    // `last_key` still said it was armed, so the supervisor's next tick answered
    // `SkipUnchanged` and never re-registered it. Pressing a diagnostic button on
    // Saturday was enough to make the machine sleep through the service, and
    // restarting the app was the only cure.
    //
    // The fixture is that Saturday: a service on Sunday at 11:00 (so a wake at
    // 10:50, `WAKE_LEAD_MINUTES` earlier) and a test-wake two minutes from now.

    /// Saturday 12:00, the day before an 11:00 service.
    fn saturday() -> NaiveDateTime {
        dtm("2026-05-30 12:00")
    }

    /// The `pmset` wall clock of the wake for Sunday's 11:00 service.
    const SUNDAY_WAKE: &str = "05/31/26 10:50:00";

    #[tokio::test]
    async fn mac_test_wake_files_beside_the_real_schedule_instead_of_replacing_it() {
        let shell = Arc::new(FakeShell::new());
        let engine = WakeEngine::with(shell.clone(), no_timers(), WakePlatform::MacArm);
        let upcoming = [dtm("2026-05-31 11:00")];

        assert!(
            engine
                .reschedule(&upcoming, saturday(), true, false)
                .await
                .ok
        );
        let after_schedule = pmset_state(&shell.log());
        assert_eq!(
            after_schedule,
            vec![(SUNDAY_WAKE.to_string(), WAKE_OWNER.to_string())],
            "the fixture itself has to file Sunday's wake"
        );

        let test = engine.schedule_test(120, saturday()).await;
        assert!(test.ok, "{test:?}");
        assert_eq!(test.scheduled_at.as_deref(), Some("2026-05-30T12:02:00"));

        let state = pmset_state(&shell.log());
        assert!(
            state.contains(&(SUNDAY_WAKE.to_string(), WAKE_OWNER.to_string())),
            "the test-wake deleted Sunday's wake: {state:?}"
        );
        assert!(
            state.contains(&("05/30/26 12:02:00".to_string(), WAKE_OWNER_TEST.to_string())),
            "the test-wake was not filed under its own owner: {state:?}"
        );
        // ONE `cancelall` in the whole run — the schedule's own, before the
        // schedule's own filing. The test-wake path must never sweep a label.
        assert_eq!(shell.count("cancelall"), 1);
        // …and the happy path still raises no admin prompt.
        assert_eq!(shell.count("osascript"), 0);
    }

    #[tokio::test]
    async fn mac_cancelling_the_test_wake_keeps_sundays_wake_and_the_dedup_key_honest() {
        let shell = Arc::new(FakeShell::new());
        let engine = WakeEngine::with(shell.clone(), no_timers(), WakePlatform::MacArm);
        let upcoming = [dtm("2026-05-31 11:00")];

        assert!(
            engine
                .reschedule(&upcoming, saturday(), true, false)
                .await
                .ok
        );
        assert!(engine.schedule_test(120, saturday()).await.ok);
        assert!(engine.cancel_test().await, "the cancel itself must succeed");

        let state = pmset_state(&shell.log());
        assert!(
            state.contains(&(SUNDAY_WAKE.to_string(), WAKE_OWNER.to_string())),
            "cancelling the test-wake deleted Sunday's wake: {state:?}"
        );
        // The test's own event IS gone: a cancel that leaves it behind would wake
        // the machine for nothing.
        assert!(
            !state.iter().any(|(_, owner)| owner == WAKE_OWNER_TEST),
            "the test-wake outlived its cancel: {state:?}"
        );
        assert_eq!(shell.count("cancelall"), 1);

        // The other half of the bug: the supervisor's next (non-forced) tick
        // dedups — and that is now HONEST, because the OS really does still hold
        // the wake `last_key` describes. Before the fix this same skip was the
        // reason nothing ever re-registered.
        let filings = shell.count("schedule wake");
        assert!(
            engine
                .reschedule(&upcoming, saturday(), true, false)
                .await
                .ok
        );
        assert_eq!(
            shell.count("schedule wake"),
            filings,
            "an unchanged schedule must stay a no-op"
        );
        assert!(
            pmset_state(&shell.log()).contains(&(SUNDAY_WAKE.to_string(), WAKE_OWNER.to_string()))
        );
    }

    #[tokio::test]
    async fn mac_a_second_test_wake_cancels_the_first_one_by_name() {
        // Two presses in a row must not stack two test events — and the way the
        // first one goes away is a `cancel` naming its own minute, never a sweep.
        let shell = Arc::new(FakeShell::new());
        let engine = WakeEngine::with(shell.clone(), no_timers(), WakePlatform::MacArm);
        assert!(engine.schedule_test(120, saturday()).await.ok);
        assert!(engine.schedule_test(300, saturday()).await.ok);

        let state = pmset_state(&shell.log());
        assert_eq!(
            state,
            vec![("05/30/26 12:05:00".to_string(), WAKE_OWNER_TEST.to_string())],
            "the first test event should have been cancelled by name: {state:?}"
        );
        assert!(
            shell.log().contains(
                &"pmset schedule cancel wake 05/30/26 12:02:00 SundayRec-test".to_string()
            )
        );
        assert_eq!(shell.count("cancelall"), 0);
    }

    #[tokio::test]
    async fn windows_test_wake_and_its_cancel_leave_the_schedule_task_alone() {
        // The same story on the platform where the clear is unavoidable. Since A3
        // the real schedule is a Task Scheduler task, and the manual test-wake is
        // an in-process timer in its own slot: neither can reach the other.
        let timers = Arc::new(FakeTimers::default());
        let shell = Arc::new(FakeShell::new());
        let engine = WakeEngine::with(shell.clone(), timers.clone(), WakePlatform::Win);
        let upcoming = [dtm("2026-05-31 11:00")];

        assert!(
            engine
                .reschedule(&upcoming, saturday(), true, false)
                .await
                .ok
        );
        assert_eq!(shell.count("schtasks /Create"), 1);
        assert!(timers.armed_in(TimerSlot::Schedule).is_empty());
        let task_calls = shell.count("schtasks");
        let own_deletes = shell.count("schtasks /Delete /TN SundayRec\\Wake-tester");

        assert!(engine.schedule_test(120, saturday()).await.ok);
        assert_eq!(
            timers.armed_in(TimerSlot::Test),
            vec!["2026-05-30T12:02:00"]
        );
        assert_eq!(
            shell.count("schtasks"),
            task_calls,
            "the test-wake touched the task"
        );

        assert!(engine.cancel_test().await);
        assert!(timers.armed_in(TimerSlot::Test).is_empty());
        assert_eq!(
            shell.count("schtasks /Delete /TN SundayRec\\Wake-tester"),
            own_deletes
        );
        // The schedule's slot was cleared only by its own reschedule.
        assert_eq!(timers.clears(TimerSlot::Schedule), 1);
    }

    #[tokio::test]
    async fn a_test_wake_on_an_unsupported_platform_reports_unsupported() {
        let shell = Arc::new(FakeShell::new());
        let engine = WakeEngine::with(shell.clone(), no_timers(), WakePlatform::Linux);
        let res = engine.schedule_test(120, saturday()).await;
        assert!(!res.ok);
        assert_eq!(res.reason.as_deref(), Some("unsupported"));
        assert!(res.job_id.is_none());
        assert!(shell.log().is_empty());
        // Nothing was filed, so there is nothing to cancel — and no OS call to
        // make while finding that out.
        assert!(!engine.cancel_test().await);
        assert!(shell.log().is_empty());
    }

    // ── Verification reads ──────────────────────────────────────────────────

    #[tokio::test]
    async fn mac_observed_wakes_prefer_iokit_for_absolute_events() {
        let shell = Arc::new(FakeShell::new().otherwise(Err("pmset must not run".into())));
        let iokit = vec![VerifiedWake {
            scheduled_at: dtm("2026-05-31 10:20"),
            owner_label: "SundayRec".into(),
        }];
        let got = observed_wakes(
            shell.as_ref(),
            WakePlatform::MacArm,
            Some(iokit),
            dtm("2026-05-31 10:00"),
        )
        .await;
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].owner_label, "SundayRec");
        // IOKit has no repeating events: `pmset -g sched` is read once for those
        // (A3) — and only once, not as the fallback ladder as well.
        assert_eq!(shell.count("pmset"), 1);
    }

    #[tokio::test]
    async fn mac_observed_wakes_fall_back_to_pmset_when_iokit_reports_nothing() {
        // Apple Silicon can hold an active schedule IOKit does not list. Treating
        // an empty IOKit answer as authoritative would tell the user their wake is
        // missing and prompt a pointless admin re-register.
        let sched = "Scheduled power events:\n [0]  wake at 5/31/2026 10:20:00 by 'SundayRec'\n";
        let shell = Arc::new(FakeShell::new().on("pmset -g sched", Ok(CmdOutput::ok(sched))));
        let got = observed_wakes(
            shell.as_ref(),
            WakePlatform::MacArm,
            Some(Vec::new()),
            dtm("2026-05-31 10:00"),
        )
        .await;
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].scheduled_at, dtm("2026-05-31 10:20"));
        assert_eq!(shell.count("pmset -g sched"), 1);
    }

    #[tokio::test]
    async fn windows_battery_read_falls_back_from_wmic_to_cim() {
        // `wmic` is gone from recent Windows builds; without the fallback the
        // power-source panel would read "unknown" on every modern laptop.
        let shell = Arc::new(
            FakeShell::new()
                .on("wmic", Err("program not found".into()))
                .on("Get-CimInstance", Ok(CmdOutput::ok("1\r\n"))),
        );
        let on_battery = check_power_source(shell.as_ref(), WakePlatform::Win).await;
        assert_eq!(on_battery, Some(true));
        assert_eq!(shell.count("wmic"), 1);
        assert_eq!(shell.count("Get-CimInstance"), 1);
    }

    #[tokio::test]
    async fn windows_battery_read_stops_at_wmic_when_it_answers() {
        let shell = Arc::new(
            FakeShell::new()
                .on("wmic", Ok(CmdOutput::ok("BatteryStatus=2\r\n")))
                .on("Get-CimInstance", Err("must not be reached".into())),
        );
        assert_eq!(
            check_power_source(shell.as_ref(), WakePlatform::Win).await,
            Some(false)
        );
        assert_eq!(shell.count("Get-CimInstance"), 0);
    }

    #[tokio::test]
    async fn verify_flags_a_mismatch_when_the_os_is_missing_one_of_our_wakes() {
        let shell = Arc::new(FakeShell::new().otherwise(Ok(CmdOutput::ok(""))));
        let expected = [dtm("2026-05-31 10:20"), dtm("2026-06-10 10:20")];
        let iokit = vec![VerifiedWake {
            scheduled_at: dtm("2026-05-31 10:20"),
            owner_label: "SundayRec".into(),
        }];
        let status =
            verify_with(shell.as_ref(), WakePlatform::MacArm, Some(iokit), &expected).await;
        assert!(status.has_mismatch);
        assert_eq!(status.expected_wakes.len(), 2);
        assert_eq!(status.observed_wakes.len(), 1);
        assert_eq!(status.observed_wakes[0].scheduled_at, "2026-05-31T10:20:00");
    }

    // ── Error classification ────────────────────────────────────────────────

    #[test]
    fn admin_prompt_cancel_is_told_apart_from_a_real_failure() {
        assert!(is_admin_prompt_cancel(
            "execution error: User canceled. (-128)"
        ));
        assert!(is_admin_prompt_cancel("User cancelled"));
        assert!(is_admin_prompt_cancel("AppleScript error -128"));
        assert!(!is_admin_prompt_cancel("Authentication failed"));
        assert!(!is_admin_prompt_cancel("pmset: command not found"));
    }

    // ── Verify cache (R3, optional half) ────────────────────────────────────
    //
    // One test, not three: `WAKE_VERIFY_CACHE` is a process-wide static, and
    // `verify_scheduled_wakes` itself is untestable here without spawning the
    // REAL `pmset` (it calls `real_shell()`, not an injected one — every other
    // test in this file goes through `verify_with`/`schedule_mac` precisely to
    // avoid that). So this drives `cached_wake_status` + the same
    // `WakeVerifyCacheEntry` the real function writes, directly — one test
    // keeps the whole narrative on one thread, so cargo's default parallel
    // test runner cannot interleave two mutations of the same static.
    #[test]
    fn wake_verify_cache_hits_the_same_schedule_misses_a_changed_one_and_expires() {
        let expected = [dtm("2026-05-31 10:20")];
        let key = key_of(&expected);
        assert!(
            cached_wake_status(&key).is_none(),
            "an empty cache starts as a miss"
        );

        let status = WakeStatus {
            expected_wakes: vec!["2026-05-31T10:20:00".to_string()],
            observed_wakes: vec![],
            has_mismatch: false,
            on_battery: Some(false),
            standby_enabled: Some(true),
            armed: None,
        };
        *lock_recover(&WAKE_VERIFY_CACHE) = Some(WakeVerifyCacheEntry {
            key: key.clone(),
            at: Instant::now(),
            status: status.clone(),
        });

        // The hit: same key, fresh entry.
        let hit = cached_wake_status(&key).expect("a fresh entry is a hit");
        assert_eq!(hit.expected_wakes, status.expected_wakes);
        assert_eq!(hit.has_mismatch, status.has_mismatch);
        assert_eq!(hit.on_battery, status.on_battery);

        // The miss that matters most: a DIFFERENT schedule must NEVER read
        // the old verdict back. This is the exact bug R3's four renderer
        // triggers exist to prevent — a settings change is one of them
        // precisely because a blind (un-keyed) cache would otherwise serve a
        // stale mismatch for up to `WAKE_VERIFY_CACHE_TTL` after it.
        let other_key = key_of(&[dtm("2026-06-10 10:20")]);
        assert!(
            cached_wake_status(&other_key).is_none(),
            "a changed schedule must not read the previous schedule's cached verdict"
        );

        // The TTL: backdated well past it, without sleeping — the fast way
        // to prove the expiry branch fires.
        *lock_recover(&WAKE_VERIFY_CACHE) = Some(WakeVerifyCacheEntry {
            key: key.clone(),
            at: Instant::now() - WAKE_VERIFY_CACHE_TTL - Duration::from_secs(1),
            status,
        });
        assert!(
            cached_wake_status(&key).is_none(),
            "an entry older than the TTL is a miss, not a stale hit"
        );

        // Leave the static as this test found it — it is process-wide, and a
        // stray `Some` here would be a fixture only this test knows about,
        // silently changing whatever runs next in the same process.
        *lock_recover(&WAKE_VERIFY_CACHE) = None;
    }

    // ── A3: the layout — pmset repeat, persisted arming, the Windows task ─────

    /// Eight Sundays 10:20 starting 2026-05-31 (starts at 10:30).
    fn eight_sundays() -> Vec<NaiveDateTime> {
        (0..8)
            .map(|w| dtm("2026-05-31 10:30") + chrono::Duration::weeks(w))
            .collect()
    }

    #[tokio::test]
    async fn mac_never_replaces_somebody_elses_repeating_event() {
        let now = dtm("2026-05-30 12:00");
        let shell = Arc::new(FakeShell::new().on(
            "pmset -g sched",
            Ok(CmdOutput::ok(
                "Repeating power events:\n  shutdown at 11:00PM every day\n",
            )),
        ));
        let engine = WakeEngine::with(shell.clone(), no_timers(), WakePlatform::MacArm);
        let res = engine.reschedule(&eight_sundays(), now, true, false).await;
        assert!(res.ok, "{res:?}");
        assert_eq!(shell.count("pmset repeat"), 0, "{:?}", shell.log());
        assert_eq!(shell.count("schedule wake"), 8, "absolute events instead");
        // The decision is remembered, so the next pass is a no-op.
        let n = shell.log().len();
        assert!(
            engine
                .reschedule(&eight_sundays(), now, true, false)
                .await
                .ok
        );
        assert_eq!(shell.log().len(), n);
        // …and emptying the plan does not `repeat cancel` their event either.
        let _ = engine.reschedule(&[], now, true, true).await;
        assert_eq!(shell.count("pmset repeat"), 0, "{:?}", shell.log());
    }

    #[tokio::test]
    async fn mac_files_one_repeating_event_for_a_weekly_slot_not_eight_absolute_ones() {
        let shell = Arc::new(FakeShell::new());
        let engine = WakeEngine::with(shell.clone(), no_timers(), WakePlatform::MacArm);
        let res = engine
            .reschedule(&eight_sundays(), dtm("2026-05-30 12:00"), true, false)
            .await;
        assert!(res.ok);
        assert_eq!(shell.count("pmset repeat wakeorpoweron U 10:20:00"), 1);
        assert_eq!(
            shell.count("schedule wake"),
            0,
            "no absolute events for a pure weekly plan"
        );
        assert_eq!(shell.count("osascript"), 0);
    }

    #[tokio::test]
    async fn mac_escalates_the_repeat_and_the_absolute_events_in_one_prompt() {
        // Sunday 10:30 weekly (repeat) + Wednesday 18:30 at a second time → one repeat + 8 absolute.
        let mut starts = eight_sundays();
        starts.extend((0..8).map(|w| dtm("2026-06-03 18:30") + chrono::Duration::weeks(w)));
        let shell = Arc::new(
            FakeShell::new()
                .on("osascript", Ok(CmdOutput::ok("")))
                .on("pmset repeat", Ok(CmdOutput::failed(1, "not authorized")))
                .otherwise(Ok(CmdOutput::ok(""))),
        );
        let engine = WakeEngine::with(shell.clone(), no_timers(), WakePlatform::MacArm);
        let res = engine
            .reschedule(&starts, dtm("2026-05-30 12:00"), true, true)
            .await;
        assert!(res.ok);
        assert_eq!(
            shell.count("osascript"),
            1,
            "ONE prompt for the whole layout"
        );
        let script = shell
            .log()
            .into_iter()
            .find(|l| l.contains("osascript"))
            .unwrap();
        assert!(
            script.contains("pmset repeat wakeorpoweron 'U'")
                || script.contains("pmset repeat wakeorpoweron 'W'")
        );
        assert!(script.contains("pmset schedule wake"));
    }

    #[tokio::test]
    async fn a_plan_that_loses_its_weekly_slot_cancels_the_repeat_we_installed() {
        let shell = Arc::new(FakeShell::new());
        let engine = WakeEngine::with(shell.clone(), no_timers(), WakePlatform::MacArm);
        let now = dtm("2026-05-30 12:00");
        assert!(
            engine
                .reschedule(&eight_sundays(), now, true, false)
                .await
                .ok
        );
        assert_eq!(shell.count("pmset repeat cancel"), 0);
        assert!(engine.reschedule(&[], now, true, false).await.ok);
        assert_eq!(shell.count("pmset repeat cancel"), 1);
        // …and a plan that never had one does not touch the user's repeating events.
        let shell2 = Arc::new(FakeShell::new());
        let engine2 = WakeEngine::with(shell2.clone(), no_timers(), WakePlatform::MacArm);
        assert!(engine2.reschedule(&[], now, true, true).await.ok);
        assert_eq!(shell2.count("pmset repeat"), 0);
    }

    #[tokio::test]
    async fn the_sliding_horizon_does_not_re_ask_for_the_password_every_day() {
        let shell = Arc::new(FakeShell::new());
        let engine = WakeEngine::with(shell.clone(), no_timers(), WakePlatform::MacArm);
        let starts = eight_sundays();
        assert!(
            engine
                .reschedule(&starts, dtm("2026-05-30 12:00"), true, false)
                .await
                .ok
        );
        let after_first = shell.log().len();
        // A week later the first occurrence has passed: same plan, same layout key.
        let later: Vec<_> = starts[1..].to_vec();
        assert!(
            engine
                .reschedule(&later, dtm("2026-06-06 12:00"), true, false)
                .await
                .ok
        );
        assert_eq!(
            shell.log().len(),
            after_first,
            "an unchanged plan must be a no-op"
        );
    }

    #[tokio::test]
    async fn absolute_events_are_renewed_a_week_before_they_run_out() {
        let mut starts = eight_sundays();
        starts.extend((0..8).map(|w| dtm("2026-06-03 18:30") + chrono::Duration::weeks(w)));
        let shell = Arc::new(FakeShell::new());
        let engine = WakeEngine::with(shell.clone(), no_timers(), WakePlatform::MacArm);
        let now = dtm("2026-05-30 12:00");
        assert!(engine.reschedule(&starts, now, true, false).await.ok);
        let after_first = shell.log().len();
        assert!(
            engine
                .reschedule(&starts, now + chrono::Duration::days(20), true, false)
                .await
                .ok
        );
        assert_eq!(shell.log().len(), after_first);
        // 50 days later: within the renewal margin of the 56-day coverage.
        assert!(
            engine
                .reschedule(&starts, now + chrono::Duration::days(50), true, false)
                .await
                .ok
        );
        assert!(
            shell.log().len() > after_first,
            "the absolute events were not renewed"
        );
    }

    #[tokio::test]
    async fn the_armed_layout_survives_a_restart_so_nothing_is_re_failed() {
        let dir = tempfile::tempdir().unwrap();
        let pool = crate::db::store::open_pool(&dir.path().join("t.sqlite"))
            .await
            .unwrap();
        let now = dtm("2026-05-30 12:00");
        let first = WakeEngine::with(
            Arc::new(FakeShell::new()),
            no_timers(),
            WakePlatform::MacArm,
        );
        first.restore(&pool, now).await;
        assert!(
            first
                .reschedule(&eight_sundays(), now, true, false)
                .await
                .ok
        );

        // «Restart»: a fresh engine whose `pmset` would FAIL (no root in the
        // background). With the persisted state it never gets that far.
        let failing =
            Arc::new(FakeShell::new().otherwise(Ok(CmdOutput::failed(1, "not authorized"))));
        let second = WakeEngine::with(failing.clone(), no_timers(), WakePlatform::MacArm);
        second.restore(&pool, now).await;
        let res = second.reschedule(&eight_sundays(), now, true, false).await;
        assert!(res.ok, "a restart with an unchanged plan must not re-fail");
        assert!(failing.log().is_empty());

        // A CHANGED plan is a different key and does reach the OS (and fails — the
        // volunteer is rightly told).
        let mut changed = eight_sundays();
        changed.extend((0..8).map(|w| dtm("2026-06-03 18:30") + chrono::Duration::weeks(w)));
        let res = second.reschedule(&changed, now, true, false).await;
        assert!(!res.ok);
        assert_eq!(res.reason.as_deref(), Some("permission"));
    }

    #[tokio::test]
    async fn an_armed_state_for_another_platform_or_one_that_ran_out_is_ignored() {
        let now = dtm("2026-05-30 12:00");
        let st = |platform: &str, valid_until: Option<&str>| ArmedState {
            platform: platform.into(),
            key: "k".into(),
            valid_until: valid_until.map(String::from),
            has_repeat: true,
            cancel_pending: false,
            repeat_blocked: false,
            armed_at: "2026-05-01T00:00:00".into(),
        };
        assert!(armed_from_state(&st("mac-arm", None), WakePlatform::MacArm, now).is_some());
        assert!(armed_from_state(&st("win", None), WakePlatform::MacArm, now).is_none());
        assert!(
            armed_from_state(
                &st("mac-arm", Some("2026-05-29T00:00:00")),
                WakePlatform::MacArm,
                now
            )
            .is_none()
        );
        assert!(
            armed_from_state(
                &st("mac-arm", Some("2026-07-29T00:00:00")),
                WakePlatform::MacArm,
                now
            )
            .is_some()
        );
    }

    #[tokio::test]
    async fn windows_creates_the_task_unelevated_and_replaces_the_in_process_timer() {
        let timers = Arc::new(FakeTimers::default());
        let shell = Arc::new(FakeShell::new());
        let engine = WakeEngine::with(shell.clone(), timers.clone(), WakePlatform::Win);
        let res = engine
            .reschedule(&eight_sundays(), dtm("2026-05-30 12:00"), true, false)
            .await;
        assert!(res.ok);
        assert_eq!(res.count, Some(8));
        assert_eq!(
            shell.count("schtasks /Create /TN SundayRec\\Wake-tester /XML"),
            1
        );
        assert!(
            !shell
                .log()
                .iter()
                .any(|l| l.contains("/RU") || l.contains("HIGHEST"))
        );
        assert!(timers.armed_in(TimerSlot::Schedule).is_empty());
        // An empty plan removes the task.
        assert!(
            engine
                .reschedule(&[], dtm("2026-05-30 12:00"), true, false)
                .await
                .ok
        );
        assert_eq!(
            shell.count("schtasks /Delete /TN SundayRec\\Wake-tester"),
            1
        );
    }

    #[tokio::test]
    async fn windows_falls_back_to_the_in_process_timers_when_the_task_cannot_be_created() {
        let timers = Arc::new(FakeTimers::default());
        let shell = Arc::new(FakeShell::new().on(
            "schtasks",
            Ok(CmdOutput::failed(1, "ERROR: Access is denied.")),
        ));
        let engine = WakeEngine::with(shell, timers.clone(), WakePlatform::Win);
        let res = engine
            .reschedule(
                &[dtm("2026-05-31 11:00")],
                dtm("2026-05-30 12:00"),
                true,
                false,
            )
            .await;
        assert!(res.ok);
        assert_eq!(
            timers.armed_in(TimerSlot::Schedule),
            vec!["2026-05-31T10:50:00"]
        );
        assert!(res.message.unwrap().starts_with("task_failed"));
    }

    #[tokio::test]
    async fn mac_verification_finds_the_repeating_event_the_absolute_reader_cannot_see() {
        // Expected: the eight Sundays. Observed: only `pmset repeat` — the old
        // absolute-only read would have called every one of them missing.
        let now = chrono::Local::now().naive_local();
        let first_sunday = (0..8)
            .map(|d| (now + chrono::Duration::days(d)).date())
            .find(|d| d.weekday() == chrono::Weekday::Sun)
            .unwrap();
        let expected: Vec<_> = (0..4)
            .map(|w| first_sunday.and_hms_opt(10, 20, 0).unwrap() + chrono::Duration::weeks(w))
            .filter(|d| *d > now)
            .collect();
        let sched = "Repeating power events:\n  wakepoweron at 10:20AM every Sunday\n";
        let shell = FakeShell::new().on("pmset -g sched", Ok(CmdOutput::ok(sched)));
        let status = verify_with(&shell, WakePlatform::MacArm, Some(Vec::new()), &expected).await;
        assert!(!status.has_mismatch, "{status:?}");
        // …and with the repeating event gone, it IS a mismatch.
        let shell = FakeShell::new().on(
            "pmset -g sched",
            Ok(CmdOutput::ok("Scheduled power events:\n")),
        );
        let status = verify_with(&shell, WakePlatform::MacArm, Some(Vec::new()), &expected).await;
        assert!(status.has_mismatch);
    }
}
