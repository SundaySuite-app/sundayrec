//! How a plan's wake points are laid out in the OS's own schedulers — pure,
//! OS-free (planlegger-tillit A3).
//!
//! ## Why the layout exists
//!
//! The first wake design registered ONE absolute event per upcoming start,
//! 14 days ahead. On macOS that needs root for every registration, and the only
//! place that asks for it is a button («Registrer vekkinger») that nobody presses
//! again: from week 3 the Mac slept through the service. The OS has a better
//! primitive for «every Sunday at 10:50»:
//!
//! * **macOS** — `pmset repeat wakeorpoweron MTWRFSU HH:MM:SS`: one repeating
//!   event (the OS holds exactly ONE), installed once with an admin prompt and
//!   valid until somebody removes it. Slots at other times keep absolute
//!   `pmset schedule wake` events, now over 8 weeks instead of 14 days.
//! * **Windows** — a per-user Task Scheduler task with `WakeToRun`, one weekly
//!   trigger per distinct time. It survives the app quitting, wakes the machine
//!   and relaunches SundayRec (`--scheduled`), and needs no admin at all.
//!
//! [`plan_wake_layout`] turns the wake points (start − lead, already in the
//! future) into that shape; everything else here is the text the two OSes are
//! given and the text we read back.

use chrono::{Datelike, Duration, NaiveDateTime, NaiveTime, Timelike};
use regex::Regex;
use std::collections::BTreeMap;
use std::sync::LazyLock;

use crate::wake::VerifiedWake;

/// How far ahead absolute one-off wakes are registered. 8 weeks: the longest
/// the OS holds events usefully, and the renewal cadence of the layout.
pub const WAKE_HORIZON_WEEKS: i64 = 8;

/// The same, in days — what the supervisor enumerates for the wake path.
pub const WAKE_HORIZON_DAYS: i64 = WAKE_HORIZON_WEEKS * 7;

/// The layout is re-applied when its absolute events run out within this many
/// days (so the admin prompt, where there is one, comes a week before the cliff
/// and not on it).
pub const RENEW_MARGIN_DAYS: i64 = 7;

/// A wake that repeats every week on `days` (0 = Monday … 6 = Sunday) at `time`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WeeklyWake {
    pub days: Vec<u8>,
    pub time: NaiveTime,
}

/// Wake points split into what a repeating OS event covers and what stays
/// absolute.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WakeLayout {
    pub weekly: Vec<WeeklyWake>,
    pub one_offs: Vec<NaiveDateTime>,
}

fn wd(d: NaiveDateTime) -> u8 {
    d.weekday().num_days_from_monday() as u8
}

fn hm(d: NaiveDateTime) -> NaiveTime {
    NaiveTime::from_hms_opt(d.hour(), d.minute(), 0).unwrap_or(NaiveTime::MIN)
}

/// Lay `points` out. A (weekday, time) that occurs at least twice in the horizon
/// is WEEKLY; one that occurs once is a one-off. At most `max_weekly_times`
/// distinct times become repeating events — the ones covering the most weekdays
/// (earliest time breaks a tie); everything else stays absolute.
///
/// macOS passes 1 (`pmset repeat` holds one wake event), Windows passes
/// `usize::MAX`.
pub fn plan_wake_layout(points: &[NaiveDateTime], max_weekly_times: usize) -> WakeLayout {
    let mut groups: BTreeMap<(NaiveTime, u8), usize> = BTreeMap::new();
    for p in points {
        *groups.entry((hm(*p), wd(*p))).or_default() += 1;
    }
    // time → weekdays that repeat at it
    let mut by_time: BTreeMap<NaiveTime, Vec<u8>> = BTreeMap::new();
    for ((time, day), n) in &groups {
        if *n >= 2 {
            by_time.entry(*time).or_default().push(*day);
        }
    }
    let mut ranked: Vec<(NaiveTime, Vec<u8>)> = by_time.into_iter().collect();
    // Most weekdays first; BTreeMap order (earliest time) is kept for ties by the stable sort.
    ranked.sort_by_key(|(_, days)| std::cmp::Reverse(days.len()));
    ranked.truncate(max_weekly_times);
    let weekly: Vec<WeeklyWake> = ranked
        .into_iter()
        .map(|(time, mut days)| {
            days.sort_unstable();
            WeeklyWake { days, time }
        })
        .collect();
    let one_offs = points
        .iter()
        .copied()
        .filter(|p| {
            !weekly
                .iter()
                .any(|w| w.time == hm(*p) && w.days.contains(&wd(*p)))
        })
        .collect();
    WakeLayout { weekly, one_offs }
}

