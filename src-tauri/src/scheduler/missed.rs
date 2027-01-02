//! Planned recordings that did not happen: finding them, starting late, and
//! telling once.

use super::*;

/// A missed scheduled recording, surfaced to the UI.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "MissedRecordingInfo.ts")]
#[serde(rename_all = "camelCase")]
pub struct MissedRecordingInfo {
    /// ISO-like local start time the recording was supposed to begin.
    pub at: String,
    /// Human-readable label.
    pub label: String,
}

/// On-demand missed-recording check (call at startup / resume). Late-starts ONE
/// slot currently inside the 60-min window, then returns + emits the
/// older occurrences that were missed. See the module header for the
/// persistence gap.
///
/// `now` is the caller's: the supervisor's cursor treats everything up to it as
/// judged here, so the two must be the same instant.
///
/// The two halves pull in opposite directions after a crash, and both are right:
/// late-starting a service already in progress is WANTED (the second half of the
/// sermon is better than nothing), while reporting that same service as missed is
/// the bug — the recording exists, in fragments the recovery task is still
/// finalising. `covered_windows_local` is what tells the second half about work
/// the first half's own subsystem has not finished writing down.
pub async fn check_missed(
    app: &AppHandle,
    pool: &SqlitePool,
    now: NaiveDateTime,
) -> AppResult<Vec<MissedRecordingInfo>> {
    // An unreadable plan is an ERROR, never an empty one: an empty plan answers
    // «nothing was missed», the caller believes the net ran, and the start it
    // should have made is skipped with nobody told.
    let settings = settings::load(pool).await?;

    // Late-start what is active right now. EVERY active trigger counts as
    // handled by this pass (its key goes into the dedup set below, so the missed
    // report does not also claim it), but at most ONE may reach the recorder:
    // `RecorderEngine::start` stops whatever is running before it starts, so a
    // second start does not add a recording — it kills the one that began
    // 200 ms ago. `late_start_choice` makes "one pass, one start" a property of
    // the core rather than a discipline this loop had to keep, and it is handed
    // an engine reading taken one statement earlier. The old code read the
    // engine ONCE, above a `for`, and every iteration after the first acted on a
    // fact the first had already invalidated (F1 finding A4).
    let triggers = active_within(settings.active_slots(), now, MISSED_WINDOW_MS);
    let triggered_keys: std::collections::HashSet<String> =
        triggers.iter().map(|t| t.key.clone()).collect();
    // `is_active()`, the same predicate `fire()` uses — not "anything but
    // `Idle`". `Idle` is the never-yet-started engine; a machine that recorded
    // this morning sits in `Stopped` forever after, and the old test therefore
    // switched the late-start net OFF for the rest of the day. That included the
    // post-oversleep pass, which is exactly when an evening service that passed
    // while the lid was shut needs it.
    let busy = app.state::<RecorderEngine>().current_state().is_active();
    // An occurrence something already accounts for — the operator's own take
    // (stopped at 11:25), a take-log line of one that ran, a session this slot
    // claimed — is NOT late-started again while the 60-minute window is open.
    // An unreadable history or take log is no evidence: then the start goes
    // ahead, because a duplicate is a smaller failure than a missing service.
    let startable: Vec<ActiveTrigger> = if triggers.is_empty() || busy {
        triggers.clone()
    } else {
        let history = recording_history_local(pool).await.unwrap_or_default();
        let covered = covered_windows_local(crate::recorder::recovery::pending_windows(app));
        let started_takes = crate::db::store::list_scheduled_takes(pool)
            .await
            .map(|t| sundayrec_core::plan_report::started_take_times(&t))
            .unwrap_or_default();
        let claimed = *lock_recover(&SCHEDULED_SESSION);
        triggers
            .iter()
            .filter(|t| {
                let claimed_at = claimed.filter(|c| c.source == t.kind).map(|c| c.at);
                let done = late_start_already_covered(
                    t.when,
                    &history,
                    &covered,
                    &started_takes,
                    claimed_at,
                );
                if done {
                    tracing::info!(
                        when = %t.when,
                        "scheduler: this occurrence already ran — not late-starting it again"
                    );
                }
                !done
            })
            .cloned()
            .collect()
    };
    if let Some(t) = late_start_choice(&startable, busy) {
        // A6/A7: the SAME bounded, retrying start as the planned one — the old
        // late-start awaited `start_with_handoff` with no timeout at all, so a
        // wedged device-open here froze the whole supervisor.
        let engine = app.state::<RecorderEngine>();
        let scheduled_at = fmt_dt(now);
        match start_scheduled(app, &engine, pool, &settings, t.kind).await {
            StartOutcome::Started { fallback, attempts } => {
                claim_session(&engine, t.kind);
                crate::telemetry::counters::count(
                    sundayrec_core::telemetry::CounterName::RecordingStartedScheduled,
                );
                if fallback {
                    notify_fallback_mic(app, &settings, t.kind);
                }
                let take_id = log_take(
                    app,
                    &scheduled_at,
                    outcome_for_start(attempts, fallback),
                    Some("late_start"),
                )
                .await;
                spawn_sound_check(app, lang_of(&settings), SoundCheck::Real { take_id });
            }
            StartOutcome::KeptSlow => {
                claim_session(&engine, t.kind);
                crate::telemetry::counters::count(
                    sundayrec_core::telemetry::CounterName::RecordingStartedScheduled,
                );
                let take_id =
                    log_take(app, &scheduled_at, TakeOutcome::Retried, Some("late_start")).await;
                spawn_sound_check(app, lang_of(&settings), SoundCheck::Real { take_id });
            }
            StartOutcome::Preempted => {
                // Same answer as the planned start: adopt a manual take, else say
                // that the start was skipped — never silently.
                if adopt_running_take(&engine, &settings, t.kind) {
                    tracing::info!(
                        "scheduler: a recording began during the late-start retries — adopted it"
                    );
                } else {
                    tracing::warn!(
                        "scheduler: a recording began during the late-start retries — skipping"
                    );
                    notify_skipped_busy(app, &settings);
                }
            }
            StartOutcome::Failed(info) => {
                tracing::error!("scheduler: late-start of missed recording failed: {info:?}");
                log_take(
                    app,
                    &scheduled_at,
                    TakeOutcome::Failed,
                    Some(&info.detail()),
                )
                .await;
                // The recovery attempt for an already-missed recording
                // just failed too — the operator hears it natively. This trigger
                // is in `triggered_keys`, so the missed report below will NOT claim
                // it: without this dispatch a late start that could not be made
                // was said nowhere at all.
                dispatch_scheduler_failure(
                    app,
                    "scheduled_late_start_failed",
                    AlertText::ScheduledLateStartFailed
                        .fill(lang_of(&settings), &[("detail", &info.detail())]),
                );
            }
        }
    }

    // History start times → local naive, for the dedup window.
    // An unreadable history is NOT an empty one: with no rows every past
    // occurrence looks unrecorded and the volunteer is told, loudly, that a
    // recorded service was missed. Skip the report; the next pass asks again.
    let Some(history) = recording_history_local(pool).await else {
        tracing::warn!("scheduler: recording history unreadable — skipping the missed report");
        return Ok(Vec::new());
    };
    // …and the recordings the database does not know about YET: a crash leaves a
    // session manifest behind, and startup recovery is still concatenating it
    // into a history row while this runs. Without these windows the sweep
    // reports a service that is being salvaged one task over as never recorded
    // (F1 finding A10) — which, with the missed dispatch behind it, is a desktop
    // notification saying so.
    let covered = covered_windows_local(crate::recorder::recovery::pending_windows(app));
    let missed = missed_recordings(
        settings.active_slots(),
        now,
        &history,
        &covered,
        &triggered_keys,
    );
    let out: Vec<MissedRecordingInfo> = missed
        .iter()
        .map(|m| MissedRecordingInfo {
            at: fmt_dt(m.when),
            label: m.label.clone(),
        })
        .collect();
    if !out.is_empty() {
        let _ = app.emit(MISSED_EVENT, &out);
        let slots: Vec<crate::notify::MissedSlot> = missed
            .iter()
            .map(crate::notify::MissedSlot::from_missed)
            .collect();
        report_missed(app, pool, &settings, &slots).await;
    }
    Ok(out)
}

