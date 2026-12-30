//! The check ahead of a planned recording, and what it leaves behind.

use super::*;

/// B4: add a line to the scheduled-take log and tell the renderer the health
/// picture may have changed. Best-effort: a log that cannot be written must
/// never get in the way of the recording itself. Returns the row id.
pub(super) async fn log_take(
    app: &AppHandle,
    scheduled_at: &str,
    outcome: TakeOutcome,
    detail: Option<&str>,
) -> Option<String> {
    let db = app.try_state::<Db>()?;
    let id = match crate::db::store::insert_scheduled_take(
        &db.pool,
        crate::util::now_ms(),
        scheduled_at,
        outcome,
        detail,
    )
    .await
    {
        Ok(id) => Some(id),
        Err(e) => {
            tracing::warn!("scheduler: could not write the take log: {e}");
            None
        }
    };
    notify_health_changed(app);
    id
}

/// The renderer re-reads the plan health when it hears this.
pub const HEALTH_EVENT: &str = "plan://health";

pub(super) fn notify_health_changed(app: &AppHandle) {
    let _ = app.emit(HEALTH_EVENT, ());
}

/// [`planned_minutes_for`] for the plan-health report.
pub(crate) fn planned_minutes(settings: &Settings, kind: TriggerKind) -> Option<u32> {
    planned_minutes_for(settings, kind)
}

/// When the pending test take starts, if one is planned.
pub(crate) fn test_plan_start_at() -> Option<NaiveDateTime> {
    test_plan::start_at()
}

/// B3: plan the test take. See [`test_plan::start`].
pub(crate) fn test_plan_start(
    app: &AppHandle,
    engine: &SchedulerEngine,
    settings: &Settings,
) -> Result<NaiveDateTime, sundayrec_core::plan_report::TestRefusal> {
    test_plan::start(app, engine, settings)
}

/// B3: drop a pending test take (before it started).
pub(crate) fn test_plan_cancel(engine: &SchedulerEngine) -> bool {
    test_plan::cancel(engine)
}

/// How long the slot `kind` is planned to record — what the preflight
/// sizes the free disk against. `None` when the source is gone or degenerate.
pub(super) fn planned_minutes_for(settings: &Settings, kind: TriggerKind) -> Option<u32> {
    match kind {
        TriggerKind::Slot(i) => {
            let slot = settings.active_slots().get(i)?;
            planned_duration_minutes(&slot.start, &slot.stop, slot.max.unwrap_or(0).max(0) as u32)
        }
        TriggerKind::Test => Some((sundayrec_core::plan_report::TEST_LEN_SECS / 60) as u32),
    }
}

pub(super) async fn run_scheduled_preflight(
    app: &AppHandle,
    pool: &SqlitePool,
    settings: &Settings,
    kind: TriggerKind,
) {
    use sundayrec_core::preflight::PreflightSeverity;
    let documents = crate::save_folder::documents_dir(app);
    let planned = planned_minutes_for(settings, kind);
    // C2: the slot's own microphone and camera are the ones checked.
    let outcome = crate::preflight::run_preflight_for(
        pool,
        documents.as_deref(),
        planned,
        slot_options(settings, kind).as_ref(),
    )
    .await;
    // B2: keep the plan-health reading current right when it matters.
    crate::plan_health::remember_preflight(app, &settings_for(settings, kind), &outcome).await;
    let findings = outcome.findings;
    let errors: Vec<_> = findings
        .iter()
        .filter(|f| f.severity == PreflightSeverity::Error)
        .collect();
    if let Some(first) = errors.first() {
        // ALWAYS fires — a preflight ERROR half an hour before a service is a
        // problem report: should_notify pins PreflightFinding on regardless of
        // the notify_start/notify_stop comfort toggles.
        if should_notify(SchedulerNotice::PreflightFinding, settings) {
            // F2-I18N-R2: BOTH halves are localized now. The finding carries a
            // `PreflightCode`, and the code names its own `AlertText` arm — so
            // the notification is written in the volunteer's language rather
            // than in the engine's. `message` (English) remains the reserve
            // for a finding with no code, which is only ever one the SHELL
            // built; the scheduler never sees those, so in practice this is
            // the total-function branch and not a fallback anybody hits.
            let lang = lang_of(settings);
            let body = preflight_notification_body(first, lang);
            notify_user(app, &AlertText::PreflightTitle.text(lang), &body);
        }
    }

    // The preflight card only appears if someone opens the app. A configured
    // mixer that is not plugged in, half an hour before a scheduled recording,
    // is the single most common and most preventable cause of a lost service —
    // so it also goes out as a live warning, carrying the device NAME so the
    // operator knows what to go and find.
    if !outcome.facts.device_present {
        let name = outcome.device_name.unwrap_or_default();
        crate::notify::warn(
            app,
            sundayrec_core::notify::BackendWarning::error(
                sundayrec_core::notify::code::DEVICE_MISSING,
            )
            .msg(format!("The audio device \"{name}\" is not connected."))
            .param("device", name),
        );
    }

    // B2: say it when the machine is not set to wake for this recording. No
    // toggle governs it: a recording the machine sleeps through is the failure
    // this whole phase exists to catch.
    if matches!(
        crate::plan_health::wake_state_for_next(app, settings),
        sundayrec_core::plan_report::WakeFact::NotArmed
    ) {
        notify_user(
            app,
            APP_TITLE,
            &AlertText::PreflightWakeNotArmed.text(lang_of(settings)),
        );
    }

    let _ = app.emit("scheduler://preflight", &findings);
}

/// The native preflight sentence for the first ERROR finding.
///
/// Every sentence comes from the finding's own code and params. The Record
/// page's card looks the same code up in its own catalogue, and
/// `the_card_and_the_notification_say_the_same_words` (`sundayrec-core`) holds
/// the two to the same words. (The `device_missing` warning banner is a
/// separate surface with its own code and sentence — it is not this one.)
fn preflight_notification_body(
    first: &sundayrec_core::preflight::PreflightFinding,
    lang: Lang,
) -> String {
    match first.code {
        Some(code) => {
            let vars: Vec<(&str, &str)> = code
                .alert()
                .params()
                .iter()
                .map(|p| (*p, first.params.get(*p).map(String::as_str).unwrap_or("?")))
                .collect();
            code.alert().fill(lang, &vars)
        }
        None => first.message.clone(),
    }
}
