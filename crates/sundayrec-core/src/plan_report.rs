//! «Kan jeg stole på planen?» — the pure half of planlegger-tillit fase B.
//!
//! Fase A made the scheduler do its job; fase B makes it SAY whether it can. The
//! shell (`src-tauri/src/plan_health.rs`) gathers facts from the OS and the
//! database; everything that decides something lives here, clock-free and
//! OS-free, so the rules carry the tests:
//!
//! * [`derive_health`] (B1) — facts → one [`HealthItem`] per problem, each with
//!   the fix a button can perform.
//! * [`TakeOutcome`] / [`infer_missed_reason`] (B2, B4) — how a scheduled take
//!   ended, and why a missed one was missed.
//! * [`TestPlan`] / [`test_allowed`] / [`test_verdict`] (B3) — the lifecycle of
//!   the «Test planen» take that runs through the real path.

use chrono::{Duration, NaiveDateTime};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::plan_guard::{AutostartState, SilenceVerdict};

// ─────────────────────────────────────────────────────────────────────────────
//   B4 — how a scheduled take ended
// ─────────────────────────────────────────────────────────────────────────────

/// How many scheduled takes the log keeps.
pub const TAKE_LOG_MAX: usize = 20;

/// The outcome of one scheduled take, as the log and the health sheet say it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "TakeOutcome.ts")]
#[serde(rename_all = "snake_case")]
pub enum TakeOutcome {
    /// Started at the first attempt.
    Started,
    /// Started, but only after one or more retries.
    Retried,
    /// Started from the system default microphone (the configured one was gone).
    FallbackMic,
    /// Started, but the 60 s check found no sound (or a file that does not grow).
    Silent,
    /// Every attempt failed.
    Failed,
    /// Never started: the app was closed or the machine asleep (see `detail`).
    Missed,
    /// The «Test planen» take worked.
    TestOk,
    /// The «Test planen» take did not work.
    TestFail,
}

impl TakeOutcome {
    /// The take did NOT give the volunteer a usable recording (or the test said
    /// so). `Retried`/`FallbackMic` are warnings the log shows but that do not
    /// count as a problem.
    pub fn is_bad(self) -> bool {
        matches!(
            self,
            TakeOutcome::Silent | TakeOutcome::Failed | TakeOutcome::Missed | TakeOutcome::TestFail
        )
    }

    /// The snake_case tag stored in SQLite (the serde form).
    pub fn as_str(self) -> &'static str {
        match self {
            TakeOutcome::Started => "started",
            TakeOutcome::Retried => "retried",
            TakeOutcome::FallbackMic => "fallback_mic",
            TakeOutcome::Silent => "silent",
            TakeOutcome::Failed => "failed",
            TakeOutcome::Missed => "missed",
            TakeOutcome::TestOk => "test_ok",
            TakeOutcome::TestFail => "test_fail",
        }
    }

    /// Inverse of [`Self::as_str`]; an unknown tag (a newer build wrote it) reads
    /// as `Started` — the least alarming honest reading is NOT invented, so the
    /// shell skips unknown rows instead (`None`).
    pub fn parse(tag: &str) -> Option<Self> {
        Some(match tag {
            "started" => TakeOutcome::Started,
            "retried" => TakeOutcome::Retried,
            "fallback_mic" => TakeOutcome::FallbackMic,
            "silent" => TakeOutcome::Silent,
            "failed" => TakeOutcome::Failed,
            "missed" => TakeOutcome::Missed,
            "test_ok" => TakeOutcome::TestOk,
            "test_fail" => TakeOutcome::TestFail,
            _ => return None,
        })
    }
}

/// One line of the log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "TakeLogEntry.ts")]
#[serde(rename_all = "camelCase")]
pub struct TakeLogEntry {
    /// Row id (the shell assigns it).
    pub id: String,
    /// When the line was written (epoch ms).
    pub ts: i64,
    /// When the take was due (zone-less local ISO, like every schedule string).
    pub scheduled_at: String,
    pub outcome: TakeOutcome,
    /// A stable code or short detail: `app_closed` / `asleep` for a missed take,
    /// the error text for a failed one. `None` when there is nothing to add.
    pub detail: Option<String>,
}

