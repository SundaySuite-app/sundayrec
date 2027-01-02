//! Menubar tray (PU-2 P2b) — **GUI-UNVERIFIED**, `tray` feature (in `default`).
//!
//! The impure half of the tray. The *model* — which localized items, their
//! actions, the tooltip, the icon — is the unit-tested [`sundayrec_core::tray`].
//! This module is only the glue:
//!   - turn a [`TrayItem`] list into a `tauri::menu::Menu` ([`build_menu`]),
//!   - wire each [`TrayAction`] to an app event the renderer/commands handle
//!     ([`emit_action`]).
//!
//! (The `sundayrec://` deep-link dispatch that used to live here left with the
//! Sunday-suite integrations.)
//!
//! ## Keeping the menu alive
//!
//! The menu used to be built ONCE at startup from `TrayState::default()` and
//! never touched again: a tray that permanently said "✅ Klar / Start opptak nå"
//! even mid-recording, with no next-recording line.
//! [`TrayController`] closes that loop. It is Tauri-managed state holding the
//! live [`TrayState`] + [`Lang`] and the `TrayIcon` handle, and every mutation
//! goes through [`update`], which re-renders the menu, the tooltip and the icon
//! — but only when the projected state actually CHANGED, so the high-frequency
//! `recording://state` stream can't thrash the menubar.
//!
//! State reaches it through [`wire_state_sources`], which SUBSCRIBES to the
//! events the recorder and scheduler already emit (`app.listen`) rather than
//! reaching into either engine. The recorder's capture/stop path is
//! hardware-verified; the tray observes it from the outside and can never
//! perturb it.
//!
//! ## ⚠️ GUI-UNVERIFIED
//!
//! The `TrayIconBuilder`, the menu rendering and the runtime-painted status
//! badge need a real desktop session to verify — wired + compiling under
//! `--features tray`, never run headless. The badge compositing itself is pure
//! + unit-tested in core.

use std::sync::Mutex;

use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::{AppHandle, Emitter, Listener, Manager, Runtime};

use sundayrec_core::lang::Lang;
use sundayrec_core::tray::{
    TrayAction, TrayItem, TrayState, build_menu as build_model, format_next_label, icon_for,
    tooltip,
};
#[cfg(not(target_os = "macos"))]
use sundayrec_core::tray::{badge_rgb, with_status_badge};
#[cfg(target_os = "macos")]
use sundayrec_core::tray::{menubar_tint, tint_glyph};

/// The event the tray emits for an action the renderer/commands handle. The
/// payload is the action's stable string id (see [`action_id`]). Mirrors the
/// `tray-…` IPC sends in the Electron `tray.ts` click handlers.
pub const TRAY_ACTION_EVENT: &str = "tray://action";

/// The stable string id for a [`TrayAction`], used as the menu-item id and the
/// emitted event payload so the shell can route a click without re-deriving it.
pub fn action_id(action: TrayAction) -> &'static str {
    match action {
        TrayAction::ShowOnError => "show-on-error",
        TrayAction::None => "none",
        TrayAction::OpenWindow => "open-window",
        TrayAction::StartRecording => "start-recording",
        TrayAction::StopRecording => "stop-recording",
        TrayAction::OpenRecordingsFolder => "open-recordings-folder",
        TrayAction::RunPreflight => "run-preflight",
        TrayAction::Quit => "quit",
    }
}

/// Reverse of [`action_id`] — resolve a menu-item id back to its [`TrayAction`].
pub fn action_from_id(id: &str) -> Option<TrayAction> {
    Some(match id {
        "show-on-error" => TrayAction::ShowOnError,
        "none" => TrayAction::None,
        "open-window" => TrayAction::OpenWindow,
        "start-recording" => TrayAction::StartRecording,
        "stop-recording" => TrayAction::StopRecording,
        "open-recordings-folder" => TrayAction::OpenRecordingsFolder,
        "run-preflight" => TrayAction::RunPreflight,
        "quit" => TrayAction::Quit,
        _ => return None,
    })
}

