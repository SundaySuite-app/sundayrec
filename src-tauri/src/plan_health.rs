//! The process-wide facts «can the plan be trusted?» is made of, kept where the
//! plan-health status of planlegger-tillit fase B can read them with one lock.
//!
//! Fase A only WRITES here (and logs); fase B turns it into the yellow dot on
//! the week strip. Keeping the state in one managed struct — not scattered
//! statics — is what lets B read «autostart registered? wake armed? wake timers
//! allowed?» without reaching into the modules that learned each fact.
//!
//! * [`PlanHealth::autostart`] — A2: is the OS login item really registered?
//! * [`PlanHealth::wake_timers_allowed`] — A3 (Windows): `powercfg`'s «Allow
//!   wake timers», `None` where it cannot be read.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::time::{Duration, Instant};

use chrono::Local;
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use sundayrec_core::plan_guard::{AutostartAction, AutostartState, autostart_action};
use sundayrec_core::plan_report::{
    HealthFacts, HealthItem, NotifyFact, TakeLogEntry, derive_health, wake_fact,
};
use sundayrec_core::schedule::{ScheduledEventKind, TriggerKind, upcoming_events};
use sundayrec_core::settings::Settings;
use tauri::{AppHandle, Manager, Runtime};
use ts_rs::TS;

use crate::notify::permission::NotificationPermission;
use crate::util::lock_recover;

/// The `app_setting` key the «app was running» pulse is stored under.
const ALIVE_KEY: &str = "lastAlive";

/// How long a device/disk reading is trusted before the next status read
/// refreshes it in the background.
const DEVICE_FACTS_TTL: Duration = Duration::from_secs(10 * 60);

/// The bound on a foreground device/disk refresh (the sheet opening).
const REFRESH_BOUND: Duration = Duration::from_secs(15);

/// Same horizon the wake layout is computed over.
const HORIZON_DAYS: i64 = sundayrec_core::wake_layout::WAKE_HORIZON_DAYS;

/// What the last preflight-style reading found about the NEXT take: device,
/// camera and disk. Cached because enumerating audio devices is not something a
/// once-a-minute status poll should do.
#[derive(Debug, Clone, Copy)]
struct DeviceFacts {
    device_present: Option<bool>,
    camera_present: Option<bool>,
    free_bytes: Option<u64>,
    needed_bytes: Option<u64>,
    at: Instant,
}

/// Managed state. Cheap to read from a command (`app.state::<PlanHealth>()`).
#[derive(Default)]
pub struct PlanHealth {
    autostart: Mutex<AutostartState>,
    wake_timers_allowed: Mutex<Option<bool>>,
    /// The «enable it once» repair has been spent in this process. A login item
    /// the OS (or a managed-device policy) keeps removing must not be re-added in
    /// a loop on every settings save.
    autostart_repair_tried: AtomicBool,
    /// B1: the cached device/camera/disk reading, `None` until the first.
    devices: Mutex<Option<DeviceFacts>>,
    /// A refresh is already running — never two enumerations at once.
    refreshing: AtomicBool,
    /// When THIS process started (epoch ms) — B2's missed-take reason.
    boot_ms: AtomicI64,
    /// The last pulse the PREVIOUS process wrote (epoch ms); `i64::MIN` = none.
    prev_alive_ms: AtomicI64,
}

impl PlanHealth {
    pub fn new() -> Self {
        let h = Self::default();
        h.boot_ms.store(crate::util::now_ms(), Ordering::SeqCst);
        h.prev_alive_ms.store(i64::MIN, Ordering::SeqCst);
        h
    }

    /// When this process started (epoch ms).
    pub fn boot_ms(&self) -> i64 {
        self.boot_ms.load(Ordering::SeqCst)
    }

    /// The previous process's last pulse, when there was one.
    pub fn prev_alive_ms(&self) -> Option<i64> {
        match self.prev_alive_ms.load(Ordering::SeqCst) {
            i64::MIN => None,
            v => Some(v),
        }
    }

    /// The last autostart reading.
    pub fn autostart(&self) -> AutostartState {
        *lock_recover(&self.autostart)
    }

    pub fn set_autostart(&self, s: AutostartState) {
        *lock_recover(&self.autostart) = s;
    }

    /// Windows «Allow wake timers» (`None` = not readable / not Windows).
    pub fn wake_timers_allowed(&self) -> Option<bool> {
        *lock_recover(&self.wake_timers_allowed)
    }

    pub fn set_wake_timers_allowed(&self, v: Option<bool>) {
        *lock_recover(&self.wake_timers_allowed) = v;
    }
}

