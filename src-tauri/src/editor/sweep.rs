//! Clearing away what an editor that was cut off left behind.

use super::*;

/// Sweep every folder the app could plausibly have left an editor temp in, on
/// startup (E6.5).
///
/// [`cleanup_temp_files`] was reachable only through the
/// `editor_cleanup_temp_files` Tauri command, and that command had ZERO callers
/// — renderer or otherwise; V1/PR3 deleted it, so THIS sweep is now the whole
/// cleanup. Before it, an export or a mastering apply that crashed left
/// its `.__editor_tmp` / `.__editor_bak` beside the recording forever, and each
/// one is the size of the recording it was editing. A 90-minute service's
/// backup is hundreds of megabytes of invisible litter on the operator's disk.
///
/// The folders are the ones the editor can actually write into: the configured
/// save folder, plus the parent directory of every recording in history (a
/// recording moved or imported from elsewhere is edited in place). De-duped and
/// canonicalised by the core before any readdir.
///
/// An export can also write where NEITHER list looks — a folder picked by hand
/// for that one export, or beside a file opened from outside the library — so
/// the folder scan is followed by the export journal (F2-4b): every render temp
/// a crashed export wrote down before ffmpeg started, reaped wherever it is,
/// and only if it still is exactly that (see `export_journal`). The folder
/// scan stays: it is what cleans up after a crash from before the journal
/// existed.
///
/// `engine` is the app's export engine. This runs in the background, and a
/// volunteer can be exporting again before it gets anywhere — into the save
/// folder, under the same deterministic temp name a crashed render left there.
/// NEITHER half deletes a file with the name of the temp the running export
/// renders into ([`RenderInFlight`](export_journal::RenderInFlight)); before
/// that guard the folder scan did, and the export failed with "export produced
/// no output file".
///
/// Best-effort: a settings or history read that fails simply narrows the sweep.
/// Returns how many files were removed.
pub async fn startup_sweep(pool: &sqlx::SqlitePool, engine: &ExportEngine) -> usize {
    startup_sweep_in(pool, engine, std::env::temp_dir()).await
}

/// [`startup_sweep`] with the temp dir named. The OS temp dir is shared with
/// every other process on the machine — the installed app, another test run —
/// so a test that sweeps the real one counts whatever preview happens to be
/// mid-render there. That made the sweep test fail at random.
pub(super) async fn startup_sweep_in(
    pool: &sqlx::SqlitePool,
    engine: &ExportEngine,
    temp_dir: std::path::PathBuf,
) -> usize {
    let mut folders: Vec<String> = Vec::new();
    if let Ok(settings) = crate::settings::load(pool).await
        && let Some(save) = settings.save_folder
    {
        folders.push(save);
    }
    if let Ok(rows) = crate::db::store::list_recordings(pool).await {
        for row in rows {
            if let Some(parent) = std::path::Path::new(&row.file_path).parent() {
                folders.push(parent.to_string_lossy().into_owned());
            }
        }
    }

    // Blocking readdir/unlink off the async runtime. The mastering-preview
    // sweep rides in the same blocking task: same lifecycle, same best-effort
    // contract, one log line.
    let in_flight = engine.render_temp.clone();
    let scanned = tokio::task::spawn_blocking(move || {
        cleanup_temp_files(&folders, &in_flight) + cleanup_preview_temp_files(&temp_dir)
    })
    .await
    .unwrap_or(0);
    let journalled =
        export_journal::sweep(pool, engine.render_temp.clone(), crate::util::now_ms()).await;
    let removed = scanned + journalled;
    if removed > 0 {
        tracing::info!(
            removed,
            "startup: swept editor temp/backup + mastering-preview leftovers"
        );
    }
    removed
}

/// Sweep the OS temp dir for what older versions left behind: the mastering-preview mp3s
/// (`sundayrec-master-preview-*.mp3`) and the playback-proxy m4a files
/// (`sundayrec-playback-proxy-*.m4a`), neither of which is written any more (the playback
/// engine, B5b/B5c, plays the recording itself) — and for the
/// staged copy of a crashed mastered export (`sundayrec-export-pcm-*.f32`, ~2 GB
/// for 90 minutes; an export that ends any other way deletes its own). The predicates stay
/// for as long as a machine can still hold files from those versions. Same discipline as
/// [`cleanup_temp_files`]: the pure predicate decides, this layer does the
/// readdir/unlink, best-effort, never panics. Returns how many were removed.
pub fn cleanup_preview_temp_files(dir: &std::path::Path) -> usize {
    use sundayrec_core::editor::is_playback_proxy_temp_name;
    use sundayrec_core::mastering::is_preview_temp_name;
    use sundayrec_core::pcm_stream::is_staged_pcm_name;
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut removed = 0usize;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if (is_preview_temp_name(&name)
            || is_playback_proxy_temp_name(&name)
            || is_staged_pcm_name(&name))
            && std::fs::remove_file(entry.path()).is_ok()
        {
            removed += 1;
        }
    }
    removed
}

