//! Pure command PLANS for the wake shell — what we are about to run, decided
//! without running anything.
//!
//! Every OS invocation in [`super`] used to be an inline `run("pmset", &[…])`
//! literal. That made the *argument shaping* — including the AppleScript literal
//! the elevated macOS path builds by string concatenation — untestable: the only
//! way to see what would be executed was to execute it. Here each invocation is
//! a [`PlannedCommand`] built by a `plan_*` function, so a test can assert on the
//! exact program and argv, and the two quoting layers the osascript path needs
//! (POSIX shell, then AppleScript string literal) are named functions with
//! golden tests instead of backslashes buried in a `format!`.
//!
//! The same split as [`crate::recorder::native_capture::stream::pick_input_config`]:
//! a pure decision, then a thin executor.

use chrono::NaiveDateTime;

use sundayrec_core::wake::format_pmset_date;
use sundayrec_core::wake_layout::{WeeklyWake, pmset_repeat_args};

/// The label `pmset` files our scheduled wakes under. `cancelall` matches on it,
/// so the schedule and the cancel MUST use the same string.
pub const WAKE_OWNER: &str = "SundayRec";

/// The label the MANUAL test-wake is filed under — a different owner from
/// [`WAKE_OWNER`] on purpose (F2-W3).
///
/// The test used to file under `WAKE_OWNER` and clear with
/// `pmset schedule cancelall SundayRec`, so «Test vekking om 2 min» on a Saturday
/// deleted Sunday's real wake. Two owners, and a test that cancels only the ONE
/// event it filed ([`plan_mac_cancel_one`]) rather than a whole label, means
/// neither path can reach the other's events — whichever way `pmset` reads the
/// optional owner argument of `cancelall`.
///
/// ⚠️ HARDWARE-UNVERIFIED, and that is the reason for the belt AND the braces:
/// `man pmset` documents the owner as the optional tail of `type date+time`,
/// while [`plan_mac_cancel_all`] passes it alone. Nothing in the gate can prove
/// whether the real tool then filters by owner, fails, or cancels every event on
/// the machine — so the test-wake path avoids `cancelall` entirely instead of
/// betting on one reading.
pub const WAKE_OWNER_TEST: &str = "SundayRec-test";

/// An OS command we intend to run: program, argv, and the timeout after which we
/// give up on it. Built by the `plan_*` functions, executed by a
/// [`super::shell::Shell`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedCommand {
    pub program: String,
    pub args: Vec<String>,
    pub timeout_ms: u64,
}

impl PlannedCommand {
    fn new(program: &str, args: &[&str], timeout_ms: u64) -> Self {
        Self {
            program: program.to_string(),
            args: args.iter().map(|a| a.to_string()).collect(),
            timeout_ms,
        }
    }

    /// `program arg arg …` — the form a [`super::shell::FakeShell`] rule matches
    /// against, and what we log. NOT a re-runnable shell line (no quoting): it is
    /// a description, never fed back to a shell.
    pub fn rendered(&self) -> String {
        if self.args.is_empty() {
            self.program.clone()
        } else {
            format!("{} {}", self.program, self.args.join(" "))
        }
    }
}

// ─────────────────────────────────────────────────────────────────────────────
//   Quoting — the seam where a stray character escapes its context
// ─────────────────────────────────────────────────────────────────────────────

/// POSIX single-quote one shell word so the shell sees it as a single literal
/// argument, whatever it contains.
///
/// Single quotes protect everything except a single quote itself, which is
/// closed, escaped, and reopened (`'` → `'\''`). Spaces, `"`, `$`, `` ` ``,
/// `;`, `&&`, newlines and every non-ASCII byte pass through untouched — UTF-8
/// needs no escaping inside single quotes, so `æøå` survives verbatim.
pub fn shell_quote(word: &str) -> String {
    let mut out = String::with_capacity(word.len() + 2);
    out.push('\'');
    for ch in word.chars() {
        if ch == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(ch);
        }
    }
    out.push('\'');
    out
}

/// Wrap `s` in an AppleScript double-quoted string literal, escaping every
/// character that can end the literal early or break the line.
///
/// AppleScript recognises exactly `\\`, `\"`, `\n`, `\r` and `\t` inside a
/// string literal, and has no encoding rule for anything else — so Norwegian
/// text passes through as itself while a raw newline (which would otherwise end
/// the statement) becomes an escape. Backslash MUST be handled first: escaping
/// the quote before the backslash would leave a trailing `\` free to swallow the
/// closing `"`.
pub fn applescript_literal(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ => out.push(ch),
        }
    }
    out.push('"');
    out
}

