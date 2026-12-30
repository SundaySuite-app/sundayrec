//! The one export that may run at a time, and how it is cancelled.

use super::*;

/// The export engine: the ONE in-flight ffmpeg child an export owns, so
/// `editor_cancel_export` can kill a render the user gave up on (a 90-minute
/// service used to be unkillable — the button was a stub returning `true`).
///
/// A single slot rather than the mastering engine's id-keyed map because export
/// is single-flight — and, since F2-A-B, single-flight because THIS TYPE says
/// so rather than because a button was assumed to be disabled (see
/// `ExportEngine::try_begin`).
/// The mutex is recovered with `unwrap_or_else(|e| e.into_inner())` for the same
/// reason the other engines do — it guards a plain `Option` with no invariant a
/// panic could half-break, and one panicked export must not poison every later
/// export/cancel.
pub struct ExportEngine {
    /// The live render's child process; `None` when nothing is exporting. Only
    /// ever populated feature-on, but the slot compiles either way so
    /// [`cancel_export`] can answer "nothing to cancel" in the default build.
    child: std::sync::Mutex<Option<tokio::process::Child>>,
    /// "The user pressed Avbryt." Set by [`cancel_export`] whether or not a
    /// child was parked at that instant, and checked before every spawn.
    ///
    /// Killing the parked child alone LOSES a cancel: a mastered export spends
    /// real time between passes with the slot empty (the source probe, the
    /// measure/plan step, the jingle duration probes), and a cancel landing in
    /// one of those gaps killed nothing and was then forgotten — the export
    /// simply carried on and the next pass spawned as if nothing had happened.
    cancelled: std::sync::atomic::AtomicBool,
    /// Whether an export owns the engine right now. Held by an [`ExportSlot`]
    /// for the whole of [`export`], handed out by `ExportEngine::try_begin`.
    ///
    /// The single-slot design above USED to rest on "the button disables for
    /// the duration". It does not: a double-click on Eksporter got two calls
    /// through the renderer's guard (both waiting on the same memoised sound
    /// analysis), and two exports on ONE engine destroy each other. B's
    /// `reset_cancel()` clears A's cancel; B's `hold(child_b)` DROPS
    /// `Some(child_a)`, and `kill_on_drop(true)` SIGKILLs A's ffmpeg. A then
    /// reads EOF, `take()`s B's child, waits for B — and reports success on a
    /// TRUNCATED file, because `out_path.exists()` is true of a file ffmpeg
    /// never finished. B, left with `None`, reports "cancelled" although B's
    /// file is the whole one. Two lies from one race.
    ///
    /// A renderer-side guard cannot fix this: the engine is reachable from any
    /// caller of the command, and "the UI would never do that" is exactly the
    /// assumption that broke.
    // Read only by `try_begin`/`ExportSlot` (feature-on or test); the field
    // itself compiles either way so the struct has ONE shape — same reason as
    // `child` above.
    #[cfg_attr(not(feature = "editor"), allow(dead_code))]
    in_flight: std::sync::atomic::AtomicBool,
    /// The render temp the running export owns (F2-4b), claimed by
    /// [`TempRender`] for exactly as long as a file may be at that path. The
    /// startup sweep holds a clone, and never deletes the path it names.
    pub(super) render_temp: export_journal::RenderInFlight,
    /// Where the render temp is journalled (F2-4b): the app database, attached
    /// by `lib.rs` setup the moment it is open ([`attach_journal`](Self::attach_journal)).
    /// Unset, nothing is journalled and the export runs exactly as before — the
    /// state of every test that does not ask for a journal.
    // Read only by the export (feature-on) — same reason as `in_flight`.
    #[cfg_attr(not(feature = "editor"), allow(dead_code))]
    journal: std::sync::OnceLock<sqlx::SqlitePool>,
    /// The running export's journal row `(id, temp path)`, when one was
    /// written — for the export to drop once its temp is delivered or gone.
    #[cfg_attr(not(feature = "editor"), allow(dead_code))]
    journal_row: std::sync::Mutex<Option<(String, String)>>,
}

/// The token that says "this export owns the engine". Dropping it frees the
/// engine again.
///
/// RAII and not an `end()` call at the bottom of [`export`], because [`export`]
/// has around a dozen `?` early returns (a missing input, an unsupported
/// format, a cut plan that keeps nothing, every cancel check, every ffmpeg
/// failure) plus the panic path. An `end()` reachable only by falling off the
/// end would leave the engine permanently "busy" the first time an export
/// failed — turning a one-off error into an app that refuses to export until it
/// is restarted.
#[cfg(any(feature = "editor", test))]
pub struct ExportSlot<'a> {
    engine: &'a ExportEngine,
}

#[cfg(any(feature = "editor", test))]
impl Drop for ExportSlot<'_> {
    fn drop(&mut self) {
        self.engine
            .in_flight
            .store(false, std::sync::atomic::Ordering::SeqCst);
    }
}

