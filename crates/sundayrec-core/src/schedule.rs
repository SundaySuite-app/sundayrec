//! The scheduler decision core (Fase 5.1) — pure, clock-free recurrence logic.
//!
//! Ported from the Electron main process `src/main/scheduler.ts`. That file is
//! the behavioural specification; this module rebuilds the *decisions* it makes
//! as deterministic Rust so they can be exercised entirely under `cargo test`,
//! with `now` passed in rather than read from the wall clock (the Electron
//! helpers already take `now: Date` for exactly this reason).
//!
//! What lives here (pure):
//!   - the [`ScheduleSlot`] type (serde-compatible with
//!     the Electron `types/index.ts` interfaces, so stored/exported profiles
//!     keep their meaning),
//!   - `HH:MM` / `YYYY-MM-DD` parsing with the Electron fallback defaults,
//!   - "is this slot active right now?" (the late-start window),
//!   - midnight-crossing and degenerate-slot detection,
//!   - the reminder / preflight *lead-time offset* math (with previous-day
//!     wrap-around),
//!   - "next occurrence" / "most-recent occurrence" of a weekly (weekday, time),
//!   - the upcoming-dates / next-recording selection used to drive wake
//!     scheduling and the tray tooltip,
//!   - the missed-recording look-back decision (what to late-start, what to log).
//!
//! What stays in the `src-tauri` shell (impure): reading `Local::now()`, the
//! tokio timers that actually fire start/stop, sending notifications, and
//! persisting/triggering recordings. The shell converts real wall-clock time
//! (and stored history epoch-ms) into the `NaiveDateTime` local-wall frame this
//! module works in, so every comparison here is tz-free and reproducible.
//!
//! ## Weekday convention
//!
//! `ScheduleSlot.days` uses the UI convention **0 = Monday … 6 = Sunday**. That
//! happens to be exactly chrono's [`Weekday::num_days_from_monday`], so this
//! module operates directly in that space — there is no node-schedule
//! `0 = Sunday` conversion to mirror (node-schedule is the Electron timer engine,
//! not part of the decision logic).

use std::collections::HashSet;

use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Default slot start time when the stored string is empty/malformed — mirrors
/// the Electron `(slot.start || '11:00')`.
pub const DEFAULT_START: &str = "11:00";
/// Default slot stop time — mirrors the Electron `(slot.stop || '12:00')`.
pub const DEFAULT_STOP: &str = "12:00";

/// Late-start grace window (ms): a slot whose start time passed at most this
/// long ago is still considered "active now". 5 min — the Electron
/// `slotActiveNow` default `windowMs`.
#[cfg(test)]
pub const DEFAULT_WINDOW_MS: i64 = 5 * 60_000;

/// Window for late-starting an in-progress slot on a missed-check pass (ms).
/// 60 min — a congregation that began 45 min late still gets the rest captured.
/// (`scheduler.ts` `MISSED_WINDOW_MS`.)
pub const MISSED_WINDOW_MS: i64 = 60 * 60_000;

/// How far back a missed-check looks for slots that never ran (ms).
///
/// 7 days. The Electron build (and this one until runde 2 of `docs/VARSLING.md`)
/// looked back 24 h, so a machine that was switched off from Sunday until
/// Tuesday never said a word about the service it missed. A week covers the
/// ordinary case — the machine is next opened some day before the following
/// Sunday — and the `notify_seen` ledger keeps each occurrence to ONE
/// notification however many launches rediscover it (its retention,
/// `notify::seen::SEEN_RETENTION_MS` in the shell, is 8 days for exactly this).
pub const MISSED_LOG_WINDOW_MS: i64 = 7 * 24 * 60 * 60_000;

/// A history entry within ±this of an expected start "covers" it, so we don't
/// double-log a missed recording (ms). 30 min — the Electron `historyCovers`.
pub const HISTORY_COVER_MS: i64 = 30 * 60_000;

/// Background preflight runs this many minutes before a scheduled start, so the
/// user gets an alert in time to act. (`scheduler.ts` `PREFLIGHT_LEAD_MIN`.)
pub const PREFLIGHT_LEAD_MIN: i32 = 30;

// ── Scheduler-supervisor safeguards ──────────────────────────────────────────
//
// These bound the impure supervisor loop so a scheduled recording CANNOT be
// silently missed or run away. They are pure so the decisions are unit-tested.

/// The longest the supervisor sleeps before re-checking the WALL clock. A naive
/// `sleep(days)` is fragile: a tokio timer can drift or under-count across macOS
/// system-sleep, and a clock change (NTP/DST) during a multi-day wait makes the
/// recording fire late or never. Capping the wait means we re-evaluate against
/// the real clock at least this often, so the FINAL sleep before a recording is
/// always short + precise. 5 minutes balances responsiveness vs. churn.
pub const MAX_SUPERVISOR_SLEEP_MS: u64 = 5 * 60 * 1000;

/// Cap a computed wait (ms) so the supervisor re-checks the clock periodically.
pub fn capped_supervisor_sleep_ms(wait_ms: u64) -> u64 {
    wait_ms.min(MAX_SUPERVISOR_SLEEP_MS)
}

/// A hard max-duration BACKSTOP (minutes) for a scheduled recording: even if the
/// scheduled Stop event is missed (the app/supervisor died after the start, the
/// machine slept through it), the recording can't run forever and fill the disk.
/// Longer than any realistic service; the user's chosen slot max wins when set.
pub const SCHEDULED_MAX_BACKSTOP_MINUTES: u32 = 240;

/// Absolute ceiling (24 h) for a slot's own recording: the slot's stop is the
/// deadline, so the cap is the slot's real length — never the flat 240-min
/// backstop, which silently cut long blocks from the week view.
pub const SCHEDULED_MAX_CEILING_MINUTES: u32 = 24 * 60;

/// The cap for a slot's own recording: its `max` when set (> 0), else the
/// 24 h ceiling (the stop time itself is the real deadline).
fn slot_cap_minutes(slot_max: u32) -> u32 {
    if slot_max > 0 {
        slot_max.min(SCHEDULED_MAX_CEILING_MINUTES)
    } else {
        SCHEDULED_MAX_CEILING_MINUTES
    }
}

/// The manual-max a scheduled recording is started with: the user's slot `max`
/// when they set one (> 0), else the [`SCHEDULED_MAX_BACKSTOP_MINUTES`] safety net
/// so a missed Stop can never leave a recording running indefinitely.
pub fn scheduled_max_minutes(slot_max: u32) -> u32 {
    if slot_max > 0 {
        slot_max
    } else {
        SCHEDULED_MAX_BACKSTOP_MINUTES
    }
}

/// The auto-stop a scheduled recording is started with: whole minutes from
/// `now` to the next wall-clock `stop` ("HH:MM" — tomorrow's when today's has
/// passed, which is what a past-midnight stop is), rounded UP and at least 1,
/// capped by the slot's `max` when set, else the 24 h ceiling.
///
/// Armed as the engine's own deadline, so the countdown the volunteer sees, the
/// «+15 min» / «Avbryt auto-stop» buttons and the slot's stop are ONE clock —
/// where the deadline used to be the 240-min backstop and the slot's Stop
/// event ran a second, invisible one.
pub fn minutes_until_stop(stop: &str, now: NaiveDateTime, slot_max: u32) -> u32 {
    let (eh, em) = parse_hm(stop, (12, 0));
    let mut at = now.date().and_hms_opt(eh, em, 0).unwrap_or(now);
    if at <= now {
        at += Duration::days(1);
    }
    let secs = (at - now).num_seconds().max(1) as u32;
    secs.div_ceil(60).clamp(1, slot_cap_minutes(slot_max))
}

/// How long a scheduled recording is PLANNED to run, in minutes: start → stop
/// (past midnight when the stop is earlier), capped by the same max the start
/// is armed with (the slot's `max`, else the real length). `None` for a degenerate
/// start == stop, which is never scheduled. What the preflight disk check
/// sizes the free space against.
pub fn planned_duration_minutes(start: &str, stop: &str, slot_max: u32) -> Option<u32> {
    if is_degenerate(start, stop) {
        return None;
    }
    let (sh, sm) = parse_hm(start, (11, 0));
    let (eh, em) = parse_hm(stop, (12, 0));
    let mut span = (eh * 60 + em) as i64 - (sh * 60 + sm) as i64;
    if span <= 0 {
        span += 24 * 60;
    }
    Some((span as u32).min(slot_cap_minutes(slot_max)))
}

// ─────────────────────────────────────────────────────────────────────────────
//   Types — serde-compatible with the Electron `types/index.ts` interfaces
// ─────────────────────────────────────────────────────────────────────────────

/// A recording window: weekly (the default), one-off (`date`), with optional
/// holidays to skip (`skip_dates`) and optional per-slot recording choices
/// (`options`). Mirrors the Electron `ScheduleSlot` (`types/index.ts:18`):
/// `{ days: number[]; start: string; stop: string; max?: number }` — every
/// field after `max` is new and `#[serde(default)]`, so a profile written by an
/// older build keeps loading as the weekly slot it always was.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "ScheduleSlot.ts")]
#[serde(rename_all = "camelCase")]
pub struct ScheduleSlot {
    /// Active weekdays, 0 = Monday … 6 = Sunday. Ignored when [`Self::date`]
    /// is set (the one date decides the weekday).
    #[serde(default)]
    pub days: Vec<u32>,
    /// Start time `HH:MM` (local wall clock).
    #[serde(default = "default_start")]
    pub start: String,
    /// Stop time `HH:MM` (local wall clock). May be < start (crosses midnight).
    #[serde(default = "default_stop")]
    pub stop: String,
    /// Optional hard cap in minutes for this slot's recording length.
    #[serde(default)]
    pub max: Option<i32>,
    /// What this slot records differently from the settings. Every field
    /// `None` = «som vanlig». An unreadable value loses only itself (a beta
    /// that stored a quality this build does not know, then rolled back, must
    /// not cost the Sunday slot).
    #[serde(default, deserialize_with = "lenient_options")]
    pub options: SlotOptions,
    /// «Bare denne datoen» (`YYYY-MM-DD`): the slot runs once, on this local
    /// date, and `days` is ignored. `None` = weekly.
    #[serde(default)]
    #[ts(type = "string | null")]
    pub date: Option<NaiveDate>,
    /// «Hopp over»: local START dates (`YYYY-MM-DD`) on which this slot does
    /// not run — a holiday. Past entries are pruned on save.
    #[serde(default, deserialize_with = "lenient_dates")]
    #[ts(type = "Array<string>")]
    pub skip_dates: Vec<NaiveDate>,
}

/// Which of the three audio-quality cards a slot picks (`SheetMore`'s
/// `QUALITY`): each is a `format` + `bitrate` pair that the global settings
/// write together, so the slot holds the pair as one id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "AudioQuality.ts")]
#[serde(rename_all = "camelCase")]
pub enum AudioQuality {
    /// «God»: MP3 · 256 kbps.
    Mp3,
    /// «Best»: FLAC.
    Flac,
    /// «Arkiv»: WAV.
    Wav,
}

impl AudioQuality {
    /// The output format this card writes.
    pub fn format(self) -> crate::settings::FileFormat {
        use crate::settings::FileFormat;
        match self {
            AudioQuality::Mp3 => FileFormat::Mp3,
            AudioQuality::Flac => FileFormat::Flac,
            AudioQuality::Wav => FileFormat::Wav,
        }
    }

    /// The bitrate the card writes with its format; `None` = lossless (the
    /// stored bitrate is left alone, nothing reads it).
    pub fn bitrate(self) -> Option<&'static str> {
        match self {
            AudioQuality::Mp3 => Some("256"),
            AudioQuality::Flac | AudioQuality::Wav => None,
        }
    }
}

/// A camera chosen for one slot — the same pair the settings keep
/// (`video_device_name` / `video_device_index`): the recorder opens by NAME,
/// the index only tells «video is on» checks that a camera is configured.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "SlotCamera.ts")]
#[serde(rename_all = "camelCase")]
pub struct SlotCamera {
    pub name: String,
    #[serde(default)]
    pub index: Option<i32>,
}

/// A microphone chosen for one slot — the pair the settings keep
/// (`device_id` / `device_name`); the recorder matches by NAME.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "SlotAudioDevice.ts")]
#[serde(rename_all = "camelCase")]
pub struct SlotAudioDevice {
    #[serde(default)]
    pub id: Option<String>,
    pub name: String,
}