/// An epoch-ms instant in the local-wall frame the core compares in.
fn local_naive(ms: u64) -> Option<NaiveDateTime> {
    Local
        .timestamp_millis_opt(ms as i64)
        .single()
        .map(|dt| dt.naive_local())
}

/// Unfinalised crash-recovery manifests → the local-wall windows
/// [`missed_recordings`] treats as evidence that something DID record.
///
/// The same conversion [`recording_history_local`] performs on stored history,
/// for the same reason: the decision core is tz-free by construction, and this
/// is the seam where wall time is chosen.
///
/// A pair that cannot be represented at all (a nonsense timestamp in a manifest
/// somebody hand-edited) is dropped rather than guessed. Dropping one costs a
/// missed-report that may be false — exactly where the app already was — while
/// guessing could silence a genuine one.
pub(crate) fn covered_windows_local(pending: Vec<(u64, u64)>) -> Vec<CoveredWindow> {
    pending
        .into_iter()
        .filter_map(|(start_ms, last_seen_ms)| {
            Some(CoveredWindow {
                start: local_naive(start_ms)?,
                last_seen: local_naive(last_seen_ms)?,
            })
        })
        .collect()
}

/// Tell the operator about the Sundays that were not recorded.
///
/// ## The hole this closes
///
/// [`check_missed`] used to emit an event to a renderer that may not be running
/// and stop there. A church whose machine slept through Sunday morning learned
/// about it when somebody asked for the recording. Now the same sweep raises a
/// native notification.
///
/// ## Once per occurrence, durably
///
/// [`check_missed`] runs at startup AND after every wake, so the same Sunday is
/// rediscovered every time the app launches for as long as it stays inside the
/// 24-hour window. The `notify_seen` ledger ([`crate::notify::seen`]) is what
/// makes that one notification instead of five, and it is a TABLE rather than a
/// flag in RAM for exactly that reason: the repeats are separated by restarts,
/// which is precisely what RAM does not survive.
///
/// The ledger is stamped AFTER the notification: failing to stamp it costs one
/// possible repeat on the next launch, which is a great deal better than a
/// stamped Sunday nobody was ever told about.
async fn report_missed(
    app: &AppHandle,
    pool: &SqlitePool,
    settings: &Settings,
    missed: &[crate::notify::MissedSlot],
) {
    use sundayrec_core::notify::SeenScope;

    let lang = lang_of(settings);
    let now = crate::util::now_ms();

    let fresh = unreported_missed(pool, missed, now).await;
    if fresh.is_empty() {
        tracing::debug!("scheduler: every missed occurrence had already been reported");
        return;
    }

    let reasons: Vec<MissedReason> = fresh.iter().map(|m| missed_reason_for(app, m)).collect();
    let mut message = missed_summary(&fresh, lang);
    // B2: say WHY when it is knowable — and the same for every occurrence in the
    // notice (a mixed bag gets no reason rather than a wrong one).
    if let Some(why) = shared_reason(&reasons) {
        message.push(' ');
        message.push_str(&why.text(lang));
    }
    tracing::warn!(
        count = fresh.len(),
        "scheduler: reporting missed scheduled recording(s)"
    );
    crate::notify::dispatch_failure(
        app,
        crate::notify::FailureCtx::now(
            crate::notify::CODE_SCHEDULED_MISSED,
            message,
            sundayrec_core::notify::FailureSource::Missed,
        ),
    );

    // «Vekkehistorikk» — the log under Avansert → Test vekking — was written by
    // nothing: `insert_wake_failure` had tests and no caller, so the list was
    // empty on every machine. A missed occurrence belongs in it exactly when a
    // wake was supposed to get the machine up for it; with «Vekk maskinen fra
    // dvale» off, nothing was going to wake it, and the entry («Gikk glipp av en
    // planlagt vekking») would blame the wrong thing. `fresh` is already the
    // once-per-occurrence set, so the log gets one line per missed Sunday.
    // B4: the take log gets one line per missed occurrence, with the reason.
    for (slot, reason) in fresh.iter().zip(&reasons) {
        log_take(app, &slot.at, TakeOutcome::Missed, reason.code()).await;
    }

    if settings.wake_from_sleep {
        for slot in &fresh {
            if let Err(e) =
                crate::db::store::insert_wake_failure(pool, &missed_wake_entry(slot, now)).await
            {
                tracing::warn!("scheduler: could not log the missed wake: {e}");
            }
        }
    }

    for slot in &fresh {
        if let Err(e) =
            crate::notify::seen::seen_mark(pool, SeenScope::Missed, &slot.seen_key(), now).await
        {
            // The alert HAS gone out; failing to record that means one possible
            // repeat on the next launch, which is a great deal better than
            // refusing to send it in the first place.
            tracing::warn!("scheduler: could not stamp the missed ledger: {e}");
        }
    }
}