/// The half-written render, and the promise that it does not outlive the
/// export that is writing it (F2-4).
///
/// [`export`] renders into `<stem>_redigert.__editor_tmp.<ext>` and renames it
/// onto the delivered name only after ffmpeg exits zero. Everything between
/// those two points is a file that must not survive: a cancel, the kill-timer,
/// an ffmpeg failure, a failed hardware render whose software retry also
/// failed, a rename that could not complete.
///
/// RAII, for the same reason [`ExportSlot`] is: the tail of `export()` returns
/// through `?` from half a dozen places, and a `remove_file` line at the bottom
/// would be reached by exactly none of them — which is how a truncated file
/// wearing the finished name reached a Sunday service in the first place.
/// [`delivered`](TempRender::delivered) disarms it on the ONE path where the
/// temp is no longer ours: the rename has already moved it.
///
/// It is not the only cleanup: a hard power cut runs no `Drop` anywhere, and
/// the leftover is then reaped by `startup_sweep` — which is why the temp name
/// is one `sundayrec_core::editor::is_editor_temp_name` recognises, and why the
/// export journals the path before ffmpeg starts (F2-4b): the folder scan only
/// reaches the folders the app knows about, the journal reaches the rest.
///
/// While armed it also CLAIMS the path in the engine's
/// [`RenderInFlight`](export_journal::RenderInFlight), so the startup sweep —
/// which runs in the background and can meet a fresh export of the same
/// recording at the same deterministic path — never deletes a render that is
/// still being written: not through a journal row, and not through the folder
/// scan. The claim is released only after the file is gone.
#[cfg(feature = "editor")]
pub(super) struct TempRender {
    /// `None` once the file has been delivered (renamed) — nothing to reap.
    path: Option<String>,
    /// The engine's claim on the path, released last in `Drop`.
    claim: export_journal::RenderInFlight,
}

#[cfg(feature = "editor")]
impl TempRender {
    /// Guard `path` until it is delivered or this value drops, and claim it
    /// against the startup sweep for as long.
    pub(super) fn armed(engine: &ExportEngine, path: &str) -> Self {
        let claim = engine.render_temp.clone();
        claim.claim(path);
        Self {
            path: Some(path.to_string()),
            claim,
        }
    }

    /// The render made it to its final name — stand down.
    pub(super) fn delivered(&mut self) {
        self.path = None;
    }
}

#[cfg(feature = "editor")]
impl Drop for TempRender {
    fn drop(&mut self) {
        // Best-effort, and deliberately silent about "it was not there": the
        // common case is an export that failed BEFORE ffmpeg created anything.
        if let Some(path) = self.path.take() {
            match std::fs::remove_file(&path) {
                Ok(()) => tracing::info!("export: removed the unfinished render"),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => tracing::warn!(
                    error = %e,
                    "export: could not remove the unfinished render — the startup \
                     sweep will reap it"
                ),
            }
        }
        // Last: until the file above is gone, the path is still ours.
        self.claim.release();
    }
}

impl Default for ExportEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl ExportEngine {
    /// A fresh engine with no export in flight.
    pub fn new() -> Self {
        Self {
            child: std::sync::Mutex::new(None),
            cancelled: std::sync::atomic::AtomicBool::new(false),
            in_flight: std::sync::atomic::AtomicBool::new(false),
            render_temp: export_journal::RenderInFlight::default(),
            journal: std::sync::OnceLock::new(),
            journal_row: std::sync::Mutex::new(None),
        }
    }

    /// Journal every export's render temp in `pool` from now on (F2-4b), so
    /// the startup sweep can reap one a crash left in a folder it would never
    /// scan. Called once, from `lib.rs` setup; a second call is ignored.
    pub fn attach_journal(&self, pool: sqlx::SqlitePool) {
        let _ = self.journal.set(pool);
    }

    /// Write the render temp into the journal — BEFORE ffmpeg can create it,
    /// which is the whole point: a crash after this line leaves a row that
    /// names the file. (A power cut, too, once the commit has reached the disk
    /// — the database runs `synchronous=NORMAL`; see `export_journal`.)
    /// Best-effort (see `export_journal::record`): no journal attached, or a
    /// write that fails, and the export renders anyway.
    #[cfg(feature = "editor")]
    pub(super) async fn journal_render_temp(&self, path: &str) {
        let Some(pool) = self.journal.get() else {
            return;
        };
        let row = export_journal::record(pool, path, crate::util::now_ms())
            .await
            .map(|id| (id, path.to_string()));
        *self.journal_row.lock().unwrap_or_else(|e| e.into_inner()) = row;
    }