/// A2: read the autostart registration back and record the verdict.
///
/// Called at startup and after every settings save (`scheduler_reschedule`).
/// With no active slot there is nothing to be late for, so it only records
/// `NotNeeded`. With slots, a login item that is missing while `launch_at_login`
/// is ON is re-enabled ONCE per process; a missing item the volunteer never
/// asked for is recorded as a problem but not silently created (it is their
/// login item list).
pub async fn check_autostart<R: Runtime>(app: &AppHandle<R>) {
    use tauri_plugin_autostart::ManagerExt;

    let Some(db) = app.try_state::<crate::db::Db>() else {
        return;
    };
    let Some(health) = app.try_state::<PlanHealth>() else {
        return;
    };
    // Unreadable is not «no plan»: say nothing rather than «not needed».
    let Ok(settings) = crate::settings::load(&db.pool).await else {
        return;
    };
    let has_slots = !settings.active_slots().is_empty();
    let read = |app: &AppHandle<R>| match app.autolaunch().is_enabled() {
        Ok(v) => Some(v),
        Err(e) => {
            tracing::warn!("plan health: reading the autostart registration failed: {e}");
            None
        }
    };

    let state = match autostart_action(has_slots, settings.launch_at_login, read(app)) {
        AutostartAction::NotNeeded => AutostartState::NotNeeded,
        AutostartAction::Registered => AutostartState::Registered,
        AutostartAction::Unknown => AutostartState::Unknown,
        AutostartAction::Missing => {
            tracing::warn!(
                "plan health: a recording is planned but SundayRec is not registered to start \
                 with the machine — a reboot would leave the plan without an app"
            );
            AutostartState::Missing
        }
        AutostartAction::TryEnable => {
            tracing::warn!(
                "plan health: launch_at_login is on but the login item is not registered"
            );
            if health.autostart_repair_tried.swap(true, Ordering::SeqCst) {
                AutostartState::Missing
            } else {
                match app.autolaunch().enable() {
                    Ok(()) if read(app) == Some(true) => {
                        tracing::info!("plan health: the login item was re-registered");
                        AutostartState::Repaired
                    }
                    Ok(()) => {
                        tracing::warn!("plan health: enabling the login item did not take");
                        AutostartState::Missing
                    }
                    Err(e) => {
                        tracing::warn!("plan health: enabling the login item failed: {e}");
                        AutostartState::Missing
                    }
                }
            }
        }
    };
    health.set_autostart(state);
}

/// A3 (Windows): read «Allow wake timers» from `powercfg` and record it. With it
/// off, a Task Scheduler wake fires without resuming the machine and nothing
/// about the arming reports that — the plan health (fase B) shows it. A no-op
/// off Windows (`None` there).
pub async fn check_wake_timers<R: Runtime>(app: &AppHandle<R>) {
    if crate::wake::current_platform() != sundayrec_core::wake::WakePlatform::Win {
        return;
    }
    let Some(health) = app.try_state::<PlanHealth>() else {
        return;
    };
    let allowed = crate::wake::get_sleep_config().await.wake_timers_enabled;
    if allowed == Some(false) {
        tracing::warn!(
            "plan health: «Allow wake timers» is OFF in the active power scheme — a scheduled \
             wake will not resume this machine"
        );
    }
    health.set_wake_timers_allowed(allowed);
}

// ─────────────────────────────────────────────────────────────────────────────
//   B2 — the «app was running» pulse
// ─────────────────────────────────────────────────────────────────────────────

/// Read the previous run's last pulse and start this run's. Call ONCE, before
/// the scheduler starts: the missed-take check at its first pass asks which of
/// «the app was closed» and «the machine slept» it was, and the answer is
/// whatever the old process last wrote.
pub async fn note_boot(app: &AppHandle, pool: &SqlitePool) {
    let Some(health) = app.try_state::<PlanHealth>() else {
        return;
    };
    if let Ok(Some(raw)) = crate::db::store::get_setting(pool, ALIVE_KEY).await
        && let Ok(v) = raw.parse::<i64>()
    {
        health.prev_alive_ms.store(v, Ordering::SeqCst);
    }
    pulse(pool).await;
}

/// Write «still running» (the watchdog tick calls this every 30 s).
pub async fn pulse(pool: &SqlitePool) {
    let now = crate::util::now_ms().to_string();
    if let Err(e) = crate::db::store::set_setting(pool, ALIVE_KEY, &now).await {
        tracing::debug!("plan health: could not write the pulse: {e}");
    }
}

// ─────────────────────────────────────────────────────────────────────────────
//   B1 — the report
// ─────────────────────────────────────────────────────────────────────────────

