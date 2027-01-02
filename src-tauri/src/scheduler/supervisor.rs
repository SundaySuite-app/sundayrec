//! The loop that waits for the next planned event and acts on it.

use super::*;

/// How long the supervisor waits before reading the settings again after a
/// failed read (a transient db error), keeping the last good plan meanwhile.
const SETTINGS_RETRY: StdDuration = StdDuration::from_secs(30);

/// How long the supervisor parks when no event is scheduled at all. A
/// reschedule signal wakes it sooner; this is the safety net for a signal that
/// never comes (a settings write that did not call `reschedule()`).
const IDLE_RECHECK: StdDuration = StdDuration::from_secs(5 * 60);

/// How many EXPECTED background wake failures (needs-admin / disabled / the
/// prompt dismissed) this process has already reported.
///
/// The supervisor re-runs on every settings change and every timer, so the
/// choice is between one log line per pass and none at all — and "none at all"
/// is what shipped: `permission`, the failure that means this machine will sleep
/// through the service, was filtered to silence. One report per launch, the rest
/// counted. It re-arms on the next start, which is also the next time the
/// answer can have changed.
static QUIET_WAKE_REPORTS: AtomicU32 = AtomicU32::new(0);

/// Open or close the supervisor's keep-awake window for this pass (F2-W5).
///
/// One line, but its own function for two reasons: the supervisor cannot be
/// unit-tested (it needs an `AppHandle` and a db pool), and a copy of this
/// expression written in a test would be free to drift from the one that ships.
/// The tests below call exactly this.
///
/// The decision is [`should_block`] — "is any upcoming start within
/// [`BLOCKER_SOON_MS`](sundayrec_core::wake::BLOCKER_SOON_MS)" — and it is
/// re-asked every pass, so the window closes on its own when the start passes
/// without one (the app was hidden, the slot was deleted, the machine came back
/// late) rather than needing a matching release somewhere.
pub(super) fn drive_keep_awake(
    keep: &mut KeepAwake,
    upcoming: &[NaiveDateTime],
    now: NaiveDateTime,
) {
    keep.set(should_block(upcoming, now));
}