/// A key for «is this the layout the OS already holds?» that does NOT move with
/// the sliding horizon: weekly parts by value, one-offs only when they are
/// single dated events. Two passes a day apart over the same slots give the same
/// key — otherwise the sliding window would re-ask for the admin prompt daily.
pub fn layout_key(layout: &WakeLayout) -> String {
    // The empty layout keeps the engine's «empty key» (`""`), which
    // `decide_reschedule` treats as «nothing armed, nothing to clear».
    if layout.weekly.is_empty() && layout.one_offs.is_empty() {
        return String::new();
    }
    let weekly = layout
        .weekly
        .iter()
        .map(|w| {
            format!(
                "{}@{}",
                w.days
                    .iter()
                    .map(u8::to_string)
                    .collect::<Vec<_>>()
                    .join(""),
                w.time.format("%H:%M")
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    // A one-off that is one occurrence of a weekly slot at another time shows up
    // every week; key those by (weekday, time) so the window sliding does not
    // change the key. Genuinely single events (a dated recording) keep their date.
    let mut recurring: Vec<String> = Vec::new();
    let mut singles: Vec<String> = Vec::new();
    let mut seen: BTreeMap<(u8, NaiveTime), Vec<NaiveDateTime>> = BTreeMap::new();
    for o in &layout.one_offs {
        seen.entry((wd(*o), hm(*o))).or_default().push(*o);
    }
    for ((day, time), v) in seen {
        if v.len() >= 2 {
            recurring.push(format!("{day}@{}", time.format("%H:%M")));
        } else {
            singles.push(v[0].format("%Y-%m-%dT%H:%M").to_string());
        }
    }
    format!(
        "w[{weekly}]r[{}]s[{}]",
        recurring.join(","),
        singles.join(",")
    )
}

/// Whether the layout still needs a renewal at `now` although its key is
/// unchanged: it holds absolute events and the OS's coverage (`valid_until`) is
/// within [`RENEW_MARGIN_DAYS`]. A layout of repeating events only never expires.
pub fn needs_renewal(
    layout: &WakeLayout,
    valid_until: Option<NaiveDateTime>,
    now: NaiveDateTime,
) -> bool {
    if layout.one_offs.is_empty() {
        return false;
    }
    match valid_until {
        Some(v) => v - now <= Duration::days(RENEW_MARGIN_DAYS),
        None => true,
    }
}

/// When the absolute events of a layout armed at `now` run out.
pub fn coverage_end(layout: &WakeLayout, now: NaiveDateTime) -> Option<NaiveDateTime> {
    if layout.one_offs.is_empty() {
        None
    } else {
        Some(now + Duration::days(WAKE_HORIZON_DAYS))
    }
}

// ─────────────────────────────────────────────────────────────────────────────
//   macOS — pmset repeat
// ─────────────────────────────────────────────────────────────────────────────

/// `pmset` weekday letters, Monday first: `M T W R F S U`.
const PMSET_DAY_LETTERS: [char; 7] = ['M', 'T', 'W', 'R', 'F', 'S', 'U'];

/// The `(days, time)` arguments of `pmset repeat wakeorpoweron <days> <time>`:
/// `("U", "10:50:00")`.
pub fn pmset_repeat_args(w: &WeeklyWake) -> (String, String) {
    let days: String = w
        .days
        .iter()
        .filter_map(|d| PMSET_DAY_LETTERS.get(*d as usize))
        .collect();
    (
        days,
        format!("{:02}:{:02}:00", w.time.hour(), w.time.minute()),
    )
}

/// Parse the «Repeating power events» section of `pmset -g sched`.
///
/// ```text
/// Repeating power events:
///   wakepoweron at 10:50AM every Sunday
///   wakepoweron at 6:00AM every weekday
/// ```
///
/// ⚠️ HARDWARE-UNVERIFIED wording: the parser accepts `every day`, `every
/// weekday`, `every weekend` and day-name lists (full or three-letter, split on
/// commas/spaces/`and`), with a 12- or 24-hour clock. A line it cannot read is
/// skipped — which makes verification say «not armed», the safe direction.
pub fn parse_pmset_repeating(stdout: &str) -> Vec<WeeklyWake> {
    static ROW: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)\b(?:wake|wakeorpoweron|wakepoweron|poweron)\b\s+at\s+(\d{1,2}):(\d{2})(?::\d{2})?\s*(AM|PM)?\s+every\s+(.+?)\s*$",
        )
        .unwrap()
    });
    let mut out = Vec::new();
    let mut in_repeating = false;
    for raw in stdout.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let lower = line.to_lowercase();
        if lower.starts_with("repeating power events") {
            in_repeating = true;
            continue;
        }
        if lower.starts_with("scheduled power events") {
            in_repeating = false;
            continue;
        }
        if !in_repeating {
            continue;
        }
        let Some(c) = ROW.captures(line) else {
            continue;
        };
        let mut hour: u32 = c[1].parse().unwrap_or(99);
        let min: u32 = c[2].parse().unwrap_or(99);
        match c.get(3).map(|m| m.as_str().to_uppercase()).as_deref() {
            Some("PM") if hour < 12 => hour += 12,
            Some("AM") if hour == 12 => hour = 0,
            _ => {}
        }
        let (Some(time), Some(days)) = (
            NaiveTime::from_hms_opt(hour, min, 0),
            parse_every_days(&c[4]),
        ) else {
            continue;
        };
        out.push(WeeklyWake { days, time });
    }
    out
}