/// Everything the dot and the sheet show. Items are the verdict; the rest is the
/// evidence («armed until …», «free 40 GB of 1.2 GB needed») so the sheet can say
/// more than «something is wrong».
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "PlanHealthReport.ts")]
#[serde(rename_all = "camelCase")]
pub struct PlanHealthReport {
    /// One per problem, most urgent first. Empty = green.
    pub items: Vec<HealthItem>,
    /// The newest line of the take log.
    pub last_take: Option<TakeLogEntry>,
    /// The OS holds a wake for the next take (`None` = not applicable/unknown).
    pub wake_armed: Option<bool>,
    /// Local ISO: when the registered wakes run out (`None` = never/unknown).
    pub wake_valid_until: Option<String>,
    pub autostart: AutostartState,
    pub notifications: NotificationPermission,
    #[ts(type = "number | null")]
    pub free_bytes: Option<u64>,
    #[ts(type = "number | null")]
    pub needed_bytes: Option<u64>,
    pub device_present: Option<bool>,
    pub camera_present: Option<bool>,
    pub wake_timers_allowed: Option<bool>,
    /// Local ISO: a test take is planned to start then.
    pub test_at: Option<String>,
}

fn fmt_local(dt: chrono::NaiveDateTime) -> String {
    dt.format("%Y-%m-%dT%H:%M:%S").to_string()
}

/// Build the report. `refresh`: re-read device/camera/disk now (bounded) instead
/// of trusting the cache — the sheet asks for that, the once-a-minute poll does
/// not (a stale cache only schedules a background refresh).
pub async fn build_report(app: &AppHandle, refresh: bool) -> PlanHealthReport {
    let Some(db) = app.try_state::<crate::db::Db>() else {
        return empty_report();
    };
    let health = app.state::<PlanHealth>();
    let Ok(settings) = crate::settings::load(&db.pool).await else {
        return empty_report();
    };
    let now = Local::now().naive_local();
    let events = upcoming_events(settings.active_slots(), now, 0, HORIZON_DAYS);
    let next_start = events
        .iter()
        .find(|e| e.kind == ScheduledEventKind::Start && e.source != TriggerKind::Test);
    let has_plan = next_start.is_some();

    // Device / camera / disk — cached.
    let stale = lock_recover(&health.devices)
        .as_ref()
        .is_none_or(|d| d.at.elapsed() > DEVICE_FACTS_TTL);
    if has_plan && (refresh || stale) {
        if refresh {
            let _ = tokio::time::timeout(REFRESH_BOUND, refresh_devices(app, &settings)).await;
        } else if !health.refreshing.swap(true, Ordering::SeqCst) {
            let app = app.clone();
            let settings = settings.clone();
            tauri::async_runtime::spawn(async move {
                let _ = tokio::time::timeout(REFRESH_BOUND, refresh_devices(&app, &settings)).await;
                app.state::<PlanHealth>()
                    .refreshing
                    .store(false, Ordering::SeqCst);
            });
        }
    }
    let devices = *lock_recover(&health.devices);

    // The wake for the NEXT take.
    let upcoming: Vec<chrono::NaiveDateTime> = events
        .iter()
        .filter(|e| e.kind == ScheduledEventKind::Start && e.source != TriggerKind::Test)
        .map(|e| e.at)
        .collect();
    let caps = sundayrec_core::wake::detect_capabilities(crate::wake::current_platform());
    let (armed_for, valid_until) = match app.try_state::<crate::wake::WakeEngine>() {
        Some(w) => w.armed_for(&upcoming, now),
        None => (None, None),
    };
    let wake = wake_fact(
        settings.wake_from_sleep,
        caps.can_wake_from_sleep,
        armed_for,
        valid_until,
        upcoming.first().copied(),
    );

    // OS notifications.
    let identifier = app.config().identifier.clone();
    let notifications = tauri::async_runtime::spawn_blocking(move || {
        crate::notify::permission::current(&identifier)
    })
    .await
    .unwrap_or(NotificationPermission::Unknown);

    let takes = crate::db::store::list_scheduled_takes(&db.pool)
        .await
        .unwrap_or_default();
    let last_take = takes.into_iter().next();

    let autostart = health.autostart();
    let wake_timers_allowed = health.wake_timers_allowed();
    let facts = HealthFacts {
        has_plan,
        notifications: match notifications {
            NotificationPermission::Granted => NotifyFact::Granted,
            NotificationPermission::Denied => NotifyFact::Denied,
            NotificationPermission::Unknown => NotifyFact::Unknown,
        },
        wake,
        autostart,
        free_bytes: devices.and_then(|d| d.free_bytes),
        needed_bytes: devices.and_then(|d| d.needed_bytes),
        device_present: devices.and_then(|d| d.device_present),
        camera_present: devices.and_then(|d| d.camera_present),
        wake_timers_allowed,
        last_take: last_take.as_ref().map(|t| t.outcome),
        wake_leftover: app
            .try_state::<crate::wake::WakeEngine>()
            .is_some_and(|w| w.cancel_pending()),
    };
    PlanHealthReport {
        items: derive_health(&facts),
        last_take,
        wake_armed: armed_for,
        wake_valid_until: valid_until.map(fmt_local),
        autostart,
        notifications,
        free_bytes: facts.free_bytes,
        needed_bytes: facts.needed_bytes,
        device_present: facts.device_present,
        camera_present: facts.camera_present,
        wake_timers_allowed,
        test_at: crate::scheduler::test_plan_start_at().map(fmt_local),
    }
}

