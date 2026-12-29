//! B3 — «Test planen»: a one-minute take, planned two minutes ahead, that runs
//! through the REAL path (the supervisor's own queue, [`start_scheduled`] with
//! its retries, the sound probe, the scheduled stop) and ends in a receipt.
//!
//! ## Where the test lives
//!
//! In memory, in [`TEST_RUN`] — never in the volunteer's slots, so it can not
//! survive a restart, show up in the week or move a real recording. The
//! supervisor merges [`pending_events`] into the events it enumerates
//! (`TriggerKind::Test`), and [`super::fire`] hands the two events to
//! [`fire_start`] and [`complete`].
//!
//! ## What it must never do
//!
//! Adopt or interrupt a running recording (the start refuses when anything is
//! active), send the «started» / «stopped» comfort notices, or count as a real
//! scheduled start in the telemetry. Its file is named with
//! [`TEST_FILE_MARKER`] and is deleted — file, sidecars and history row — as soon
//! as the engine reports it finished; the clean-up refuses any file without the
//! marker in its name.

use super::*;

use sundayrec_core::plan_guard::SilenceVerdict;
use sundayrec_core::plan_report::{
    TEST_FILE_MARKER, TestPlan, TestRefusal, TestSound, TestStep, test_allowed, test_verdict,
};

/// Event channel: the test finished; the payload is a [`TestReceipt`].
pub const TEST_RECEIPT_EVENT: &str = "plan://test-receipt";

/// How long the clean-up waits for the engine to report the test file finished
/// (finalisation of a video take can take minutes) before it stops listening.
const CLEANUP_WINDOW: StdDuration = StdDuration::from_secs(15 * 60);

/// What the test did, for the receipt.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "TestReceipt.ts")]
#[serde(rename_all = "camelCase")]
pub struct TestReceipt {
    /// Green: the take started AND the sound check passed.
    pub ok: bool,
    /// Local `HH:MM:SS` the recording started; `None` when it never did.
    pub started_at: Option<String>,
    /// How long it actually recorded.
    pub seconds: u32,
    pub sound: TestSound,
    /// The start error, when the take never started.
    pub detail: Option<String>,
}

#[derive(Debug, Clone)]
struct TestRun {
    plan: TestPlan,
    started_ms: Option<i64>,
    start_error: Option<String>,
    sound: Option<SilenceVerdict>,
}

static TEST_RUN: Mutex<Option<TestRun>> = Mutex::new(None);

/// When the pending test starts (also while it runs — the sheet shows it).
pub(super) fn start_at() -> Option<NaiveDateTime> {
    lock_recover(&TEST_RUN).as_ref().map(|r| r.plan.start_at)
}