/// One line of the «Repeating power events» section of `pmset -g sched`, of ANY
/// kind — the wake ones [`parse_pmset_repeating`] reads, but also the shutdown,
/// sleep and restart events an owner or an IT policy may have set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepeatingEvent {
    /// The event type as `pmset` prints it, lower-cased (`wakepoweron`,
    /// `shutdown`, `sleep` …); empty for a line that could not be read.
    pub kind: String,
    /// A wake / power-on event.
    pub is_wake: bool,
    /// When it repeats, if the line could be read.
    pub weekly: Option<WeeklyWake>,
}

/// Every repeating event in `pmset -g sched`, wake or not. A line in the section
/// that cannot be read is KEPT (as an unreadable event): it is somebody's, and
/// [`repeat_is_safe`] treats it as foreign.
pub fn parse_pmset_repeating_events(stdout: &str) -> Vec<RepeatingEvent> {
    static ROW: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)^([a-z]+)\s+at\s+(\d{1,2}:\d{2}(?::\d{2})?\s*(?:AM|PM)?)\s+every\s+(.+?)\s*$",
        )
        .unwrap()
    });
    let mut out = Vec::new();
    let mut in_repeating = false;
    for raw in stdout.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let lower = line.to_lowercase();
        if lower.starts_with("repeating power events") {
            in_repeating = true;
            continue;
        }
        if lower.ends_with(':') {
            in_repeating = false;
            continue;
        }
        if !in_repeating {
            continue;
        }
        let kind = ROW
            .captures(line)
            .map(|c| c[1].to_lowercase())
            .unwrap_or_default();
        let is_wake = matches!(
            kind.as_str(),
            "wake" | "wakeorpoweron" | "wakepoweron" | "poweron"
        );
        let weekly = parse_pmset_repeating(&format!("Repeating power events:\n{line}"))
            .into_iter()
            .next();
        out.push(RepeatingEvent {
            kind,
            is_wake,
            weekly,
        });
    }
    out
}

