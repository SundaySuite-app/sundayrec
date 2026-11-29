//! The pure decisions behind «planleggeren du kan stole på» (planlegger-tillit
//! fase A) — everything here is clock-free and OS-free, so the supervisor's
//! impure shell (`src-tauri/src/scheduler`, `plan_health`, `wake`) can stay thin
//! and the rules can carry the tests.
//!
//! One file for the small rules that would otherwise each be an inline `if`
//! somewhere in a 2 800-line supervisor, where an inline `if` is exactly where a
//! rule drifts out of step with what a test claims:
//!
//! * A2 [`autostart_action`] — does the login item have to be read back/repaired?
//! * A4 [`wake_jump_detected`], [`next_sleep_cap_ms`] — notice a sleep/resume,
//!   and sleep short when a start is close.
//! * A6 [`watchdog_verdict`] — is the supervisor hanging while a start is near?
//! * A7 [`retry_decision`] — try a failed scheduled start again, and fall back
//!   to the system default mic on the last attempt.
//! * A8 [`silence_verdict`] — is the recording that «runs» actually capturing?

use serde::{Deserialize, Serialize};

use crate::lang::Lang;

// ─────────────────────────────────────────────────────────────────────────────
//   A2 — the login item
// ─────────────────────────────────────────────────────────────────────────────

/// What the shell found when it read the autostart registration back.
/// Stored where the plan-health status (fase B) reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AutostartState {
    /// Not read yet in this process.
    #[default]
    Unchecked,
    /// No active slot — the app does not need to start with the machine.
    NotNeeded,
    /// Slots exist and the OS login item is registered.
    Registered,
    /// Slots exist but the login item is NOT registered (and the setting does not
    /// ask for it, or the repair did not take): the machine will not bring the
    /// app back after a reboot.
    Missing,
    /// `launch_at_login` was on but the item was gone; re-enabling it worked.
    Repaired,
    /// The reading itself failed — the answer is unknown, not «fine».
    Unknown,
}

/// What the shell must do after reading the registration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutostartAction {
    /// Nothing to check (no active slots).
    NotNeeded,
    /// Registered — record it, done.
    Registered,
    /// The setting says «on» but the OS item is gone: enable it, ONCE.
    TryEnable,
    /// Not registered, and the volunteer has not asked for it: record it as a
    /// problem for the plan health, do not silently change their login items.
    Missing,
    /// The read failed: record «unknown», do not claim either way.
    Unknown,
}

/// THE rule. `registered` is `autostart().is_enabled()`'s answer (`None` = the
/// call errored).
pub fn autostart_action(
    has_active_slots: bool,
    launch_at_login: bool,
    registered: Option<bool>,
) -> AutostartAction {
    if !has_active_slots {
        return AutostartAction::NotNeeded;
    }
    match registered {
        Some(true) => AutostartAction::Registered,
        Some(false) if launch_at_login => AutostartAction::TryEnable,
        Some(false) => AutostartAction::Missing,
        None => AutostartAction::Unknown,
    }
}

// ─────────────────────────────────────────────────────────────────────────────
//   A4 — noticing a sleep/resume, and sleeping short near a start
// ─────────────────────────────────────────────────────────────────────────────

/// The wall clock must have run this far ahead of the monotonic clock before a
/// tick counts as «the machine slept (or the clock jumped)». Bigger than any
/// scheduling jitter, far smaller than the shortest nap that can swallow a start.
pub const WAKE_JUMP_THRESHOLD_MS: i64 = 15_000;

/// How often the wake detector samples. Cheap (two clock reads), and the resume
/// is noticed within one period of the machine coming back.
pub const WAKE_POLL_MS: u64 = 5_000;