/// Sweep `folders` for crashed-edit `.__editor_tmp`/`.__editor_bak` leftovers,
/// returning how many were deleted. Mirrors `cleanupEditorTempFiles`: the core
/// de-dups + the predicate decides what to unlink; this layer does the readdir/
/// unlink (best-effort, never throws). Non-existent dirs are skipped.
///
/// Except the temp an export is rendering into right now (`in_flight`), asked
/// by NAME under the lock the export claims it with: these folders are
/// canonicalised, so their paths need not be spelled like the export's.
/// How long a delivery scratch file must have been left alone before the startup sweep removes it.
const DELIVERY_TMP_MIN_AGE: std::time::Duration = std::time::Duration::from_secs(60 * 60);

pub(super) fn cleanup_temp_files(
    folders: &[String],
    in_flight: &export_journal::RenderInFlight,
) -> usize {
    use sundayrec_core::editor::{dedupe_cleanup_dirs, is_editor_temp_name};
    let dirs = dedupe_cleanup_dirs(folders, |s| {
        std::fs::canonicalize(s)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| s.to_string())
    });
    let mut removed = 0usize;
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            // A delivery scratch file is swept only when it has not been written to for
            // a while: recovery may be delivering a crashed recording right now.
            let stale_delivery_tmp = crate::recorder::concat::is_delivery_tmp_name(&name)
                && entry
                    .metadata()
                    .ok()
                    .filter(|m| m.is_file())
                    .and_then(|m| m.modified().ok())
                    .and_then(|t| t.elapsed().ok())
                    .is_some_and(|age| age >= DELIVERY_TMP_MIN_AGE);
            if !is_editor_temp_name(&name) && !stale_delivery_tmp {
                continue;
            }
            let unlinked = in_flight
                .unless_claimed_name(&name, || std::fs::remove_file(entry.path()).is_ok())
                .unwrap_or(false);
            if unlinked {
                removed += 1;
            }
        }
    }
    removed
}

/// How old a leaked `sundayrec-editor-*` temp dir must be before the sweep
/// removes it. A day is well past any live use and safely past a concurrent
/// instance of an older build still holding one open.
#[cfg(feature = "editor")]
pub(super) const STALE_TEMP_DIR_AGE: std::time::Duration =
    std::time::Duration::from_secs(24 * 60 * 60);

/// Best-effort removal of the per-call temp dirs the OLD peaks path created and
/// never deleted — one directory holding a full 8 kHz WAV per editor open, which
/// on a busy machine is gigabytes of `/tmp` nobody ever looked at. Nothing writes
/// these any more (P3 streams the decode); this clears what earlier versions left
/// behind. Only touches dirs older than [`STALE_TEMP_DIR_AGE`].
#[cfg(feature = "editor")]
pub(super) fn sweep_legacy_editor_temp_dirs_in(root: &Path, max_age: std::time::Duration) -> usize {
    use sundayrec_core::editor::is_editor_temp_dir_name;

    let now = std::time::SystemTime::now();
    let Ok(entries) = std::fs::read_dir(root) else {
        return 0;
    };
    let mut removed = 0usize;
    for entry in entries.flatten() {
        if !entry
            .file_name()
            .to_str()
            .is_some_and(is_editor_temp_dir_name)
        {
            continue;
        }
        let stale = entry
            .metadata()
            .ok()
            .filter(|m| m.is_dir())
            .and_then(|m| m.modified().ok())
            .and_then(|m| now.duration_since(m).ok())
            .is_some_and(|age| age >= max_age);
        if stale && std::fs::remove_dir_all(entry.path()).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// Run the legacy-temp sweep at most once per process — it is a `/tmp` readdir,
/// cheap but pointless to repeat on every file the user opens.
#[cfg(feature = "editor")]
pub(super) fn sweep_editor_temp_once() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        sweep_legacy_editor_temp_dirs_in(&std::env::temp_dir(), STALE_TEMP_DIR_AGE);
    });
}
