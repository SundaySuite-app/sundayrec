//! Scheduler commands (Fase 5.1) — the thin IPC layer over [`crate::scheduler`].
//!
//! The renderer:
//!   - saves the slots through the normal `settings_save`, then calls
//!     `scheduler_reschedule` so the supervisor picks up the change immediately,
//!   - reads `scheduler_status` for the "next recording" + the next 14 days.
//!
//! Live updates arrive as `scheduler://{next,missed,preflight}` events.
//!
//!
//! The late-start safety net ([`crate::scheduler::check_missed`]) is driven by
//! the supervisor itself at startup and after a suspected sleep; the renderer
//! never calls it.

use serde::{Deserialize, Serialize};
use sundayrec_core::plan_report::{TakeLogEntry, TestRefusal};
use tauri::State;
use ts_rs::TS;

use crate::db::Db;
use crate::error::AppResult;
use crate::scheduler::{ScheduleStatus, SchedulerEngine, status};

/// Wake the supervisor to recompute its timers (call after saving schedule
/// settings) and return the fresh status.
#[tauri::command]
pub async fn scheduler_reschedule(
    app: tauri::AppHandle,
    engine: State<'_, SchedulerEngine>,
    db: State<'_, Db>,
) -> AppResult<ScheduleStatus> {
    engine.reschedule();
    // A2: «after every save» — the slots/`launch_at_login` just changed, so the
    // login item is read back (and repaired once) against the new settings.
    crate::plan_health::check_autostart(&app).await;
    crate::plan_health::check_wake_timers(&app).await;
    let mut st = status(&db.pool).await?;
    st.health = Some(crate::plan_health::build_report(&app, false).await);
    Ok(st)
}

/// The next scheduled start + the next 14 days of starts.
///
/// B1: with the plan-health report. `refresh` re-reads device, camera and disk
/// now (the health sheet opening) instead of trusting the cache the once-a-minute
/// poll uses.
#[tauri::command]
pub async fn scheduler_status(
    app: tauri::AppHandle,
    db: State<'_, Db>,
    refresh: Option<bool>,
) -> AppResult<ScheduleStatus> {
    let mut st = status(&db.pool).await?;
    st.health = Some(crate::plan_health::build_report(&app, refresh.unwrap_or(false)).await);
    Ok(st)
}

/// The log of the last 20 scheduled takes, newest first (B4).
#[tauri::command]
pub async fn plan_take_log(db: State<'_, Db>) -> AppResult<Vec<TakeLogEntry>> {
    crate::db::store::list_scheduled_takes(&db.pool).await
}

/// What «Test planen» answered.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "PlanTestStarted.ts")]
#[serde(rename_all = "camelCase")]
pub struct PlanTestStarted {
    pub ok: bool,
    /// Local ISO: when the test take starts (when `ok`).
    pub start_at: Option<String>,
    /// Why not: `recording`, `take_near` or `already_planned`.
    pub reason: Option<String>,
}

/// B3: plan a one-minute test take two minutes from now.
#[tauri::command]
pub async fn plan_test_start(
    app: tauri::AppHandle,
    engine: State<'_, SchedulerEngine>,
    db: State<'_, Db>,
) -> AppResult<PlanTestStarted> {
    let settings = crate::settings::load(&db.pool).await.unwrap_or_default();
    Ok(
        match crate::scheduler::test_plan_start(&app, &engine, &settings) {
            Ok(at) => PlanTestStarted {
                ok: true,
                start_at: Some(at.format("%Y-%m-%dT%H:%M:%S").to_string()),
                reason: None,
            },
            Err(refusal) => PlanTestStarted {
                ok: false,
                start_at: None,
                reason: Some(
                    match refusal {
                        TestRefusal::Recording => "recording",
                        TestRefusal::TakeNear => "take_near",
                        TestRefusal::AlreadyPlanned => "already_planned",
                    }
                    .to_string(),
                ),
            },
        },
    )
}

/// B3: drop a test take that has not started yet.
#[tauri::command]
pub async fn plan_test_cancel(
    app: tauri::AppHandle,
    engine: State<'_, SchedulerEngine>,
) -> AppResult<bool> {
    let cancelled = crate::scheduler::test_plan_cancel(&engine);
    if cancelled {
        let _ = tauri::Emitter::emit(&app, crate::scheduler::HEALTH_EVENT, ());
    }
    Ok(cancelled)
}