/// Build a `tauri::menu::Menu` from the core tray model for `state` + `lang`.
/// Each clickable item carries the [`action_id`] as its menu-item id so the
/// `on_menu_event` handler can resolve it via [`action_from_id`]. Disabled rows
/// (status / next-recording info) become disabled items. GUI-UNVERIFIED.
pub fn build_menu<R: Runtime>(
    app: &AppHandle<R>,
    state: &TrayState,
    lang: Lang,
) -> tauri::Result<Menu<R>> {
    let menu = Menu::new(app)?;
    for item in build_model(state, lang) {
        match item {
            TrayItem::Separator => {
                menu.append(&PredefinedMenuItem::separator(app)?)?;
            }
            TrayItem::Item {
                label,
                action,
                enabled,
            } => {
                let mi = MenuItem::with_id(app, action_id(action), &label, enabled, None::<&str>)?;
                menu.append(&mi)?;
            }
        }
    }
    Ok(menu)
}

/// Emit the [`TRAY_ACTION_EVENT`] for `action`, or perform it directly for the
/// ones the backend owns end-to-end:
///   - **show** (`OpenWindow`/`ShowOnError`) → bring the window forward;
///   - **stop** (`StopRecording`) → call the recorder engine's `stop()` directly
///     (the same path as the `stop_recording` command), so a tray "Stopp opptak"
///     works even with no window focused;
///   - **quit** → ask [`crate::window::request_quit`], and exit only if nothing
///     is being recorded (a live capture is refused once, then stopped and
///     waited for).
///
/// Everything else (start — which needs the renderer's device/settings context,
/// preflight, diagnostics) is emitted as [`TRAY_ACTION_EVENT`] for
/// the renderer to turn into the matching `invoke(...)`. This mirrors how the
/// Electron `tray.ts` mixed `app.quit()`/`win.show()` + a direct stop with
/// `webContents.send(...)` for the rest.
pub fn emit_action<R: Runtime>(app: &AppHandle<R>, action: TrayAction) {
    match action {
        // THE way back from a window hidden by a close during a recording (P3
        // «Frivilligen først»). Goes through `window::show_main` so the hide
        // notice re-arms and the un-minimise is not forgotten here.
        TrayAction::OpenWindow | TrayAction::ShowOnError => crate::window::show_main(app),
        TrayAction::StopRecording => {
            // Wire straight to the recorder command's effect — `RecorderEngine`
            // is managed state, and `stop()` is safe when nothing is running.
            app.state::<crate::recorder::engine::RecorderEngine>()
                .stop();
            // Still surface the event so the renderer can refresh its UI state.
            let _ = app.emit(TRAY_ACTION_EVENT, action_id(action));
        }
        // P3b: the same seam Cmd+Q and the app menu use. During a live capture
        // the first «Avslutt» is refused with a notification and the second one
        // (inside `QUIT_CONFIRM_WINDOW_MS`) stops the recording and WAITS for
        // the file; with nothing running this is `app.exit(0)`, exactly as
        // before. `request_quit` returning `Handled` means the app must stay
        // alive — it has already taken over.
        TrayAction::Quit => {
            if crate::window::request_quit(app) == crate::window::QuitVerdict::Proceed
                && crate::window::confirm_quit_for_plan(app)
            {
                app.exit(0);
            }
        }
        TrayAction::None => {}
        other => {
            let _ = app.emit(TRAY_ACTION_EVENT, action_id(other));
        }
    }
}

/// Handle an `on_menu_event` by id: resolve it to an action and run [`emit_action`].
pub fn handle_menu_event<R: Runtime>(app: &AppHandle<R>, menu_id: &str) {
    if let Some(action) = action_from_id(menu_id) {
        emit_action(app, action);
    }
}

// ─────────────────────────────────────────────────────────────────────────────
//   The live tray — managed state, rebuilt on every change
// ─────────────────────────────────────────────────────────────────────────────

/// The live tray: the `TrayIcon` handle plus the [`TrayState`]/[`Lang`] the
/// menu, tooltip and icon are projected from. Stored as Tauri-managed state, so
/// it lives for the whole process (which is also what keeps the tray on screen —
/// dropping the handle removes it).
pub struct TrayController<R: Runtime> {
    icon: tauri::tray::TrayIcon<R>,
    view: Mutex<TrayView>,
}

/// Everything the tray renders from. Compared before each rebuild so a
/// no-op update (the recorder emits `recording://state` on every transition,
/// several times a second while reconnecting) costs nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
struct TrayView {
    state: TrayState,
    lang: Lang,
}