/// B2: why was this occurrence missed — from when this process started and the
/// last pulse the previous one wrote (see [`infer_missed_reason`]).
fn missed_reason_for(app: &AppHandle, slot: &crate::notify::MissedSlot) -> MissedReason {
    let Some(health) = app.try_state::<crate::plan_health::PlanHealth>() else {
        return MissedReason::Unknown;
    };
    let Some(due_ms) = NaiveDateTime::parse_from_str(&slot.at, "%Y-%m-%dT%H:%M:%S")
        .ok()
        .and_then(|dt| Local.from_local_datetime(&dt).single())
        .map(|dt| dt.timestamp_millis())
    else {
        return MissedReason::Unknown;
    };
    infer_missed_reason(due_ms, health.boot_ms(), health.prev_alive_ms())
}

/// The one reason every occurrence shares, as the sentence to append; `None`
/// when it is unknown or the occurrences disagree.
pub(super) fn shared_reason(reasons: &[MissedReason]) -> Option<AlertText> {
    let first = *reasons.first()?;
    if reasons.iter().any(|r| *r != first) {
        return None;
    }
    match first {
        MissedReason::AppClosed => Some(AlertText::MissedWhyAppClosed),
        MissedReason::Asleep => Some(AlertText::MissedWhyAsleep),
        MissedReason::Unknown => None,
    }
}