/// The test's remaining steps as events, for the supervisor's queue.
pub(super) fn pending_events() -> Vec<ScheduledEvent> {
    lock_recover(&TEST_RUN)
        .as_ref()
        .map(|r| {
            r.plan
                .pending()
                .into_iter()
                .map(|(step, at)| ScheduledEvent {
                    at,
                    kind: match step {
                        TestStep::Start => ScheduledEventKind::Start,
                        TestStep::Stop => ScheduledEventKind::Stop,
                    },
                    source: TriggerKind::Test,
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Plan the test now. Refused while recording, while a real take is near, or
/// when one is already planned.
pub(super) fn start(
    app: &AppHandle,
    engine: &SchedulerEngine,
    settings: &Settings,
) -> Result<NaiveDateTime, TestRefusal> {
    let recording = app.state::<RecorderEngine>().current_state().is_active();
    let now = Local::now().naive_local();
    let next_real = upcoming_events(
        settings.active_slots(),
        now,
        settings.reminder_minutes,
        HORIZON_DAYS,
    )
    .first()
    .map(|e| (e.at - now).num_minutes());
    let mut run = lock_recover(&TEST_RUN);
    test_allowed(recording, run.is_some(), next_real)?;
    let plan = TestPlan::new(now);
    *run = Some(TestRun {
        plan,
        started_ms: None,
        start_error: None,
        sound: None,
    });
    drop(run);
    engine.reschedule();
    notify_health_changed(app);
    Ok(plan.start_at)
}

/// Drop a test that has not started yet.
pub(super) fn cancel(engine: &SchedulerEngine) -> bool {
    let mut run = lock_recover(&TEST_RUN);
    if run.as_ref().is_some_and(|r| !r.plan.started) {
        *run = None;
        drop(run);
        engine.reschedule();
        true
    } else {
        false
    }
}

/// The sound check's verdict arrives here.
pub(super) fn note_sound(verdict: SilenceVerdict) {
    if let Some(r) = lock_recover(&TEST_RUN).as_mut() {
        r.sound = Some(verdict);
    }
}

fn mark_started() {
    if let Some(r) = lock_recover(&TEST_RUN).as_mut() {
        r.plan.started = true;
    }
}

fn mark_recording(started_ms: i64) {
    if let Some(r) = lock_recover(&TEST_RUN).as_mut() {
        r.started_ms = Some(started_ms);
    }
}

/// The test's Start fired: start through the real, retrying path.
pub(super) async fn fire_start(
    app: &AppHandle,
    pool: &SqlitePool,
    settings: &Settings,
    engine: &RecorderEngine,
) {
    mark_started();
    // Something began recording in the two minutes since the button: it is not
    // ours to adopt or to stop.
    if engine.current_state().is_active() {
        fail(app, "busy").await;
        return;
    }
    match start_scheduled(app, engine, pool, settings, TriggerKind::Test).await {
        StartOutcome::Started { .. } | StartOutcome::KeptSlow => {
            claim_session(engine, TriggerKind::Test);
            let started_ms = crate::util::now_ms();
            mark_recording(started_ms);
            spawn_sound_check(app, lang_of(settings), SoundCheck::Test);
            // The clean-up deletes ONLY what this record describes — written
            // before anything can be left behind, so a quit or crash mid-test
            // still lets the next launch tell which file was the test's.
            let record = TestTakeRecord::new(started_ms);
            remember_take(pool, &record).await;
            arm_cleanup(app, record);
        }
        StartOutcome::Preempted => fail(app, "busy").await,
        StartOutcome::Failed(info) => fail(app, &info.detail()).await,
    }
}

/// The start did not work: the receipt is red at once, and the Stop is dropped
/// with the run.
async fn fail(app: &AppHandle, detail: &str) {
    if let Some(r) = lock_recover(&TEST_RUN).as_mut() {
        r.start_error = Some(detail.to_string());
    }
    complete(app).await;
}

/// The receipt, from what the run saw. Pure.
fn receipt_of(run: &TestRun, now_ms: i64) -> TestReceipt {
    let started = run.started_ms.is_some();
    let (ok, sound) = test_verdict(started, run.sound);
    TestReceipt {
        ok,
        started_at: run.started_ms.and_then(clock_of),
        seconds: run
            .started_ms
            .map_or(0, |m| ((now_ms - m).max(0) / 1000) as u32),
        sound,
        detail: run.start_error.clone(),
    }
}

/// `HH:MM:SS` on the local clock.
fn clock_of(ms: i64) -> Option<String> {
    Local
        .timestamp_millis_opt(ms)
        .single()
        .map(|dt| dt.format("%H:%M:%S").to_string())
}

/// End the run: emit the receipt, write the take log line, forget the test.
pub(super) async fn complete(app: &AppHandle) {
    let Some(run) = lock_recover(&TEST_RUN).take() else {
        return;
    };
    let receipt = receipt_of(&run, crate::util::now_ms());
    tracing::info!(?receipt, "scheduler: the test take is done");
    let _ = app.emit(TEST_RECEIPT_EVENT, &receipt);
    let outcome = if receipt.ok {
        TakeOutcome::TestOk
    } else {
        TakeOutcome::TestFail
    };
    let detail = receipt
        .detail
        .clone()
        .or_else(|| (!receipt.ok).then(|| format!("{:?}", receipt.sound)));
    log_take(app, &fmt_dt(run.plan.start_at), outcome, detail.as_deref()).await;
}

// ─────────────────────────────────────────────────────────────────────────────
//   Clean-up
// ─────────────────────────────────────────────────────────────────────────────

/// The `app_setting` key the running test take is recorded under.
const TAKE_SETTING_KEY: &str = "planTestTake";

/// How far around the test's start a leftover file's modification time may lie
/// and still be the test's: the take lasts a minute and finalises within
/// minutes; this is generous on both sides yet nowhere near «any file with the
/// marker, ever».
const LEFTOVER_MTIME_BEFORE_MS: i64 = 60_000;
const LEFTOVER_MTIME_AFTER_MS: i64 = 3 * 60 * 60_000;

/// What identifies THE test take, written when it starts: the minute it began
/// and the day its file name carries. A file is the test's only when its name
/// has exactly the shape the recorder generates for it
/// (`SundayRec-test_<day>[_N].<ext>`, see [`is_generated_test_name`]) — and, for
/// the leftover sweep, when it was written in the test's own time window. The
/// marker alone is not enough: a file somebody named «SundayRec-test…» is theirs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct TestTakeRecord {
    started_ms: i64,
    /// `YYYY-MM-DD`, local — the date the recorder puts in the file name.
    day: String,
}

impl TestTakeRecord {
    fn new(started_ms: i64) -> Self {
        Self {
            started_ms,
            day: sundayrec_core::filename::local_date_str(Local::now().naive_local()),
        }
    }
}

async fn remember_take(pool: &SqlitePool, record: &TestTakeRecord) {
    if let Ok(json) = serde_json::to_string(record)
        && let Err(e) = crate::db::store::set_setting(pool, TAKE_SETTING_KEY, &json).await
    {
        tracing::warn!("scheduler: could not record the test take for its clean-up: {e}");
    }
}

async fn forget_take(pool: &SqlitePool) {
    if let Err(e) = crate::db::store::delete_setting(pool, TAKE_SETTING_KEY).await {
        tracing::warn!("scheduler: could not clear the test take record: {e}");
    }
}

async fn recorded_take(pool: &SqlitePool) -> Option<TestTakeRecord> {
    let raw = crate::db::store::get_setting(pool, TAKE_SETTING_KEY)
        .await
        .ok()??;
    serde_json::from_str(&raw).ok()
}

/// Is `name` the file (or a sidecar of it) the recorder makes for the test take
/// of `day`: `SundayRec-test_<day>`, an optional `_<n>` (the same-day
/// uniqueness suffix), then the extension. Pure.
fn is_generated_test_name(name: &str, day: &str) -> bool {
    let Some(rest) = name.strip_prefix(&format!("{TEST_FILE_MARKER}_{day}")) else {
        return false;
    };
    let rest = match rest.strip_prefix('_') {
        Some(after) => {
            let digits = after.chars().take_while(char::is_ascii_digit).count();
            if digits == 0 {
                return false;
            }
            &after[digits..]
        }
        None => rest,
    };
    rest.starts_with('.')
}

/// Does `candidate` belong to the take whose main file stem is `stem`? The main
/// file and its sidecars share the stem, and the stem must have the generated
/// shape of the test take of `day`.
fn belongs_to_take(stem: &str, candidate: &str, day: &str) -> bool {
    is_generated_test_name(&format!("{stem}.x"), day)
        && candidate.starts_with(stem)
        && is_generated_test_name(candidate, day)
}

/// Delete the test take once the engine reports it finished.
fn arm_cleanup(app: &AppHandle, record: TestTakeRecord) {
    use crate::recorder::engine::{FINISHED_EVENT, RecordingFinished};
    use tauri::Listener;

    let slot: Arc<Mutex<Option<tauri::EventId>>> = Arc::new(Mutex::new(None));
    let (slot_in, app_in) = (slot.clone(), app.clone());
    let day = record.day.clone();
    let id = app.listen(FINISHED_EVENT, move |ev| {
        let Ok(f) = serde_json::from_str::<RecordingFinished>(ev.payload()) else {
            return;
        };
        let name = std::path::Path::new(&f.file_path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if !is_generated_test_name(&name, &day) {
            return;
        }
        if let Some(id) = lock_recover(&slot_in).take() {
            app_in.unlisten(id);
        }
        let app = app_in.clone();
        let day = day.clone();
        tauri::async_runtime::spawn(async move { delete_take(&app, &f, &day).await });
    });
    *lock_recover(&slot) = Some(id);
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(CLEANUP_WINDOW).await;
        if let Some(id) = lock_recover(&slot).take() {
            app.unlisten(id);
        }
    });
}

/// How long after startup the leftover sweep waits: crash recovery may still
/// be finalising an interrupted take into its file, and a file recovery is
/// writing must not be deleted under it.
const LEFTOVER_SWEEP_DELAY: StdDuration = StdDuration::from_secs(120);

/// The regular files directly in `dir` that are the test take `record` describes:
/// the generated name of its day AND a modification time inside its window. Not
/// recursive: a take's file and its sidecars sit beside each other in the save
/// folder.
fn leftover_test_files(dir: &std::path::Path, record: &TestTakeRecord) -> Vec<std::path::PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter(|e| is_generated_test_name(&e.file_name().to_string_lossy(), &record.day))
        .filter(|e| {
            let mtime_ms = e
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as i64);
            mtime_in_window(mtime_ms, record.started_ms)
        })
        .map(|e| e.path())
        .collect()
}

/// Was a file last written inside the window of a test that began at
/// `started_ms`? An unreadable time is NOT inside. Pure.
fn mtime_in_window(mtime_ms: Option<i64>, started_ms: i64) -> bool {
    mtime_ms.is_some_and(|m| {
        m >= started_ms - LEFTOVER_MTIME_BEFORE_MS && m <= started_ms + LEFTOVER_MTIME_AFTER_MS
    })
}

/// On startup: delete a test take a quit (or crash) left behind — the in-memory
/// listener that deletes it when the engine reports it finished died with the
/// process. Only what the persisted test-take record describes (the generated
/// name of ITS day, written in ITS window) — no record, nothing is deleted. Files
/// and history rows; never while a recording is active, and after a delay (see
/// [`LEFTOVER_SWEEP_DELAY`]).
pub(super) fn spawn_leftover_sweep(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(LEFTOVER_SWEEP_DELAY).await;
        if app.state::<RecorderEngine>().current_state().is_active() {
            return; // a take is running: leave the folder alone, next start asks again
        }
        let Some(db) = app.try_state::<Db>() else {
            return;
        };
        // No record = no test take to clean up. A file named like one is theirs.
        let Some(record) = recorded_take(&db.pool).await else {
            return;
        };
        let Ok(settings) = settings::load(&db.pool).await else {
            return; // the folder is not known: next start asks again
        };
        let Ok(folder) = crate::save_folder::resolve(&app, settings.save_folder.as_deref()) else {
            return;
        };
        let rec = record.clone();
        let found =
            tauri::async_runtime::spawn_blocking(move || leftover_test_files(&folder, &rec))
                .await
                .unwrap_or_default();
        for path in found {
            match std::fs::remove_file(&path) {
                Ok(()) => {
                    tracing::info!("scheduler: deleted a leftover test take file {path:?}");
                    let _ = crate::db::store::delete_recordings_for_paths(
                        &db.pool,
                        &[path.to_string_lossy().into_owned()],
                    )
                    .await;
                }
                Err(e) => tracing::warn!("scheduler: could not delete {path:?}: {e}"),
            }
        }
        forget_take(&db.pool).await;
    });
}