impl TrayView {
    /// Take on a language: the «next recording» row carries a weekday, so it has to
    /// be written again too — it only came in with the scheduler's own event.
    fn relabel(&mut self, lang: Lang, next: Option<chrono::NaiveDateTime>) {
        self.lang = lang;
        self.state.next_recording_label = next_label(next, lang);
    }
}

fn next_label(next: Option<chrono::NaiveDateTime>, lang: Lang) -> Option<String> {
    let iso = next.map(|at| at.format("%Y-%m-%dT%H:%M:%S").to_string());
    format_next_label(iso.as_deref(), lang)
}

/// The scheduler's own idea of the next start.
fn next_start<R: Runtime>(app: &AppHandle<R>) -> Option<chrono::NaiveDateTime> {
    app.try_state::<crate::scheduler::SchedulerEngine>()
        .and_then(|s| s.next_recording())
}

impl<R: Runtime> TrayController<R> {
    /// Re-render the menu + tooltip + icon for `view`. Best-effort: a failed
    /// menu build logs and leaves the previous menu in place rather than
    /// tearing the tray down.
    fn render(&self, app: &AppHandle<R>, view: &TrayView) {
        match build_menu(app, &view.state, view.lang) {
            Ok(menu) => {
                if let Err(e) = self.icon.set_menu(Some(menu)) {
                    tracing::warn!("tray: set_menu failed: {e}");
                }
            }
            Err(e) => tracing::warn!("tray: menu build failed: {e}"),
        }
        if let Err(e) = self
            .icon
            .set_tooltip(Some(tooltip(&view.state, view.lang).as_str()))
        {
            tracing::debug!("tray: set_tooltip unavailable: {e}");
        }
        // Image and template flag in ONE call: the new image is drawn with the
        // right mode at once (a red frame drawn as a template would flash
        // white). Off macOS the templated call is the plain one.
        if let Some(image) = status_icon(app, &view.state) {
            let set = if menubar_is_template(&view.state) {
                self.icon.set_icon_templated(Some(image))
            } else {
                self.icon.set_icon(Some(image))
            };
            if let Err(e) = set {
                tracing::warn!("tray: set_icon failed: {e}");
            }
        }
    }
}

/// The tray image for `state`: the app's own window icon, with a red (recording)
/// or amber (error) dot painted into its bottom-right corner.
///
/// Dedicated tray assets were never bundled (docs/archive/NEEDS-RICHARD.md PU-2). Rather
/// than block "the icon reflects what the app is doing" on three PNGs, the badge
/// is composited at runtime from the icon's own RGBA buffer — the compositing is
/// the pure, unit-tested `sundayrec_core::tray::with_status_badge`. Idle returns
/// the untouched app icon, so the tray always ends a session looking like itself.
fn status_icon<R: Runtime>(
    app: &AppHandle<R>,
    state: &TrayState,
) -> Option<tauri::image::Image<'static>> {
    #[cfg(target_os = "macos")]
    {
        let _ = app;
        Some(menubar_glyph(state))
    }
    #[cfg(not(target_os = "macos"))]
    {
        badged_app_icon(app, state)
    }
}

/// macOS: the cross with sound waves, no background — the same weight as the
/// other menubar icons (`icons/tray/menubar.png`, stored as raw RGBA so no
/// image decoder is needed). Idle is a template (white/black by the system);
/// recording paints the whole glyph red, a problem amber.
#[cfg(target_os = "macos")]
const MENUBAR_GLYPH: &[u8] = include_bytes!("../../icons/tray/menubar.rgba");
#[cfg(target_os = "macos")]
const MENUBAR_W: u32 = 52;
#[cfg(target_os = "macos")]
const MENUBAR_H: u32 = 36;

#[cfg(target_os = "macos")]
fn menubar_glyph(state: &TrayState) -> tauri::image::Image<'static> {
    let rgba = match menubar_tint(icon_for(state)) {
        Some(rgb) => tint_glyph(MENUBAR_GLYPH, rgb),
        None => MENUBAR_GLYPH.to_vec(),
    };
    tauri::image::Image::new_owned(rgba, MENUBAR_W, MENUBAR_H)
}

/// Whether the menubar image should be a template (macOS only): idle yes,
/// recording/problem no — a template can't carry the red.
#[cfg(target_os = "macos")]
fn menubar_is_template(state: &TrayState) -> bool {
    menubar_tint(icon_for(state)).is_none()
}