/// What one slot records differently from the global settings (C1). Every
/// field is optional and `None` means «som vanlig» — the slot follows the
/// settings, so a slot with `SlotOptions::default()` behaves byte-identically
/// to a slot from before this existed. The overlay itself is
/// [`crate::settings::Settings::with_slot_options`].
///
/// Stored with the settings and read only in Rust (security finding E1: the
/// renderer never hands the engine a set of options, only saves settings).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "SlotOptions.ts")]
#[serde(rename_all = "camelCase")]
pub struct SlotOptions {
    /// File/title name, e.g. «Gudstjeneste».
    #[serde(default, deserialize_with = "lenient_opt")]
    pub name: Option<String>,
    /// Video on/off for this slot. `Some(true)` needs a camera: [`Self::camera`],
    /// else the settings' camera.
    #[serde(default, deserialize_with = "lenient_opt")]
    pub video: Option<bool>,
    #[serde(default, deserialize_with = "lenient_opt")]
    pub camera: Option<SlotCamera>,
    #[serde(default, deserialize_with = "lenient_opt")]
    pub video_quality: Option<crate::capture::VideoQuality>,
    #[serde(default, deserialize_with = "lenient_opt")]
    pub audio_quality: Option<AudioQuality>,
    #[serde(default, deserialize_with = "lenient_opt")]
    pub audio_device: Option<SlotAudioDevice>,
    #[serde(default, deserialize_with = "lenient_opt")]
    pub stop_on_silence: Option<bool>,
    /// Auto-split interval in minutes, 0 = off.
    #[serde(default, deserialize_with = "lenient_opt")]
    pub split_minutes: Option<u32>,
    /// Pre-roll in seconds, 0 = off.
    #[serde(default, deserialize_with = "lenient_opt")]
    pub pre_roll_seconds: Option<u32>,
}

impl SlotOptions {
    /// True when nothing is overridden (the slot follows the settings).
    pub fn is_default(&self) -> bool {
        *self == SlotOptions::default()
    }
}

/// An optional field that reads or is `None`: a value this build cannot read
/// costs that one field and nothing else.
fn lenient_opt<'de, D, T>(de: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let raw = serde_json::Value::deserialize(de)?;
    Ok(serde_json::from_value(raw).unwrap_or(None))
}

/// [`SlotOptions`] that is not an object (or whose object cannot be read at
/// all) is «som vanlig», never a dropped slot.
fn lenient_options<'de, D>(de: D) -> Result<SlotOptions, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw = serde_json::Value::deserialize(de)?;
    Ok(serde_json::from_value(raw).unwrap_or_default())
}

/// A list of dates where one unreadable entry is dropped, not the slot.
fn lenient_dates<'de, D>(de: D) -> Result<Vec<NaiveDate>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw = serde_json::Value::deserialize(de)?;
    Ok(match raw {
        serde_json::Value::Array(items) => items
            .into_iter()
            .filter_map(|v| serde_json::from_value::<NaiveDate>(v).ok())
            .collect(),
        _ => Vec::new(),
    })
}

/// The longest slot name kept (a file name must stay short).
pub const SLOT_NAME_MAX_CHARS: usize = 60;
/// The most skipped dates one slot keeps.
pub const SKIP_DATES_MAX: usize = 100;
/// How long after its day a one-off slot or a skipped date is kept: the
/// missed-check looks back a day, so two days of grace.
pub const PAST_GRACE_DAYS: i64 = 2;

impl Default for ScheduleSlot {
    fn default() -> Self {
        ScheduleSlot::weekly(Vec::new(), DEFAULT_START, DEFAULT_STOP)
    }
}

impl ScheduleSlot {
    /// The slot as the UI makes a new weekly one: no options, no date.
    pub fn weekly(days: Vec<u32>, start: &str, stop: &str) -> Self {
        ScheduleSlot {
            days,
            start: start.to_string(),
            stop: stop.to_string(),
            max: None,
            options: SlotOptions::default(),
            date: None,
            skip_dates: Vec::new(),
        }
    }

    /// The weekdays this slot starts on: its one date's weekday for a one-off,
    /// else `days`.
    pub fn effective_days(&self) -> Vec<u32> {
        match self.date {
            Some(d) => vec![d.weekday().num_days_from_monday()],
            None => self.days.clone(),
        }
    }

    /// Does this slot START on `date`? Weekly: the weekday is one of `days`.
    /// One-off: it is the date. A skipped date never starts.
    pub fn starts_on(&self, date: NaiveDate) -> bool {
        if self.skip_dates.contains(&date) {
            return false;
        }
        match self.date {
            Some(d) => d == date,
            None => self.days.contains(&date.weekday().num_days_from_monday()),
        }
    }

    /// Tidy what the user typed: a trimmed, bounded name (an empty one is
    /// «som vanlig»), bounded numbers, and sorted, de-duplicated, bounded
    /// skipped dates. Pure; runs from `Settings::validate`.
    pub fn normalize(&mut self) {
        // A one-off is its date. Written with `days: []` it is NEVER a weekly
        // slot to an older build (which reads `days` and knows no `date`);
        // with a weekday in `days` it would repeat every week there.
        if self.date.is_some() {
            self.days.clear();
        }
        let o = &mut self.options;
        o.name = o
            .name
            .take()
            .map(|n| {
                n.trim()
                    .chars()
                    .take(SLOT_NAME_MAX_CHARS)
                    .collect::<String>()
            })
            .filter(|n| !n.is_empty());
        o.split_minutes = o.split_minutes.map(|m| m.min(480));
        o.pre_roll_seconds = o.pre_roll_seconds.map(|s| s.min(60));
        o.camera = o.camera.take().filter(|c| !c.name.trim().is_empty());
        o.audio_device = o.audio_device.take().filter(|d| !d.name.trim().is_empty());
        self.skip_dates.sort();
        self.skip_dates.dedup();
        self.skip_dates.truncate(SKIP_DATES_MAX);
    }

    /// Drop what is long past: skipped dates before `today − grace`. A past
    /// one-off slot is removed by [`prune_past_slots`].
    fn prune_skip_dates(&mut self, today: NaiveDate) {
        let cutoff = today - Duration::days(PAST_GRACE_DAYS);
        self.skip_dates.retain(|d| *d >= cutoff);
    }
}

/// Remove one-off slots whose day is long past and prune every slot's old
/// skipped dates. Returns whether anything changed. The shell calls it on save
/// with the local date (this module has no clock).
pub fn prune_past_slots(slots: &mut Vec<ScheduleSlot>, today: NaiveDate) -> bool {
    let before = slots.clone();
    let cutoff = today - Duration::days(PAST_GRACE_DAYS);
    slots.retain(|s| s.date.is_none_or(|d| d >= cutoff));
    for s in slots.iter_mut() {
        s.prune_skip_dates(today);
    }
    *slots != before
}

fn default_start() -> String {
    DEFAULT_START.to_string()
}
fn default_stop() -> String {
    DEFAULT_STOP.to_string()
}

// ─────────────────────────────────────────────────────────────────────────────
//   Parsing
// ─────────────────────────────────────────────────────────────────────────────

/// Parse `"HH:MM"` → `(hour, minute)`, falling back to `fallback` when the
/// string is empty or either component is missing/non-numeric.
///
/// The Electron code does `(slot.start || '11:00').split(':').map(Number)` and
/// passes the result to `Date.setHours`. We are stricter about garbage (a
/// half-formed `"9"` becomes the fallback rather than an `Invalid Date`), but
/// agree on every well-formed `HH:MM` and on the empty-string default.
pub fn parse_hm(s: &str, fallback: (u32, u32)) -> (u32, u32) {
    if s.trim().is_empty() {
        return fallback;
    }
    let mut parts = s.split(':');
    let h = parts.next().and_then(|p| p.trim().parse::<u32>().ok());
    let m = parts.next().and_then(|p| p.trim().parse::<u32>().ok());
    match (h, m) {
        (Some(h), Some(m)) if h < 24 && m < 60 => (h, m),
        _ => fallback,
    }
}

/// Weekday of `dt` in the UI convention (0 = Monday … 6 = Sunday).
pub fn weekday_mon0(dt: NaiveDateTime) -> u32 {
    dt.weekday().num_days_from_monday()
}

fn at_time(dt: NaiveDateTime, h: u32, m: u32) -> Option<NaiveDateTime> {
    dt.date().and_hms_opt(h, m, 0)
}

// ─────────────────────────────────────────────────────────────────────────────
//   Active-now (late-start) detection
// ─────────────────────────────────────────────────────────────────────────────

/// Whether [`slot_active_start`] finds an occurrence in progress.
#[cfg(test)]
pub fn slot_is_active_now(slot: &ScheduleSlot, now: NaiveDateTime, window_ms: i64) -> bool {
    slot_active_start(slot, now, window_ms).is_some()
}

/// The START of the occurrence [`slot_is_active_now`] found active — the
/// instant the plan said the recording begins (not `now`). `None` = not active.
pub fn slot_active_start(
    slot: &ScheduleSlot,
    now: NaiveDateTime,
    window_ms: i64,
) -> Option<NaiveDateTime> {
    active_start_on_dates(
        &slot.start,
        &slot.stop,
        |d| slot.starts_on(d),
        now,
        window_ms,
    )
}

/// The late-start test, with «does the slot start on this DATE?» as a
/// predicate: today, or — for a crossing slot where `now` is in the early hours
/// — yesterday (the 23:00–01:00 slot is still active at 00:10). The Electron
/// port checked only `today == d` with a same-day stop, so a crossing slot could
/// never late-start: `now < stop_t` went false the instant `now >= start`.
fn active_start_on_dates(
    start: &str,
    stop: &str,
    starts_on: impl Fn(NaiveDate) -> bool,
    now: NaiveDateTime,
    window_ms: i64,
) -> Option<NaiveDateTime> {
    let (sh, sm) = parse_hm(start, (11, 0));
    let (eh, em) = parse_hm(stop, (12, 0));
    let crosses = crosses_midnight(start, stop);
    let mut candidates = vec![now];
    if crosses {
        candidates.push(now - Duration::days(1));
    }
    for day in candidates {
        if !starts_on(day.date()) {
            continue;
        }
        let Some(start_t) = at_time(day, sh, sm) else {
            continue;
        };
        // The stop belongs to the day AFTER the start for a crossing slot.
        let stop_t =
            at_time(start_t, eh, em).map(|t| if crosses { t + Duration::days(1) } else { t });
        let Some(stop_t) = stop_t else { continue };
        let late = (now - start_t).num_milliseconds();
        if late >= 0 && late <= window_ms && now < stop_t {
            return Some(start_t);
        }
    }
    None
}

// ─────────────────────────────────────────────────────────────────────────────
//   Slot shape helpers
// ─────────────────────────────────────────────────────────────────────────────

/// True if the stop time is earlier in the day than the start time, i.e. the
/// recording runs past midnight into the next day. (`scheduler.ts:87`.)
pub fn crosses_midnight(start: &str, stop: &str) -> bool {
    let (sh, sm) = parse_hm(start, (11, 0));
    let (eh, em) = parse_hm(stop, (12, 0));
    eh < sh || (eh == sh && em < sm)
}

/// True if start == stop. Such a slot is rejected by the scheduler because the
/// crosses-midnight branch would otherwise turn it into a 24-h recording
/// (`scheduler.ts:73`). The UI blocks it; this guards direct/imported edits.
pub fn is_degenerate(start: &str, stop: &str) -> bool {
    let (sh, sm) = parse_hm(start, (11, 0));
    let (eh, em) = parse_hm(stop, (12, 0));
    sh == eh && sm == em
}

// ─────────────────────────────────────────────────────────────────────────────
//   Lead-time offset (reminder + background preflight)
// ─────────────────────────────────────────────────────────────────────────────

/// A weekday/time computed by subtracting a lead from a start time, wrapping to
/// the previous day when the lead crosses midnight.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LeadEvent {
    /// Weekday 0 = Monday … 6 = Sunday.
    pub weekday: u32,
    pub hour: u32,
    pub minute: u32,
}

/// Given a start at `(sh, sm)` on `weekday`, return the (weekday, hour, minute)
/// of the event `lead_min` minutes earlier. If the subtraction pushes before
/// 00:00 the weekday shifts back one day. Direct port of the reminder/preflight
/// offset math at `scheduler.ts:127` and `:142`.
pub fn lead_event(weekday: u32, sh: u32, sm: u32, lead_min: i32) -> LeadEvent {
    let total = sh as i32 * 60 + sm as i32 - lead_min;
    let norm = total.rem_euclid(1440);
    let h = (norm / 60) as u32;
    let m = (norm % 60) as u32;
    let wd = if total < 0 {
        (weekday + 6) % 7
    } else {
        weekday
    };
    LeadEvent {
        weekday: wd,
        hour: h,
        minute: m,
    }
}

// ─────────────────────────────────────────────────────────────────────────────
//   Occurrence math
// ─────────────────────────────────────────────────────────────────────────────

/// The earliest datetime > `now` that lands on `weekday` (0 = Mon … 6 = Sun) at
/// `h:m`. If today is the weekday but the time has already passed, returns the
/// occurrence one week out. Mirrors what node-schedule's `nextInvocation` would
/// report for a weekly rule.
pub fn next_occurrence(weekday: u32, h: u32, m: u32, now: NaiveDateTime) -> Option<NaiveDateTime> {
    let today = weekday_mon0(now);
    let mut days_ahead = (weekday as i64 - today as i64).rem_euclid(7);
    let today_at = at_time(now, h, m)?;
    if days_ahead == 0 && today_at <= now {
        days_ahead = 7;
    }
    (now.date() + Duration::days(days_ahead)).and_hms_opt(h, m, 0)
}