/// A tick of the wake detector: `wall_delta_ms` is how much the WALL clock
/// advanced since the last tick, `mono_delta_ms` how much the MONOTONIC clock
/// did. On macOS (`mach_absolute_time` pauses in sleep for `Instant`) and
/// Windows alike a sleep makes wall ≫ monotonic; a manual clock change does too,
/// and is just as worth a re-check of the plan.
pub fn wake_jump_detected(wall_delta_ms: i64, mono_delta_ms: i64) -> bool {
    wall_delta_ms.saturating_sub(mono_delta_ms) > WAKE_JUMP_THRESHOLD_MS
}

/// When the next event is closer than this, the supervisor sleeps in short
/// steps ([`NEAR_SLEEP_CAP_MS`]) instead of up to five minutes.
pub const NEAR_EVENT_MS: u64 = 15 * 60_000;

/// The sleep cap near an event: a machine that resumes and falls asleep again
/// within 2 minutes (Windows' unattended-sleep timeout) cannot be caught by a
/// five-minute timer, but it can by a 20 s one.
pub const NEAR_SLEEP_CAP_MS: u64 = 20_000;

/// The supervisor's sleep for a wait of `wait_ms`: the ordinary cap far from an
/// event, [`NEAR_SLEEP_CAP_MS`] inside [`NEAR_EVENT_MS`].
pub fn next_sleep_cap_ms(wait_ms: u64) -> u64 {
    if wait_ms < NEAR_EVENT_MS {
        wait_ms.min(NEAR_SLEEP_CAP_MS)
    } else {
        crate::schedule::capped_supervisor_sleep_ms(wait_ms)
    }
}

/// A resume that finds a start closer than this takes the keep-awake block at
/// once — before the next pass — so the machine cannot doze off again.
pub const RESUME_KEEP_AWAKE_MS: u64 = 30 * 60_000;

/// Whether a resume must take keep-awake immediately: a start within
/// [`RESUME_KEEP_AWAKE_MS`] (or already overdue, `ms_to_next` ≤ 0).
pub fn resume_needs_keep_awake(ms_to_next: Option<i64>) -> bool {
    ms_to_next.is_some_and(|ms| ms < RESUME_KEEP_AWAKE_MS as i64)
}

// ─────────────────────────────────────────────────────────────────────────────
//   A6 — the watchdog
// ─────────────────────────────────────────────────────────────────────────────

/// No supervisor heartbeat for this long, while a start is near, is a hang.
pub const HEARTBEAT_STALE_MS: u64 = 2 * 60_000;

/// «A start is near» for the watchdog: within this, or already overdue.
pub const WATCHDOG_NEAR_MS: i64 = 10 * 60_000;

/// What the watchdog does on a pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchdogVerdict {
    /// Healthy, or nothing near enough to matter.
    Fine,
    /// Hung with a start near: tell the volunteer and restart the supervisor.
    Hung,
}

/// `since_heartbeat_ms`: age of the supervisor's last heartbeat.
/// `ms_to_next`: milliseconds to the next scheduled start (negative = overdue
/// but not yet handled), `None` = no plan.
pub fn watchdog_verdict(since_heartbeat_ms: u64, ms_to_next: Option<i64>) -> WatchdogVerdict {
    let near = ms_to_next.is_some_and(|ms| ms <= WATCHDOG_NEAR_MS);
    if near && since_heartbeat_ms >= HEARTBEAT_STALE_MS {
        WatchdogVerdict::Hung
    } else {
        WatchdogVerdict::Fine
    }
}

// ─────────────────────────────────────────────────────────────────────────────
//   A7 — retry before giving up
// ─────────────────────────────────────────────────────────────────────────────

/// How many times a scheduled start is attempted in all.
pub const START_ATTEMPTS: u32 = 3;

/// The pause between two attempts.
pub const START_RETRY_GAP_MS: u64 = 20_000;

/// Why an attempt failed, as far as the retry rule cares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartFailure {
    /// The OS refused microphone access. Retrying cannot change that — the
    /// volunteer has to, and must hear it NOW, not after a minute of pretending.
    PermissionDenied,
    /// The configured input device is not there (unplugged, renamed).
    DeviceMissing,
    /// Anything else — transient until proven otherwise.
    Other,
}