fn empty_report() -> PlanHealthReport {
    PlanHealthReport {
        items: Vec::new(),
        last_take: None,
        wake_armed: None,
        wake_valid_until: None,
        autostart: AutostartState::Unchecked,
        notifications: NotificationPermission::Unknown,
        free_bytes: None,
        needed_bytes: None,
        device_present: None,
        camera_present: None,
        wake_timers_allowed: None,
        test_at: None,
    }
}

/// Read device, camera and disk for the next take and cache them. Reuses the
/// preflight (device enumeration bounded at 30 s inside, disk, ffmpeg) rather
/// than a second implementation.
pub async fn refresh_devices(app: &AppHandle, settings: &Settings) {
    let Some(db) = app.try_state::<crate::db::Db>() else {
        return;
    };
    let now = Local::now().naive_local();
    let events = upcoming_events(settings.active_slots(), now, 0, HORIZON_DAYS);
    let Some(next) = events
        .iter()
        .find(|e| e.kind == ScheduledEventKind::Start && e.source != TriggerKind::Test)
    else {
        return;
    };
    let planned = crate::scheduler::planned_minutes(settings, next.source);
    let documents = crate::save_folder::documents_dir(app);
    // C2: the NEXT take's own microphone and camera, not the settings'.
    let slot = crate::scheduler::slot_options(settings, next.source);
    let outcome =
        crate::preflight::run_preflight_for(&db.pool, documents.as_deref(), planned, slot.as_ref())
            .await;
    remember_preflight(
        app,
        &crate::scheduler::settings_for(settings, next.source),
        &outcome,
    )
    .await;
}

/// Cache what a preflight run found. Also called by the scheduler's own T−30
/// preflight, so the dot is current right when it matters.
pub async fn remember_preflight(
    app: &AppHandle,
    settings: &Settings,
    outcome: &crate::preflight::PreflightOutcome,
) {
    let facts = outcome.facts;
    let camera_present = if facts.video_active {
        match settings.video_device_name.clone() {
            Some(name) => camera_listed(&name).await,
            None => None,
        }
    } else {
        None
    };
    let cached = DeviceFacts {
        // `device_present` is `true` also for «nothing to check» — a device is
        // only «present» as evidence when one is configured.
        device_present: outcome.device_name.as_ref().map(|_| facts.device_present),
        camera_present,
        free_bytes: facts.free_bytes,
        needed_bytes: facts.planned_capture_bytes,
        at: Instant::now(),
    };
    if let Some(h) = app.try_state::<PlanHealth>() {
        *lock_recover(&h.devices) = Some(cached);
    }
}

/// Is a camera by this name connected? `None` when the listing failed or hung
/// (unknown is not absent).
async fn camera_listed(name: &str) -> Option<bool> {
    let wanted = name.trim().to_lowercase();
    let listed = tokio::time::timeout(
        Duration::from_secs(5),
        tokio::task::spawn_blocking(crate::camera::list),
    )
    .await;
    match listed {
        Ok(Ok(Ok(cams))) => Some(cams.iter().any(|c| c.name.trim().to_lowercase() == wanted)),
        _ => None,
    }
}

/// The wake state for the next take, for the T−30 notification.
pub fn wake_state_for_next(
    app: &AppHandle,
    settings: &Settings,
) -> sundayrec_core::plan_report::WakeFact {
    let now = Local::now().naive_local();
    let upcoming: Vec<_> = upcoming_events(settings.active_slots(), now, 0, HORIZON_DAYS)
        .into_iter()
        .filter(|e| e.kind == ScheduledEventKind::Start)
        .map(|e| e.at)
        .collect();
    let caps = sundayrec_core::wake::detect_capabilities(crate::wake::current_platform());
    let (armed_for, valid_until) = match app.try_state::<crate::wake::WakeEngine>() {
        Some(w) => w.armed_for(&upcoming, now),
        None => (None, None),
    };
    wake_fact(
        settings.wake_from_sleep,
        caps.can_wake_from_sleep,
        armed_for,
        valid_until,
        upcoming.first().copied(),
    )
}
