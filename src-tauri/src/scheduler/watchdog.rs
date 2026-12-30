//! The heartbeat, the watchdog that listens to it, and the wake detector (A4, A6).

use super::*;

/// The supervisor's pulse, for the watchdog (A6).
///
/// Two atomics and nothing else: when to worry (`awaiting`: the start the
/// supervisor is working towards) and whether it is alive (`last`). A hung
/// supervisor stops beating but keeps `awaiting` — so a start that came and went
/// during the hang reads as OVERDUE, which is exactly what the watchdog needs
/// and `next_recording` (forward-looking) cannot say.
pub(super) struct Heartbeat {
    last_ms: AtomicU64,
    awaiting: AtomicI64,
}

/// `awaiting` value for «no start ahead».
const NO_START: i64 = i64::MIN;

impl Heartbeat {
    pub(super) const fn new() -> Self {
        Self {
            last_ms: AtomicU64::new(0),
            awaiting: AtomicI64::new(NO_START),
        }
    }

    pub(super) fn beat(&self) {
        self.last_ms.store(mono_ms(), Ordering::SeqCst);
    }

    pub(super) fn set_awaiting(&self, at: Option<NaiveDateTime>) {
        let v = at.map_or(NO_START, |a| a.and_utc().timestamp_millis());
        self.awaiting.store(v, Ordering::SeqCst);
    }

    /// Age of the last beat on the MONOTONIC clock (`now_mono_ms` from
    /// [`mono_ms`]); `None` until the supervisor has beaten once (a supervisor
    /// that has not started yet is not a hung one). The wall clock would read a
    /// whole night's sleep as a hung supervisor on the first tick after wake.
    pub(super) fn age_ms(&self, now_mono_ms: u64) -> Option<u64> {
        match self.last_ms.load(Ordering::SeqCst) {
            0 => None,
            last => Some(now_mono_ms.saturating_sub(last)),
        }
    }

    /// Milliseconds from `now` to the start being awaited (negative = overdue).
    pub(super) fn ms_to_awaited(&self, now: NaiveDateTime) -> Option<i64> {
        match self.awaiting.load(Ordering::SeqCst) {
            NO_START => None,
            at => Some(at - now.and_utc().timestamp_millis()),
        }
    }
}

pub(super) static HEARTBEAT: Heartbeat = Heartbeat::new();

/// Milliseconds on the monotonic clock since the first call, plus one (so it is
/// never 0, which means «no beat yet»).
pub(super) fn mono_ms() -> u64 {
    static ANCHOR: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    ANCHOR
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_millis() as u64
        + 1
}

/// How often the watchdog looks.
const WATCHDOG_TICK: StdDuration = StdDuration::from_secs(30);

/// A6: if the supervisor has not beaten for two minutes while a start is within
/// ten minutes (or already overdue), tell the operator natively and end the
/// supervisor so [`crate::supervise`] re-spawns it.
///
/// Never twice within five minutes: a restart that does not cure the hang must
/// not become a notification storm in the middle of a service.
pub(super) async fn watchdog(app: AppHandle, cancel: Arc<Notify>) {
    let mut last_action: Option<std::time::Instant> = None;
    let mut guard = WatchdogGuard::default();
    let mut last_wall = crate::util::now_ms();
    let mut last_mono = std::time::Instant::now();
    loop {
        tokio::time::sleep(WATCHDOG_TICK).await;
        let wall_delta = crate::util::now_ms() - last_wall;
        let mono_delta = last_mono.elapsed().as_millis() as i64;
        last_wall = crate::util::now_ms();
        last_mono = std::time::Instant::now();
        // B2: the «app was running» pulse the next launch reads to tell a closed
        // app from a sleeping machine. Same tick, so it adds no task of its own.
        if let Some(db) = app.try_state::<Db>() {
            crate::plan_health::pulse(&db.pool).await;
        }
        let now = Local::now().naive_local();
        let Some(age) = HEARTBEAT.age_ms(mono_ms()) else {
            continue;
        };
        let raw = watchdog_verdict(age, HEARTBEAT.ms_to_awaited(now));
        // A wake from sleep must not read as a hung supervisor: skip the tick
        // that saw the clock jump and ask for two stale ticks after it.
        let jumped = wake_jump_detected(wall_delta, mono_delta);
        if guard.judge(raw, jumped) != WatchdogVerdict::Hung {
            continue;
        }
        if last_action.is_some_and(|t| t.elapsed() < StdDuration::from_secs(300)) {
            continue;
        }
        last_action = Some(std::time::Instant::now());
        tracing::error!(
            age_ms = age,
            "scheduler: NO HEARTBEAT while a start is near or overdue — restarting the supervisor"
        );
        dispatch_scheduler_failure(
            &app,
            "scheduler_hung",
            AlertText::SchedulerHung.text(crate::ui_lang::current()),
        );
        // Re-arm the pulse so the fresh supervisor starts from «alive».
        HEARTBEAT.beat();
        cancel.notify_one();
    }
}

/// A4: a thread that notices the machine waking up.
///
/// Every [`WAKE_POLL_MS`] it reads the WALL clock and compares the advance with
/// the nominal period ([`wake_jump_detected`]). A sleeping machine freezes the
/// thread's own sleep, so after the resume the wall clock is hours ahead of what
/// five seconds should have been. That works the same on macOS and Windows and
/// needs no native dependency — an `NSWorkspaceDidWakeNotification` /
/// `WM_POWERBROADCAST` listener was the alternative and was left out on
/// purpose: a jump detector also catches a manual clock change, which is just as
/// good a reason to re-read the plan, and it cannot be broken by an event the OS
/// forgot to deliver. (It cannot see a nap shorter than its threshold either —
/// the supervisor's own oversleep check and the 20 s sleep cap cover those.)
pub(super) fn spawn_wake_watch(resumed: Arc<AtomicBool>, notify: Arc<Notify>) {
    let spawned = std::thread::Builder::new()
        .name("wake-watch".into())
        .spawn(move || {
            let mut last_wall = crate::util::now_ms();
            loop {
                std::thread::sleep(StdDuration::from_millis(WAKE_POLL_MS));
                let wall = crate::util::now_ms();
                if wake_jump_detected(wall - last_wall, WAKE_POLL_MS as i64) {
                    tracing::info!(
                        jump_ms = wall - last_wall,
                        "scheduler: the machine resumed (or the clock jumped) — waking the supervisor"
                    );
                    resumed.store(true, Ordering::SeqCst);
                    notify.notify_one();
                }
                last_wall = wall;
            }
        });
    if let Err(e) = spawned {
        tracing::warn!("scheduler: could not start the wake detector: {e}");
    }
}

/// Sleep `ms` in short steps, beating the watchdog's pulse — a retry wait is
/// long enough that the supervisor would otherwise look hung.
pub(super) async fn sleep_beating(ms: u64) {
    let deadline = tokio::time::Instant::now() + StdDuration::from_millis(ms);
    while tokio::time::Instant::now() < deadline {
        HEARTBEAT.beat();
        let left = deadline - tokio::time::Instant::now();
        tokio::time::sleep(left.min(StdDuration::from_secs(5))).await;
    }
}