/// Which device the next attempt opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttemptDevice {
    /// The configured one.
    Configured,
    /// The system default input (last-resort fallback for a missing device).
    SystemDefault,
}

/// The verdict after attempt number `attempt` (1-based) failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetryDecision {
    /// Wait [`START_RETRY_GAP_MS`], then try again on `device`.
    Retry { device: AttemptDevice },
    /// Give up: dispatch the failure.
    GiveUp,
    /// Give up at once, no further attempts (a permanent cause).
    GiveUpNow,
}

/// THE retry rule. `device_missing_seen` is true if ANY attempt so far found the
/// configured device missing (the fallback triggers on the LAST attempt only, so
/// a device that merely enumerates slowly gets two chances to come back first).
pub fn retry_decision(
    attempt: u32,
    failure: StartFailure,
    device_missing_seen: bool,
) -> RetryDecision {
    if failure == StartFailure::PermissionDenied {
        return RetryDecision::GiveUpNow;
    }
    if attempt >= START_ATTEMPTS {
        return RetryDecision::GiveUp;
    }
    let next_is_last = attempt + 1 == START_ATTEMPTS;
    let device = if next_is_last && (device_missing_seen || failure == StartFailure::DeviceMissing)
    {
        AttemptDevice::SystemDefault
    } else {
        AttemptDevice::Configured
    };
    RetryDecision::Retry { device }
}

/// «tar opp fra standardmikrofon fordi <navn> manglet» — said when the last
/// attempt used the system default. Failure-class: ignores the notify toggles.
pub fn fallback_notice(name: &str, lang: Lang) -> String {
    match lang {
        Lang::No => format!("SundayRec tar opp fra standardmikrofon fordi «{name}» manglet."),
        Lang::En => format!(
            "SundayRec is recording from the default microphone because «{name}» was missing."
        ),
    }
}

// ─────────────────────────────────────────────────────────────────────────────
//   A8 — is the recording that «runs» actually recording?
// ─────────────────────────────────────────────────────────────────────────────

/// How long after a scheduled start the sound check looks.
pub const SILENCE_CHECK_AFTER_MS: u64 = 60_000;

/// A peak at or below this (linear, 0..=1; ≈ −70 dBFS) is «flat»: a live mixer
/// feed at silence still wobbles above it, a dead input sits at exactly zero.
pub const FLAT_PEAK_THRESHOLD: f32 = 0.000_3;

/// What the 60 s check concluded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SilenceVerdict {
    /// The file grew and the level moved: fine.
    Fine,
    /// The recorder is running but the audio has been flat the whole minute.
    NoSound,
    /// The file did not grow either — the capture itself is stuck (the engine's
    /// own stall handling owns that case; we say it too, loudly).
    NotGrowing,
    /// The session ended before the check — nothing to say.
    NotRunning,
}

/// `still_recording`: the SAME session is still active. `bytes_then`/`bytes_now`:
/// the output file's size at the start and at the check. `peak_max`: the highest
/// peak seen over the minute (linear).
pub fn silence_verdict(
    still_recording: bool,
    bytes_then: u64,
    bytes_now: u64,
    peak_max: f32,
) -> SilenceVerdict {
    if !still_recording {
        return SilenceVerdict::NotRunning;
    }
    if bytes_now <= bytes_then {
        return SilenceVerdict::NotGrowing;
    }
    if peak_max <= FLAT_PEAK_THRESHOLD {
        return SilenceVerdict::NoSound;
    }
    SilenceVerdict::Fine
}