/// The latest datetime ≤ `now` that lands on `weekday` at `h:m`. Direct port of
/// `scheduler.ts` `mostRecentOccurrence`.
pub fn most_recent_occurrence(
    weekday: u32,
    h: u32,
    m: u32,
    now: NaiveDateTime,
) -> Option<NaiveDateTime> {
    let today = weekday_mon0(now);
    let mut days_back = (today as i64 - weekday as i64).rem_euclid(7);
    let today_at = at_time(now, h, m)?;
    if days_back == 0 && today_at > now {
        days_back = 7;
    }
    (now.date() - Duration::days(days_back)).and_hms_opt(h, m, 0)
}

/// −1 when a lead event landed on the day BEFORE its start day, else 0.
fn lead_day_offset(start_weekday: u32, lead_weekday: u32) -> i64 {
    if lead_weekday == start_weekday { 0 } else { -1 }
}

/// [`next_occurrence`] for one start weekday of `slot`, honouring a one-off
/// `date` (the weekday is then ignored: the date IS the occurrence, once, and
/// only while it is ahead) and the `skip_dates` (a skipped week rolls on to the
/// next). `day_offset` is how many days the EVENT lies from the slot's START
/// day — +1 for the stop of a slot that crosses midnight, −1 for a reminder or
/// preflight whose lead crosses back over midnight — so a skipped START date
/// takes its stop, reminder and preflight with it.
pub fn next_slot_occurrence(
    slot: &ScheduleSlot,
    weekday: u32,
    h: u32,
    m: u32,
    day_offset: i64,
    now: NaiveDateTime,
) -> Option<NaiveDateTime> {
    if let Some(date) = slot.date {
        if slot.skip_dates.contains(&date) {
            return None;
        }
        let at = (date + Duration::days(day_offset)).and_hms_opt(h, m, 0)?;
        return (at > now).then_some(at);
    }
    let mut from = now;
    // A year of skipped weeks at most (SKIP_DATES_MAX is far fewer).
    for _ in 0..60 {
        let occ = next_occurrence(weekday, h, m, from)?;
        let start_date = occ.date() - Duration::days(day_offset);
        if !slot.skip_dates.contains(&start_date) {
            return Some(occ);
        }
        from = occ;
    }
    None
}

/// [`most_recent_occurrence`] for one start weekday of `slot` (START only):
/// a one-off yields its date while that is not ahead; a skipped date yields
/// `None` — nothing was planned that day, so nothing can have been missed.
pub fn most_recent_slot_occurrence(
    slot: &ScheduleSlot,
    weekday: u32,
    h: u32,
    m: u32,
    now: NaiveDateTime,
) -> Option<NaiveDateTime> {
    let cand = match slot.date {
        Some(date) => date.and_hms_opt(h, m, 0).filter(|c| *c <= now)?,
        None => most_recent_occurrence(weekday, h, m, now)?,
    };
    (!slot.skip_dates.contains(&cand.date())).then_some(cand)
}

// ─────────────────────────────────────────────────────────────────────────────
//   Upcoming / next selection
// ─────────────────────────────────────────────────────────────────────────────

/// All future START occurrences (one per active slot-weekday, plus each future
/// special) within `days_ahead` days of `now`, sorted ascending. Drives wake
/// scheduling and the "next 14 days" UI. Mirrors `getUpcomingDates`: one entry
/// per recurrence job (its single next invocation), bounded by the cutoff.
pub fn upcoming_dates(
    slots: &[ScheduleSlot],
    now: NaiveDateTime,
    days_ahead: i64,
) -> Vec<NaiveDateTime> {
    let cutoff = now + Duration::days(days_ahead);
    let mut out: Vec<NaiveDateTime> = Vec::new();

    for slot in slots {
        if is_degenerate(&slot.start, &slot.stop) {
            continue;
        }
        let (sh, sm) = parse_hm(&slot.start, (11, 0));
        for d in slot.effective_days() {
            if let Some(inv) = next_slot_occurrence(slot, d, sh, sm, 0, now)
                && inv > now
                && inv < cutoff
            {
                out.push(inv);
            }
        }
    }
    out.sort();
    out
}

/// The single nearest future START across all slots, or `None` if
/// nothing is scheduled ahead. Port of `getNextRecording` (minus the job key).
pub fn next_recording(slots: &[ScheduleSlot], now: NaiveDateTime) -> Option<NaiveDateTime> {
    let mut best: Option<NaiveDateTime> = None;
    let mut consider = |dt: NaiveDateTime| {
        if dt > now && best.map(|b| dt < b).unwrap_or(true) {
            best = Some(dt);
        }
    };
    for slot in slots {
        if is_degenerate(&slot.start, &slot.stop) {
            continue;
        }
        let (sh, sm) = parse_hm(&slot.start, (11, 0));
        for d in slot.effective_days() {
            if let Some(inv) = next_slot_occurrence(slot, d, sh, sm, 0, now) {
                consider(inv);
            }
        }
    }
    best
}

// ─────────────────────────────────────────────────────────────────────────────
//   Upcoming-event enumeration (drives the supervisor timer loop)
// ─────────────────────────────────────────────────────────────────────────────

/// What a [`ScheduledEvent`] tells the supervisor to do when its time arrives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScheduledEventKind {
    /// Begin recording the source slot.
    Start,
    /// Stop the current recording.
    Stop,
    /// Fire the "recording starts in N minutes" reminder notification.
    Reminder,
    /// Run the background preflight check (`PREFLIGHT_LEAD_MIN` before start).
    Preflight,
}

impl ScheduledEventKind {
    /// Firing order among events that share the same instant: a Stop goes
    /// first so a recording that ends exactly when the next one begins (a
    /// 11:00–12:30 slot and a 12:30–13:30 special) is closed before the
    /// follow-up Start looks for a free recorder; the lead-in notices come last.
    pub fn fire_rank(self) -> u8 {
        match self {
            ScheduledEventKind::Stop => 0,
            ScheduledEventKind::Start => 1,
            ScheduledEventKind::Reminder => 2,
            ScheduledEventKind::Preflight => 3,
        }
    }
}

/// A single timed action the scheduler supervisor should perform. The shell
/// sorts these, sleeps until the nearest, fires it, then recomputes — so this
/// enumeration replaces the per-job node-schedule timers from the Electron
/// build with one deterministic, testable list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduledEvent {
    /// When to fire (local wall clock).
    pub at: NaiveDateTime,
    /// What to do.
    pub kind: ScheduledEventKind,
    /// Which slot this came from (index into the input slices).
    pub source: TriggerKind,
}

/// Enumerate every START/STOP/REMINDER/PREFLIGHT moment within `horizon_days`
/// of `now`, sorted ascending by time (and, within the same instant, Stop <
/// Start < Reminder < Preflight). The supervisor sleeps until the first entry,
/// fires every event that is due ([`events_due`]), and re-enumerates from the
/// moment it fired ([`enumeration_base`]) — so a fired event naturally drops
/// off (its next occurrence rolls a week/horizon out) while a sibling at the
/// same instant is not mistaken for the past. Mirrors the set of timers
/// `reschedule()` registers in `scheduler.ts`, minus the DST-gap *warning*
/// (which is a node-schedule artefact handled in the shell, not a decision).
///
/// - Degenerate slots (start == stop) contribute nothing (Electron skips them).
/// - `reminder_min == 0` suppresses REMINDER events (the Electron `reminderMin > 0` guard).
/// - STOP events are emitted for the slot's stop time even when the
///   matching start has already passed, exactly like the Electron stop job —
///   so an app launched mid-service still stops on time. `STOP` is idempotent
///   in the shell (a no-op when nothing is recording).
pub fn upcoming_events(
    slots: &[ScheduleSlot],
    now: NaiveDateTime,
    reminder_min: i32,
    horizon_days: i64,
) -> Vec<ScheduledEvent> {
    let cutoff = now + Duration::days(horizon_days);
    let mut out: Vec<ScheduledEvent> = Vec::new();

    let mut push = |at: Option<NaiveDateTime>, kind, source| {
        if let Some(at) = at
            && at > now
            && at < cutoff
        {
            out.push(ScheduledEvent { at, kind, source });
        }
    };

    for (i, slot) in slots.iter().enumerate() {
        if is_degenerate(&slot.start, &slot.stop) {
            continue;
        }
        let (sh, sm) = parse_hm(&slot.start, (11, 0));
        let (eh, em) = parse_hm(&slot.stop, (12, 0));
        let crosses = crosses_midnight(&slot.start, &slot.stop);
        let src = TriggerKind::Slot(i);
        for d in slot.effective_days() {
            push(
                next_slot_occurrence(slot, d, sh, sm, 0, now),
                ScheduledEventKind::Start,
                src,
            );
            let stop_wd = if crosses { (d + 1) % 7 } else { d };
            push(
                next_slot_occurrence(slot, stop_wd, eh, em, i64::from(crosses), now),
                ScheduledEventKind::Stop,
                src,
            );
            if reminder_min > 0 {
                let le = lead_event(d, sh, sm, reminder_min);
                push(
                    next_slot_occurrence(
                        slot,
                        le.weekday,
                        le.hour,
                        le.minute,
                        lead_day_offset(d, le.weekday),
                        now,
                    ),
                    ScheduledEventKind::Reminder,
                    src,
                );
            }
            let pf = lead_event(d, sh, sm, PREFLIGHT_LEAD_MIN);
            push(
                next_slot_occurrence(
                    slot,
                    pf.weekday,
                    pf.hour,
                    pf.minute,
                    lead_day_offset(d, pf.weekday),
                    now,
                ),
                ScheduledEventKind::Preflight,
                src,
            );
        }
    }

    // Stable and total: events at the same instant fire in a fixed order,
    // whatever order the slots happened to be listed in.
    out.sort_by_key(|e| (e.at, e.kind.fire_rank()));
    out
}

/// Every event in `events` (sorted, as [`upcoming_events`] returns them) that
/// is due at `fire_at`, in firing order. The supervisor fires ALL of them in
/// one go: firing only `events.first()` and re-enumerating from «now» made the
/// siblings that share its instant look like the past, so a recording starting
/// the moment another one ends was never started.
pub fn events_due(events: &[ScheduledEvent], fire_at: NaiveDateTime) -> Vec<ScheduledEvent> {
    events
        .iter()
        .take_while(|e| e.at <= fire_at)
        .cloned()
        .collect()
}

/// Whether a due event still fires after the late-start net (`check_missed`)
/// has just run on waking from an oversleep. The net already started whatever
/// is inside its window, so a stale Start would be a false «skipped» or a
/// second start, and a stale Reminder/Preflight is noise; a Stop still fires,
/// so a recording the net started late is not left to the max-duration
/// backstop. Without the net (a normal wake) everything due fires.
pub fn fire_after_missed_net(kind: ScheduledEventKind, net_ran: bool) -> bool {
    !net_ran || kind == ScheduledEventKind::Stop
}

/// The longest a scheduled Start waits for a Stop fired just before it to
/// release the recorder: the stop's finalise bound plus a margin.
pub const STOP_SETTLE_MS: u64 = crate::timeouts::RecorderTimeouts::STOP_FINALIZE_MS + 15_000;

/// How far from the wall clock a recorded fire time may be and still anchor
/// the next enumeration. Past it the fire is old news (or the clock jumped).
/// Derived from [`STOP_SETTLE_MS`]: a fire group that waited out a whole
/// Stop→Start settle ends that long after its anchor, and an event that came
/// due meanwhile must still count as unfired.
pub const FIRE_ANCHOR_WINDOW_SECS: i64 = (STOP_SETTLE_MS / 1000) as i64 + 60;

/// How far BEHIND a recorded fire time the wall clock may have been stepped
/// and the fire still anchor the enumeration. The case it exists for is the
/// autumn DST change: at 03:00 the local clock returns to 02:00, so an event
/// at 02:30 that fired in the first pass is enumerated again in the repeated
/// hour and would fire a second time. 90 min covers the one-hour step plus
/// the settle margin; a bigger jump back is a clock correction, not a repeat.
pub const FIRE_ANCHOR_CLOCK_STEP_BACK_SECS: i64 = 90 * 60;

/// The instant [`upcoming_events`] should enumerate from. After a fire it is
/// the fire time rather than `now`: anything strictly after it has not been
/// fired yet — including an event that came due while the fire itself was
/// busy (a start can take seconds) — and nothing at or before it is fired
/// twice, which includes a wall-clock hour that repeats (see
/// [`FIRE_ANCHOR_CLOCK_STEP_BACK_SECS`]). Without a recent fire it is simply
/// `now`.
pub fn enumeration_base(now: NaiveDateTime, fired_through: Option<NaiveDateTime>) -> NaiveDateTime {
    match fired_through {
        Some(f) => {
            let ahead_secs = (f - now).num_seconds();
            if (-FIRE_ANCHOR_WINDOW_SECS..=FIRE_ANCHOR_CLOCK_STEP_BACK_SECS).contains(&ahead_secs) {
                f
            } else {
                now
            }
        }
        None => now,
    }
}