/// The planned start times (zone-less local ISO → date-time) of the take-log
/// lines of takes that RAN: started, retried, fallback mic, or silent. A failed
/// or missed line is not a take, so it covers nothing — a late start is exactly
/// its remedy. Unreadable times are skipped.
pub fn started_take_times(entries: &[TakeLogEntry]) -> Vec<NaiveDateTime> {
    entries
        .iter()
        .filter(|e| {
            matches!(
                e.outcome,
                TakeOutcome::Started
                    | TakeOutcome::Retried
                    | TakeOutcome::FallbackMic
                    | TakeOutcome::Silent
            )
        })
        .filter_map(|e| NaiveDateTime::parse_from_str(&e.scheduled_at, "%Y-%m-%dT%H:%M:%S").ok())
        .collect()
}

/// The outcome of a start that DID happen.
pub fn outcome_for_start(attempts: u32, fallback: bool) -> TakeOutcome {
    if fallback {
        TakeOutcome::FallbackMic
    } else if attempts > 1 {
        TakeOutcome::Retried
    } else {
        TakeOutcome::Started
    }
}

/// Keep the newest `max` entries of a newest-first list. The database trims the
/// same way (`ORDER BY ts DESC LIMIT`); this is the rule written once.
pub fn cap_log<T>(mut entries: Vec<T>, max: usize) -> Vec<T> {
    entries.truncate(max);
    entries
}

// ─────────────────────────────────────────────────────────────────────────────
//   B2 — why a take was missed
// ─────────────────────────────────────────────────────────────────────────────

/// What kept a take from starting, as far as the app can know.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MissedReason {
    /// SundayRec was not running when the take was due.
    AppClosed,
    /// SundayRec was running but the machine slept through it.
    Asleep,
    /// Not knowable (no evidence either way).
    Unknown,
}

impl MissedReason {
    /// The stable code stored in the log's `detail`.
    pub fn code(self) -> Option<&'static str> {
        match self {
            MissedReason::AppClosed => Some("app_closed"),
            MissedReason::Asleep => Some("asleep"),
            MissedReason::Unknown => None,
        }
    }
}

/// How stale the previous run's last pulse may be, relative to the due time,
/// before «the app was closed» is the reading: the pulse is written every 30 s,
/// so a pulse within two minutes of the due time means the app was alive then.
pub const ALIVE_SLACK_MS: i64 = 120_000;

/// THE rule. `scheduled_ms` is when the take was due, `boot_ms` when THIS
/// process started, `prev_alive_ms` the last pulse the PREVIOUS process wrote
/// (`None` = there was none, a first run).
///
/// * This process started after the take was due → the app was not running at
///   the time (and if the previous run's pulse is also older than the due time,
///   it is certain).
/// * This process was already up at the due time → it was running, so the
///   machine was asleep (a hung supervisor has its own alarm: A6).
pub fn infer_missed_reason(
    scheduled_ms: i64,
    boot_ms: i64,
    prev_alive_ms: Option<i64>,
) -> MissedReason {
    if boot_ms <= scheduled_ms {
        return MissedReason::Asleep;
    }
    match prev_alive_ms {
        // The old process was still pulsing at the due time and this one only
        // began afterwards: it died (crash, power cut) around then.
        Some(alive) if alive + ALIVE_SLACK_MS >= scheduled_ms => MissedReason::Unknown,
        _ => MissedReason::AppClosed,
    }
}

// ─────────────────────────────────────────────────────────────────────────────
//   B1 — plan health
// ─────────────────────────────────────────────────────────────────────────────

/// What is wrong. One code per kind of problem; the renderer owns the words.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "HealthCode.ts")]
#[serde(rename_all = "snake_case")]
pub enum HealthCode {
    /// The OS will not show SundayRec's notifications.
    NotificationsOff,
    /// The machine is not set to wake for the next recording.
    WakeNotArmed,
    /// The registered wakes run out before the next recording.
    WakeExpiring,
    /// SundayRec does not start with the machine.
    AutostartMissing,
    /// Not enough free disk for the next recording.
    DiskLow,
    /// The audio device of the next recording is not connected.
    DeviceMissing,
    /// The camera of the next recording is not connected.
    CameraMissing,
    /// Windows' «Allow wake timers» is off.
    WakeTimersOff,
    /// The last scheduled take went wrong.
    LastTakeBad,
    /// An old wake of ours is still in the OS and could not be taken down
    /// without an admin password. Reported even when there is no plan.
    WakeLeftover,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "HealthSeverity.ts")]