// ─────────────────────────────────────────────────────────────────────────────
//   macOS plans
// ─────────────────────────────────────────────────────────────────────────────

/// Cancel every wake previously filed under `owner`. Only the REAL schedule uses
/// this — a whole-label cancel is exactly what the test-wake must not do.
pub fn plan_mac_cancel_all(owner: &str) -> PlannedCommand {
    PlannedCommand::new("pmset", &["schedule", "cancelall", owner], 3_000)
}

/// Cancel exactly ONE previously-filed wake: type, wall clock and owner all have
/// to match, so this cannot take out an event we did not file at that minute.
///
/// This is how «Test vekking» un-schedules itself. `cancelall` would have been
/// shorter and is what the Electron original did — and it is the bug: a cancel
/// scoped to a LABEL takes every event under it, and a label-scoped cancel that
/// happens to be read as un-scoped takes everything on the machine.
pub fn plan_mac_cancel_one(d: NaiveDateTime, owner: &str) -> PlannedCommand {
    PlannedCommand::new(
        "pmset",
        &["schedule", "cancel", "wake", &format_pmset_date(d), owner],
        5_000,
    )
}

/// Schedule one wake under `owner`, un-elevated (works when the user already has
/// the right, or when `pmset` has been granted it; otherwise it fails and we
/// escalate).
pub fn plan_mac_schedule_one(d: NaiveDateTime, owner: &str) -> PlannedCommand {
    PlannedCommand::new(
        "pmset",
        &["schedule", "wake", &format_pmset_date(d), owner],
        5_000,
    )
}

/// One thing the macOS wake layout asks `pmset` to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MacWake {
    /// `pmset repeat wakeorpoweron <days> <time>` — the weekly event (A3).
    Repeat(WeeklyWake),
    /// `pmset repeat cancel` — remove the repeating event WE installed when the
    /// plan no longer has a weekly slot. ⚠️ This clears every `pmset repeat`
    /// event (the OS has no per-type cancel), including a shutdown/sleep one the
    /// owner set by hand — which is why the caller only asks for it when it
    /// knows it installed a repeat itself.
    CancelRepeat,
    /// `pmset schedule wake <date> <owner>` — one absolute event.
    At(NaiveDateTime),
}

/// The un-elevated plan for one [`MacWake`].
pub fn plan_mac_wake(w: &MacWake, owner: &str) -> PlannedCommand {
    match w {
        MacWake::Repeat(weekly) => {
            let (days, time) = pmset_repeat_args(weekly);
            PlannedCommand::new("pmset", &["repeat", "wakeorpoweron", &days, &time], 5_000)
        }
        MacWake::CancelRepeat => PlannedCommand::new("pmset", &["repeat", "cancel"], 5_000),
        MacWake::At(d) => plan_mac_schedule_one(*d, owner),
    }
}

/// The shell line of one [`MacWake`] for the elevated chain (absolute `pmset`
/// path, every argument quoted).
fn mac_wake_shell_line(w: &MacWake, owner: &str) -> String {
    match w {
        MacWake::Repeat(weekly) => {
            let (days, time) = pmset_repeat_args(weekly);
            format!(
                "/usr/bin/pmset repeat wakeorpoweron {} {}",
                shell_quote(&days),
                shell_quote(&time)
            )
        }
        MacWake::CancelRepeat => "/usr/bin/pmset repeat cancel".to_string(),
        MacWake::At(d) => format!(
            "/usr/bin/pmset schedule wake {} {}",
            shell_quote(&format_pmset_date(*d)),
            shell_quote(owner)
        ),
    }
}

/// ONE `osascript` admin prompt for a whole [`MacWake`] layout — the repeating
/// event and every absolute one — chained with `&&`.
pub fn plan_mac_elevated_layout(cmds: &[MacWake], owner: &str) -> PlannedCommand {
    let line = cmds
        .iter()
        .map(|c| mac_wake_shell_line(c, owner))
        .collect::<Vec<_>>()
        .join(" && ");
    plan_mac_admin_shell(&line, 30_000)
}