/// May SundayRec install its `pmset repeat` wake? `pmset repeat` REPLACES the
/// whole repeating set, so it is only safe when nothing in it belongs to
/// somebody else: every event there must be a wake event that is ours — the one
/// we would install, or (`had_repeat`) the one we installed earlier. A
/// shutdown/sleep/restart event, an unreadable line, or a foreign wake event
/// means «do not touch the repeat; use absolute events only».
pub fn repeat_is_safe(events: &[RepeatingEvent], ours: &WeeklyWake, had_repeat: bool) -> bool {
    events.iter().all(|e| {
        e.is_wake
            && (had_repeat
                || e.weekly.as_ref().is_some_and(|w| {
                    w.time == ours.time && {
                        let mut a = w.days.clone();
                        let mut b = ours.days.clone();
                        a.sort_unstable();
                        b.sort_unstable();
                        a == b
                    }
                }))
    })
}

fn parse_every_days(s: &str) -> Option<Vec<u8>> {
    let lower = s.to_lowercase();
    let t = lower.trim();
    match t {
        "day" => return Some((0..7).collect()),
        "weekday" => return Some((0..5).collect()),
        "weekend" => return Some(vec![5, 6]),
        _ => {}
    }
    const NAMES: [&str; 7] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];
    let mut days = Vec::new();
    for word in t
        .split(|c: char| !c.is_alphabetic())
        .filter(|w| w.len() >= 3)
    {
        if let Some(i) = NAMES.iter().position(|n| word.starts_with(n)) {
            days.push(i as u8);
        }
    }
    days.sort_unstable();
    days.dedup();
    if days.is_empty() { None } else { Some(days) }
}

/// Concrete wake instants a set of repeating events produces in `[from, to]` —
/// so the verification can hold the OS's repeating events against the same list
/// of expected points the absolute ones are held against.
pub fn expand_weekly(
    weekly: &[WeeklyWake],
    from: NaiveDateTime,
    to: NaiveDateTime,
    label: &str,
) -> Vec<VerifiedWake> {
    let mut out = Vec::new();
    let mut day = from.date();
    while day <= to.date() {
        for w in weekly {
            if w.days
                .contains(&(day.weekday().num_days_from_monday() as u8))
            {
                let at = day.and_time(w.time);
                if at >= from && at <= to {
                    out.push(VerifiedWake {
                        scheduled_at: at,
                        owner_label: label.to_string(),
                    });
                }
            }
        }
        match day.succ_opt() {
            Some(d) => day = d,
            None => break,
        }
    }
    out
}

// ─────────────────────────────────────────────────────────────────────────────
//   Windows — Task Scheduler
// ─────────────────────────────────────────────────────────────────────────────

/// The folder-and-name the first build of the wake task lived under. One name
/// for the whole machine — a second Windows user's SundayRec replaced the
/// first one's task — so it is only ever DELETED now, as a migration.
pub const WIN_TASK_NAME_LEGACY: &str = "SundayRec\\Wake";

/// The Windows wake task of `user`: `SundayRec\Wake-<user>`. Task names are
/// machine-wide, and the task runs as its creator, so each user gets their own.
///
/// Only characters Task Scheduler rejects in a name (and control characters)
/// are replaced; a real Windows user name cannot contain any of them, so the
/// installer's uninstall hook, which has only `%USERNAME%` to go by, builds the
/// very same name.
pub fn win_task_name(user: &str) -> String {
    let clean: String = user
        .trim()
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect();
    if clean.is_empty() {
        "SundayRec\\Wake-user".to_string()
    } else {
        format!("SundayRec\\Wake-{clean}")
    }
}