async fn delete_take(app: &AppHandle, f: &crate::recorder::engine::RecordingFinished, day: &str) {
    let path = std::path::PathBuf::from(&f.file_path);
    if let (Some(dir), Some(stem)) = (path.parent(), path.file_stem()) {
        let stem = stem.to_string_lossy().into_owned();
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if belongs_to_take(&stem, &name, day)
                    && let Err(e) = std::fs::remove_file(entry.path())
                {
                    tracing::warn!("scheduler: could not delete the test file {name}: {e}");
                }
            }
        }
    }
    if let Some(db) = app.try_state::<Db>() {
        let removed = match &f.recording_id {
            Some(id) => {
                crate::db::store::delete_recordings_by_ids(&db.pool, std::slice::from_ref(id)).await
            }
            None => {
                crate::db::store::delete_recordings_for_paths(
                    &db.pool,
                    std::slice::from_ref(&f.file_path),
                )
                .await
            }
        };
        if let Err(e) = removed {
            tracing::warn!("scheduler: could not remove the test take's history row: {e}");
        }
        forget_take(&db.pool).await;
    }
    tracing::info!("scheduler: the test take was deleted");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_leftover_sweep_finds_only_the_recorded_take_in_its_window() {
        let dir = tempfile::tempdir().unwrap();
        let mk = |rel: &str| {
            let p = dir.path().join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, b"x").unwrap();
            p
        };
        let day = "2026-06-07";
        let take = mk(&format!("{TEST_FILE_MARKER}_{day}.mp3"));
        let sidecar = mk(&format!("{TEST_FILE_MARKER}_{day}.audio.wav"));
        let unique = mk(&format!("{TEST_FILE_MARKER}_{day}_2.mp3"));
        // Not the test's, however much they look like it.
        let lookalike = mk("SundayRec-testopptak.mp3");
        let manual_other_day = mk(&format!("{TEST_FILE_MARKER}_2026-06-01.mp3"));
        let _real = mk(&format!("Gudstjeneste_{day}.mp3"));
        let _nested = mk(&format!("sub/{TEST_FILE_MARKER}_{day}.mp3"));
        // A directory with the marker in its name is not a file.
        std::fs::create_dir_all(dir.path().join(format!("{TEST_FILE_MARKER}-dir"))).unwrap();
        // Files were just written: a record that began a minute ago owns them…
        let now_ms = crate::util::now_ms();
        let record = TestTakeRecord {
            started_ms: now_ms - 60_000,
            day: day.to_string(),
        };
        let mut found = leftover_test_files(dir.path(), &record);
        found.sort();
        let mut want = vec![take.clone(), sidecar, unique];
        want.sort();
        assert_eq!(found, want);
        assert!(!found.contains(&lookalike));
        assert!(!found.contains(&manual_other_day));
        // …a test from two days ago does not own a file written now (a manual
        // take given the same name on the same day later).
        let old = TestTakeRecord {
            started_ms: now_ms - 2 * 24 * 60 * 60_000,
            day: day.to_string(),
        };
        assert!(leftover_test_files(dir.path(), &old).is_empty());
        assert!(leftover_test_files(&dir.path().join("nope"), &record).is_empty());
    }

    #[test]
    fn the_name_must_have_the_exact_generated_shape() {
        let day = "2026-11-29";
        assert!(is_generated_test_name("SundayRec-test_2026-11-29.mp3", day));
        assert!(is_generated_test_name(
            "SundayRec-test_2026-11-29_2.mp3",
            day
        ));
        assert!(is_generated_test_name(
            "SundayRec-test_2026-11-29.audio.wav",
            day
        ));
        // The two named in the review: both survive.
        assert!(!is_generated_test_name("SundayRec-testopptak.mp3", day));
        assert!(!is_generated_test_name("SundayRec-test.mp3", day));
        // Other days, other names, a suffix that is not a number.
        assert!(!is_generated_test_name(
            "SundayRec-test_2026-11-28.mp3",
            day
        ));
        assert!(!is_generated_test_name(
            "SundayRec-test_2026-11-29_x.mp3",
            day
        ));
        assert!(!is_generated_test_name(
            "My SundayRec-test_2026-11-29.mp3",
            day
        ));
        assert!(!is_generated_test_name("SundayRec-test_2026-11-29", day));
    }

    #[test]
    fn the_window_is_around_the_tests_own_start() {
        let start = 1_000_000_000_000_i64;
        assert!(mtime_in_window(Some(start), start));
        assert!(mtime_in_window(Some(start + 10 * 60_000), start));
        assert!(!mtime_in_window(Some(start + 4 * 60 * 60_000), start));
        assert!(!mtime_in_window(Some(start - 5 * 60_000), start));
        assert!(!mtime_in_window(None, start));
    }

    fn run(started: Option<i64>, sound: Option<SilenceVerdict>, err: Option<&str>) -> TestRun {
        TestRun {
            plan: TestPlan::new(Local::now().naive_local()),
            started_ms: started,
            start_error: err.map(str::to_string),
            sound,
        }
    }

    #[test]
    fn a_started_take_with_sound_gives_a_green_receipt_with_its_length() {
        let r = receipt_of(
            &run(Some(1_000_000), Some(SilenceVerdict::Fine), None),
            1_060_400,
        );
        assert!(r.ok);
        assert_eq!(r.seconds, 60);
        assert_eq!(r.sound, TestSound::Ok);
        assert!(r.started_at.is_some());
        assert_eq!(r.detail, None);
    }

    #[test]
    fn a_silent_take_is_red_and_says_so() {
        let r = receipt_of(
            &run(Some(1_000_000), Some(SilenceVerdict::NoSound), None),
            1_060_000,
        );
        assert!(!r.ok);
        assert_eq!(r.sound, TestSound::Silent);
    }

    #[test]
    fn a_take_that_never_started_is_red_with_the_error_and_no_clock() {
        let r = receipt_of(&run(None, None, Some("device_not_found")), 5_000);
        assert!(!r.ok);
        assert_eq!(r.started_at, None);
        assert_eq!(r.seconds, 0);
        assert_eq!(r.detail.as_deref(), Some("device_not_found"));
    }

    #[test]
    fn only_the_generated_files_of_the_recorded_day_are_ever_deleted() {
        let day = "2026-11-29";
        // A sidecar shares the stem; an unrelated file in the folder does not.
        let stem = "SundayRec-test_2026-11-29";
        assert!(belongs_to_take(stem, "SundayRec-test_2026-11-29.wav", day));
        assert!(belongs_to_take(stem, "SundayRec-test_2026-11-29.json", day));
        assert!(!belongs_to_take(stem, "2026-11-29_Gudstjeneste.wav", day));
        // A stem that is not the test's deletes nothing, whatever the candidate.
        assert!(!belongs_to_take(
            "Gudstjeneste_2026-11-29",
            "Gudstjeneste_2026-11-29.wav",
            day
        ));
        assert!(!belongs_to_take(
            "SundayRec-testopptak",
            "SundayRec-testopptak.mp3",
            day
        ));
    }

    #[test]
    fn the_run_queues_a_start_then_a_stop_and_only_the_stop_once_started() {
        // The static is shared by the tests of this file; one test owns it.
        *lock_recover(&TEST_RUN) = Some(run(None, None, None));
        let ev = pending_events();
        assert_eq!(ev.len(), 2);
        assert_eq!(ev[0].kind, ScheduledEventKind::Start);
        assert_eq!(ev[1].kind, ScheduledEventKind::Stop);
        assert!(ev.iter().all(|e| e.source == TriggerKind::Test));
        mark_started();
        let ev = pending_events();
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0].kind, ScheduledEventKind::Stop);
        // A test that already started cannot be cancelled by the button.
        assert!(!cancel(&SchedulerEngine::new()));
        *lock_recover(&TEST_RUN) = None;
        assert!(pending_events().is_empty());
        assert!(start_at().is_none());
    }
}