/// How old the previous pass's watermark may be and still be enumerated from.
/// The loop passes every 20 s near an event, so anything older means the
/// process did not run (sleep, a wedge, a clock jump) and the late-start net
/// (`check_missed`) is the one to judge what passed. Same bound as a fire
/// anchor: a fire group that waited out a Stop→Start settle is not «old».
pub const LOOKBACK_MAX_SECS: i64 = FIRE_ANCHOR_WINDOW_SECS;

/// What the supervisor remembers between its passes, so that an event cannot
/// fall between two of them.
///
/// [`upcoming_events`] lists only what is strictly AFTER the instant it is
/// given. The loop used to give it «now»: a sleep that ended a few
/// milliseconds before a start, followed by a settings read that ended after
/// it, made the start roll to next week without a word. The cursor keeps the
/// instant up to which everything has been dealt with, and what it was waiting
/// for, and lists anything in between as overdue — to be fired now.
#[derive(Debug, Clone, Default)]
pub struct EventCursor {
    /// When the last group of events fired (see [`enumeration_base`]).
    fired_through: Option<NaiveDateTime>,
    /// Nothing at or before this instant is left unfired.
    seen_through: Option<NaiveDateTime>,
    /// What the previous pass listed. `None` before the first pass.
    awaited: Option<Vec<(NaiveDateTime, ScheduledEventKind)>>,
}

impl EventCursor {
    /// The events for this pass, sorted as [`upcoming_events`] sorts them.
    /// Entries at or before `now` are overdue and must be fired at once.
    ///
    /// An overdue entry is listed only when the previous pass was already
    /// waiting for it: a time the volunteer has just typed in, or switched on
    /// again, after it passed, is not a start that slipped between two passes.
    pub fn events(
        &mut self,
        slots: &[ScheduleSlot],
        now: NaiveDateTime,
        reminder_min: i32,
        horizon_days: i64,
    ) -> Vec<ScheduledEvent> {
        // A fire still anchors by the rules of `enumeration_base`, so nothing
        // fired is listed again (the repeated autumn hour included).
        let recent_fire = self
            .fired_through
            .filter(|f| enumeration_base(now, Some(*f)) == *f);
        // A watermark AHEAD of the clock means the clock was set back: it says
        // nothing about what is due now.
        let seen = self
            .seen_through
            .filter(|s| *s <= now && (now - *s).num_seconds() <= LOOKBACK_MAX_SECS);
        let base = match seen {
            Some(s) => recent_fire.map_or(s, |f| f.max(s)),
            None => recent_fire.unwrap_or(now),
        };

        let mut events: Vec<ScheduledEvent> = Vec::new();
        if base < now {
            events = upcoming_events(slots, base, reminder_min, horizon_days);
            events.retain(|e| {
                e.at <= now
                    && self
                        .awaited
                        .as_ref()
                        .is_none_or(|a| a.contains(&(e.at, e.kind)))
            });
        }
        let overdue = !events.is_empty();
        events.extend(upcoming_events(
            slots,
            base.max(now),
            reminder_min,
            horizon_days,
        ));

        self.seen_through = Some(if overdue { base } else { now });
        self.awaited = Some(events.iter().map(|e| (e.at, e.kind)).collect());
        events
    }

    /// Everything due at `fire_at` has been fired.
    pub fn fired(&mut self, fire_at: NaiveDateTime) {
        self.fired_through = Some(fire_at);
        self.seen_through = Some(self.seen_through.map_or(fire_at, |s| s.max(fire_at)));
    }

    /// The late-start net has judged everything up to `at`: what passed before
    /// it is its business, not an overdue event.
    pub fn net_ran(&mut self, at: NaiveDateTime) {
        self.seen_through = Some(at);
    }
}

// ─────────────────────────────────────────────────────────────────────────────
//   Missed-recording look-back + active-trigger detection
// ─────────────────────────────────────────────────────────────────────────────

/// Which scheduled item a missed-check found active right now, with the dedup
/// key the [`missed_recordings`] pass uses to avoid double-counting it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveTrigger {
    /// The occurrence's planned START (not `now`): what history, the take log
    /// and a claimed session are held against to see whether it already ran.
    pub when: NaiveDateTime,
    /// Index into the originating slots slice.
    pub kind: TriggerKind,
    /// Stable dedup key shared with [`missed_recordings`].
    pub key: String,
}

/// What an [`ActiveTrigger`] came from: a weekly slot, or the transient
/// «Test planen» take (never produced by the enumeration — the shell injects it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TriggerKind {
    Slot(usize),
    Test,
}

/// Dedup key for a slot occurrence — `slot:<weekday>:<start>-<stop>`. Internal
/// to this module (both [`active_within`] and [`missed_recordings`] use it), so
/// the exact shape only has to be self-consistent.
fn slot_key(slot: &ScheduleSlot, when: NaiveDateTime) -> String {
    match slot.date {
        // A one-off is its DATE; the weekday key would also match the weekly
        // slot of the same time.
        Some(date) => format!("slot:{date}:{}-{}", slot.start, slot.stop),
        None => format!("slot:{}:{}-{}", weekday_mon0(when), slot.start, slot.stop),
    }
}

/// Slots whose start time is within the late-start `window_ms` of
/// `now`. ALL of them, deliberately: every occurrence in here has been *handled*
/// by this pass and must therefore be fed to [`missed_recordings`] as
/// `triggered`, whether or not it is the one that got the microphone.
///
/// Which single one that is, is [`late_start_choice`]'s decision — see there for
/// why "each of these is started" was never a thing the recorder could do.
/// Mirrors the trigger half of `checkMissedRecordings`.
pub fn active_within(
    slots: &[ScheduleSlot],
    now: NaiveDateTime,
    window_ms: i64,
) -> Vec<ActiveTrigger> {
    let mut out = Vec::new();
    for (i, slot) in slots.iter().enumerate() {
        if let Some(when) = slot_active_start(slot, now, window_ms) {
            out.push(ActiveTrigger {
                when,
                kind: TriggerKind::Slot(i),
                key: slot_key(slot, now),
            });
        }
    }
    out
}

/// The ONE trigger a late-start pass may act on — the first of `active`, or
/// `None` when the recorder is already busy.
///
/// ## Why one, and why this is a decision rather than a loop
///
/// The recorder has a single session. `RecorderEngine::start` begins by stopping
/// whatever is running, so "start each active trigger" does not mean two
/// recordings — it means the second start *kills* the first, and the church is
/// left with a 200 ms fragment plus a recording that began late by however long
/// the first take lasted. That is exactly what happened at 11:20 on a Sunday
/// with a weekly slot and a hand-entered special at the same time: `check_missed`
/// read the engine state ONCE before its loop, so both triggers passed a guard
/// that had gone stale the moment the first one started (F1 finding A4).
///
/// Re-reading the state inside the loop would have fixed the symptom. Returning
/// at most one trigger fixes the shape: there is no longer a loop for a later
/// edit to re-break, and the invariant "a pass starts at most one recording" is
/// a property of this function that a test can hold, instead of a discipline the
/// shell has to keep.
///
/// ## Which one
///
/// The FIRST — which, given [`active_within`]'s order, means a weekly slot beats
/// a special at the same minute. Not because a slot deserves it, but because
/// that is what the on-time path already does: [`upcoming_events`] sorts stably
/// by time with slots pushed first, so `fire()` starts the slot and skips the
/// special as "a recording is already active". A service must produce the same
/// file whether the app was running at 11:00 or launched at 11:20.
///
/// (Note that the buggy behaviour produced the opposite — the special, started
/// second, was the survivor. Aligning on the on-time path therefore changes
/// which of two same-minute entries names the file. Two entries for one service
/// is a schedule mistake either way; the app now makes the same mistake twice
/// instead of two different ones, and stops destroying a take to do it.)
///
/// `already_recording` is the caller's FRESH reading of the engine — the whole
/// point of the finding is that a stale one is worthless.
pub fn late_start_choice(
    active: &[ActiveTrigger],
    already_recording: bool,
) -> Option<&ActiveTrigger> {
    if already_recording {
        return None;
    }
    active.first()
}

/// Does something already account for the occurrence starting at `when`, so a
/// late start would be a SECOND recording of the same service?
///
/// The operator who started the service by hand (or whose on-time take ran) and
/// stopped it at 11:25 must not get a fresh recording at 11:26 because the
/// late-start window (60 min) is still open. «Accounts for» is any of: a
/// history row starting within [`HISTORY_COVER_MS`] of `when` (the take exists),
/// a recording known to be running or crash-recovering ([`CoveredWindow`]), a
/// take-log line of a take that RAN (`started_takes`: start times of lines whose
/// outcome was a start — a failed attempt does NOT cover, a late start is
/// exactly its remedy), or a session this slot already claimed
/// (`claimed_at`: when it did, `None` = none).
pub fn late_start_already_covered(
    when: NaiveDateTime,
    history: &[NaiveDateTime],
    covered: &[CoveredWindow],
    started_takes: &[NaiveDateTime],
    claimed_at: Option<NaiveDateTime>,
) -> bool {
    history_covers(history, when)
        || windows_cover(covered, when)
        || history_covers(started_takes, when)
        // A claim at or after the occurrence's start (a little before it for a
        // clock that is a minute fast) is THIS occurrence's; last week's is
        // days older.
        || claimed_at.is_some_and(|c| (c - when).num_milliseconds() >= -HISTORY_COVER_MS)
}

/// A stretch of wall-clock time during which a recording is KNOWN to have been
/// running, even though no history row says so yet.
///
/// Reconstructed from a crash-recovery manifest that startup recovery has not
/// finished with: `start` is the session's own start, `last_seen` the newest
/// evidence on disk that it was still writing (see
/// `recorder::recovery::pending_windows`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CoveredWindow {
    /// When the interrupted session started.
    pub start: NaiveDateTime,
    /// The last moment it was demonstrably still recording. Never before
    /// `start`.
    pub last_seen: NaiveDateTime,
}

/// True if `when` falls inside any window — either close enough to a window's
/// start to be the same occurrence, or inside a stretch that was demonstrably
/// still recording.
///
/// Two clauses because a window answers two different questions. The first
/// mirrors [`history_covers`] exactly (±[`HISTORY_COVER_MS`] of the start),
/// because that is the row this recovery is *about to write*: a pending window
/// is a history entry that has not landed yet. The second catches the occurrence
/// that started while an earlier, longer recording was still running — a special
/// at 11:30 inside an 11:00–12:30 take.
///
/// There is deliberately NO grace after `last_seen`: a recording that ended at
/// 10:00 says nothing about a service at 10:20, and a tail grace here would
/// silently suppress a genuinely missed one.
fn windows_cover(windows: &[CoveredWindow], when: NaiveDateTime) -> bool {
    windows.iter().any(|w| {
        (w.start - when).num_milliseconds().abs() < HISTORY_COVER_MS
            || (when >= w.start && when <= w.last_seen)
    })
}

/// A scheduled recording that the missed-check determined never ran and is too
/// stale to late-start — the shell tells the operator natively and, when a wake
/// was supposed to get the machine up for it, logs it to the wake-failure ring.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissedRecording {
    /// The expected (wall-clock) start time.
    pub when: NaiveDateTime,
    /// The CANONICAL label — Norwegian, frozen. Hashed into the durable
    /// `notify_seen` key that makes the missed notice fire once, so it must not
    /// follow the UI language (see `sundayrec_core::alerts`'s header). What a
    /// person reads is built from [`Self::kind`] instead.
    pub label: String,
    /// What the occurrence was, for wording it in the volunteer's language
    /// (`alerts::missed_label`).
    pub kind: MissedKind,
}

/// What a [`MissedRecording`] was — the facts its sentence is built from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MissedKind {
    /// A weekly slot, by its own start/stop (`"11:00"`, `"13:00"`).
    Weekly { start: String, stop: String },
}