/// The argument the task launches the app with. A second instance (the app was
/// already running) is turned into «nothing to show» by the single-instance
/// handler; a cold start hides the window.
pub const SCHEDULED_ARG: &str = "--scheduled";

const WIN_DAY_NAMES: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn xml_dt(d: NaiveDateTime) -> String {
    d.format("%Y-%m-%dT%H:%M:%S").to_string()
}

/// The next occurrence of `w` on or after `now` — a weekly trigger's
/// `StartBoundary` must be a real instant, and one in the past is accepted but
/// reads as «already started» in the Task Scheduler UI.
fn next_weekly(w: &WeeklyWake, now: NaiveDateTime) -> Option<NaiveDateTime> {
    (0..8).find_map(|i| {
        let day = now.date() + Duration::days(i);
        let at = day.and_time(w.time);
        (at >= now
            && w.days
                .contains(&(day.weekday().num_days_from_monday() as u8)))
        .then_some(at)
    })
}

/// The Task Scheduler 1.2 XML of the wake task: one weekly `CalendarTrigger`
/// per [`WeeklyWake`], one `TimeTrigger` per one-off, `WakeToRun`, running as the
/// logged-on user with the LEAST privilege (so creating it needs no admin).
///
/// `MultipleInstancesPolicy = Parallel`: a task whose previous run is still
/// «running» (it launched the app, which never exits) must still fire — and the
/// second process is a no-op, the app being single-instance. `ExecutionTimeLimit
/// = PT0S`: any other limit makes Task Scheduler kill the app it started.
///
/// ⚠️ HARDWARE-UNVERIFIED on a real Windows box (see `wake/mod.rs`).
pub fn win_wake_task_xml(
    layout: &WakeLayout,
    exe_path: &str,
    args: &str,
    now: NaiveDateTime,
) -> String {
    let mut triggers = String::new();
    for w in &layout.weekly {
        let Some(start) = next_weekly(w, now) else {
            continue;
        };
        let days: String = w
            .days
            .iter()
            .filter_map(|d| WIN_DAY_NAMES.get(*d as usize))
            .map(|n| format!("<{n} />"))
            .collect();
        triggers.push_str(&format!(
            "    <CalendarTrigger>\n      <StartBoundary>{}</StartBoundary>\n      <Enabled>true</Enabled>\n      <ScheduleByWeek>\n        <DaysOfWeek>{days}</DaysOfWeek>\n        <WeeksInterval>1</WeeksInterval>\n      </ScheduleByWeek>\n    </CalendarTrigger>\n",
            xml_dt(start)
        ));
    }
    for o in &layout.one_offs {
        triggers.push_str(&format!(
            "    <TimeTrigger>\n      <StartBoundary>{}</StartBoundary>\n      <Enabled>true</Enabled>\n    </TimeTrigger>\n",
            xml_dt(*o)
        ));
    }
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>Wakes the computer shortly before a planned SundayRec recording and starts SundayRec. Managed by SundayRec - recreated when the plan changes.</Description>
  </RegistrationInfo>
  <Triggers>
{triggers}  </Triggers>
  <Principals>
    <Principal id="Author">
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>LeastPrivilege</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>Parallel</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>true</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
    <IdleSettings>
      <StopOnIdleEnd>false</StopOnIdleEnd>
      <RestartOnIdle>false</RestartOnIdle>
    </IdleSettings>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <RunOnlyIfIdle>false</RunOnlyIfIdle>
    <WakeToRun>true</WakeToRun>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>7</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{}</Command>
      <Arguments>{}</Arguments>
    </Exec>
  </Actions>
</Task>
"#,
        xml_escape(exe_path),
        xml_escape(args)
    )
}