/// The notification for a non-`Fine` verdict, `None` when there is nothing to say.
pub fn silence_notice(verdict: SilenceVerdict, lang: Lang) -> Option<String> {
    match (verdict, lang) {
        (SilenceVerdict::NoSound, Lang::No) => {
            Some("Opptaket går, men det kommer ikke lyd. Sjekk mikseren og kabelen.".into())
        }
        (SilenceVerdict::NoSound, Lang::En) => Some(
            "The recording is running, but no sound is coming in. Check the mixer and cable."
                .into(),
        ),
        (SilenceVerdict::NotGrowing, Lang::No) => {
            Some("Opptaket går, men filen vokser ikke. Sjekk lydkilden.".into())
        }
        (SilenceVerdict::NotGrowing, Lang::En) => Some(
            "The recording is running, but the file is not growing. Check the audio source.".into(),
        ),
        (SilenceVerdict::Fine | SilenceVerdict::NotRunning, _) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn autostart_is_only_checked_when_a_plan_exists() {
        assert_eq!(
            autostart_action(false, true, Some(false)),
            AutostartAction::NotNeeded
        );
        assert_eq!(
            autostart_action(true, false, Some(true)),
            AutostartAction::Registered
        );
        assert_eq!(
            autostart_action(true, true, Some(true)),
            AutostartAction::Registered
        );
    }

    #[test]
    fn a_missing_login_item_is_repaired_only_when_the_setting_asks_for_it() {
        assert_eq!(
            autostart_action(true, true, Some(false)),
            AutostartAction::TryEnable
        );
        assert_eq!(
            autostart_action(true, false, Some(false)),
            AutostartAction::Missing
        );
        assert_eq!(autostart_action(true, true, None), AutostartAction::Unknown);
    }

    #[test]
    fn the_wake_detector_ignores_jitter_and_catches_a_sleep() {
        assert!(!wake_jump_detected(5_020, 5_000));
        assert!(!wake_jump_detected(5_000, 5_000));
        assert!(
            !wake_jump_detected(20_000, 5_000),
            "15 s exactly is not past the threshold"
        );
        assert!(wake_jump_detected(20_001, 5_000));
        // Hours asleep.
        assert!(wake_jump_detected(3 * 3_600_000, 5_000));
        // The clock moved BACK: not a wake.
        assert!(!wake_jump_detected(-60_000, 5_000));
    }

    #[test]
    fn the_sleep_cap_drops_to_twenty_seconds_near_an_event() {
        assert_eq!(next_sleep_cap_ms(3 * 3_600_000), 300_000);
        assert_eq!(
            next_sleep_cap_ms(NEAR_EVENT_MS),
            300_000,
            "15 min exactly is not near"
        );
        assert_eq!(next_sleep_cap_ms(NEAR_EVENT_MS - 1), 20_000);
        assert_eq!(
            next_sleep_cap_ms(5_000),
            5_000,
            "never sleeps past the event"
        );
        assert_eq!(next_sleep_cap_ms(0), 0);
    }

    #[test]
    fn a_resume_near_a_start_takes_keep_awake_at_once() {
        assert!(resume_needs_keep_awake(Some(10 * 60_000)));
        assert!(resume_needs_keep_awake(Some(-5_000)), "overdue counts");
        assert!(!resume_needs_keep_awake(Some(31 * 60_000)));
        assert!(!resume_needs_keep_awake(None));
    }

    #[test]
    fn the_watchdog_needs_both_a_stale_heartbeat_and_a_near_start() {
        let stale = HEARTBEAT_STALE_MS;
        assert_eq!(
            watchdog_verdict(stale, Some(5 * 60_000)),
            WatchdogVerdict::Hung
        );
        assert_eq!(
            watchdog_verdict(stale, Some(-60_000)),
            WatchdogVerdict::Hung,
            "overdue"
        );
        assert_eq!(
            watchdog_verdict(stale - 1, Some(5 * 60_000)),
            WatchdogVerdict::Fine
        );
        assert_eq!(
            watchdog_verdict(stale, Some(3 * 3_600_000)),
            WatchdogVerdict::Fine,
            "start far off"
        );
        assert_eq!(
            watchdog_verdict(stale, None),
            WatchdogVerdict::Fine,
            "no plan"
        );
    }

    #[test]
    fn a_failed_start_is_tried_three_times_in_all() {
        assert_eq!(
            retry_decision(1, StartFailure::Other, false),
            RetryDecision::Retry {
                device: AttemptDevice::Configured
            }
        );
        assert_eq!(
            retry_decision(2, StartFailure::Other, false),
            RetryDecision::Retry {
                device: AttemptDevice::Configured
            }
        );
        assert_eq!(
            retry_decision(3, StartFailure::Other, false),
            RetryDecision::GiveUp
        );
    }

    #[test]
    fn a_missing_device_falls_back_to_the_default_on_the_last_attempt_only() {
        assert_eq!(
            retry_decision(1, StartFailure::DeviceMissing, true),
            RetryDecision::Retry {
                device: AttemptDevice::Configured
            },
            "the second attempt still wants the real device — it may just be slow"
        );
        assert_eq!(
            retry_decision(2, StartFailure::DeviceMissing, true),
            RetryDecision::Retry {
                device: AttemptDevice::SystemDefault
            }
        );
        // …also when the missing device was seen earlier and this failure is something else.
        assert_eq!(
            retry_decision(2, StartFailure::Other, true),
            RetryDecision::Retry {
                device: AttemptDevice::SystemDefault
            }
        );
        assert_eq!(
            retry_decision(3, StartFailure::DeviceMissing, true),
            RetryDecision::GiveUp
        );
        assert_eq!(
            retry_decision(2, StartFailure::Other, false),
            RetryDecision::Retry {
                device: AttemptDevice::Configured
            }
        );
    }

    #[test]
    fn a_denied_microphone_is_never_retried() {
        for attempt in 1..=3 {
            assert_eq!(
                retry_decision(attempt, StartFailure::PermissionDenied, false),
                RetryDecision::GiveUpNow
            );
        }
    }

    #[test]
    fn the_fallback_notice_names_the_missing_device() {
        let no = fallback_notice("Behringer X32", Lang::No);
        assert!(
            no.contains("standardmikrofon") && no.contains("Behringer X32"),
            "{no}"
        );
        assert!(fallback_notice("X32", Lang::En).contains("default microphone"));
    }

    #[test]
    fn a_flat_but_growing_recording_is_reported_as_silent() {
        assert_eq!(
            silence_verdict(true, 1_000, 900_000, 0.0),
            SilenceVerdict::NoSound
        );
        assert_eq!(
            silence_verdict(true, 1_000, 900_000, FLAT_PEAK_THRESHOLD),
            SilenceVerdict::NoSound
        );
        assert_eq!(
            silence_verdict(true, 1_000, 900_000, 0.05),
            SilenceVerdict::Fine
        );
    }

    #[test]
    fn a_file_that_does_not_grow_is_reported_before_the_level_is_even_looked_at() {
        assert_eq!(
            silence_verdict(true, 5_000, 5_000, 0.5),
            SilenceVerdict::NotGrowing
        );
    }

    #[test]
    fn an_ended_session_says_nothing() {
        assert_eq!(
            silence_verdict(false, 0, 0, 0.0),
            SilenceVerdict::NotRunning
        );
        assert_eq!(silence_notice(SilenceVerdict::NotRunning, Lang::No), None);
        assert_eq!(silence_notice(SilenceVerdict::Fine, Lang::En), None);
    }

    #[test]
    fn the_silence_notice_uses_the_agreed_sentence() {
        let s = silence_notice(SilenceVerdict::NoSound, Lang::No).unwrap();
        assert!(
            s.starts_with("Opptaket går, men det kommer ikke lyd"),
            "{s}"
        );
        assert!(
            silence_notice(SilenceVerdict::NoSound, Lang::En)
                .unwrap()
                .contains("no sound")
        );
        assert!(silence_notice(SilenceVerdict::NotGrowing, Lang::No).is_some());
    }
}