    /// Drop the running export's journal row. Called once the export's body has
    /// returned, i.e. once its temp has been delivered (renamed) or removed
    /// (`TempRender`'s Drop).
    ///
    /// Unless the temp is somehow still THERE: `TempRender` could not remove it
    /// (a file the killed ffmpeg still holds open on Windows, a permission
    /// error). Then the row is exactly what the next launch needs to reap it,
    /// wherever the folder is — so it stays.
    #[cfg(feature = "editor")]
    pub(super) async fn forget_render_temp(&self) {
        let row = self
            .journal_row
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        let (Some(pool), Some((id, path))) = (self.journal.get(), row) else {
            return;
        };
        if tokio::fs::symlink_metadata(&path).await.is_ok() {
            tracing::warn!(
                "export: the unfinished render is still on disk — its journal row stays for \
                 the startup sweep"
            );
            return;
        }
        export_journal::forget(pool, &id).await;
    }

    /// Claim the engine for one export, or `None` when another one already has
    /// it. The claim is released when the returned [`ExportSlot`] drops.
    ///
    /// `compare_exchange` and not a load-then-store: the read and the write
    /// must be ONE step, or two calls arriving together both see `false` and
    /// both proceed — which is the very race this exists to stop.
    #[cfg(any(feature = "editor", test))]
    pub(super) fn try_begin(&self) -> Option<ExportSlot<'_>> {
        self.in_flight
            .compare_exchange(
                false,
                true,
                std::sync::atomic::Ordering::SeqCst,
                std::sync::atomic::Ordering::SeqCst,
            )
            .ok()
            .map(|_| ExportSlot { engine: self })
    }

    /// Hand the engine the live render so a cancel can reach it.
    #[cfg(feature = "editor")]
    pub(super) fn hold(&self, child: tokio::process::Child) {
        *self.child.lock().unwrap_or_else(|e| e.into_inner()) = Some(child);
    }

    /// Reclaim the live render (leaving the slot empty). `None` means someone
    /// else already took it — i.e. a cancel won the race.
    pub(super) fn take(&self) -> Option<tokio::process::Child> {
        self.child.lock().unwrap_or_else(|e| e.into_inner()).take()
    }

    /// Record that a cancel was asked for, so a pass that has not spawned yet
    /// still sees it.
    fn request_cancel(&self) {
        self.cancelled
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// Whether an export owns the engine right now (the background listen preparation does
    /// not start then).
    #[cfg_attr(not(feature = "editor"), allow(dead_code))]
    pub fn is_exporting(&self) -> bool {
        self.in_flight.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Whether a cancel is pending for the export currently in flight.
    ///
    /// Read by the editor's export passes and by the (ungated) cancel tests;
    /// `request_cancel`/`take` stay ungated because `cancel_export` compiles in
    /// both feature states.
    #[cfg(any(feature = "editor", test))]
    pub(super) fn is_cancelled(&self) -> bool {
        self.cancelled.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Clear the flag at the START of an export — the engine outlives every
    /// export (it is Tauri managed state), so a cancel of the PREVIOUS one must
    /// not abort the next. Only exports (editor-gated) and the cancel tests
    /// ever clear it, hence the gate.
    #[cfg(any(feature = "editor", test))]
    pub(super) fn reset_cancel(&self) {
        self.cancelled
            .store(false, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Abort the in-flight export. Returns whether a render was actually killed.
/// Compiles in both feature states — the slot is empty in the default build, so
/// even there this answers a calm "nothing to cancel" rather than erroring.
///
/// The flag is raised EITHER WAY. Between an export's passes the child slot is
/// legitimately empty (probe / parse / jingle-duration awaits), and a cancel
/// that only kills a parked child is silently dropped in exactly those windows;
/// [`export`] checks the flag before every spawn, so the abort survives the gap.
pub async fn cancel_export(engine: &ExportEngine) -> AppResult<bool> {
    engine.request_cancel();
    match engine.take() {
        // `kill()` on a tokio child both signals AND reaps it, so the aborted
        // ffmpeg leaves no zombie behind.
        Some(mut child) => {
            let _ = child.kill().await;
            Ok(true)
        }
        None => Ok(false),
    }
}

/// A recording is starting: end any export that is running. The two are both
/// full-file ffmpeg work on the same CPU and disk, and the recording is the
/// one that cannot be redone (audit 2026-10: the editor's guard stood only at
/// the export CLICK, so an export started earlier ran on through the start of a
/// scheduled recording). Returns whether a render was killed. Best effort — a
/// recording must start whatever this finds; the cancelled export reports
/// `cancelled` to its own caller.
pub async fn cancel_export_for_recording<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> bool {
    use tauri::Manager;
    // The background listen preparation is the same kind of work, and nobody waits for it.
    cancel_listen_prepare();
    // An open or playing listening session holds the sound card and decodes beside the
    // recording (M4R #8). It stops here, in the backend, so it holds with the window hidden.
    listen::stop_for_recording(app).await;
    let Some(engine) = app.try_state::<ExportEngine>() else {
        return false;
    };
    let killed = cancel_export(&engine).await.unwrap_or(false);
    if killed {
        tracing::warn!("a recording is starting: the running export was cancelled");
    }
    killed
}
