//! What the volunteer is told, and when.

use super::*;

/// Fire a native OS notification. Now a one-line delegation to
/// [`crate::notify::native`]: the helper used to be private here, which is part
/// of why the recorder's failures never produced one — there was nothing shared
/// to call. The reminder + preflight call sites below are unchanged.
pub(super) fn notify_user(app: &AppHandle, title: &str, body: &str) {
    crate::notify::native(app, title, body);
}

/// The scheduler's notification classes, for [`should_notify`]. Only the two
/// SUCCESS notices are operator-silenceable; everything else is a problem
/// report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SchedulerNotice {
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
pub(super) fn should_notify(notice: SchedulerNotice, settings: &Settings) -> bool {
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
pub(super) fn stopped_notice_due(was_active: bool, settings: &Settings) -> bool {
    was_active && should_notify(SchedulerNotice::StoppedScheduled, settings)
}

/// The wake-failure kinds already told to the operator in this process.
static WAKE_NOTICES: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

/// `true` the first time `key` is seen in this process — the once-per-launch
/// gate for [`AlertText::WakeNotArmed`]. The supervisor re-runs on every
/// settings change and timer, and a permission problem does not go away
/// between passes.
pub(super) fn first_wake_notice(key: &'static str) -> bool {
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
pub(super) fn dispatch_scheduler_failure(app: &AppHandle, code: &str, message: String) {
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