/// Decide which recent slots should be logged as *missed*: they can't be run
/// now (older than the late-start window, or already past their stop time) but
/// are recent enough to matter, isn't already covered by a `triggered` late-start,
/// isn't already present in `history` (within ±30 min), and isn't inside a
/// `covered` window. Direct port of `scheduler.ts` `logMissedRecordings`, plus
/// the `covered` clause Electron never had.
///
/// ## Why `covered` exists (F1 finding A10)
///
/// `history` is the database, and after a crash the database is *behind the
/// truth*. The recording ran; the row that says so is written by startup
/// recovery, which has to concat the fragments first — minutes of ffmpeg for a
/// three-hour service. The missed-check runs at startup too, from its own task,
/// and asked the database a question recovery had not finished answering. The
/// answer was "nothing recorded on Sunday", and that answer becomes a native
/// notification telling a volunteer their recording was lost while it is, in
/// fact, being salvaged in the next process over.
///
/// `covered` is the evidence recovery has not written down yet: one window per
/// unfinalised manifest still on disk. Waiting for recovery to finish instead
/// was considered and rejected — it would gate the late-start net (the thing
/// that rescues the *second half of the sermon*) behind a concat that can take
/// minutes, so an app relaunched at 11:20 would sit still until 11:30. The late
/// start after a crash is WANTED; only the false "was not recorded" is the bug.
///
/// `history`, `covered` and `now` are in the same local-wall `NaiveDateTime`
/// frame — the shell converts stored epoch-ms into local time before calling, so
/// every comparison here is tz-free.
pub fn missed_recordings(
    slots: &[ScheduleSlot],
    now: NaiveDateTime,
    history: &[NaiveDateTime],
    covered: &[CoveredWindow],
    triggered: &HashSet<String>,
) -> Vec<MissedRecording> {
    let mut out = Vec::new();
    let start_cutoff = now - Duration::milliseconds(MISSED_LOG_WINDOW_MS);

    for slot in slots {
        // A degenerate slot is never scheduled (see `upcoming_events`), so it
        // can never have been "missed" either.
        if is_degenerate(&slot.start, &slot.stop) {
            continue;
        }
        let (sh, sm) = parse_hm(&slot.start, (11, 0));
        for d in slot.effective_days() {
            let Some(candidate) = most_recent_slot_occurrence(slot, d, sh, sm, now) else {
                continue;
            };
            let age = (now - candidate).num_milliseconds();
            // Still inside the late-start window AND still running: a late start can
            // take it. A short slot whose stop time has passed (11:00–11:30, woken
            // at 11:45) can no longer be started, and nobody asks again until the
            // next launch — so it is reported now.
            if age <= MISSED_WINDOW_MS
                && slot_active_start(slot, now, MISSED_WINDOW_MS) == Some(candidate)
            {
                continue;
            }
            if candidate < start_cutoff {
                continue; // older than 24 h
            }
            if triggered.contains(&slot_key(slot, candidate)) {
                continue;
            }
            if history_covers(history, candidate) {
                continue;
            }
            if windows_cover(covered, candidate) {
                continue;
            }
            out.push(MissedRecording {
                when: candidate,
                label: format!("Ukentlig opptak ({}–{})", slot.start, slot.stop),
                kind: MissedKind::Weekly {
                    start: slot.start.clone(),
                    stop: slot.stop.clone(),
                },
            });
        }
    }

    out
}