#[serde(rename_all = "snake_case")]
pub enum HealthSeverity {
    /// Should be looked at; the recording may still work.
    Warn,
    /// The recording will very likely not happen.
    Error,
}

/// The one button that fixes an item. The renderer maps each id to an action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "HealthFix.ts")]
#[serde(rename_all = "snake_case")]
pub enum HealthFix {
    /// Open the OS notification settings.
    OpenNotificationSettings,
    /// Register the OS wake (`wake_reschedule`, may ask for a password).
    RegisterWake,
    /// Turn «start with the machine» on.
    EnableAutostart,
    /// Turn Windows' wake timers on.
    FixWakeTimers,
    /// Open the sound-source sheet to pick another device.
    OpenSource,
    /// Open the save-folder section to make room.
    OpenFolder,
}

/// One problem and its fix.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "HealthItem.ts")]
#[serde(rename_all = "camelCase")]
pub struct HealthItem {
    pub code: HealthCode,
    pub severity: HealthSeverity,
    pub fix: Option<HealthFix>,
}

/// What the wake looks like for the next take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WakeFact {
    /// «Vekk maskinen» is off, or this platform cannot arm — nothing to report.
    NotApplicable,
    /// Armed for the next take.
    Armed,
    /// The OS does not hold a wake for the next take.
    NotArmed,
    /// Armed, but the registration ends before the next take.
    Expiring,
    /// Could not be read.
    Unknown,
}

/// Notification permission, reduced to what the rules need (the shell maps its
/// own enum onto this; core does not know the shell's type).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotifyFact {
    Granted,
    Denied,
    Unknown,
}

/// Everything [`derive_health`] looks at.
#[derive(Debug, Clone, Copy)]
pub struct HealthFacts {
    /// Auto-record is on and at least one slot exists. Without a plan there is
    /// nothing to be healthy about.
    pub has_plan: bool,
    pub notifications: NotifyFact,
    pub wake: WakeFact,
    pub autostart: AutostartState,
    /// Free bytes on the save volume, when readable.
    pub free_bytes: Option<u64>,
    /// Bytes the next take is expected to need.
    pub needed_bytes: Option<u64>,
    /// `Some(false)` = proven absent. `None` = unknown (never a problem).
    pub device_present: Option<bool>,
    pub camera_present: Option<bool>,
    /// Windows «Allow wake timers»; `None` = unknown / not Windows.
    pub wake_timers_allowed: Option<bool>,
    pub last_take: Option<TakeOutcome>,
    /// An old wake of ours waits for an admin-capable reschedule to come down.
    pub wake_leftover: bool,
}

/// Facts → problems, most urgent first. Pure.
///
/// «Unknown» is never a problem: a check that could not run must not cry wolf,
/// the same rule the preflight keeps for the device.
pub fn derive_health(f: &HealthFacts) -> Vec<HealthItem> {
    use HealthCode as C;
    use HealthFix as X;
    use HealthSeverity::{Error, Warn};

    // A leftover wake has nothing to do with whether a plan exists — it is what
    // is LEFT when the plan went away — so it is told without one too.
    let leftover = HealthItem {
        code: C::WakeLeftover,
        severity: Warn,
        fix: Some(X::RegisterWake),
    };
    if !f.has_plan {
        return if f.wake_leftover {
            vec![leftover]
        } else {
            Vec::new()
        };
    }
    let mut out = Vec::new();
    let mut push = |code, severity, fix| {
        out.push(HealthItem {
            code,
            severity,
            fix,
        })
    };

    if f.device_present == Some(false) {
        push(C::DeviceMissing, Error, Some(X::OpenSource));
    }
    if f.camera_present == Some(false) {
        push(C::CameraMissing, Warn, Some(X::OpenSource));
    }
    if let (Some(free), Some(need)) = (f.free_bytes, f.needed_bytes)
        && free < need
    {
        push(C::DiskLow, Error, Some(X::OpenFolder));
    }
    match f.wake {
        WakeFact::NotArmed => push(C::WakeNotArmed, Error, Some(X::RegisterWake)),
        WakeFact::Expiring => push(C::WakeExpiring, Warn, Some(X::RegisterWake)),
        WakeFact::Armed | WakeFact::NotApplicable | WakeFact::Unknown => {}
    }
    if f.wake_timers_allowed == Some(false) {
        push(C::WakeTimersOff, Error, Some(X::FixWakeTimers));
    }
    if f.autostart == AutostartState::Missing {
        push(C::AutostartMissing, Warn, Some(X::EnableAutostart));
    }
    if f.notifications == NotifyFact::Denied {
        push(C::NotificationsOff, Warn, Some(X::OpenNotificationSettings));
    }
    if f.last_take.is_some_and(TakeOutcome::is_bad) {
        push(C::LastTakeBad, Warn, None);
    }
    if f.wake_leftover {
        out.push(leftover);
    }
    out
}

