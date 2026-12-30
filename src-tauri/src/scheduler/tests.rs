#![cfg(test)]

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
    let covered = covered_windows_local(crate::recorder::recovery::pending_windows_in(dir.path()));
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
    let covered = covered_windows_local(crate::recorder::recovery::pending_windows_in(dir.path()));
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
    let covered = covered_windows_local(crate::recorder::recovery::pending_windows_in(dir.path()));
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
    use sundayrec_core::plan_guard::{AttemptDevice, RetryDecision, StartFailure, retry_decision};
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