/// True if any history start time is within ±[`HISTORY_COVER_MS`] of `when`.
fn history_covers(history: &[NaiveDateTime], when: NaiveDateTime) -> bool {
    history
        .iter()
        .any(|&h| (h - when).num_milliseconds().abs() < HISTORY_COVER_MS)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dt(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
    }

    #[test]
    fn supervisor_sleep_is_capped() {
        // Far away: capped, then recompute against the clock.
        let week = 7 * 24 * 60 * 60 * 1000;
        assert_eq!(capped_supervisor_sleep_ms(week), MAX_SUPERVISOR_SLEEP_MS);
        // Within the cap: sleep the exact wait.
        assert_eq!(capped_supervisor_sleep_ms(1234), 1234);
        // Exactly at the cap boundary: one sleep covers it.
        assert_eq!(
            capped_supervisor_sleep_ms(MAX_SUPERVISOR_SLEEP_MS),
            MAX_SUPERVISOR_SLEEP_MS
        );
        // Due now: no sleep.
        assert_eq!(capped_supervisor_sleep_ms(0), 0);
    }

    #[test]
    fn scheduled_max_minutes_enforces_a_backstop() {
        // The user's max wins when set.
        assert_eq!(scheduled_max_minutes(90), 90);
        assert_eq!(scheduled_max_minutes(1), 1);
        // No max (0 = "unlimited") → the safety backstop, never 0 (no infinite run).
        assert_eq!(scheduled_max_minutes(0), SCHEDULED_MAX_BACKSTOP_MINUTES);
        const { assert!(SCHEDULED_MAX_BACKSTOP_MINUTES >= 180) };
    }

    // 2026-06-07 is a Sunday; 2026-06-08 a Monday. We anchor weekday tests here.
    // chrono Mon=0 ⇒ Monday 2026-06-08 has weekday_mon0 == 0.
    #[test]
    fn weekday_convention_is_monday_zero() {
        assert_eq!(weekday_mon0(dt("2026-06-08 10:00")), 0); // Mon
        assert_eq!(weekday_mon0(dt("2026-06-09 10:00")), 1); // Tue
        assert_eq!(weekday_mon0(dt("2026-06-07 10:00")), 6); // Sun
    }

    #[test]
    fn parse_hm_handles_defaults_and_garbage() {
        assert_eq!(parse_hm("09:30", (11, 0)), (9, 30));
        assert_eq!(parse_hm("", (11, 0)), (11, 0));
        assert_eq!(parse_hm("   ", (11, 0)), (11, 0));
        assert_eq!(parse_hm("9", (11, 0)), (11, 0)); // missing minute → fallback
        assert_eq!(parse_hm("ab:cd", (12, 0)), (12, 0));
        assert_eq!(parse_hm("25:00", (12, 0)), (12, 0)); // out of range → fallback
        assert_eq!(parse_hm("10:75", (12, 0)), (12, 0));
        assert_eq!(parse_hm("00:00", (11, 0)), (0, 0));
    }

    #[test]
    fn crosses_midnight_and_degenerate() {
        assert!(!crosses_midnight("11:00", "12:00"));
        assert!(crosses_midnight("23:00", "01:00"));
        assert!(crosses_midnight("23:30", "23:00"));
        assert!(!crosses_midnight("23:00", "23:30"));

        assert!(is_degenerate("11:00", "11:00"));
        assert!(!is_degenerate("11:00", "12:00"));
    }

    #[test]
    fn lead_event_same_day_and_wraparound() {
        // 11:00 start, 30-min lead → 10:30 same weekday.
        assert_eq!(
            lead_event(6, 11, 0, 30),
            LeadEvent {
                weekday: 6,
                hour: 10,
                minute: 30
            }
        );
        // 00:10 start (Monday=0), 30-min lead → 23:40 previous day (Sunday=6).
        assert_eq!(
            lead_event(0, 0, 10, 30),
            LeadEvent {
                weekday: 6,
                hour: 23,
                minute: 40
            }
        );
        // Lead 0 → unchanged.
        assert_eq!(
            lead_event(3, 9, 15, 0),
            LeadEvent {
                weekday: 3,
                hour: 9,
                minute: 15
            }
        );
    }

    #[test]
    fn next_occurrence_today_future_and_past() {
        // now = Sunday 10:00. Next Sunday-11:00 is today.
        assert_eq!(
            next_occurrence(6, 11, 0, dt("2026-06-07 10:00")),
            Some(dt("2026-06-07 11:00"))
        );
        // now = Sunday 11:30 → today's 11:00 passed → next week.
        assert_eq!(
            next_occurrence(6, 11, 0, dt("2026-06-07 11:30")),
            Some(dt("2026-06-14 11:00"))
        );
        // now = Monday → next Sunday is 6 days out.
        assert_eq!(
            next_occurrence(6, 11, 0, dt("2026-06-08 09:00")),
            Some(dt("2026-06-14 11:00"))
        );
    }

    #[test]
    fn most_recent_occurrence_today_and_back() {
        // now = Sunday 11:30 → most recent Sunday-11:00 is today.
        assert_eq!(
            most_recent_occurrence(6, 11, 0, dt("2026-06-07 11:30")),
            Some(dt("2026-06-07 11:00"))
        );
        // now = Sunday 10:00 → today's 11:00 hasn't happened → last week.
        assert_eq!(
            most_recent_occurrence(6, 11, 0, dt("2026-06-07 10:00")),
            Some(dt("2026-05-31 11:00"))
        );
        // now = Monday → most recent Sunday was yesterday.
        assert_eq!(
            most_recent_occurrence(6, 11, 0, dt("2026-06-08 09:00")),
            Some(dt("2026-06-07 11:00"))
        );
    }

    fn sunday_slot() -> ScheduleSlot {
        ScheduleSlot {
            days: vec![6],
            start: "11:00".to_string(),
            stop: "12:00".to_string(),
            max: None,
            ..Default::default()
        }
    }

    #[test]
    fn next_recording_is_none_when_nothing_future_or_all_degenerate() {
        // No slots → nothing to fire.
        assert!(next_recording(&[], dt("2026-06-07 09:00")).is_none());
        // A degenerate slot is skipped, leaving nothing.
        let deg = vec![ScheduleSlot {
            days: vec![6],
            start: "11:00".to_string(),
            stop: "11:00".to_string(),
            max: None,
            ..Default::default()
        }];
        assert!(next_recording(&deg, dt("2026-06-07 09:00")).is_none());
    }

    #[test]
    fn next_recording_rolls_past_an_occurrence_that_just_started() {
        // `now` is exactly at the slot start: that occurrence is no longer in the
        // future (strict `> now`), so the next fire rolls a week forward.
        let slots = vec![sunday_slot()];
        assert_eq!(
            next_recording(&slots, dt("2026-06-07 11:00")),
            Some(dt("2026-06-14 11:00"))
        );
    }

    #[test]
    fn upcoming_dates_bounds_and_sorts() {
        let slots = vec![ScheduleSlot {
            days: vec![6, 0], // Sun + Mon
            start: "11:00".to_string(),
            stop: "12:00".to_string(),
            max: None,
            ..Default::default()
        }];
        // now = Sunday 2026-06-07 09:00, window 14 days.
        let up = upcoming_dates(&slots, dt("2026-06-07 09:00"), 14);
        // Sun 11:00 today, Mon 11:00 tomorrow (next occurrences of each job).
        assert_eq!(up, vec![dt("2026-06-07 11:00"), dt("2026-06-08 11:00")]);
        // Degenerate slot contributes nothing.
        let deg = vec![ScheduleSlot {
            days: vec![6],
            start: "11:00".to_string(),
            stop: "11:00".to_string(),
            max: None,
            ..Default::default()
        }];
        assert!(upcoming_dates(&deg, dt("2026-06-07 09:00"), 14).is_empty());
    }

    #[test]
    fn active_within_finds_current_slot_with_key() {
        let slots = vec![sunday_slot()];
        let triggers = active_within(&slots, dt("2026-06-07 11:03"), DEFAULT_WINDOW_MS);
        assert_eq!(triggers.len(), 1);
        assert_eq!(triggers[0].kind, TriggerKind::Slot(0));
        assert_eq!(triggers[0].key, "slot:6:11:00-12:00");
    }

    #[test]
    fn missed_recordings_logs_stale_uncovered_occurrence() {
        let slots = vec![sunday_slot()];
        // now = Sunday 13:00 → 11:00 start is 2 h ago: older than the 60-min
        // late-start window, within 24 h, not triggered, not in history → missed.
        let now = dt("2026-06-07 13:00");
        let missed = missed_recordings(&slots, now, &[], &[], &HashSet::new());
        assert_eq!(missed.len(), 1);
        assert_eq!(missed[0].when, dt("2026-06-07 11:00"));
        assert_eq!(missed[0].label, "Ukentlig opptak (11:00–12:00)");
    }

    /// start == stop is rejected: it must not be
    /// scheduled, late-started, or reported as «missed» every week.
    #[test]
    fn minutes_until_stop_counts_to_the_stop_across_midnight_and_caps() {
        // Rounded up: 11:00:20 → 12:00 is 59m40s, armed as 60.
        let late =
            NaiveDateTime::parse_from_str("2026-06-07 11:00:20", "%Y-%m-%d %H:%M:%S").unwrap();
        assert_eq!(minutes_until_stop("12:00", late, 0), 60);
        assert_eq!(minutes_until_stop("12:00", dt("2026-06-07 11:00"), 0), 60);
        // A late start counts what is LEFT, not the whole slot.
        assert_eq!(minutes_until_stop("12:00", dt("2026-06-07 11:20"), 0), 40);
        // Past midnight.
        assert_eq!(minutes_until_stop("00:30", dt("2026-06-07 23:00"), 0), 90);
        // The slot's max and the backstop still cap it.
        assert_eq!(
            minutes_until_stop("14:00", dt("2026-06-07 11:00"), 120),
            120
        );
        // A long slot is NOT cut at the 240-min backstop: 08:00 → 23:00 = 15 h.
        assert_eq!(minutes_until_stop("23:00", dt("2026-06-07 08:00"), 0), 900);
        // 8 h slot → stop deadline is exactly 8 h.
        assert_eq!(minutes_until_stop("16:00", dt("2026-06-07 08:00"), 0), 480);
        // Midnight-crossing long slot: 20:00 → 06:00 = 10 h.
        assert_eq!(minutes_until_stop("06:00", dt("2026-06-07 20:00"), 0), 600);
    }

    #[test]
    fn planned_duration_spans_midnight_and_is_capped_by_the_max() {
        assert_eq!(planned_duration_minutes("11:00", "12:30", 0), Some(90));
        assert_eq!(planned_duration_minutes("23:00", "00:30", 0), Some(90));
        // Capped by the slot max; else the real length.
        assert_eq!(planned_duration_minutes("11:00", "14:00", 120), Some(120));
        assert_eq!(planned_duration_minutes("08:00", "20:00", 0), Some(720));
        assert_eq!(planned_duration_minutes("20:00", "06:00", 0), Some(600));
        assert_eq!(planned_duration_minutes("08:00", "20:00", 90), Some(90));
        assert_eq!(planned_duration_minutes("11:00", "11:00", 0), None);
    }

    #[test]
    fn degenerate_slot_is_never_scheduled_or_reported_missed() {
        let deg_slot = vec![ScheduleSlot {
            days: vec![6],
            start: "11:00".to_string(),
            stop: "11:00".to_string(),
            max: None,
            ..Default::default()
        }];
        // Two hours after the 11:00 start: well past the late-start window.
        let now = dt("2026-06-07 13:00");
        assert!(missed_recordings(&deg_slot, now, &[], &[], &HashSet::new()).is_empty());
        // Not scheduled: no events, not the next recording, no wake date.
        let early = dt("2026-06-06 09:00");
        assert!(upcoming_events(&deg_slot, early, 15, 3).is_empty());
        assert_eq!(next_recording(&deg_slot, early), None);
        assert!(upcoming_dates(&deg_slot, early, 3).is_empty());
    }

    #[test]
    fn missed_recordings_suppressed_when_covered_or_triggered_or_fresh() {
        let slots = vec![sunday_slot()];
        let now = dt("2026-06-07 13:00");

        // Covered by a history entry within ±30 min of 11:00 → suppressed.
        let history = vec![dt("2026-06-07 11:10")];
        assert!(missed_recordings(&slots, now, &history, &[], &HashSet::new()).is_empty());

        // Triggered this pass → suppressed.
        let mut triggered = HashSet::new();
        triggered.insert("slot:6:11:00-12:00".to_string());
        assert!(missed_recordings(&slots, now, &[], &[], &triggered).is_empty());

        // Still inside the 60-min late-start window (11:30) → not yet "missed".
        assert!(
            missed_recordings(&slots, dt("2026-06-07 11:30"), &[], &[], &HashSet::new()).is_empty()
        );
    }

    #[test]
    fn a_short_slot_that_already_ended_is_missed_and_not_still_startable() {
        // 11:00–11:30, and the machine woke at 11:45: too late to start, yet only
        // 45 minutes old. It used to be neither «active» nor «missed».
        let mut slot = sunday_slot();
        slot.stop = "11:30".to_string();
        let slots = vec![slot];
        let now = dt("2026-06-07 11:45");
        assert!(active_within(&slots, now, MISSED_WINDOW_MS).is_empty());
        let missed = missed_recordings(&slots, now, &[], &[], &HashSet::new());
        assert_eq!(missed.len(), 1);
        assert_eq!(missed[0].when, dt("2026-06-07 11:00"));
        // …and a recording that did run still silences it.
        let history = vec![dt("2026-06-07 11:01")];
        assert!(missed_recordings(&slots, now, &history, &[], &HashSet::new()).is_empty());
    }

    #[test]
    fn missed_recordings_look_back_seven_days_and_no_further() {
        let slots = vec![sunday_slot()];
        // now = Tuesday 14:00. Sunday 7 June (two days back) is reported;
        // Sunday 31 May (nine days back) is outside the window.
        let now = dt("2026-06-09 14:00");
        let missed = missed_recordings(&slots, now, &[], &[], &HashSet::new());
        assert_eq!(missed.len(), 1);
        assert_eq!(missed[0].when, dt("2026-06-07 11:00"));
    }

    // ── A4: one pass, one start ─────────────────────────────────────────────

    #[test]
    fn late_start_choice_starts_exactly_one_of_two_simultaneous_triggers() {
        // The Sunday this finding is named after: a weekly 11:00 slot AND a
        // second slot at the same minute, app launched at 11:20.
        // Two entries for one service — a schedule mistake, but one the app
        // must survive without destroying a take.
        let slots = vec![sunday_slot(), sunday_slot()];
        let active = active_within(&slots, dt("2026-06-07 11:20"), MISSED_WINDOW_MS);
        // BOTH are active — that half is deliberate, because both keys have to
        // reach `missed_recordings` as handled.
        assert_eq!(active.len(), 2, "both slots inside the window");

        // …but the recorder gets ONE, and it is the same one `fire()` would have
        // picked on time (slots sort first in `upcoming_events`).
        let chosen = late_start_choice(&active, false).expect("an idle engine starts one");
        assert_eq!(chosen.kind, TriggerKind::Slot(0));

        // The bug itself: the second start used to pass a guard read before the
        // first one. A fresh reading refuses it.
        assert_eq!(
            late_start_choice(&active, true),
            None,
            "a busy recorder starts nothing — `start()` stops what is running first"
        );
    }

    #[test]
    fn a_late_start_is_skipped_when_the_occurrence_already_ran() {
        let when = dt("2026-06-07 11:00");
        let none: &[NaiveDateTime] = &[];
        // Nothing accounts for it: late-start.
        assert!(!late_start_already_covered(when, none, &[], none, None));
        // The operator's own take (history row at 11:02), stopped early at 11:25.
        assert!(late_start_already_covered(
            when,
            &[dt("2026-06-07 11:02")],
            &[],
            none,
            None
        ));
        // A take-log line of a take that ran, history not written yet.
        assert!(late_start_already_covered(
            when,
            none,
            &[],
            &[dt("2026-06-07 11:00")],
            None
        ));
        // A session this slot claimed (adopted manual take) at/after the start.
        assert!(late_start_already_covered(
            when,
            none,
            &[],
            none,
            Some(dt("2026-06-07 11:00"))
        ));
        // …but not last Sunday's claim, nor last week's history.
        assert!(!late_start_already_covered(
            when,
            &[dt("2026-05-31 11:00")],
            &[],
            &[dt("2026-05-31 11:00")],
            Some(dt("2026-05-31 11:00"))
        ));
        // A recording being recovered covers it too.
        assert!(late_start_already_covered(
            when,
            none,
            &[CoveredWindow {
                start: dt("2026-06-07 11:05"),
                last_seen: dt("2026-06-07 11:40"),
            }],
            none,
            None
        ));
    }

    #[test]
    fn the_active_trigger_carries_the_planned_start() {
        let slots = vec![sunday_slot()];
        let t = active_within(&slots, dt("2026-06-07 11:23"), MISSED_WINDOW_MS);
        assert_eq!(t[0].when, dt("2026-06-07 11:00"));
    }

    #[test]
    fn late_start_choice_has_nothing_to_do_without_triggers() {
        assert_eq!(late_start_choice(&[], false), None);
        assert_eq!(late_start_choice(&[], true), None);
    }

    // ── A10: a recovery in flight is not a missed recording ─────────────────

    #[test]
    fn covered_windows_table() {
        // One interrupted session: started 11:00, last wrote at 11:35 (the crash).
        let w = [CoveredWindow {
            start: dt("2026-06-07 11:00"),
            last_seen: dt("2026-06-07 11:35"),
        }];
        let cases: [(&str, bool, &str); 7] = [
            ("2026-06-07 11:00", true, "the window's own start"),
            (
                "2026-06-07 11:20",
                true,
                "inside the stretch that was recording",
            ),
            (
                "2026-06-07 11:35",
                true,
                "the last moment it was seen alive",
            ),
            (
                "2026-06-07 10:31",
                true,
                "29 min BEFORE the start — inside ±HISTORY_COVER_MS, same as the \
                 history row this recovery is about to write",
            ),
            (
                "2026-06-07 10:29",
                false,
                "31 min before → a different occurrence",
            ),
            (
                "2026-06-07 11:50",
                false,
                "15 min after the last write: nothing was recording, and there is \
                 deliberately no tail grace",
            ),
            ("2026-06-07 13:00", false, "long after"),
        ];
        for (when, expected, why) in cases {
            assert_eq!(windows_cover(&w, dt(when)), expected, "{when}: {why}");
        }
        assert!(
            !windows_cover(&[], dt("2026-06-07 11:20")),
            "no windows, no cover"
        );
    }

    #[test]
    fn missed_recordings_suppressed_by_a_recovery_still_in_flight() {
        // The crash Sunday: the 11:00 service recorded until 11:35, the app died,
        // it was relaunched at 12:30. Startup recovery is still concatenating, so
        // `history` is EMPTY — the row does not exist yet.
        let slots = vec![sunday_slot()];
        let now = dt("2026-06-07 12:30");
        assert_eq!(
            missed_recordings(&slots, now, &[], &[], &HashSet::new()).len(),
            1,
            "precondition: without the manifest this is a (false) missed report"
        );

        let pending = [CoveredWindow {
            start: dt("2026-06-07 11:00"),
            last_seen: dt("2026-06-07 11:35"),
        }];
        assert!(
            missed_recordings(&slots, now, &[], &pending, &HashSet::new()).is_empty(),
            "a manifest on disk says it DID record — recovery just has not written \
             the row yet"
        );

        // And the window does not become a blanket amnesty: an evening service
        // outside it is still missed.
        let evening = vec![ScheduleSlot {
            days: vec![6],
            start: "18:00".to_string(),
            stop: "19:00".to_string(),
            max: None,
            ..Default::default()
        }];
        let missed = missed_recordings(
            &evening,
            dt("2026-06-07 20:00"),
            &[],
            &pending,
            &HashSet::new(),
        );
        assert_eq!(
            missed.len(),
            1,
            "18:00 is nowhere near the 11:00–11:35 window"
        );
    }

    #[test]
    fn upcoming_events_enumerates_start_stop_reminder_preflight() {
        let slots = vec![sunday_slot()];
        // now = Sunday 09:00; reminder 15 min; horizon 2 days.
        let now = dt("2026-06-07 09:00");
        let ev = upcoming_events(&slots, now, 15, 2);
        // Expect today: preflight 10:30, reminder 10:45, start 11:00, stop 12:00.
        let want = [
            (dt("2026-06-07 10:30"), ScheduledEventKind::Preflight),
            (dt("2026-06-07 10:45"), ScheduledEventKind::Reminder),
            (dt("2026-06-07 11:00"), ScheduledEventKind::Start),
            (dt("2026-06-07 12:00"), ScheduledEventKind::Stop),
        ];
        assert_eq!(ev.len(), want.len());
        for (got, (at, kind)) in ev.iter().zip(want.iter()) {
            assert_eq!(got.at, *at);
            assert_eq!(got.kind, *kind);
            assert_eq!(got.source, TriggerKind::Slot(0));
        }
    }

    /// Mimic the supervisor: pick the due group at `fire_at`, then enumerate
    /// again from the anchored base. Returns (kind, source) of what fired.
    fn fire_and_reenumerate(
        slots: &[ScheduleSlot],
        now: NaiveDateTime,
        fire_at: NaiveDateTime,
    ) -> (Vec<(ScheduledEventKind, TriggerKind)>, Vec<ScheduledEvent>) {
        let events = upcoming_events(slots, now, 0, 2);
        let fired: Vec<_> = events_due(&events, fire_at)
            .iter()
            .map(|e| (e.kind, e.source))
            .collect();
        // The next pass runs a little after the fire, so `now` has moved on.
        let later = fire_at + Duration::seconds(2);
        let next = upcoming_events(slots, enumeration_base(later, Some(fire_at)), 0, 2);
        (fired, next)
    }

    #[test]
    fn back_to_back_recordings_fire_stop_then_start_at_the_shared_instant() {
        // Weekly 11:00–12:30 service, and a 12:30–13:30 slot the same Sunday.
        let mut slots = vec![ScheduleSlot {
            days: vec![6],
            start: "11:00".to_string(),
            stop: "12:30".to_string(),
            max: None,
            ..Default::default()
        }];
        slots.push(ScheduleSlot {
            days: vec![6],
            start: "12:30".to_string(),
            stop: "13:30".to_string(),
            max: None,
            ..Default::default()
        });
        let (fired, next) =
            fire_and_reenumerate(&slots, dt("2026-06-07 12:00"), dt("2026-06-07 12:30"));
        // BOTH events at 12:30 fire — Stop first, so the second Start finds a
        // free recorder — in one group.
        assert_eq!(
            fired,
            vec![
                (ScheduledEventKind::Stop, TriggerKind::Slot(0)),
                (ScheduledEventKind::Start, TriggerKind::Slot(1)),
            ]
        );
        // …and the next enumeration neither repeats them nor skips ahead past
        // the second slot's own Stop.
        assert_eq!(next[0].kind, ScheduledEventKind::Stop);
        assert_eq!(next[0].source, TriggerKind::Slot(1));
        assert_eq!(next[0].at, dt("2026-06-07 13:30"));
    }

    #[test]
    fn two_slots_sharing_a_boundary_fire_in_a_fixed_order_whatever_the_listing_order() {
        let a = ScheduleSlot {
            days: vec![6],
            start: "09:00".to_string(),
            stop: "10:00".to_string(),
            max: None,
            ..Default::default()
        };
        let b = ScheduleSlot {
            days: vec![6],
            start: "10:00".to_string(),
            stop: "11:00".to_string(),
            max: None,
            ..Default::default()
        };
        for slots in [vec![a.clone(), b.clone()], vec![b.clone(), a.clone()]] {
            let (fired, _) =
                fire_and_reenumerate(&slots, dt("2026-06-07 09:30"), dt("2026-06-07 10:00"));
            let kinds: Vec<_> = fired.iter().map(|f| f.0).collect();
            assert_eq!(
                kinds,
                vec![ScheduledEventKind::Stop, ScheduledEventKind::Start]
            );
        }
    }

    #[test]
    fn reminder_and_preflight_do_not_displace_a_start_at_the_same_instant() {
        // reminder 30 min before a 12:00 start = 11:30, the same instant the
        // 11:00–11:30 slot stops. Every one of them is due; Stop leads.
        let slots = vec![
            ScheduleSlot {
                days: vec![6],
                start: "11:00".to_string(),
                stop: "11:30".to_string(),
                max: None,
                ..Default::default()
            },
            ScheduleSlot {
                days: vec![6],
                start: "12:00".to_string(),
                stop: "13:00".to_string(),
                max: None,
                ..Default::default()
            },
        ];
        let events = upcoming_events(&slots, dt("2026-06-07 11:10"), 30, 1);
        let due = events_due(&events, dt("2026-06-07 11:30"));
        assert_eq!(due.len(), 3); // Stop, Reminder, Preflight (12:00 − 30 min)
        assert_eq!(due[0].kind, ScheduledEventKind::Stop);
        assert_eq!(due[1].kind, ScheduledEventKind::Reminder);
        assert_eq!(due[2].kind, ScheduledEventKind::Preflight);
    }

    #[test]
    fn after_the_missed_net_only_stops_still_fire() {
        use ScheduledEventKind::*;
        for k in [Start, Stop, Reminder, Preflight] {
            assert!(
                fire_after_missed_net(k, false),
                "{k:?} fires on a normal wake"
            );
        }
        assert!(fire_after_missed_net(Stop, true));
        for k in [Start, Reminder, Preflight] {
            assert!(
                !fire_after_missed_net(k, true),
                "{k:?} is stale after the net"
            );
        }
    }

    #[test]
    fn enumeration_base_anchors_on_a_recent_fire_only() {
        let now = dt("2026-06-07 12:30");
        assert_eq!(enumeration_base(now, None), now);
        // A fire a few seconds ago (or a hair in the future: the timer woke
        // early) anchors; an event that came due while firing stays visible.
        let recent = now - Duration::seconds(5);
        assert_eq!(enumeration_base(now, Some(recent)), recent);
        let ahead = now + Duration::seconds(1);
        assert_eq!(enumeration_base(now, Some(ahead)), ahead);
        // The anchor outlives a full Stop→Start settle (plus margin)…
        let settle = Duration::milliseconds(STOP_SETTLE_MS as i64);
        assert!(FIRE_ANCHOR_WINDOW_SECS > settle.num_seconds());
        let after_settle = now - settle;
        assert_eq!(enumeration_base(now, Some(after_settle)), after_settle);
        // An old fire — or a clock that jumped — is ignored.
        assert_eq!(
            enumeration_base(now, Some(now - Duration::minutes(10))),
            now
        );
        // A fire far ahead of the clock is a correction, not a repeated hour.
        assert_eq!(enumeration_base(now, Some(now + Duration::hours(3))), now);
    }

    /// Autumn DST: 03:00 → 02:00. An event at 02:30 fires in the first pass;
    /// when the clock reads 02:00 again it must not be enumerated a second time.
    #[test]
    fn a_repeated_dst_hour_does_not_refire_an_event() {
        let slots = vec![ScheduleSlot {
            days: vec![6], // Sunday 2026-10-25 is the Norwegian fall-back day
            start: "02:30".to_string(),
            stop: "04:00".to_string(),
            max: None,
            ..Default::default()
        }];
        let fired = dt("2026-10-25 02:30");
        // Clock stepped back: 02:00 again, 30 min before the recorded fire.
        let now = dt("2026-10-25 02:00");
        let base = enumeration_base(now, Some(fired));
        let ev = upcoming_events(&slots, base, 0, 1);
        assert!(
            !ev.iter()
                .any(|e| e.kind == ScheduledEventKind::Start && e.at <= fired),
            "the 02:30 start already fired in the first pass: {ev:?}"
        );
    }

    // ── EventCursor: nothing falls between two passes ───────────────────

    /// A cursor whose last pass was at `seen`, as the supervisor leaves it
    /// before it sleeps.
    fn cursor_waiting(seen: NaiveDateTime) -> (ScheduleSlot, EventCursor) {
        let slot = sunday_slot();
        let mut cursor = EventCursor::default();
        cursor.events(std::slice::from_ref(&slot), seen, 0, 14);
        (slot, cursor)
    }

    fn starts_at(events: &[ScheduledEvent]) -> Vec<NaiveDateTime> {
        events
            .iter()
            .filter(|e| e.kind == ScheduledEventKind::Start)
            .map(|e| e.at)
            .collect()
    }

    #[test]
    fn a_start_that_passed_five_ms_between_two_passes_is_still_due() {
        let t = dt("2026-06-07 11:00");
        let (slot, mut cursor) = cursor_waiting(t - Duration::milliseconds(15));
        let now = t + Duration::milliseconds(5);
        let events = cursor.events(std::slice::from_ref(&slot), now, 0, 14);
        assert_eq!(events_due(&events, now)[0].kind, ScheduledEventKind::Start);
        assert_eq!(events_due(&events, now)[0].at, t);
        // Not fired (a settings change won the sleep): still due next pass.
        let again = cursor.events(
            std::slice::from_ref(&slot),
            now + Duration::seconds(1),
            0,
            14,
        );
        assert_eq!(again[0].at, t);
    }

    #[test]
    fn a_start_that_passed_while_the_settings_were_read_is_still_due() {
        let t = dt("2026-06-07 11:00");
        let (slot, mut cursor) = cursor_waiting(t - Duration::seconds(20));
        let now = t + Duration::seconds(30);
        let events = cursor.events(std::slice::from_ref(&slot), now, 0, 14);
        assert_eq!(events[0].at, t);
        // …and the next week is listed too, not replaced by the overdue one.
        assert!(starts_at(&events).contains(&(t + Duration::days(7))));
    }

    #[test]
    fn a_fired_start_is_never_listed_again() {
        let t = dt("2026-06-07 11:00");
        let (slot, mut cursor) = cursor_waiting(t - Duration::seconds(1));
        let now = t + Duration::milliseconds(5);
        cursor.events(std::slice::from_ref(&slot), now, 0, 14);
        cursor.fired(t);
        for later in [1, 20, 60, 190, 3000] {
            let events = cursor.events(
                std::slice::from_ref(&slot),
                t + Duration::seconds(later),
                0,
                14,
            );
            assert_eq!(starts_at(&events), vec![t + Duration::days(7)], "{later}");
        }
        // The autumn hour: the clock goes back an hour right after the fire.
        let (slot, mut cursor) = cursor_waiting(t - Duration::seconds(1));
        cursor.events(std::slice::from_ref(&slot), t, 0, 14);
        cursor.fired(t);
        let events = cursor.events(
            std::slice::from_ref(&slot),
            t - Duration::minutes(59),
            0,
            14,
        );
        assert!(!starts_at(&events).contains(&t));
    }

    #[test]
    fn a_clock_set_back_without_a_fire_loses_nothing() {
        let t = dt("2026-06-07 11:00");
        // The clock ran fast, past a start nobody was waiting for.
        let (slot, mut cursor) = cursor_waiting(t + Duration::minutes(5));
        let events = cursor.events(
            std::slice::from_ref(&slot),
            t - Duration::minutes(25),
            0,
            14,
        );
        assert_eq!(starts_at(&events), vec![t]);
    }

    #[test]
    fn after_a_sleep_the_missed_net_owns_what_passed() {
        let t = dt("2026-06-07 11:00");
        let woke = t + Duration::minutes(40);
        // The net ran: nothing before it is listed as overdue.
        let (slot, mut cursor) = cursor_waiting(t - Duration::seconds(10));
        cursor.net_ran(woke);
        let events = cursor.events(
            std::slice::from_ref(&slot),
            woke + Duration::seconds(1),
            0,
            14,
        );
        assert_eq!(starts_at(&events), vec![t + Duration::days(7)]);
        // Without it, a watermark that old is not trusted either.
        let (slot, mut cursor) = cursor_waiting(t - Duration::seconds(10));
        let events = cursor.events(std::slice::from_ref(&slot), woke, 0, 14);
        assert_eq!(starts_at(&events), vec![t + Duration::days(7)]);
    }

    #[test]
    fn a_time_added_after_it_passed_does_not_start() {
        let t = dt("2026-06-07 11:00");
        let mut cursor = EventCursor::default();
        cursor.events(&[], t - Duration::minutes(1), 0, 14);
        let slot = sunday_slot();
        let events = cursor.events(
            std::slice::from_ref(&slot),
            t + Duration::seconds(30),
            0,
            14,
        );
        assert_eq!(starts_at(&events), vec![t + Duration::days(7)]);
    }

    /// Start-up: the net runs, then the first pass reads the settings. A start
    /// in between belongs to neither unless the net's instant is the watermark.
    #[test]
    fn a_start_between_the_startup_net_and_the_first_pass_is_due() {
        let t = dt("2026-06-07 11:00");
        let mut cursor = EventCursor::default();
        cursor.net_ran(t - Duration::milliseconds(40));
        let slot = sunday_slot();
        let events = cursor.events(
            std::slice::from_ref(&slot),
            t + Duration::milliseconds(40),
            0,
            14,
        );
        assert_eq!(events[0].at, t);
    }

    #[test]
    fn upcoming_events_suppresses_reminder_when_zero_and_skips_degenerate() {
        let slots = vec![sunday_slot()];
        let now = dt("2026-06-07 09:00");
        // reminder_min = 0 → no Reminder events.
        let ev = upcoming_events(&slots, now, 0, 2);
        assert!(!ev.iter().any(|e| e.kind == ScheduledEventKind::Reminder));
        assert!(ev.iter().any(|e| e.kind == ScheduledEventKind::Start));

        // Degenerate slot → nothing at all.
        let deg = vec![ScheduleSlot {
            days: vec![6],
            start: "11:00".to_string(),
            stop: "11:00".to_string(),
            max: None,
            ..Default::default()
        }];
        assert!(upcoming_events(&deg, now, 15, 7).is_empty());
    }

    #[test]
    fn upcoming_events_emits_stop_even_when_start_passed() {
        // now = Sunday 11:30 (past the 11:00 start, before 12:00 stop). The
        // start rolls to next week but the stop is still today → emitted, so an
        // app launched mid-service still stops on time.
        let slots = vec![sunday_slot()];
        let ev = upcoming_events(&slots, dt("2026-06-07 11:30"), 0, 1);
        let stops: Vec<_> = ev
            .iter()
            .filter(|e| e.kind == ScheduledEventKind::Stop)
            .collect();
        assert_eq!(stops.len(), 1);
        assert_eq!(stops[0].at, dt("2026-06-07 12:00"));
    }

    #[test]
    fn upcoming_events_handles_midnight_crossing_stop_next_day() {
        // 23:00–01:00 Saturday slot. now = Saturday 22:00.
        let slots = vec![ScheduleSlot {
            days: vec![5], // Sat
            start: "23:00".to_string(),
            stop: "01:00".to_string(),
            max: None,
            ..Default::default()
        }];
        let now = dt("2026-06-06 22:00"); // Sat
        let ev = upcoming_events(&slots, now, 0, 2);
        let start = ev
            .iter()
            .find(|e| e.kind == ScheduledEventKind::Start)
            .unwrap();
        let stop = ev
            .iter()
            .find(|e| e.kind == ScheduledEventKind::Stop)
            .unwrap();
        assert_eq!(start.at, dt("2026-06-06 23:00"));
        // Stop is on Sunday 01:00 (the next day).
        assert_eq!(stop.at, dt("2026-06-07 01:00"));
    }

    #[test]
    fn schedule_slot_defaults_fill_from_partial_json() {
        let s: ScheduleSlot = serde_json::from_str(r#"{ "days": [6] }"#).unwrap();
        assert_eq!(s.days, vec![6]);
        assert_eq!(s.start, "11:00");
        assert_eq!(s.stop, "12:00");
        assert_eq!(s.max, None);
    }

    // ── C1/C2: per-slot options, one-off dates and skipped dates ────────────

    fn sunday_1100() -> ScheduleSlot {
        ScheduleSlot::weekly(vec![6], "11:00", "12:00")
    }

    fn day(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    /// The blob an older build stored: no `options`, `date` or `skipDates`.
    #[test]
    fn an_old_slot_blob_loads_as_the_weekly_slot_it_was() {
        let s: ScheduleSlot = serde_json::from_str(
            r#"{ "days": [6], "start": "11:00", "stop": "12:30", "max": 120 }"#,
        )
        .unwrap();
        assert_eq!(s.days, vec![6]);
        assert_eq!(s.max, Some(120));
        assert!(s.options.is_default());
        assert_eq!(s.date, None);
        assert!(s.skip_dates.is_empty());
    }

    #[test]
    fn a_slot_with_options_round_trips() {
        let mut s = sunday_1100();
        s.options = SlotOptions {
            name: Some("Gudstjeneste".into()),
            video: Some(true),
            camera: Some(SlotCamera {
                name: "Kor-kamera".into(),
                index: Some(1),
            }),
            video_quality: Some(crate::capture::VideoQuality::P1080_60),
            audio_quality: Some(AudioQuality::Flac),
            audio_device: Some(SlotAudioDevice {
                id: None,
                name: "Behringer".into(),
            }),
            stop_on_silence: Some(true),
            split_minutes: Some(60),
            pre_roll_seconds: Some(30),
        };
        s.date = Some(day("2026-12-24"));
        s.skip_dates = vec![day("2026-12-25")];
        let json = serde_json::to_string(&s).unwrap();
        assert!(json.contains("\"videoQuality\":\"1080p60\""), "{json}");
        assert!(json.contains("\"date\":\"2026-12-24\""), "{json}");
        assert_eq!(serde_json::from_str::<ScheduleSlot>(&json).unwrap(), s);
    }

    /// A value a rolled-back build cannot read costs that field, not the slot.
    #[test]
    fn an_unreadable_option_costs_only_itself() {
        let s: ScheduleSlot = serde_json::from_str(
            r#"{ "days": [6], "options": { "name": "Kveld", "videoQuality": "8k120",
                 "audioQuality": 7, "splitMinutes": 45 },
                 "skipDates": ["2026-12-25", "not a date", 5] }"#,
        )
        .unwrap();
        assert_eq!(s.options.name.as_deref(), Some("Kveld"));
        assert_eq!(s.options.video_quality, None);
        assert_eq!(s.options.audio_quality, None);
        assert_eq!(s.options.split_minutes, Some(45));
        assert_eq!(s.skip_dates, vec![day("2026-12-25")]);
        // …and options that are not an object at all are «som vanlig».
        let s: ScheduleSlot =
            serde_json::from_str(r#"{ "days": [6], "options": "oops" }"#).unwrap();
        assert!(s.options.is_default());
    }

    #[test]
    fn a_weekly_slot_skips_its_skipped_dates_and_nothing_else() {
        // 2026-06-07 is a Sunday.
        let mut s = sunday_1100();
        s.skip_dates = vec![day("2026-06-07")];
        let now = dt("2026-06-06 09:00");
        let ev = upcoming_events(std::slice::from_ref(&s), now, 15, 30);
        let starts: Vec<_> = ev
            .iter()
            .filter(|e| e.kind == ScheduledEventKind::Start)
            .map(|e| e.at)
            .collect();
        // The 7th is skipped; the 14th (inside 30 days) still runs, and so do
        // its siblings — but nothing of the skipped day is left.
        assert_eq!(starts, vec![dt("2026-06-14 11:00")]);
        for e in &ev {
            assert!(e.at.date() != day("2026-06-07"), "{e:?}");
        }
        assert_eq!(
            next_recording(std::slice::from_ref(&s), now),
            Some(dt("2026-06-14 11:00"))
        );
        assert_eq!(
            upcoming_dates(std::slice::from_ref(&s), now, 30),
            vec![dt("2026-06-14 11:00")]
        );
    }

    #[test]
    fn a_skipped_date_does_not_late_start_and_is_not_reported_missed() {
        let mut s = sunday_1100();
        s.skip_dates = vec![day("2026-06-07")];
        assert!(!slot_is_active_now(
            &s,
            dt("2026-06-07 11:03"),
            DEFAULT_WINDOW_MS
        ));
        assert!(slot_is_active_now(
            &sunday_1100(),
            dt("2026-06-07 11:03"),
            DEFAULT_WINDOW_MS
        ));
        assert!(
            active_within(
                std::slice::from_ref(&s),
                dt("2026-06-07 11:03"),
                MISSED_WINDOW_MS
            )
            .is_empty()
        );
        let missed = missed_recordings(
            std::slice::from_ref(&s),
            dt("2026-06-07 15:00"),
            &[],
            &[],
            &HashSet::new(),
        );
        assert!(missed.is_empty(), "{missed:?}");
    }

    #[test]
    fn a_one_off_is_stored_without_weekdays_so_an_older_build_never_repeats_it() {
        let mut s = sunday_1100();
        s.days = vec![6];
        s.date = Some(day("2026-06-10")); // a Wednesday
        s.normalize();
        assert!(s.days.is_empty(), "{:?}", s.days);
        // …and nothing about the new reading changes.
        assert_eq!(s.effective_days(), vec![2]);
        assert!(s.starts_on(day("2026-06-10")));
        assert!(!s.starts_on(day("2026-06-17")));
        let now = dt("2026-06-01 09:00");
        let ev = upcoming_events(std::slice::from_ref(&s), now, 15, 60);
        assert!(ev.iter().all(|e| e.at.date() == day("2026-06-10")));
        // A weekly slot keeps its days.
        let mut w = sunday_1100();
        w.normalize();
        assert_eq!(w.days, vec![6]);
    }

    #[test]
    fn a_one_off_runs_on_its_date_only_whatever_its_days_say() {
        let mut s = sunday_1100();
        s.days = vec![0, 1, 2]; // ignored
        s.date = Some(day("2026-06-10")); // a Wednesday
        let now = dt("2026-06-01 09:00");
        let ev = upcoming_events(std::slice::from_ref(&s), now, 15, 60);
        let starts: Vec<_> = ev
            .iter()
            .filter(|e| e.kind == ScheduledEventKind::Start)
            .collect();
        assert_eq!(starts.len(), 1);
        assert_eq!(starts[0].at, dt("2026-06-10 11:00"));
        // …stop, reminder and preflight belong to that date too.
        assert_eq!(ev.len(), 4, "{ev:?}");
        assert!(ev.iter().all(|e| e.at.date() == day("2026-06-10")));
        // Once it has passed, it never comes back.
        let later = dt("2026-06-10 12:30");
        assert!(upcoming_events(std::slice::from_ref(&s), later, 15, 60).is_empty());
        assert_eq!(next_recording(std::slice::from_ref(&s), later), None);
        // It late-starts on its own date only.
        assert!(slot_is_active_now(
            &s,
            dt("2026-06-10 11:02"),
            DEFAULT_WINDOW_MS
        ));
        assert!(!slot_is_active_now(
            &s,
            dt("2026-06-17 11:02"),
            DEFAULT_WINDOW_MS
        ));
        // A skipped one-off is simply gone.
        s.skip_dates = vec![day("2026-06-10")];
        assert!(upcoming_events(std::slice::from_ref(&s), now, 15, 60).is_empty());
    }

    #[test]
    fn a_one_off_that_crosses_midnight_stops_the_next_day_and_late_starts_after_it() {
        let mut s = ScheduleSlot::weekly(vec![], "23:00", "01:00");
        s.date = Some(day("2026-06-06")); // Saturday
        let now = dt("2026-06-06 08:00");
        let ev = upcoming_events(std::slice::from_ref(&s), now, 0, 5);
        let stop = ev
            .iter()
            .find(|e| e.kind == ScheduledEventKind::Stop)
            .unwrap();
        assert_eq!(stop.at, dt("2026-06-07 01:00"));
        // 00:10 on the 7th: the one-off began on the 6th and is still running.
        assert!(slot_is_active_now(
            &s,
            dt("2026-06-07 00:10"),
            2 * 3_600_000
        ));
        // A skipped START date takes the next-day stop with it.
        s.skip_dates = vec![day("2026-06-06")];
        assert!(upcoming_events(std::slice::from_ref(&s), now, 0, 5).is_empty());
    }

    /// A weekly crossing slot whose lead (preflight, 30 min) crosses back over
    /// midnight: skipping the START date must remove the preflight that lies on
    /// the day BEFORE it.
    #[test]
    fn skipping_a_date_takes_the_lead_events_on_the_previous_day_with_it() {
        let mut s = ScheduleSlot::weekly(vec![6], "00:10", "01:00"); // Sunday 00:10
        s.skip_dates = vec![day("2026-06-07")];
        let now = dt("2026-06-05 08:00");
        let ev = upcoming_events(std::slice::from_ref(&s), now, 15, 5);
        assert!(ev.is_empty(), "{ev:?}");
        // Not skipped: the preflight is Saturday 23:40.
        let s = ScheduleSlot::weekly(vec![6], "00:10", "01:00");
        let ev = upcoming_events(std::slice::from_ref(&s), now, 0, 5);
        let pf = ev
            .iter()
            .find(|e| e.kind == ScheduledEventKind::Preflight)
            .unwrap();
        assert_eq!(pf.at, dt("2026-06-06 23:40"));
    }

    /// DST: enumeration is wall-clock (local naive), so the Sunday after the
    /// autumn change still starts at 11:00 local and a one-off on the change
    /// day keeps its own wall time.
    #[test]
    fn dst_change_days_keep_their_wall_clock_times() {
        // Europe: 2026-10-25 (Sunday) is the 25-hour day.
        let weekly = sunday_1100();
        let now = dt("2026-10-24 12:00");
        assert_eq!(
            next_recording(std::slice::from_ref(&weekly), now),
            Some(dt("2026-10-25 11:00"))
        );
        let mut one = ScheduleSlot::weekly(vec![], "02:30", "03:30");
        one.date = Some(day("2026-10-25"));
        let ev = upcoming_events(std::slice::from_ref(&one), now, 0, 3);
        let start = ev
            .iter()
            .find(|e| e.kind == ScheduledEventKind::Start)
            .unwrap();
        assert_eq!(start.at, dt("2026-10-25 02:30"));
    }

    #[test]
    fn a_one_off_is_reported_missed_by_its_date_and_never_twice_as_weekly() {
        let mut one = sunday_1100();
        one.date = Some(day("2026-06-07"));
        let now = dt("2026-06-07 15:00");
        let missed = missed_recordings(std::slice::from_ref(&one), now, &[], &[], &HashSet::new());
        assert_eq!(missed.len(), 1);
        assert_eq!(missed[0].when, dt("2026-06-07 11:00"));
        // A week later it is old news: neither missed again nor scheduled.
        let next_week = dt("2026-06-14 15:00");
        assert!(
            missed_recordings(
                std::slice::from_ref(&one),
                next_week,
                &[],
                &[],
                &HashSet::new()
            )
            .is_empty()
        );
        // Its dedup key differs from the weekly slot's.
        assert_ne!(
            slot_key(&one, dt("2026-06-07 11:00")),
            slot_key(&sunday_1100(), dt("2026-06-07 11:00"))
        );
    }

    #[test]
    fn normalize_trims_the_name_bounds_the_numbers_and_tidies_the_skips() {
        let mut s = sunday_1100();
        s.options.name = Some("  ".into());
        s.options.split_minutes = Some(9999);
        s.options.pre_roll_seconds = Some(600);
        s.options.camera = Some(SlotCamera {
            name: " ".into(),
            index: None,
        });
        s.skip_dates = vec![day("2026-12-25"), day("2026-12-24"), day("2026-12-25")];
        s.normalize();
        assert_eq!(s.options.name, None);
        assert_eq!(s.options.split_minutes, Some(480));
        assert_eq!(s.options.pre_roll_seconds, Some(60));
        assert_eq!(s.options.camera, None);
        assert_eq!(s.skip_dates, vec![day("2026-12-24"), day("2026-12-25")]);
        s.options.name = Some(format!(" {} ", "å".repeat(200)));
        s.normalize();
        assert_eq!(
            s.options.name.as_deref().map(|n| n.chars().count()),
            Some(SLOT_NAME_MAX_CHARS)
        );
    }

    #[test]
    fn past_one_offs_and_skipped_dates_are_pruned_on_save() {
        let today = day("2026-06-10");
        let mut old_one = sunday_1100();
        old_one.date = Some(day("2026-06-01"));
        let mut recent_one = sunday_1100();
        recent_one.date = Some(day("2026-06-09"));
        let mut weekly = sunday_1100();
        weekly.skip_dates = vec![day("2026-05-01"), day("2026-06-09"), day("2026-12-24")];
        let mut slots = vec![old_one, recent_one.clone(), weekly];
        assert!(prune_past_slots(&mut slots, today));
        assert_eq!(slots.len(), 2);
        assert_eq!(
            slots[0], recent_one,
            "yesterday's one-off is kept (missed-check)"
        );
        assert_eq!(
            slots[1].skip_dates,
            vec![day("2026-06-09"), day("2026-12-24")]
        );
        assert!(!prune_past_slots(&mut slots, today), "idempotent");
    }
}