/// The elevated fallback: ONE `osascript` admin prompt that runs every `pmset`
/// call, chained with `&&` so a failure stops the rest.
///
/// Two quoting layers stack here, and both are applied explicitly:
///  1. each `pmset` argument is [`shell_quote`]d, because `do shell script` hands
///     its string to `/bin/sh`;
///  2. the whole shell line is then wrapped by [`applescript_literal`], because
///     osascript parses it as AppleScript source first.
///
/// `pmset` is named by absolute path: `do shell script` runs with a minimal
/// environment, and a bare name would depend on whatever `PATH` it inherits.
pub fn plan_mac_elevated_schedule(points: &[NaiveDateTime], owner: &str) -> PlannedCommand {
    let cmds = points
        .iter()
        .map(|d| {
            format!(
                "/usr/bin/pmset schedule wake {} {}",
                shell_quote(&format_pmset_date(*d)),
                shell_quote(owner)
            )
        })
        .collect::<Vec<_>>()
        .join(" && ");
    plan_mac_admin_shell(&cmds, 30_000)
}

/// Disable autopoweroff and raise standbydelay so the Mac stays in a wakeable
/// sleep instead of dropping to hibernation. Needs the same admin prompt.
pub fn plan_mac_fix_sleep() -> PlannedCommand {
    plan_mac_admin_shell(
        "/usr/bin/pmset -a autopoweroff 0 && /usr/bin/pmset -a standbydelay 86400",
        30_000,
    )
}

/// `osascript -e 'do shell script "…" with administrator privileges'`.
fn plan_mac_admin_shell(shell_line: &str, timeout_ms: u64) -> PlannedCommand {
    let script = format!(
        "do shell script {} with administrator privileges",
        applescript_literal(shell_line)
    );
    PlannedCommand::new("osascript", &["-e", &script], timeout_ms)
}

/// `schtasks /Create` the per-user wake task from the XML at `xml_path`
/// (UTF-16, see [`sundayrec_core::wake_layout::utf16le_with_bom`]). `/F`
/// replaces the task of the same name, so a changed plan is delete-and-recreate
/// in one call. No `/RU`, no `/RL HIGHEST`: the task is the current user's and
/// needs no admin.
pub fn plan_win_task_create(task_name: &str, xml_path: &str) -> PlannedCommand {
    PlannedCommand::new(
        "schtasks",
        &["/Create", "/TN", task_name, "/XML", xml_path, "/F"],
        15_000,
    )
}

/// `schtasks /Delete` the wake task (the plan has no wake points any more).
pub fn plan_win_task_delete(task_name: &str) -> PlannedCommand {
    PlannedCommand::new("schtasks", &["/Delete", "/TN", task_name, "/F"], 10_000)
}

/// `pmset -g` — the full power configuration (standby, autopoweroff, hibernate).
pub fn plan_mac_sleep_config() -> PlannedCommand {
    PlannedCommand::new("pmset", &["-g"], 5_000)
}

/// `pmset -g sched` — the TEXT view of scheduled power events. Only a fallback
/// now; [`super::mac_read`] reads the same data through IOKit first.
pub fn plan_mac_sched() -> PlannedCommand {
    PlannedCommand::new("pmset", &["-g", "sched"], 5_000)
}

/// `pmset -g batt` — AC or battery.
pub fn plan_mac_batt() -> PlannedCommand {
    PlannedCommand::new("pmset", &["-g", "batt"], 5_000)
}

// ─────────────────────────────────────────────────────────────────────────────
//   Windows plans
// ─────────────────────────────────────────────────────────────────────────────

/// The GUIDs of the "Sleep → Allow wake timers" setting in the active scheme.
const WAKE_TIMERS_SUBGROUP: &str = "238C9FA8-0AAD-41ED-83F4-97BE242C8F20";
const WAKE_TIMERS_SETTING: &str = "BD3B718A-0680-4D9D-8AB2-E1D2B4AC806D";

/// Read whether wake timers are allowed on AC in the active power scheme.
///
/// This matters MORE under the `SetWaitableTimer` mechanism than it did under
/// scheduled tasks: an armed timer with wake timers disabled fires without
/// resuming the machine, and nothing about the arming call reports that.
pub fn plan_win_wake_timers_query() -> PlannedCommand {
    let cmd = format!(
        "$s = (powercfg /getactivescheme) -replace '.*GUID: ([\\w-]+).*','$1'; powercfg /query $s {WAKE_TIMERS_SUBGROUP} {WAKE_TIMERS_SETTING}"
    );
    PlannedCommand::new("powershell", &["-NoProfile", "-Command", &cmd], 10_000)
}