/// Is the wake registration enough for a take at `take_at`?
/// `armed_for_layout`: the key the OS was last given equals the one the current
/// plan needs. `valid_until`: when the absolute events run out (`None` = never).
pub fn wake_fact(
    wake_enabled: bool,
    can_arm: bool,
    armed_for_layout: Option<bool>,
    valid_until: Option<NaiveDateTime>,
    take_at: Option<NaiveDateTime>,
) -> WakeFact {
    if !wake_enabled || !can_arm {
        return WakeFact::NotApplicable;
    }
    match armed_for_layout {
        None => WakeFact::Unknown,
        Some(false) => WakeFact::NotArmed,
        Some(true) => match (valid_until, take_at) {
            (Some(until), Some(at)) if until < at => WakeFact::Expiring,
            _ => WakeFact::Armed,
        },
    }
}

// ─────────────────────────────────────────────────────────────────────────────
//   B3 — «Test planen»
// ─────────────────────────────────────────────────────────────────────────────

/// Seconds from the button to the test take's start.
pub const TEST_LEAD_SECS: i64 = 120;
/// Length of the test take.
pub const TEST_LEN_SECS: i64 = 60;
/// When the test's own sound check looks (the real one waits 60 s, which is the
/// whole take).
pub const TEST_SOUND_CHECK_AFTER_MS: u64 = 40_000;
/// A real take (or its preflight/reminder) this close to the test blocks it.
pub const TEST_CLEARANCE_MIN: i64 = 10;
/// The marker in the test file's name; the clean-up refuses to delete a file
/// without it.
pub const TEST_FILE_MARKER: &str = "SundayRec-test";

/// The two steps a test plan has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TestStep {
    Start,
    Stop,
}

/// The transient test slot, held in memory only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TestPlan {
    pub start_at: NaiveDateTime,
    pub stop_at: NaiveDateTime,
    /// The Start has fired (successfully or not).
    pub started: bool,
}

impl TestPlan {
    pub fn new(now: NaiveDateTime) -> Self {
        let start_at = now + Duration::seconds(TEST_LEAD_SECS);
        Self {
            start_at,
            stop_at: start_at + Duration::seconds(TEST_LEN_SECS),
            started: false,
        }
    }

    /// The steps the supervisor still has to fire, in order.
    pub fn pending(&self) -> Vec<(TestStep, NaiveDateTime)> {
        if self.started {
            vec![(TestStep::Stop, self.stop_at)]
        } else {
            vec![
                (TestStep::Start, self.start_at),
                (TestStep::Stop, self.stop_at),
            ]
        }
    }
}

/// Why a test cannot be planned right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TestRefusal {
    /// A recording is running.
    Recording,
    /// A real take is too close to the test window.
    TakeNear,
    /// A test is already planned or running.
    AlreadyPlanned,
}

/// May a test be planned? `minutes_to_next_real` = minutes to the next real
/// slot event (start, preflight, reminder), `None` = nothing planned.
pub fn test_allowed(
    recording_active: bool,
    test_planned: bool,
    minutes_to_next_real: Option<i64>,
) -> Result<(), TestRefusal> {
    if test_planned {
        return Err(TestRefusal::AlreadyPlanned);
    }
    if recording_active {
        return Err(TestRefusal::Recording);
    }
    let window_end_min = (TEST_LEAD_SECS + TEST_LEN_SECS) / 60;
    if minutes_to_next_real.is_some_and(|m| m < window_end_min + TEST_CLEARANCE_MIN) {
        return Err(TestRefusal::TakeNear);
    }
    Ok(())
}

/// What the test's sound check said, for the receipt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "TestSound.ts")]
#[serde(rename_all = "snake_case")]
pub enum TestSound {
    Ok,
    /// Recording, but flat.
    Silent,
    /// Recording, but the file does not grow.
    NotGrowing,
    /// The check did not conclude (the take ended first, or never started).
    Unknown,
}