/// The occurrences that have NOT been reported yet, oldest first.
///
/// Separate from [`report_missed`] because this half is the whole once-guarantee
/// and the other half needs an `AppHandle` — the filter can be run twice against
/// one ledger in a test, which is exactly the sequence a machine that restarts
/// twice on a Sunday afternoon performs.
pub(super) async fn unreported_missed(
    pool: &SqlitePool,
    missed: &[crate::notify::MissedSlot],
    now_ms: i64,
) -> Vec<crate::notify::MissedSlot> {
    use sundayrec_core::notify::{SeenScope, seen_decision};

    let mut fresh = Vec::new();
    for slot in missed {
        let slot = slot.clone();
        let last = crate::notify::seen::seen_get(pool, SeenScope::Missed, &slot.seen_key())
            .await
            .unwrap_or_else(|e| {
                tracing::warn!("scheduler: could not read the missed ledger: {e}");
                None
            });
        if seen_decision(SeenScope::Missed, last, now_ms) {
            continue;
        }
        fresh.push(slot);
    }
    // OLDEST FIRST, and this sort is load-bearing: `missed_recordings` walks the
    // weekly slots, so its output is in settings order, not clock order — and [`missed_summary`] headlines `missed[0]` as
    // the oldest ("…Det eldste: …"), which would then name whichever slot
    // happened to be typed in first.
    //
    // The `at` strings sort lexicographically because `fmt_dt` is
    // `%Y-%m-%dT%H:%M:%S` — fixed-width, most significant first. That is a
    // property of the format, not a coincidence, and the tests pin it.
    fresh.sort_by(|a, b| a.at.cmp(&b.at).then_with(|| a.label.cmp(&b.label)));
    fresh
}

/// The one sentence the native notification shows.
///
/// F1 A8 made the sentence itself speak the volunteer's language; the two
/// things inside it did not. The slot's name was the canonical Norwegian label
/// (it is hashed into the durable `notify_seen` key, so it cannot follow the
/// language) and the time was the raw `2026-09-06T11:00:00` the ledger stores.
/// Both are now WORDS built beside the key: [`alerts::missed_label`] from the
/// slot's kind, and the tray's own weekday + clock («søn. 11:00») for the time.
/// The key underneath is unchanged — a volunteer who switches language is not
/// told about the same Sunday twice.
///
/// [`alerts::missed_label`]: sundayrec_core::alerts::missed_label
pub(super) fn missed_summary(missed: &[crate::notify::MissedSlot], lang: Lang) -> String {
    let words = |slot: &crate::notify::MissedSlot| {
        (
            sundayrec_core::alerts::missed_label(&slot.kind, lang),
            sundayrec_core::tray::format_next_label(Some(&slot.at), lang)
                .unwrap_or_else(|| slot.at.clone()),
        )
    };
    match missed {
        [one] => {
            let (label, at) = words(one);
            AlertText::MissedOne.fill(lang, &[("label", &label), ("at", &at)])
        }
        many => {
            let (label, at) = words(&many[0]);
            AlertText::MissedMany.fill(
                lang,
                &[
                    ("count", &many.len().to_string()),
                    ("label", &label),
                    ("at", &at),
                ],
            )
        }
    }
}

/// The «Vekkehistorikk» line for a missed occurrence: stamped `now`, keyed on
/// the time the recording (and so the wake before it) was due. The canonical
/// label goes in, as it does for every other row: the list renders the kind
/// and the time, and telemetry drops the label before anything leaves.
pub(super) fn missed_wake_entry(
    slot: &crate::notify::MissedSlot,
    now_ms: i64,
) -> sundayrec_core::wake::WakeFailureEntry {
    sundayrec_core::wake::WakeFailureEntry {
        timestamp: now_ms,
        scheduled_at: slot.at.clone(),
        kind: sundayrec_core::wake::WakeFailureKind::Missed,
        label: slot.label.clone(),
        reason: None,
        delta_sec: None,
    }
}

/// Recording start times converted to the local-wall `NaiveDateTime` frame the
/// core compares in. `None` when the history could not be READ — which must
/// never be mistaken for «no recordings».
pub(super) async fn recording_history_local(pool: &SqlitePool) -> Option<Vec<NaiveDateTime>> {
    let rows = crate::db::store::list_recordings(pool).await.ok()?;
    Some(
        rows.into_iter()
            .filter_map(|r| local_naive(r.started_at as u64))
            .collect(),
    )
}