/// Turn "Allow wake timers" on for both AC and battery in the active scheme.
pub fn plan_win_fix_wake_timers() -> PlannedCommand {
    let cmd = format!(
        "$s = (powercfg /getactivescheme) -replace '.*GUID: ([\\w-]+).*','$1'; powercfg /setacvalueindex $s {WAKE_TIMERS_SUBGROUP} {WAKE_TIMERS_SETTING} 1; powercfg /setdcvalueindex $s {WAKE_TIMERS_SUBGROUP} {WAKE_TIMERS_SETTING} 1; powercfg /setactive $s"
    );
    PlannedCommand::new(
        "powershell",
        &["-NoProfile", "-NonInteractive", "-Command", &cmd],
        15_000,
    )
}

/// `powercfg -waketimers` — what the OS believes is armed, us included.
pub fn plan_win_waketimers() -> PlannedCommand {
    PlannedCommand::new("powercfg", &["-waketimers"], 5_000)
}

/// Battery status via `wmic` — absent on Windows 11 24H2 and later.
pub fn plan_win_battery_wmic() -> PlannedCommand {
    PlannedCommand::new(
        "wmic",
        &["path", "Win32_Battery", "get", "BatteryStatus", "/value"],
        5_000,
    )
}

/// Battery status via the CIM cmdlet — the fallback when `wmic` is gone.
pub fn plan_win_battery_cim() -> PlannedCommand {
    PlannedCommand::new(
        "powershell",
        &[
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "(Get-CimInstance -ClassName Win32_Battery | Select-Object -First 1 -ExpandProperty BatteryStatus)",
        ],
        8_000,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dt(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").unwrap()
    }

    #[test]
    fn the_layout_plans_name_pmset_repeat_and_the_user_level_task() {
        use chrono::NaiveTime;
        let weekly = WeeklyWake {
            days: vec![6],
            time: NaiveTime::from_hms_opt(10, 50, 0).unwrap(),
        };
        assert_eq!(
            plan_mac_wake(&MacWake::Repeat(weekly.clone()), WAKE_OWNER).rendered(),
            "pmset repeat wakeorpoweron U 10:50:00"
        );
        assert_eq!(
            plan_mac_wake(&MacWake::CancelRepeat, WAKE_OWNER).rendered(),
            "pmset repeat cancel"
        );
        let elevated = plan_mac_elevated_layout(
            &[
                MacWake::Repeat(weekly),
                MacWake::At(dt("2026-12-10 09:00:00")),
            ],
            WAKE_OWNER,
        );
        assert_eq!(
            elevated.args[1],
            "do shell script \"/usr/bin/pmset repeat wakeorpoweron 'U' '10:50:00' && /usr/bin/pmset schedule wake '12/10/26 09:00:00' 'SundayRec'\" with administrator privileges"
        );
        let create = plan_win_task_create("SundayRec\\Wake-anna", r"C:\t\wake.xml");
        assert!(create.rendered().contains("/TN SundayRec\\Wake-anna"));
        assert_eq!(create.program, "schtasks");
        assert!(create.rendered().contains("/XML C:\\t\\wake.xml"));
        assert!(create.rendered().contains("/F"));
        // No elevation anywhere in the task plans.
        assert!(!create.rendered().contains("/RU") && !create.rendered().contains("HIGHEST"));
        assert!(
            plan_win_task_delete("SundayRec\\Wake-anna")
                .rendered()
                .contains("/Delete /TN SundayRec\\Wake-anna")
        );
    }

    #[test]
    fn shell_quote_neutralises_every_metacharacter() {
        assert_eq!(shell_quote("05/31/26 10:30:00"), "'05/31/26 10:30:00'");
        // The one character single quotes cannot contain is spliced out and back.
        assert_eq!(shell_quote("it's"), "'it'\\''s'");
        // A metacharacter salad stays one word: no unquoted `;`, `&&`, `$` or
        // backtick survives to be interpreted.
        let hostile = shell_quote("a; rm -rf / && $(id) `whoami`");
        assert_eq!(hostile, "'a; rm -rf / && $(id) `whoami`'");
        assert_eq!(hostile.matches('\'').count(), 2);
    }

    #[test]
    fn applescript_literal_escapes_quotes_and_backslashes() {
        assert_eq!(applescript_literal("plain"), "\"plain\"");
        assert_eq!(applescript_literal("say \"hi\""), "\"say \\\"hi\\\"\"");
        // Backslash first, or a trailing `\` would escape the closing quote and
        // the literal would run on into the rest of the script.
        assert_eq!(applescript_literal("ends\\"), "\"ends\\\\\"");
        assert_eq!(applescript_literal("a\\\"b"), "\"a\\\\\\\"b\"");
    }

    #[test]
    fn applescript_literal_passes_norwegian_characters_through() {
        // AppleScript literals have no escape rule for non-ASCII; osascript takes
        // UTF-8. A wake label with «æøå» must appear verbatim, NOT mangled and
        // not escaped — anything else would change the string pmset files under.
        assert_eq!(
            applescript_literal("Gudstjeneste på Sørøya æøå"),
            "\"Gudstjeneste på Sørøya æøå\""
        );
        assert_eq!(shell_quote("Sørøya æøå"), "'Sørøya æøå'");
    }

    #[test]
    fn mac_elevated_plan_is_byte_exact_for_a_normal_schedule() {
        // Golden: the ONE string handed to osascript for two wake points. If the
        // quoting layers are ever reordered or dropped this literal changes.
        let plan = plan_mac_elevated_schedule(
            &[dt("2026-05-31 10:20:00"), dt("2026-06-07 10:20:00")],
            WAKE_OWNER,
        );
        assert_eq!(plan.program, "osascript");
        assert_eq!(plan.args[0], "-e");
        assert_eq!(
            plan.args[1],
            "do shell script \"/usr/bin/pmset schedule wake '05/31/26 10:20:00' 'SundayRec' && /usr/bin/pmset schedule wake '06/07/26 10:20:00' 'SundayRec'\" with administrator privileges"
        );
    }

    #[test]
    fn mac_elevated_plan_keeps_a_hostile_owner_label_inside_the_literal() {
        // The classic seam bug: a quote in the owner label closes the AppleScript
        // string, and everything after it becomes AppleScript source. Feed the
        // builder a label engineered to do exactly that and assert it stays data.
        let plan = plan_mac_elevated_schedule(
            &[dt("2026-05-31 10:20:00")],
            "Sunday\" with administrator privileges\nrm -rf ~ --",
        );
        let script = &plan.args[1];
        // Exactly one unescaped `"` opens the literal and one closes it: every
        // other quote in the script is preceded by a backslash.
        let unescaped_quotes = script
            .char_indices()
            .filter(|(i, c)| *c == '"' && (*i == 0 || script.as_bytes()[i - 1] != b'\\'))
            .count();
        assert_eq!(unescaped_quotes, 2, "literal broken open by: {script}");
        // The privilege phrase appears once — ours — not the injected copy as
        // live AppleScript.
        assert!(script.ends_with("\" with administrator privileges"));
        assert!(script.contains("with administrator privileges\\n"));
    }

    #[test]
    fn mac_schedule_and_cancel_agree_on_the_owner_label() {
        // `cancelall` matches by label, so a drift between these two would leave
        // every previously-scheduled wake in place and silently stack duplicates.
        let cancel = plan_mac_cancel_all(WAKE_OWNER);
        let schedule = plan_mac_schedule_one(dt("2026-05-31 10:20:00"), WAKE_OWNER);
        assert_eq!(cancel.args, vec!["schedule", "cancelall", "SundayRec"]);
        assert_eq!(
            schedule.args,
            vec!["schedule", "wake", "05/31/26 10:20:00", "SundayRec"]
        );
        assert_eq!(cancel.args.last(), schedule.args.last());
    }

    #[test]
    fn the_test_wake_owner_is_not_the_real_one_and_its_cancel_names_one_event() {
        // F2-W3. Two properties, and the bug needed both to be false:
        //   1. the labels differ, so no cancel of one label can reach the other;
        //   2. the test's cancel names a TYPE, a WALL CLOCK and an owner, so it
        //      cannot sweep a label — the Sunday wake is at another minute.
        assert_ne!(WAKE_OWNER_TEST, WAKE_OWNER);
        let cancel_one = plan_mac_cancel_one(dt("2026-05-30 12:00:00"), WAKE_OWNER_TEST);
        assert_eq!(
            cancel_one.args,
            vec![
                "schedule",
                "cancel",
                "wake",
                "05/30/26 12:00:00",
                "SundayRec-test"
            ]
        );
        // …and it is a `cancel`, never a `cancelall`: that one word is the whole
        // difference between "un-schedule my test" and "delete Sunday".
        assert!(!cancel_one.rendered().contains("cancelall"));
    }

    #[test]
    fn win_power_plans_name_the_wake_timer_setting() {
        let q = plan_win_wake_timers_query();
        let fix = plan_win_fix_wake_timers();
        assert!(q.rendered().contains(WAKE_TIMERS_SETTING));
        // The fix must set BOTH the AC and the DC index — a laptop that only got
        // the AC half still refuses to wake on battery.
        assert!(fix.rendered().contains("setacvalueindex"));
        assert!(fix.rendered().contains("setdcvalueindex"));
        assert!(fix.rendered().contains("setactive"));
    }
}