/// Only macOS has template images.
#[cfg(not(target_os = "macos"))]
fn menubar_is_template(_state: &TrayState) -> bool {
    false
}

#[cfg(not(target_os = "macos"))]
fn badged_app_icon<R: Runtime>(
    app: &AppHandle<R>,
    state: &TrayState,
) -> Option<tauri::image::Image<'static>> {
    let base = app.default_window_icon()?;
    let (w, h) = (base.width(), base.height());
    // Always OWN the pixels: the borrowed `Image<'_>` is tied to the app handle,
    // and `set_icon` wants a `'static` one.
    let rgba = match badge_rgb(icon_for(state)) {
        Some(rgb) => with_status_badge(base.rgba(), w, h, rgb),
        None => base.rgba().to_vec(),
    };
    Some(tauri::image::Image::new_owned(rgba, w, h))
}

/// Mutate the tray state and re-render if anything actually changed. The single
/// write path — every source (recorder, scheduler, language) funnels through
/// here. A no-op mutation does no work.
pub fn update<R: Runtime>(app: &AppHandle<R>, mutate: impl FnOnce(&mut TrayState)) {
    let Some(ctl) = app.try_state::<TrayController<R>>() else {
        return; // tray not installed (headless / install failed)
    };
    let next = {
        let mut guard = match ctl.view.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        let before = guard.clone();
        mutate(&mut guard.state);
        if *guard == before {
            return;
        }
        guard.clone()
    };
    ctl.render(app, &next);
}

/// Switch the tray's language and relabel every row. Called from the
/// `tray_set_language` command when the renderer's language changes (the UI
/// language lives in the renderer's own settings blob, not the backend's).
pub fn set_lang<R: Runtime>(app: &AppHandle<R>, lang: Lang) {
    let Some(ctl) = app.try_state::<TrayController<R>>() else {
        return;
    };
    let next = {
        let mut guard = match ctl.view.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        if guard.lang == lang {
            return;
        }
        guard.relabel(lang, next_start(app));
        guard.clone()
    };
    ctl.render(app, &next);
}

/// Whether a `recording://state` state string means a capture is live. Anything
/// from the spawn to the graceful finalise counts — the tray must not flip back
/// to "Start opptak nå" while ffmpeg is still closing the container. Pure.
pub fn state_is_live(state: &str) -> bool {
    matches!(
        state,
        "preparing" | "recording" | "reconnecting" | "stopping"
    )
}

/// Subscribe the tray to the events the recorder and scheduler ALREADY emit.
///
/// Deliberately observational: no engine is modified and no engine call is added
/// to a capture path. `app.listen` is the least invasive seam there is — the
/// recorder's hardware-verified start/stop code has no idea the tray exists.
pub fn wire_state_sources<R: Runtime>(app: &AppHandle<R>) {
    // Recorder lifecycle. `recording://state` fires on every transition and
    // carries `RecorderStatePayload { state, … }`.
    let h = app.clone();
    app.listen(crate::recorder::engine::STATE_EVENT, move |ev| {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(ev.payload()) else {
            return;
        };
        let Some(st) = v.get("state").and_then(|s| s.as_str()) else {
            return;
        };
        let live = state_is_live(st);
        update(&h, |s| {
            s.is_recording = live;
            // A take that starts clears the previous session's error — and a
            // missed schedule, which a live take has just made old news; a
            // failed one raises the error. A clean stop leaves both as they are.
            if live {
                s.has_error = false;
                s.schedule_missed = false;
            } else if st == "failed" {
                s.has_error = true;
            }
        });
    });

    // Terminal recorder error (the reconnect budget is gone / a fatal code).
    let h = app.clone();
    app.listen(crate::recorder::engine::ERROR_EVENT, move |_| {
        update(&h, |s| {
            s.is_recording = false;
            s.has_error = true;
        });
    });

    // A scheduled recording did not happen: the sweep found one unrecorded
    // (payload: a non-empty list), or the scheduler could not start/prepare
    // one. Both used to reach only the native notification — a volunteer who
    // dismissed it, or was not there to see it, found a menu bar saying
    // «Klar».
    let h = app.clone();
    app.listen(crate::scheduler::MISSED_EVENT, move |ev| {
        let any = serde_json::from_str::<Vec<serde_json::Value>>(ev.payload())
            .map(|v| !v.is_empty())
            .unwrap_or(false);
        if any {
            update(&h, |s| s.schedule_missed = true);
        }
    });
    let h = app.clone();
    app.listen(crate::scheduler::FAILURE_EVENT, move |_| {
        update(&h, |s| s.schedule_missed = true);
    });

    // The scheduler recomputed the nearest future start (payload: a zone-less
    // local ISO string, or null when nothing is scheduled).
    let h = app.clone();
    app.listen(crate::scheduler::NEXT_EVENT, move |ev| {
        let iso = serde_json::from_str::<Option<String>>(ev.payload()).unwrap_or(None);
        let lang = current_lang(&h);
        let label = format_next_label(iso.as_deref(), lang);
        update(&h, |s| s.next_recording_label = label);
    });
    // The scheduler starts before the tray: its first event may already have gone.
    let label = next_label(next_start(app), current_lang(app));
    update(app, |s| s.next_recording_label = label);
}