/// The receipt's verdict: green only when the take STARTED and the sound
/// check PASSED. An inconclusive check is not a pass.
pub fn test_verdict(started: bool, sound: Option<SilenceVerdict>) -> (bool, TestSound) {
    let s = match sound {
        Some(SilenceVerdict::Fine) => TestSound::Ok,
        Some(SilenceVerdict::NoSound) => TestSound::Silent,
        Some(SilenceVerdict::NotGrowing) => TestSound::NotGrowing,
        Some(SilenceVerdict::NotRunning) | None => TestSound::Unknown,
    };
    (started && s == TestSound::Ok, s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn dt(h: u32, m: u32, s: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 11, 29)
            .unwrap()
            .and_hms_opt(h, m, s)
            .unwrap()
    }

    fn healthy() -> HealthFacts {
        HealthFacts {
            has_plan: true,
            notifications: NotifyFact::Granted,
            wake: WakeFact::Armed,
            autostart: AutostartState::Registered,
            free_bytes: Some(50_000_000_000),
            needed_bytes: Some(1_000_000_000),
            device_present: Some(true),
            camera_present: None,
            wake_timers_allowed: None,
            last_take: Some(TakeOutcome::Started),
            wake_leftover: false,
        }
    }

    fn codes(f: &HealthFacts) -> Vec<HealthCode> {
        derive_health(f).into_iter().map(|i| i.code).collect()
    }

    #[test]
    fn only_takes_that_ran_count_as_started() {
        let line = |outcome, at: &str| TakeLogEntry {
            id: "x".into(),
            ts: 0,
            scheduled_at: at.into(),
            outcome,
            detail: None,
        };
        let times = started_take_times(&[
            line(TakeOutcome::Started, "2026-11-29T11:00:00"),
            line(TakeOutcome::Retried, "2026-11-22T11:00:00"),
            line(TakeOutcome::Silent, "2026-11-15T11:00:00"),
            line(TakeOutcome::Failed, "2026-11-08T11:00:00"),
            line(TakeOutcome::Missed, "2026-11-01T11:00:00"),
            line(TakeOutcome::TestOk, "2026-10-25T11:00:00"),
            line(TakeOutcome::Started, "garbage"),
        ]);
        assert_eq!(times.len(), 3, "{times:?}");
    }

    #[test]
    fn a_leftover_wake_is_a_calm_item_with_or_without_a_plan() {
        for has_plan in [true, false] {
            let f = HealthFacts {
                has_plan,
                wake_leftover: true,
                ..healthy()
            };
            let items = derive_health(&f);
            assert_eq!(items.len(), 1, "has_plan={has_plan}");
            assert_eq!(items[0].code, HealthCode::WakeLeftover);
            assert_eq!(items[0].severity, HealthSeverity::Warn);
            assert_eq!(items[0].fix, Some(HealthFix::RegisterWake));
        }
    }

    #[test]
    fn a_healthy_plan_has_no_items() {
        assert!(derive_health(&healthy()).is_empty());
    }

    #[test]
    fn no_plan_means_nothing_to_report() {
        let f = HealthFacts {
            has_plan: false,
            notifications: NotifyFact::Denied,
            wake: WakeFact::NotArmed,
            ..healthy()
        };
        assert!(derive_health(&f).is_empty());
    }

    #[test]
    fn unknown_is_never_a_problem() {
        let f = HealthFacts {
            notifications: NotifyFact::Unknown,
            wake: WakeFact::Unknown,
            autostart: AutostartState::Unknown,
            free_bytes: None,
            device_present: None,
            camera_present: None,
            wake_timers_allowed: None,
            last_take: None,
            ..healthy()
        };
        assert!(derive_health(&f).is_empty());
    }

    #[test]
    fn each_problem_names_its_fix() {
        let f = HealthFacts {
            notifications: NotifyFact::Denied,
            wake: WakeFact::NotArmed,
            autostart: AutostartState::Missing,
            ..healthy()
        };
        let items = derive_health(&f);
        let fix = |c: HealthCode| items.iter().find(|i| i.code == c).and_then(|i| i.fix);
        assert_eq!(
            fix(HealthCode::NotificationsOff),
            Some(HealthFix::OpenNotificationSettings)
        );
        assert_eq!(fix(HealthCode::WakeNotArmed), Some(HealthFix::RegisterWake));
        assert_eq!(
            fix(HealthCode::AutostartMissing),
            Some(HealthFix::EnableAutostart)
        );
    }

    #[test]
    fn the_urgent_problems_come_first() {
        let f = HealthFacts {
            notifications: NotifyFact::Denied,
            wake: WakeFact::NotArmed,
            device_present: Some(false),
            ..healthy()
        };
        assert_eq!(
            codes(&f),
            vec![
                HealthCode::DeviceMissing,
                HealthCode::WakeNotArmed,
                HealthCode::NotificationsOff
            ]
        );
    }

    #[test]
    fn disk_is_low_only_when_the_free_space_is_below_the_need() {
        let mut f = healthy();
        f.free_bytes = Some(999);
        f.needed_bytes = Some(1000);
        assert_eq!(codes(&f), vec![HealthCode::DiskLow]);
        f.free_bytes = Some(1000);
        assert!(codes(&f).is_empty());
        f.needed_bytes = None;
        f.free_bytes = Some(1);
        assert!(codes(&f).is_empty(), "no planned length, no verdict");
    }

    #[test]
    fn windows_wake_timers_off_is_an_error_with_a_fix() {
        let f = HealthFacts {
            wake_timers_allowed: Some(false),
            ..healthy()
        };
        let items = derive_health(&f);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].severity, HealthSeverity::Error);
        assert_eq!(items[0].fix, Some(HealthFix::FixWakeTimers));
    }

    #[test]
    fn a_bad_last_take_is_a_warning_without_a_button() {
        for bad in [
            TakeOutcome::Failed,
            TakeOutcome::Silent,
            TakeOutcome::Missed,
            TakeOutcome::TestFail,
        ] {
            let f = HealthFacts {
                last_take: Some(bad),
                ..healthy()
            };
            let items = derive_health(&f);
            assert_eq!(items.len(), 1, "{bad:?}");
            assert_eq!(items[0].code, HealthCode::LastTakeBad);
            assert_eq!(items[0].fix, None);
        }
        for fine in [
            TakeOutcome::Started,
            TakeOutcome::Retried,
            TakeOutcome::FallbackMic,
            TakeOutcome::TestOk,
        ] {
            let f = HealthFacts {
                last_take: Some(fine),
                ..healthy()
            };
            assert!(derive_health(&f).is_empty(), "{fine:?}");
        }
    }

    #[test]
    fn wake_fact_reads_the_registration_against_the_next_take() {
        let at = Some(dt(11, 0, 0));
        assert_eq!(
            wake_fact(false, true, Some(false), None, at),
            WakeFact::NotApplicable
        );
        assert_eq!(
            wake_fact(true, false, Some(false), None, at),
            WakeFact::NotApplicable
        );
        assert_eq!(wake_fact(true, true, None, None, at), WakeFact::Unknown);
        assert_eq!(
            wake_fact(true, true, Some(false), None, at),
            WakeFact::NotArmed
        );
        assert_eq!(wake_fact(true, true, Some(true), None, at), WakeFact::Armed);
        assert_eq!(
            wake_fact(true, true, Some(true), Some(dt(10, 0, 0)), at),
            WakeFact::Expiring
        );
        assert_eq!(
            wake_fact(true, true, Some(true), Some(dt(12, 0, 0)), at),
            WakeFact::Armed
        );
    }

    #[test]
    fn the_start_outcome_names_the_most_notable_thing_that_happened() {
        assert_eq!(outcome_for_start(1, false), TakeOutcome::Started);
        assert_eq!(outcome_for_start(2, false), TakeOutcome::Retried);
        assert_eq!(outcome_for_start(3, false), TakeOutcome::Retried);
        assert_eq!(outcome_for_start(3, true), TakeOutcome::FallbackMic);
    }

    #[test]
    fn outcome_tags_round_trip_and_unknown_tags_are_skipped() {
        for o in [
            TakeOutcome::Started,
            TakeOutcome::Retried,
            TakeOutcome::FallbackMic,
            TakeOutcome::Silent,
            TakeOutcome::Failed,
            TakeOutcome::Missed,
            TakeOutcome::TestOk,
            TakeOutcome::TestFail,
        ] {
            assert_eq!(TakeOutcome::parse(o.as_str()), Some(o));
            // The stored tag IS the serde form the renderer reads.
            assert_eq!(
                serde_json::to_string(&o).unwrap(),
                format!("\"{}\"", o.as_str())
            );
        }
        assert_eq!(TakeOutcome::parse("from_the_future"), None);
    }

    #[test]
    fn the_log_keeps_only_the_newest_twenty() {
        let list: Vec<u32> = (0..35).collect(); // newest first
        let kept = cap_log(list, TAKE_LOG_MAX);
        assert_eq!(kept.len(), 20);
        assert_eq!(kept.first(), Some(&0));
        assert_eq!(kept.last(), Some(&19));
        assert_eq!(cap_log(vec![1, 2], TAKE_LOG_MAX), vec![1, 2]);
    }

    #[test]
    fn a_process_that_started_after_the_due_time_means_the_app_was_closed() {
        // Due at t, this process booted 20 min later, the old pulse is an hour old.
        let due = 100_000_000;
        assert_eq!(
            infer_missed_reason(due, due + 1_200_000, Some(due - 3_600_000)),
            MissedReason::AppClosed
        );
        // No previous run at all — a first launch — is the same reading.
        assert_eq!(
            infer_missed_reason(due, due + 1_200_000, None),
            MissedReason::AppClosed
        );
    }

    #[test]
    fn a_process_that_was_up_at_the_due_time_means_the_machine_slept() {
        assert_eq!(
            infer_missed_reason(1000, 500, Some(400)),
            MissedReason::Asleep
        );
        assert_eq!(infer_missed_reason(1000, 1000, None), MissedReason::Asleep);
    }

    #[test]
    fn a_pulse_right_at_the_due_time_followed_by_a_restart_is_not_blamed_on_the_user() {
        // The old process was pulsing a minute before the due time and this one
        // began later: a crash, not a closed app.
        let due = 10_000_000;
        assert_eq!(
            infer_missed_reason(due, due + 600_000, Some(due - 60_000)),
            MissedReason::Unknown
        );
        assert_eq!(MissedReason::Unknown.code(), None);
        assert_eq!(MissedReason::AppClosed.code(), Some("app_closed"));
        assert_eq!(MissedReason::Asleep.code(), Some("asleep"));
    }

    #[test]
    fn a_test_plan_runs_two_minutes_out_for_one_minute() {
        let p = TestPlan::new(dt(11, 0, 0));
        assert_eq!(p.start_at, dt(11, 2, 0));
        assert_eq!(p.stop_at, dt(11, 3, 0));
        assert_eq!(
            p.pending(),
            vec![
                (TestStep::Start, dt(11, 2, 0)),
                (TestStep::Stop, dt(11, 3, 0))
            ]
        );
        let started = TestPlan { started: true, ..p };
        assert_eq!(started.pending(), vec![(TestStep::Stop, dt(11, 3, 0))]);
    }

    #[test]
    fn a_test_is_refused_while_recording_or_near_a_real_take_or_twice() {
        assert_eq!(test_allowed(false, false, None), Ok(()));
        assert_eq!(test_allowed(false, false, Some(60)), Ok(()));
        assert_eq!(test_allowed(true, false, None), Err(TestRefusal::Recording));
        assert_eq!(
            test_allowed(false, true, None),
            Err(TestRefusal::AlreadyPlanned)
        );
        // 3 min of test window + 10 min clearance.
        assert_eq!(
            test_allowed(false, false, Some(12)),
            Err(TestRefusal::TakeNear)
        );
        assert_eq!(test_allowed(false, false, Some(13)), Ok(()));
    }

    #[test]
    fn the_receipt_is_green_only_for_a_started_take_with_proven_sound() {
        assert_eq!(
            test_verdict(true, Some(SilenceVerdict::Fine)),
            (true, TestSound::Ok)
        );
        assert_eq!(
            test_verdict(true, Some(SilenceVerdict::NoSound)),
            (false, TestSound::Silent)
        );
        assert_eq!(
            test_verdict(true, Some(SilenceVerdict::NotGrowing)),
            (false, TestSound::NotGrowing)
        );
        assert_eq!(test_verdict(true, None), (false, TestSound::Unknown));
        assert_eq!(
            test_verdict(true, Some(SilenceVerdict::NotRunning)),
            (false, TestSound::Unknown)
        );
        assert_eq!(
            test_verdict(false, Some(SilenceVerdict::Fine)),
            (false, TestSound::Ok),
            "a take that never started is never green"
        );
    }
}