pub(super) async fn supervisor(
    app: AppHandle,
    notify: Arc<Notify>,
    next_cache: Arc<Mutex<Option<NaiveDateTime>>>,
    resumed: Arc<AtomicBool>,
) {
    // The late-start safety net (`check_missed`) fires once at startup — an
    // app (re)launched at 11:20 for an 11:00 service must still start the
    // recording (Electron recovered up to 60 min in). It ALSO fires after a
    // suspected system sleep / clock jump (see the oversleep check below):
    // `next_occurrence` only looks FORWARD, so a start that passed while the
    // lid was closed would otherwise wait a whole week.
    //
    // `owed` until a pass has really run: a check that could not read the plan
    // proves nothing, so it is asked again soon instead of being ticked off.
    let mut missed_check_owed = true;
    // F2-W5: the supervisor's own keep-awake block, opened and closed by
    // [`drive_keep_awake`] once per pass. It lives OUTSIDE the loop because it
    // has to survive from one pass to the next — a block re-taken every pass
    // would be a stack, and one dropped at the end of every pass would leave
    // the machine free to sleep between two ticks. If this task dies, its
    // `Drop` releases and the re-spawned supervisor re-opens the window on its
    // first pass.
    let mut keep_awake = KeepAwake::new(crate::power::blocker(), "scheduled recording is due");
    // The last settings that read cleanly. A failed read must not become an
    // empty plan (the supervisor would then park with nothing to fire).
    let mut last_good: Option<Settings> = None;
    // What the passes have dealt with. The enumeration starts from there, not
    // from «now», so a start that came due between two passes — or events that
    // share a fired instant — are not mistaken for the past.
    let mut cursor = EventCursor::default();
    // A3: the armed wake layout is loaded (and read back) once per process.
    let mut wake_restored = false;
    loop {
        HEARTBEAT.beat();
        let pool = match app.try_state::<Db>() {
            Some(db) => db.pool.clone(),
            None => {
                // DB not ready yet — wait for a reschedule signal and retry.
                HEARTBEAT.set_awaiting(None);
                notify.notified().await;
                continue;
            }
        };

        if missed_check_owed {
            let net_at = Local::now().naive_local();
            match check_missed(&app, &pool, net_at).await {
                Ok(missed) => {
                    missed_check_owed = false;
                    cursor.net_ran(net_at);
                    if !missed.is_empty() {
                        tracing::info!("scheduler: missed-check reported {}", missed.len());
                    }
                }
                Err(e) => tracing::warn!("scheduler: missed-check failed, asking again: {e}"),
            }
        }

        let (settings, load_failed) = match settings::load(&pool).await {
            Ok(s) => {
                last_good = Some(s.clone());
                (s, false)
            }
            Err(e) => match &last_good {
                Some(prev) => {
                    tracing::warn!(
                        "scheduler: settings read failed ({e}) — keeping the last good plan, \
                         retrying in {}s",
                        SETTINGS_RETRY.as_secs()
                    );
                    (prev.clone(), true)
                }
                None => {
                    tracing::warn!(
                        "scheduler: settings read failed ({e}) — no plan yet, retrying in {}s",
                        SETTINGS_RETRY.as_secs()
                    );
                    tokio::select! {
                        _ = tokio::time::sleep(SETTINGS_RETRY) => {}
                        _ = notify.notified() => {}
                    }
                    continue;
                }
            },
        };

        let now = Local::now().naive_local();

        // Cache + broadcast the next start.
        // `active_slots()` and not `slots`: the level-1 switch «Ta opp
        // automatisk» is a flag now, not an empty list. See
        // `Settings::active_slots`.
        let nxt = next_recording(settings.active_slots(), now);
        *lock_recover(&next_cache) = nxt;
        let _ = app.emit(NEXT_EVENT, nxt.map(fmt_dt));

        let upcoming = upcoming_dates(settings.active_slots(), now, WAKE_HORIZON_DAYS);

        // F2-W5: keep the machine awake while a start is imminent. Deliberately
        // NOT inside the `wake_from_sleep` branch below — the two answer
        // different questions. Waking a sleeping machine is opt-in and can need
        // an admin prompt; *not falling asleep* in the half hour before a start
        // the operator has scheduled is unconditional, and it is the leg the
        // wake mechanism itself depends on: a Windows box our timer resumes at
        // T−10 min is subject to the 2-minute unattended-sleep timeout, so
        // without this it can be asleep again before the recording is due.
        drive_keep_awake(&mut keep_awake, &upcoming, now);

        // Schedule OS wake-from-sleep timers for upcoming recordings (Fase 5.2).
        // Non-admin (no prompt) from the supervisor — the WakeEngine dedups so an
        // unchanged schedule is a cheap no-op. A user-initiated reschedule (which
        // may prompt for admin) goes through the `wake_reschedule` command.
        // With «Vekk maskinen» OFF the engine still runs, to take down what an
        // earlier run armed (a Task Scheduler task, a pmset repeat) — and says
        // nothing about it.
        if let Some(wake) = app.try_state::<crate::wake::WakeEngine>() {
            // A3: the first pass of the process loads what the last run armed
            // (so a restart with an unchanged plan neither re-fails nor
            // re-notifies) and reads the OS back once — if what we persisted is
            // not what the OS holds (`pmset repeat cancel`, a deleted task), the
            // state is dropped and this pass re-applies it.
            if !wake_restored {
                wake_restored = true;
                wake.restore(&pool, now).await;
                let expected = sundayrec_core::wake::wake_points(
                    &upcoming,
                    now,
                    sundayrec_core::wake::WAKE_LEAD_MINUTES,
                );
                if settings.wake_from_sleep
                    && !expected.is_empty()
                    && crate::wake::verify_scheduled_wakes(&expected)
                        .await
                        .has_mismatch
                {
                    tracing::info!(
                        "scheduler: the OS does not hold the wakes the last run armed — re-arming"
                    );
                    wake.invalidate();
                }
            }
            let res = wake
                .reschedule(&upcoming, now, settings.wake_from_sleep, false)
                .await;
            if !settings.wake_from_sleep {
                // Taking an old wake down is housekeeping, never a notice.
                if !res.ok && res.reason.as_deref() != Some("disabled") {
                    tracing::debug!(reason = ?res.reason, "scheduler: could not take down the old wake");
                }
            } else {
                // Best-effort from the supervisor (non-admin, no prompt) — but
                // "best-effort" used to mean `permission`/`disabled`/`cancelled`
                // were filtered to SILENCE, and `permission` is the failure that
                // matters most: this pass may not prompt, the interactive
                // `wake_reschedule` is the only path that can, and if nobody
                // presses it the machine sleeps through the service. Filtered to
                // nothing, the first evidence was a missing recording.
                //
                // The supervisor re-runs on every settings change and every
                // timer, so the expected failures are reported ONCE per launch
                // and silently counted after that
                // (`background_wake_log_action`). A real failure still logs
                // every time, and never spends that one report.
                let quiet_so_far = QUIET_WAKE_REPORTS.load(Ordering::Relaxed);
                let action =
                    background_wake_log_action(res.ok, res.reason.as_deref(), quiet_so_far);
                if action.logs() {
                    tracing::warn!(
                        reason = ?res.reason,
                        message = ?res.message,
                        "scheduler: background wake reschedule failed — the machine may not \
                         wake for the next recording. An admin-capable retry is the «Registrer \
                         vekkinger» button (`wake_reschedule`); further notices of this kind \
                         are counted, not logged, until the next launch"
                    );
                }
                if action.counts() {
                    QUIET_WAKE_REPORTS.fetch_add(1, Ordering::Relaxed);
                }
                // …and the operator, once per launch per kind. The log answers
                // "was the wake ever armed?" for whoever debugs; this is the
                // volunteer's only chance to hear it before the service.
                // Never about a plan that has no wake points: there is nothing to
                // be «not armed» for, and an old wake that cannot be cancelled
                // without a password is told calmly in the plan health instead.
                let has_points = !sundayrec_core::wake::wake_points(
                    &upcoming,
                    now,
                    sundayrec_core::wake::WAKE_LEAD_MINUTES,
                )
                .is_empty();
                if has_points
                    && let Some(key) = wake_failure_notice_key(res.ok, res.reason.as_deref())
                    && first_wake_notice(key)
                {
                    notify_user(
                        &app,
                        APP_TITLE,
                        &AlertText::WakeNotArmed.text(lang_of(&settings)),
                    );
                }
            }
        }

        let mut events = cursor.events(
            settings.active_slots(),
            now,
            settings.reminder_minutes,
            HORIZON_DAYS,
        );
        // B3: a pending «Test planen» take joins the queue as two more events.
        events.extend(test_plan::pending_events());
        events.sort_by_key(|e| (e.at, e.kind.fire_rank()));

        // A6: what the watchdog measures «overdue» against — the next START.
        let next_start = events
            .iter()
            .find(|e| e.kind == ScheduledEventKind::Start)
            .map(|e| e.at);
        HEARTBEAT.set_awaiting(next_start);

        let Some(ev) = events.first().cloned() else {
            // Nothing scheduled ahead — sleep until a reschedule wakes us, but
            // never for good: re-read the plan every few minutes (and sooner
            // after a failed read).
            let park = if load_failed || missed_check_owed {
                SETTINGS_RETRY
            } else {
                IDLE_RECHECK
            };
            tokio::select! {
                _ = tokio::time::sleep(park) => {}
                _ = notify.notified() => {}
            }
            continue;
        };

        let wait_ms = (ev.at - Local::now().naive_local())
            .num_milliseconds()
            .max(0) as u64;
        // SAFEGUARD: never `sleep` a multi-day wait in one go — a tokio timer can
        // drift / under-count across macOS system-sleep, and a clock change (NTP /
        // DST) mid-wait would make the recording fire late or never. Cap the sleep
        // so we re-evaluate against the real wall clock at least every few minutes;
        // only FIRE when this sleep covers the WHOLE remaining wait (otherwise it's
        // a periodic re-check → loop + recompute).
        //
        // A4: near an event the cap drops from five minutes to 20 s
        // (`next_sleep_cap_ms`), so a machine that resumes and dozes off again
        // within Windows' two-minute unattended-sleep timeout is caught by the
        // next tick. The sleep covers the whole wait exactly when it IS the wait.
        let mut sleep_ms = next_sleep_cap_ms(wait_ms);
        let mut fire_now = wait_ms <= sleep_ms;
        if (load_failed || missed_check_owed) && sleep_ms > SETTINGS_RETRY.as_millis() as u64 {
            // Re-read the settings (or ask the net again) soon; fire only when this sleep reaches the event.
            sleep_ms = SETTINGS_RETRY.as_millis() as u64;
            fire_now = false;
        }

        let slept_from = Local::now().naive_local();
        let timer_won = tokio::select! {
            _ = tokio::time::sleep(StdDuration::from_millis(sleep_ms)) => true,
            // Settings changed / a resume signal — fall through to recompute.
            _ = notify.notified() => false,
        };
        HEARTBEAT.beat();

        // A5: the oversleep check runs WHICHEVER branch won. Oversleep = the wall
        // clock advanced far beyond the requested sleep → the machine slept (or
        // the clock jumped). A start that passed during that gap is invisible to
        // the forward-only `next_occurrence`, so run the late-start net before the
        // normal recompute. It used to sit inside the timer arm only: a `notify`
        // that won the `select!` right after a wake skipped it, the loop
        // recomputed from «now», and the start that had just passed was dropped.
        // `resumed` (A4) forces the net even after a nap too short for the
        // arithmetic.
        let wall_elapsed_ms = (Local::now().naive_local() - slept_from).num_milliseconds();
        let resumed_now = resumed.swap(false, Ordering::SeqCst);
        let post = post_sleep(wall_elapsed_ms, sleep_ms, resumed_now, timer_won, fire_now);
        if resumed_now {
            // A4: the keep-awake block FIRST, before anything slow — a machine
            // that resumes 10 minutes before a start must not get the chance to
            // doze off again while the net below runs.
            let to_next = next_start.map(|at| (at - Local::now().naive_local()).num_milliseconds());
            if resume_needs_keep_awake(to_next) {
                keep_awake.set(true);
            }
        }
        let mut net_ran = false;
        if post.run_net {
            tracing::info!(
                wall_elapsed_ms,
                sleep_ms,
                resumed = resumed_now,
                timer_won,
                "scheduler: overslept or resumed — running the missed-recording net"
            );
            let net_at = Local::now().naive_local();
            match check_missed(&app, &pool, net_at).await {
                Ok(_) => {
                    net_ran = true;
                    cursor.net_ran(net_at);
                }
                Err(e) => {
                    // Not run: whatever is due fires as usual (`net_ran` stays
                    // false), and a start that passed in the gap is asked for again
                    // at the top of the next pass.
                    missed_check_owed = true;
                    tracing::warn!("scheduler: post-sleep missed-check failed, asking again: {e}");
                }
            }
            HEARTBEAT.beat();
        }
        if post.fire {
            // Fire EVERYTHING that is due, not just `ev`: a recording
            // that starts the moment another ends shares its instant,
            // and re-enumerating from «now» would drop it as past.
            // `fire_at` is `ev.at`, not the clock: after an oversleep
            // the clock is hours past a queue of stale events that the
            // missed-net has just dealt with, and what came due while
            // firing is picked up by the cursor.
            let fire_at = ev.at;
            let mut stopped = false;
            for due in events_due(&events, fire_at) {
                if !fire_after_missed_net(due.kind, net_ran) {
                    continue;
                }
                if due.kind == ScheduledEventKind::Start && stopped {
                    // `stop()` only dispatches; give the recorder a
                    // moment to let go before the next Start asks.
                    settle_after_stop(&app).await;
                }
                stopped |= due.kind == ScheduledEventKind::Stop;
                fire(&app, &pool, &settings, &due).await;
                HEARTBEAT.beat();
            }
            // Replaces the old 1 s FIRE_GUARD: nothing at or before
            // `fire_at` is enumerated again.
            cursor.fired(fire_at);
        }
        // else: periodic re-check — recompute against the fresh clock.
    }
}
