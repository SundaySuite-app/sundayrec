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
            mark_recording(crate::util::now_ms());
            spawn_sound_check(app, lang_of(settings), SoundCheck::Test);
            arm_cleanup(app);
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

/// Is `file_name` the test take's (or one of its sidecars)?
fn is_test_file(file_name: &str) -> bool {
    file_name.contains(TEST_FILE_MARKER)
}

/// Does `candidate` belong to the take whose main file stem is `stem`? The main
/// file and its sidecars share the stem; the marker is checked again so a stem
/// that somehow lacks it deletes nothing.
fn belongs_to_take(stem: &str, candidate: &str) -> bool {
    is_test_file(stem) && candidate.starts_with(stem) && is_test_file(candidate)
}

/// Delete the test take once the engine reports it finished.
fn arm_cleanup(app: &AppHandle) {
    use crate::recorder::engine::{FINISHED_EVENT, RecordingFinished};
    use tauri::Listener;

    let slot: Arc<Mutex<Option<tauri::EventId>>> = Arc::new(Mutex::new(None));
    let (slot_in, app_in) = (slot.clone(), app.clone());
    let id = app.listen(FINISHED_EVENT, move |ev| {
        let Ok(f) = serde_json::from_str::<RecordingFinished>(ev.payload()) else {
            return;
        };
        let name = std::path::Path::new(&f.file_path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if !is_test_file(&name) {
            return;
        }
        if let Some(id) = lock_recover(&slot_in).take() {
            app_in.unlisten(id);
        }
        let app = app_in.clone();
        tauri::async_runtime::spawn(async move { delete_take(&app, &f).await });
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

/// The regular files directly in `dir` that belong to a test take — the marker
/// in the NAME, the same check [`delete_take`] makes. Not recursive: a take's
/// file and its sidecars sit beside each other in the save folder.
fn leftover_test_files(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter(|e| is_test_file(&e.file_name().to_string_lossy()))
        .map(|e| e.path())
        .collect()
}

/// On startup: delete a test take a quit (or crash) left behind — the in-memory
/// listener that deletes it when the engine reports it finished died with the
/// process. Files and history rows, marker-checked, never while a recording is
/// active, and after a delay (see [`LEFTOVER_SWEEP_DELAY`]).
pub(super) fn spawn_leftover_sweep(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(LEFTOVER_SWEEP_DELAY).await;
        if app.state::<RecorderEngine>().current_state().is_active() {
            return; // a take is running: leave the folder alone, next start asks again
        }
        let Some(db) = app.try_state::<Db>() else {
            return;
        };
        let settings = settings::load(&db.pool).await.unwrap_or_default();
        let Ok(folder) = crate::save_folder::resolve(&app, settings.save_folder.as_deref()) else {
            return;
        };
        let found = tauri::async_runtime::spawn_blocking(move || leftover_test_files(&folder))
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
    });
}

async fn delete_take(app: &AppHandle, f: &crate::recorder::engine::RecordingFinished) {
    let path = std::path::PathBuf::from(&f.file_path);
    if let (Some(dir), Some(stem)) = (path.parent(), path.file_stem()) {
        let stem = stem.to_string_lossy().into_owned();
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if belongs_to_take(&stem, &name)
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
    }
    tracing::info!("scheduler: the test take was deleted");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_leftover_sweep_finds_only_marked_files_in_the_folder_itself() {
        let dir = tempfile::tempdir().unwrap();
        let mk = |rel: &str| {
            let p = dir.path().join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, b"x").unwrap();
            p
        };
        let take = mk(&format!("2026-06-07 {TEST_FILE_MARKER}.mp3"));
        let sidecar = mk(&format!("2026-06-07 {TEST_FILE_MARKER}.audio.wav"));
        let _real = mk("2026-06-07 Gudstjeneste.mp3");
        let _nested = mk(&format!("sub/{TEST_FILE_MARKER}.mp3"));
        // A directory with the marker in its name is not a file.
        std::fs::create_dir_all(dir.path().join(format!("{TEST_FILE_MARKER}-dir"))).unwrap();
        let mut found = leftover_test_files(dir.path());
        found.sort();
        let mut want = vec![take, sidecar];
        want.sort();
        assert_eq!(found, want);
        assert!(leftover_test_files(&dir.path().join("nope")).is_empty());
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
    fn only_files_with_the_marker_are_ever_deleted() {
        assert!(is_test_file("2026-11-29_SundayRec-test.wav"));
        assert!(!is_test_file("2026-11-29_Gudstjeneste.wav"));
        // A sidecar shares the stem; an unrelated file in the folder does not.
        let stem = "2026-11-29_SundayRec-test";
        assert!(belongs_to_take(stem, "2026-11-29_SundayRec-test.wav"));
        assert!(belongs_to_take(stem, "2026-11-29_SundayRec-test.json"));
        assert!(!belongs_to_take(stem, "2026-11-29_Gudstjeneste.wav"));
        // A stem without the marker deletes nothing, whatever the candidate.
        assert!(!belongs_to_take(
            "2026-11-29_Gudstjeneste",
            "2026-11-29_Gudstjeneste.wav"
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
