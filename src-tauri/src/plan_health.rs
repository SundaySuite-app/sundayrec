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
use std::sync::atomic::{AtomicBool, Ordering};

use sundayrec_core::plan_guard::{AutostartAction, AutostartState, autostart_action};
use tauri::{AppHandle, Manager, Runtime};

use crate::util::lock_recover;

/// Managed state. Cheap to read from a command (`app.state::<PlanHealth>()`).
#[derive(Default)]
pub struct PlanHealth {
    autostart: Mutex<AutostartState>,
    wake_timers_allowed: Mutex<Option<bool>>,
    /// The «enable it once» repair has been spent in this process. A login item
    /// the OS (or a managed-device policy) keeps removing must not be re-added in
    /// a loop on every settings save.
    autostart_repair_tried: AtomicBool,
}

impl PlanHealth {
    pub fn new() -> Self {
        Self::default()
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
    let settings = crate::settings::load(&db.pool).await.unwrap_or_default();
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