/// `schtasks /XML` reads UTF-16 reliably (UTF-8 depends on the Windows build):
/// the XML as UTF-16LE with a byte-order mark.
pub fn utf16le_with_bom(s: &str) -> Vec<u8> {
    let mut out = vec![0xFF, 0xFE];
    for u in s.encode_utf16() {
        out.extend_from_slice(&u.to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sunday_wake() -> WeeklyWake {
        WeeklyWake {
            days: vec![6],
            time: NaiveTime::from_hms_opt(10, 50, 0).unwrap(),
        }
    }

    #[test]
    fn a_foreign_repeating_event_blocks_the_pmset_repeat() {
        let ours = sunday_wake();
        let none = parse_pmset_repeating_events("Scheduled power events:\n [0] wake at 11/29/26\n");
        assert!(repeat_is_safe(&none, &ours, false), "nothing there");
        let mine = parse_pmset_repeating_events(
            "Repeating power events:\n  wakepoweron at 10:50AM every Sunday\n",
        );
        assert_eq!(mine.len(), 1);
        assert!(
            repeat_is_safe(&mine, &ours, false),
            "the very event we would set"
        );
        // An IT nightly shutdown.
        let it = parse_pmset_repeating_events(
            "Repeating power events:\n  shutdown at 11:00PM every day\n  wakepoweron at 10:50AM every Sunday\n",
        );
        assert_eq!(it.len(), 2);
        assert!(!repeat_is_safe(&it, &ours, false));
        assert!(
            !repeat_is_safe(&it, &ours, true),
            "had_repeat does not excuse a shutdown"
        );
        // A foreign wake: not ours unless we installed one earlier.
        let other = parse_pmset_repeating_events(
            "Repeating power events:\n  wakepoweron at 6:00AM every weekday\n",
        );
        assert!(!repeat_is_safe(&other, &ours, false));
        assert!(
            repeat_is_safe(&other, &ours, true),
            "our older version, replaced in place"
        );
        // A line nobody can read is somebody's.
        let odd = parse_pmset_repeating_events("Repeating power events:\n  something odd\n");
        assert!(!repeat_is_safe(&odd, &ours, true));
    }

    #[test]
    fn the_wake_task_is_named_per_user_and_the_task_misses_nothing() {
        assert_eq!(win_task_name("anna"), "SundayRec\\Wake-anna");
        assert_eq!(win_task_name("Rikard Ås"), "SundayRec\\Wake-Rikard Ås");
        // Characters Task Scheduler rejects never reach the name.
        assert_eq!(win_task_name("a\\b/c:d"), "SundayRec\\Wake-a_b_c_d");
        assert_eq!(win_task_name("  "), "SundayRec\\Wake-user");
        assert_ne!(win_task_name("anna"), WIN_TASK_NAME_LEGACY);
        let xml = win_wake_task_xml(
            &WakeLayout::default(),
            "C:\\x.exe",
            SCHEDULED_ARG,
            dt("2026-11-29 10:00"),
        );
        assert!(xml.contains("<StartWhenAvailable>true</StartWhenAvailable>"));
    }

    fn dt(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
    }

    /// Every Sunday 10:50 for `weeks` weeks from 2026-11-29.
    fn sundays(time: &str, weeks: i64) -> Vec<NaiveDateTime> {
        (0..weeks)
            .map(|w| dt(&format!("2026-11-29 {time}")) + Duration::weeks(w))
            .collect()
    }

    #[test]
    fn one_weekly_slot_becomes_one_repeating_event_and_no_one_offs() {
        let l = plan_wake_layout(&sundays("10:50", 8), 1);
        assert_eq!(l.weekly.len(), 1);
        assert_eq!(l.weekly[0].days, vec![6]);
        assert_eq!(
            l.weekly[0].time,
            NaiveTime::from_hms_opt(10, 50, 0).unwrap()
        );
        assert!(l.one_offs.is_empty());
    }

    #[test]
    fn the_most_common_time_wins_and_the_rest_stay_absolute() {
        // Sunday 10:50 and Wednesday 18:20, plus Sunday evening 17:50 — mac holds one repeating time.
        let mut pts = sundays("10:50", 8);
        pts.extend((0..8).map(|w| dt("2026-12-02 18:20") + Duration::weeks(w)));
        pts.extend((0..8).map(|w| dt("2026-11-29 17:50") + Duration::weeks(w)));
        pts.sort();
        let l = plan_wake_layout(&pts, 1);
        assert_eq!(l.weekly.len(), 1);
        // All three are single-weekday times; the earliest wins the tie.
        assert_eq!(
            l.weekly[0].time,
            NaiveTime::from_hms_opt(10, 50, 0).unwrap()
        );
        assert_eq!(l.one_offs.len(), 16);
        // Windows takes them all.
        let w = plan_wake_layout(&pts, usize::MAX);
        assert_eq!(w.weekly.len(), 3);
        assert!(w.one_offs.is_empty());
    }

    #[test]
    fn several_days_at_the_same_time_share_one_repeating_event() {
        let mut pts = sundays("10:50", 8);
        pts.extend((0..8).map(|w| dt("2026-12-02 10:50") + Duration::weeks(w)));
        let l = plan_wake_layout(&pts, 1);
        assert_eq!(l.weekly[0].days, vec![2, 6]);
        assert!(l.one_offs.is_empty());
        let (days, time) = pmset_repeat_args(&l.weekly[0]);
        assert_eq!((days.as_str(), time.as_str()), ("WU", "10:50:00"));
    }

    #[test]
    fn a_single_dated_wake_stays_a_one_off() {
        let mut pts = sundays("10:50", 8);
        pts.push(dt("2026-12-10 09:00"));
        let l = plan_wake_layout(&pts, 1);
        assert_eq!(l.one_offs, vec![dt("2026-12-10 09:00")]);
    }

    #[test]
    fn the_pmset_letters_are_mtwrfsu() {
        let all = WeeklyWake {
            days: (0..7).collect(),
            time: NaiveTime::from_hms_opt(7, 5, 0).unwrap(),
        };
        assert_eq!(
            pmset_repeat_args(&all),
            ("MTWRFSU".into(), "07:05:00".into())
        );
    }

    #[test]
    fn the_key_does_not_move_when_the_horizon_slides() {
        let mut a = sundays("10:50", 8);
        a.extend((0..8).map(|w| dt("2026-11-30 18:20") + Duration::weeks(w)));
        let mut b: Vec<_> = a.iter().map(|d| *d + Duration::weeks(1)).collect();
        b.retain(|d| *d > dt("2026-12-06 00:00"));
        // A day later the earliest occurrences have dropped out and new ones entered.
        let ka = layout_key(&plan_wake_layout(&a, 1));
        let kb = layout_key(&plan_wake_layout(&b, 1));
        assert_eq!(ka, kb);
        // …and it DOES move when the plan does.
        let mut c = a.clone();
        c.extend((0..8).map(|w| dt("2026-12-01 07:00") + Duration::weeks(w)));
        assert_ne!(ka, layout_key(&plan_wake_layout(&c, 1)));
    }

    #[test]
    fn renewal_comes_a_week_before_the_absolute_events_run_out() {
        let mut pts = sundays("10:50", 8);
        pts.extend((0..8).map(|w| dt("2026-12-02 18:20") + Duration::weeks(w)));
        let l = plan_wake_layout(&pts, 1);
        let armed = dt("2026-11-28 12:00");
        let until = coverage_end(&l, armed);
        assert_eq!(until, Some(armed + Duration::days(56)));
        assert!(!needs_renewal(&l, until, armed + Duration::days(40)));
        assert!(needs_renewal(&l, until, armed + Duration::days(49)));
        // No absolute events → never expires.
        let only_weekly = plan_wake_layout(&sundays("10:50", 8), 1);
        assert_eq!(coverage_end(&only_weekly, armed), None);
        assert!(!needs_renewal(
            &only_weekly,
            None,
            armed + Duration::days(900)
        ));
    }

    #[test]
    fn repeating_events_are_parsed_back_from_pmset_sched() {
        let out = "Repeating power events:\n  wakepoweron at 10:50AM every Sunday\n  wakepoweron at 6:00PM every weekday\nScheduled power events:\n [0]  wake at 12/02/2026 18:20:00 by 'SundayRec'\n";
        let r = parse_pmset_repeating(out);
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].days, vec![6]);
        assert_eq!(r[0].time, NaiveTime::from_hms_opt(10, 50, 0).unwrap());
        assert_eq!(r[1].days, vec![0, 1, 2, 3, 4]);
        assert_eq!(r[1].time, NaiveTime::from_hms_opt(18, 0, 0).unwrap());
        // 24-hour clock and a day list.
        let r = parse_pmset_repeating(
            "Repeating power events:\n  wakeorpoweron at 10:50:00 every Wed, Sun\n",
        );
        assert_eq!(r[0].days, vec![2, 6]);
        // Nothing repeating.
        assert!(
            parse_pmset_repeating(
                "Scheduled power events:\n [0] wake at 12/02/2026 18:20:00 by 'X'\n"
            )
            .is_empty()
        );
        assert!(parse_pmset_repeating("").is_empty());
    }

    #[test]
    fn repeating_events_expand_to_concrete_instants() {
        let w = WeeklyWake {
            days: vec![6],
            time: NaiveTime::from_hms_opt(10, 50, 0).unwrap(),
        };
        let got = expand_weekly(
            &[w],
            dt("2026-11-28 00:00"),
            dt("2026-12-14 00:00"),
            "pmset repeat",
        );
        let at: Vec<_> = got.iter().map(|v| v.scheduled_at).collect();
        assert_eq!(
            at,
            vec![
                dt("2026-11-29 10:50"),
                dt("2026-12-06 10:50"),
                dt("2026-12-13 10:50")
            ]
        );
    }

    #[test]
    fn the_task_xml_wakes_to_run_unprivileged_and_never_kills_the_app() {
        let l = plan_wake_layout(&sundays("10:50", 8), usize::MAX);
        let xml = win_wake_task_xml(
            &l,
            r"C:\Program Files\SundayRec\SundayRec.exe",
            "--scheduled",
            dt("2026-11-28 12:00"),
        );
        assert!(xml.contains("<WakeToRun>true</WakeToRun>"));
        assert!(xml.contains("<RunLevel>LeastPrivilege</RunLevel>"));
        assert!(xml.contains("<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>"));
        assert!(xml.contains("<MultipleInstancesPolicy>Parallel</MultipleInstancesPolicy>"));
        assert!(xml.contains("<StartBoundary>2026-11-29T10:50:00</StartBoundary>"));
        assert!(xml.contains("<Sunday />") && !xml.contains("<Monday />"));
        assert!(xml.contains("<Arguments>--scheduled</Arguments>"));
        assert!(xml.contains(r"<Command>C:\Program Files\SundayRec\SundayRec.exe</Command>"));
    }

    #[test]
    fn the_task_xml_carries_one_offs_and_escapes_the_path() {
        let l = WakeLayout {
            weekly: vec![],
            one_offs: vec![dt("2026-12-10 09:00")],
        };
        let xml = win_wake_task_xml(
            &l,
            r"C:\A & B\<x>.exe",
            "--scheduled",
            dt("2026-11-28 12:00"),
        );
        assert!(xml.contains("<TimeTrigger>") && xml.contains("2026-12-10T09:00:00"));
        assert!(xml.contains("C:\\A &amp; B\\&lt;x&gt;.exe"));
    }

    #[test]
    fn the_xml_is_written_as_utf16le_with_a_bom() {
        let b = utf16le_with_bom("<a>æ</a>");
        assert_eq!(&b[..2], &[0xFF, 0xFE]);
        assert_eq!(b.len(), 2 + 2 * "<a>æ</a>".encode_utf16().count());
        assert_eq!(&b[2..4], &[b'<', 0]);
    }
}