/// The tray's current language (Norwegian when the tray isn't installed).
fn current_lang<R: Runtime>(app: &AppHandle<R>) -> Lang {
    app.try_state::<TrayController<R>>()
        .map(|ctl| match ctl.view.lock() {
            Ok(g) => g.lang,
            Err(p) => p.into_inner().lang,
        })
        .unwrap_or(Lang::No)
}

/// Build + install the menubar tray icon with the current [`TrayState`] menu
/// and wire its `on_menu_event` to [`handle_menu_event`]. Called once from the
/// app `setup` under the `tray` feature.
///
/// The icon image is the app's default window icon, badged for the current state
/// ([`status_icon`]); the menu *shape* is the unit-tested [`build_model`]
/// projection. The resulting [`TrayController`] is stored as managed state — that
/// is what keeps the tray alive AND what later rebuilds go through.
/// GUI-UNVERIFIED.
pub fn install<R: Runtime>(app: &AppHandle<R>, state: &TrayState, lang: Lang) -> tauri::Result<()> {
    use tauri::tray::TrayIconBuilder;

    let menu = build_menu(app, state, lang)?;
    let mut builder = TrayIconBuilder::new()
        .menu(&menu)
        .show_menu_on_left_click(true)
        .tooltip(tooltip(state, lang))
        .on_menu_event(|app, event| handle_menu_event(app, event.id.as_ref()));

    if let Some(icon) = status_icon(app, state) {
        builder = if menubar_is_template(state) {
            builder.icon_templated(icon)
        } else {
            builder.icon(icon)
        };
    }

    let icon = builder.build(app)?;
    app.manage(TrayController {
        icon,
        view: Mutex::new(TrayView {
            state: state.clone(),
            lang,
        }),
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tray_stays_recording_until_the_container_is_closed() {
        for live in ["preparing", "recording", "reconnecting", "stopping"] {
            assert!(state_is_live(live), "{live} must read as a live session");
        }
        for done in ["idle", "stopped", "failed", "something-new"] {
            assert!(!state_is_live(done), "{done} must not read as live");
        }
    }

    #[test]
    fn a_change_of_language_rewrites_the_next_recording_row() {
        let at = chrono::NaiveDate::from_ymd_opt(2027, 1, 3)
            .unwrap()
            .and_hms_opt(11, 0, 0)
            .unwrap();
        let mut view = TrayView {
            state: TrayState::default(),
            lang: Lang::No,
        };
        view.relabel(Lang::No, Some(at));
        let norwegian = view.state.next_recording_label.clone();
        view.relabel(Lang::En, Some(at));
        assert_eq!(view.lang, Lang::En);
        assert_eq!(
            view.state.next_recording_label.as_deref(),
            Some("Sun 11:00")
        );
        assert_ne!(view.state.next_recording_label, norwegian);
        view.relabel(Lang::En, None);
        assert_eq!(view.state.next_recording_label, None);
    }

    #[test]
    fn action_id_round_trips_for_every_variant() {
        for action in [
            TrayAction::ShowOnError,
            TrayAction::None,
            TrayAction::OpenWindow,
            TrayAction::StartRecording,
            TrayAction::StopRecording,
            TrayAction::OpenRecordingsFolder,
            TrayAction::RunPreflight,
            TrayAction::Quit,
        ] {
            assert_eq!(action_from_id(action_id(action)), Some(action));
        }
    }

    #[test]
    fn action_from_id_rejects_unknown() {
        assert_eq!(action_from_id("not-a-real-id"), None);
    }
}
