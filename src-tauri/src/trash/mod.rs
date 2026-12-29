//! Papirkurv — a delete you can take back.
//!
//! Until now the only delete in Historikk removed the history ROW and left the
//! file where it was: safe, but it also meant the app could not answer "get rid
//! of this recording" at all. The owner asked for a real trash, with undo.
//!
//! ## The shape
//!
//! A trashed recording's file is MOVED to `<saveFolder>/.sundayrec-trash/`,
//! renamed `<deletedAt>-<name>` so two services recorded on different Sundays
//! can share a filename without colliding. Everything the app writes beside a
//! recording — the editor sidecars, the service link, the episode cover — rides
//! along, because a restore that brings back the audio but not its cuts draft,
//! transcript and metadata is not a restore. A `manifest.json` in the trash dir
//! records where each file came from.
//!
//! ## The history row stays put
//!
//! Trashing does NOT touch the `recording` table. The row is the app's record
//! that the service was recorded at all; the trash holds the bytes. The renderer
//! hides the rows the trash names (one `trash_list` per history load; matched
//! by the row id each entry carries, by path only for entries older than that
//! field), so the row disappears from Historikk and comes back the moment the
//! file is restored — with its note, duration and cloud markers intact, none of
//! which could survive a delete-and-reinsert.
//!
//! Rows are deleted at exactly one moment: when the file is purged, and is
//! therefore genuinely gone. That is the only irreversible step in the design,
//! and it is the one behind a danger dialog.
//!
//! ## Degrading
//!
//! An entry we cannot parse is skipped rather than poisoning the list — the
//! alternative is a trash that refuses to open because of one bad record, which
//! is the worst possible failure mode for the feature whose entire job is
//! "don't lose things". An entry whose file has vanished underneath us (a user
//! tidying by hand) drops out of the listing.
//!
//! ## The four invariants of the manifest (F1-M2)
//!
//! The manifest is the app's ONLY record of where a trashed file came from. If
//! it is wrong, the bytes are still on disk but nothing can find them: not the
//! Papirkurv view, not «Angre», not the 30-day sweep. It is therefore held to
//! four rules, each of which was violated by the first implementation.
//!
//! 1. **Written atomically.** [`crate::util::write_atomic`] — scratch file,
//!    `fsync`, rename. The old `fs::write` truncated the manifest and then
//!    filled it: a power cut in that window (a church losing power mid-service
//!    is not a hypothetical) left an empty or half-written manifest, and with
//!    it a Papirkurv holding a disk's worth of recordings it could no longer
//!    name — while the disk stayed full.
//!
//! 2. **One writer at a time.** `MANIFEST_LOCK` is held across every
//!    read-modify-write. The six entry points ([`move_into_trash`], [`list`],
//!    [`restore`], [`purge`], [`purge_older_than`] and, through the last of
//!    those, `sweep::tick`) run on `spawn_blocking` threads and on the sweep's
//!    own task, so two of them could — and eventually would — read the same
//!    manifest, each add their own change, and write it back: last writer wins,
//!    the other change silently gone. A delete that says "done" and isn't is
//!    the one outcome this module may not produce.
//!
//! 3. **Journal BEFORE moving.** [`move_into_trash`] writes the entry, then
//!    moves the file. Crash in between and the manifest names a file that is
//!    not in the trash yet — [`list`] drops that entry and rewrites, and the
//!    recording is still sitting safely in the library. The other order (the
//!    original) crashed the other way: the file was in the trash directory and
//!    NOTHING pointed at it — invisible in Historikk, invisible in the
//!    Papirkurv, and never purged. Gone forever, quietly, while taking up
//!    space.
//!
//! 4. **Never overwritten when unreadable.** A `manifest.json` that exists but
//!    will not parse is renamed to `manifest.json.corrupt-<ms>` and the user is
//!    told ([`sundayrec_core::notify::code::TRASH_MANIFEST_UNREADABLE`]).
//!    Reading it as "empty" and writing a fresh one on top — what the module
//!    used to do — destroys the only clue about what was in the trash. A
//!    missing manifest still reads as an empty trash; a broken one is a
//!    different fact and now says so.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use serde::{Deserialize, Serialize};
use sundayrec_core::notify::{BackendWarning, code};
use ts_rs::TS;

use crate::db::store;
use crate::error::{AppError, AppResult};
use crate::util::lock_recover;

pub mod sweep;

/// Directory name for the trash, inside the save folder. Dot-prefixed so it
/// stays out of the way of someone browsing their recordings in Finder.
pub const TRASH_DIR: &str = ".sundayrec-trash";

/// Manifest filename inside the trash directory.
const MANIFEST: &str = "manifest.json";

/// How long a trashed recording is kept before the startup sweep removes it.
pub const AUTO_PURGE_DAYS: i64 = 30;

/// Every suffix the app appends to a recording's stem, so a trashed recording
/// takes its companions with it.
///
/// Kept in sync with the place that builds them: the editor's `Sidecar` enum
/// (`sundayrec_core::editor`). `.service.json` and the three `.cover.*` are
/// HISTORICAL — the Sunday-suite integrations and the episode-cover panels that
/// wrote them are gone, but recordings made before that still have them beside
/// them, and a companion file that stays behind when its recording is trashed
/// is a leak; so the suffixes stay on the list.
///
/// "Kept in sync" was a promise, not a mechanism — a new `Sidecar` arm that
/// nobody thought to add here does not fail to compile, it just quietly stops
/// travelling with its recording (deleted and left behind, or restored without
/// it). `sidecar_suffixes_cover_every_editor_sidecar` below now derives the
/// editor's half of this list from the enum and fails when one is missing.
pub const SIDECAR_SUFFIXES: [&str; 10] = [
    ".meta.json",
    ".cuts-draft.json",
    ".transcript.json",
    ".peaks.json",
    ".segments.json",
    ".feedback.json",
    ".service.json",
    ".cover.jpg",
    ".cover.png",
    ".cover.webp",
];

/// One file inside the trash: where it is now, and where it came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "TrashItem.ts")]
#[serde(rename_all = "camelCase")]
pub struct TrashItem {
    /// Absolute path the file had before it was trashed.
    pub original_path: String,
    /// Absolute path inside the trash directory.
    pub trashed_path: String,
}

/// One trashed recording — the media file plus the companions that moved with
/// it. The unit the Papirkurv view lists, restores and purges.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "TrashEntry.ts")]
#[serde(rename_all = "camelCase")]
pub struct TrashEntry {
    /// Stable id (UUID v7 — time-ordered, so the manifest reads chronologically).
    pub id: String,
    /// The recording's own path before deletion.
    pub original_path: String,
    /// The recording's path inside the trash.
    pub trashed_path: String,
    /// Filename shown in the list.
    pub name: String,
    /// Epoch ms. `f64` to match the `REAL` timestamps everywhere else.
    #[ts(type = "number")]
    pub deleted_at: f64,
    /// Sidecars that moved with the recording. Attached to the FIRST file of a
    /// group that shares a stem (an `.mp4` and its separate-audio `.wav`), so
    /// one set of sidecars is never claimed by two entries.
    #[serde(default)]
    pub related: Vec<TrashItem>,
    /// Size of the media file in bytes, when it could be read.
    #[ts(type = "number | null")]
    pub byte_size: Option<i64>,
    /// The history row this recording was trashed from. The row — not the path —
    /// is what the library hides, what a purge deletes and what a restore
    /// re-points: a NEW recording can reuse the exact path of a trashed take
    /// (date-only file names), and a path match would then hide it and drop its
    /// row. `None` for entries written before the field existed and for
    /// callers that only had a path; those fall back to matching `original_path`.
    #[serde(default)]
    pub recording_id: Option<String>,
}

// ── Manifest ────────────────────────────────────────────────────────────────

/// The manifest as it sits on disk. Entries are held as raw JSON so one
/// unreadable record cannot take the whole file down with it.
#[derive(Debug, Default, Serialize, Deserialize)]
struct ManifestFile {
    #[serde(default)]
    entries: Vec<serde_json::Value>,
}

/// The trash directory for a save folder.
pub fn trash_dir(save_dir: &Path) -> PathBuf {
    save_dir.join(TRASH_DIR)
}

fn manifest_path(save_dir: &Path) -> PathBuf {
    trash_dir(save_dir).join(MANIFEST)
}

/// Serialises every read-modify-write of the manifest — invariant 2 in the
/// module header.
///
/// One lock for every save folder, not one per folder: a machine has exactly
/// one save folder at a time, the operations are milliseconds of small-file
/// I/O, and a map keyed by path would be a cache to invalidate in exchange for
/// contention that does not exist.
static MANIFEST_LOCK: Mutex<()> = Mutex::new(());

/// Take `MANIFEST_LOCK`, recovering from a poisoned holder. It guards a FILE,
/// not an in-memory invariant a panic could half-break; refusing to serve the
/// Papirkurv for the rest of the session because one earlier call panicked
/// would be strictly worse than continuing.
fn manifest_guard() -> MutexGuard<'static, ()> {
    lock_recover(&MANIFEST_LOCK)
}

/// Why a manifest that EXISTS could not be turned into entries.
///
/// Kept apart from "there is no manifest" on purpose: the two used to be the
/// same answer (an empty `Vec`), and that is what made it possible to write a
/// fresh manifest straight over a broken one.
#[derive(Debug)]
enum Unreadable {
    /// The file is there but would not come off the disk.
    Io(std::io::Error),
    /// The bytes are there but are not a manifest.
    Json(serde_json::Error),
}

impl std::fmt::Display for Unreadable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "{e}"),
            Self::Json(e) => write!(f, "{e}"),
        }
    }
}

/// Parse the manifest, distinguishing "there is none" from "there is one and it
/// is broken".
///
/// `Ok(vec![])` — no manifest file: an empty trash, the normal state of a fresh
/// install. `Err` — the file is there and is not usable. An individual ENTRY
/// that will not parse is still skipped rather than failing the whole read;
/// that is the degrading rule in the module header and it is unchanged.
fn parse_manifest(save_dir: &Path) -> Result<Vec<TrashEntry>, Unreadable> {
    let raw = match std::fs::read_to_string(manifest_path(save_dir)) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(Unreadable::Io(e)),
    };
    let file: ManifestFile = serde_json::from_str(&raw).map_err(Unreadable::Json)?;
    let total = file.entries.len();
    let parsed: Vec<TrashEntry> = file
        .entries
        .into_iter()
        .filter_map(|v| serde_json::from_value::<TrashEntry>(v).ok())
        .filter(|e| entry_is_confined(save_dir, e))
        .collect();
    if parsed.len() != total {
        tracing::warn!(
            "trash: skipped {} unreadable or out-of-bounds manifest entr(y/ies)",
            total - parsed.len()
        );
    }
    Ok(parsed)
}

/// Whether two paths are the same place, spelled possibly in different case
/// (Windows and the default macOS volume do not tell `A` from `a`).
fn same_place(a: &Path, b: &Path) -> bool {
    if cfg!(any(windows, target_os = "macos")) {
        a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
    } else {
        a == b
    }
}

/// A path that names a place without any `..` or `.` detour.
fn is_plain_absolute(p: &Path) -> bool {
    use std::path::Component;
    p.is_absolute()
        && p.components()
            .all(|c| !matches!(c, Component::ParentDir | Component::CurDir))
}

/// Does a manifest entry stay inside what the trash owns?
///
/// The manifest is a plain file in the save folder, which can sit on a share
/// or a synced drive — whoever can write it can name any path in it, and the
/// twelve-hourly sweep deletes `trashed_path` with no click. So every
/// trashed path must be a direct child of THIS trash directory (and not the
/// manifest itself), and the originals must be plain absolute
/// paths — a sidecar's original sits beside the recording's, as
/// `sidecars_of` finds them. The recording's own original may live outside the
/// save folder (a file from before the folder was changed), so it is not
/// pinned there; restore never overwrites, and an original inside the trash is
/// refused.
fn entry_is_confined(save_dir: &Path, entry: &TrashEntry) -> bool {
    let dir = trash_dir(save_dir);
    let in_trash = |p: &str| -> bool {
        let p = Path::new(p);
        // Never the manifest itself (or its quarantined `.corrupt-*` twin).
        let not_bookkeeping = p
            .file_name()
            .is_some_and(|n| !n.to_string_lossy().to_lowercase().starts_with(MANIFEST));
        is_plain_absolute(p) && not_bookkeeping && p.parent().is_some_and(|d| same_place(d, &dir))
    };
    let origin = Path::new(&entry.original_path);
    let origin_ok = |p: &Path| is_plain_absolute(p) && !p.starts_with(&dir);
    if !origin_ok(origin) || !in_trash(&entry.trashed_path) {
        return false;
    }
    entry.related.iter().all(|r| {
        let o = Path::new(&r.original_path);
        origin_ok(o)
            && in_trash(&r.trashed_path)
            && match (o.parent(), origin.parent()) {
                (Some(a), Some(b)) => same_place(a, b),
                _ => false,
            }
    })
}

/// Move an unreadable manifest aside and describe what happened.
///
/// The rename is the whole point (invariant 4): those bytes are the only record
/// of what was in the trash, they are readable by a human in a text editor, and
/// the next write would otherwise land on top of them. `make_unique_path` so a
/// second failure in the same millisecond does not overwrite the first one's
/// evidence either.
///
/// Best-effort by design — a manifest we cannot even rename is still worth
/// telling the user about, and the returned warning says so either way.
fn quarantine_unreadable(save_dir: &Path, now_ms: i64, why: &str) -> BackendWarning {
    let from = manifest_path(save_dir);
    let want = trash_dir(save_dir).join(format!("{MANIFEST}.corrupt-{now_ms}"));
    let to = PathBuf::from(sundayrec_core::filename::make_unique_path(
        &want.to_string_lossy(),
        |p| Path::new(p).exists(),
    ));
    let moved = std::fs::rename(&from, &to).is_ok();
    let name = to
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| MANIFEST.to_string());

    if moved {
        tracing::warn!("trash: manifest unreadable ({why}); moved aside as {name}");
    } else {
        tracing::warn!("trash: manifest unreadable ({why}) and could not be moved aside");
    }

    BackendWarning::warn(code::TRASH_MANIFEST_UNREADABLE)
        .msg(
            "Papirkurvens innhold kunne ikke leses. Filene ligger der fortsatt, \
             men appen vet ikke lenger hvor de kom fra.",
        )
        .param("file", name)
        .param("reason", why.to_string())
}

/// Read the manifest. A missing file reads as an empty trash; a file that is
/// there but broken is moved aside and the user is told — see the module
/// header. An entry that will not parse is dropped.
pub fn read_manifest(save_dir: &Path) -> Vec<TrashEntry> {
    let _guard = manifest_guard();
    read_manifest_locked(save_dir)
}

/// [`read_manifest`] for a caller that already holds `MANIFEST_LOCK`.
/// `std::sync::Mutex` is not reentrant, so an operation takes the guard once at
/// the top and uses these `_locked` halves throughout.
fn read_manifest_locked(save_dir: &Path) -> Vec<TrashEntry> {
    match parse_manifest(save_dir) {
        Ok(entries) => entries,
        Err(why) => {
            let w = quarantine_unreadable(save_dir, store::now_ms() as i64, &why.to_string());
            crate::notify::warn_detached(w);
            Vec::new()
        }
    }
}

/// Write the manifest, creating the trash directory if needed. Atomic — see
/// invariant 1 in the module header.
#[cfg(test)]
pub fn write_manifest(save_dir: &Path, entries: &[TrashEntry]) -> AppResult<()> {
    let _guard = manifest_guard();
    write_manifest_locked(save_dir, entries)
}

/// [`write_manifest`] for a caller that already holds `MANIFEST_LOCK`.
fn write_manifest_locked(save_dir: &Path, entries: &[TrashEntry]) -> AppResult<()> {
    let dir = trash_dir(save_dir);
    std::fs::create_dir_all(&dir)?;
    // F2-W6: a leading `.` hides this on macOS for free; Windows needs the
    // real attribute or the Papirkurv sits in plain sight in Explorer, ready
    // to be mistaken for stray junk.
    crate::util::hide_dir_on_windows(&dir);
    let file = ManifestFile {
        entries: entries
            .iter()
            .map(|e| serde_json::to_value(e).unwrap_or(serde_json::Value::Null))
            .collect(),
    };
    let body = serde_json::to_string_pretty(&file)?;
    crate::util::write_atomic(&manifest_path(save_dir), body.as_bytes())?;
    Ok(())
}

// ── Moving files ────────────────────────────────────────────────────────────

/// Move one file, falling back to copy-then-delete when `rename` refuses.
///
/// `rename` cannot cross a filesystem boundary, and a save folder on an
/// external drive with the trash beside it is the normal case — but a save
/// folder that is itself a mount point is not, so the fallback exists and is
/// tested rather than assumed unreachable. The copy is verified by the copy
/// call itself; the source is only unlinked once it has landed.
pub fn move_file(from: &Path, to: &Path) -> std::io::Result<()> {
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent)?;
    }
    match std::fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(_) => copy_then_delete(from, to),
    }
}

/// The cross-volume half of [`move_file`], split out so it can be tested on its
/// own (a same-volume `rename` in a temp dir would never reach it).
///
/// ## F2-5: a copy that lands but cannot unlink its source
///
/// [`move_into_trash`] journals the entry BEFORE this runs (invariant 3), on
/// the promise that a failed move leaves no bytes sitting at `trashed_path` —
/// that is what lets [`list`] heal a half-finished move by dropping the entry.
/// A source Windows still holds a handle on breaks that promise on its own:
/// the copy succeeds, and only the unlink refuses. Left alone, that strands a
/// real file at `trashed_path` — `list()` keeps the entry (it exists!), the
/// history row is hidden as trashed, and the ORIGINAL is still sitting where
/// it was, invisible to both. So: an unlink failure undoes the copy before
/// returning the error, which puts the entry back in the shape `list()`
/// already knows how to heal — a `trashed_path` that names nothing.
pub fn copy_then_delete(from: &Path, to: &Path) -> std::io::Result<()> {
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if let Err(e) = std::fs::copy(from, to) {
        // A copy that stopped halfway (the trash volume filled up) leaves a file
        // at `to`, and [`list`] would take it for the recording. `to` is always a
        // name nothing else had, so removing it can only remove our own half.
        let _ = std::fs::remove_file(to);
        return Err(e);
    }
    if let Err(e) = std::fs::remove_file(from) {
        // The copy landed but the source would not let go. Remove the copy
        // rather than leave two live copies (one the caller thinks moved, one
        // that never left) — best-effort, since a `to` that also refuses to
        // unlink is the original problem restated, not a new one to surface.
        let _ = std::fs::remove_file(to);
        return Err(e);
    }
    Ok(())
}

/// `(dir, stem)` for a media path, or `None` when the path has neither.
fn dir_stem(path: &Path) -> Option<(PathBuf, String)> {
    let dir = path.parent()?.to_path_buf();
    let stem = path.file_stem()?.to_string_lossy().into_owned();
    Some((dir, stem))
}

/// Every companion file that exists beside `media`.
pub fn sidecars_of(media: &Path) -> Vec<PathBuf> {
    let Some((dir, stem)) = dir_stem(media) else {
        return Vec::new();
    };
    SIDECAR_SUFFIXES
        .iter()
        .map(|suffix| dir.join(format!("{stem}{suffix}")))
        .filter(|p| p.is_file())
        .collect()
}

/// A free path inside `dir` for a file called `name`, prefixed with the
/// deletion stamp so same-named recordings from different weeks coexist.
fn trash_target(dir: &Path, stamp: i64, name: &str) -> PathBuf {
    let want = dir.join(format!("{stamp}-{name}"));
    PathBuf::from(sundayrec_core::filename::make_unique_path(
        &want.to_string_lossy(),
        |p| Path::new(p).exists(),
    ))
}

/// Move recordings (and their companions) into the trash.
///
/// Paths that do not exist are skipped rather than failing the call: Historikk
/// can hold a row whose file a user already removed by hand, and refusing to
/// tidy that row would leave them no way to get rid of it.
///
/// ## The order (invariant 3)
///
/// Per recording: build the entry, WRITE THE MANIFEST, then move the file. The
/// window between the two is now the harmless one — a manifest entry whose
/// `trashed_path` does not exist is dropped by [`list`] on the next open, and
/// the recording never left the library. Reversed (the original order), the
/// same crash left a file sitting in the trash directory that nothing pointed
/// at: gone from Historikk, absent from the Papirkurv, and skipped by the
/// 30-day sweep, which only ever looks at manifest entries.
///
/// A move that FAILS is left in the manifest on purpose rather than rolled
/// back. [`move_file`]'s cross-volume fallback can copy the bytes and then fail
/// to unlink the source, and in that case the entry is TRUE — the file really
/// is in the trash. Letting [`list`] decide from what is on disk is the one
/// rule that is right in both cases.
///
/// The whole loop runs under `MANIFEST_LOCK`: the manifest is read once and
/// carried in memory, so a call with N recordings costs one read and N writes,
/// not N reads of a file that is growing under it.
#[cfg(test)]
pub fn move_into_trash(save_dir: &Path, paths: &[String]) -> AppResult<Vec<TrashEntry>> {
    let items: Vec<(Option<String>, String)> = paths.iter().map(|p| (None, p.clone())).collect();
    move_items_into_trash(save_dir, &items)
}

/// Like [`move_into_trash`], for recordings the caller knows by history row:
/// each `(row id, file path)` pair is journalled WITH its id, so the library,
/// purge and restore all follow the row rather than the path.
///
/// No save-folder check on purpose: the callers only pass paths that a history
/// row names (never a path from the webview), and a recording from a previous
/// save folder must stay deletable after the folder was changed — it goes into
/// the current folder's trash.
pub fn move_rows_into_trash(
    save_dir: &Path,
    rows: &[(String, String)],
) -> AppResult<Vec<TrashEntry>> {
    let items: Vec<(Option<String>, String)> = rows
        .iter()
        .map(|(id, path)| (Some(id.clone()), path.clone()))
        .collect();
    move_items_into_trash(save_dir, &items)
}

fn move_items_into_trash(
    save_dir: &Path,
    items: &[(Option<String>, String)],
) -> AppResult<Vec<TrashEntry>> {
    let _guard = manifest_guard();
    let dir = trash_dir(save_dir);
    std::fs::create_dir_all(&dir)?;
    // F2-W6 — see the identical call in `write_manifest_locked`. Cheap and
    // idempotent, so calling it again here (this create can run before that
    // one does) costs nothing.
    crate::util::hide_dir_on_windows(&dir);

    let stamp_ms = store::now_ms();
    let stamp = stamp_ms as i64;
    let mut claimed: Vec<PathBuf> = Vec::new();
    let mut created: Vec<TrashEntry> = Vec::new();
    let mut manifest = read_manifest_locked(save_dir);

    for (recording_id, raw) in items {
        let media = PathBuf::from(raw);
        if !media.is_file() {
            continue;
        }
        let name = media
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| raw.clone());

        // Where each sidecar will go. Sidecars are shared by every file with the
        // same stem (a video and its separate-audio sibling), so the first entry
        // of such a group takes them and the second gets none — never the same
        // file twice.
        let mut related: Vec<TrashItem> = Vec::new();
        for side in sidecars_of(&media) {
            if claimed.contains(&side) {
                continue;
            }
            // Guard, don't unwrap: a sidecar path without a final component
            // cannot be named in the trash. Unreachable through today's
            // `sidecars_of` (it always joins `stem+suffix`), but this loop runs
            // inside a user-triggered delete — a panic here would abort the
            // whole command over a cache file.
            let Some(side_name) = side.file_name().map(|n| n.to_string_lossy().into_owned()) else {
                tracing::warn!("trash: skipping unnameable sidecar {}", side.display());
                continue;
            };
            related.push(TrashItem {
                original_path: side.to_string_lossy().into_owned(),
                trashed_path: trash_target(&dir, stamp, &side_name)
                    .to_string_lossy()
                    .into_owned(),
            });
        }

        let byte_size = std::fs::metadata(&media).ok().map(|m| m.len() as i64);
        let target = trash_target(&dir, stamp, &name);
        let mut entry = TrashEntry {
            id: store::new_id(),
            original_path: media.to_string_lossy().into_owned(),
            trashed_path: target.to_string_lossy().into_owned(),
            name,
            deleted_at: stamp_ms,
            related,
            byte_size,
            recording_id: recording_id.clone(),
        };

        // Journal FIRST, move SECOND — see the doc comment above.
        manifest.push(entry.clone());
        write_manifest_locked(save_dir, &manifest)?;

        // The RECORDING before its sidecars. If it will not move (a player on
        // Windows still has it open) nothing else has been touched: the cuts and
        // the notes stay beside the recording the person still has. They used to
        // go first, and were then stranded in the trash with no entry.
        if let Err(e) = move_file(&media, &target) {
            manifest.pop();
            // Best-effort: a stale entry names a file that is not there, which
            // [`list`] drops anyway (invariant 3).
            if let Err(w) = write_manifest_locked(save_dir, &manifest) {
                tracing::warn!("trash: could not take back the entry of a failed move: {w}");
            }
            return Err(AppError::Io(e));
        }
        claimed.push(media.clone());

        let planned = entry.related.len();
        entry.related.retain(|item| {
            let side = PathBuf::from(&item.original_path);
            match move_file(&side, Path::new(&item.trashed_path)) {
                Ok(()) => {
                    claimed.push(side);
                    true
                }
                // A sidecar we cannot move is a cache or a note, never the
                // recording — say so in the log and keep the recording's move.
                Err(e) => {
                    tracing::warn!("trash: leaving {} behind: {e}", side.display());
                    false
                }
            }
        });
        if entry.related.len() != planned {
            if let Some(last) = manifest.last_mut() {
                *last = entry.clone();
            }
            write_manifest_locked(save_dir, &manifest)?;
        }
        created.push(entry);
    }

    Ok(created)
}

/// Everything currently in the trash, newest first. Entries whose file is gone
/// (removed by hand) are dropped from the listing AND from the manifest — the
/// list must describe what is actually recoverable.
///
/// This is also where invariant 3 heals itself: an entry [`move_into_trash`]
/// journalled for a move that never completed names a `trashed_path` that does
/// not exist, so it leaves here, exactly like a file someone deleted by hand.
///
/// It WRITES, so it takes the lock like every other read-modify-write — a prune
/// racing a delete is how a just-trashed recording disappears from the manifest
/// a moment after it arrived.
pub fn list(save_dir: &Path) -> Vec<TrashEntry> {
    let _guard = manifest_guard();
    let entries = read_manifest_locked(save_dir);
    let live: Vec<TrashEntry> = entries
        .iter()
        .filter(|e| Path::new(&e.trashed_path).exists())
        .cloned()
        .collect();
    if live.len() != entries.len() {
        let _ = write_manifest_locked(save_dir, &live);
    }
    let mut out = live;
    out.sort_by(|a, b| b.deleted_at.total_cmp(&a.deleted_at));
    out
}

/// Where a companion file goes back to. Normally where it came from; but when the
/// recording had to land under another name (a new recording has taken the old
/// one), it follows the recording. Left on the old name, a cuts draft would open
/// on somebody else's recording.
fn companion_target(original: &str, landed: &str, companion: &str) -> String {
    let moved = || {
        let (_, old_stem) = dir_stem(Path::new(original))?;
        let (dir, new_stem) = dir_stem(Path::new(landed))?;
        let name = Path::new(companion).file_name()?.to_str()?;
        let suffix = name.strip_prefix(&old_stem)?;
        Some(
            dir.join(format!("{new_stem}{suffix}"))
                .to_string_lossy()
                .into_owned(),
        )
    };
    if original == landed {
        return companion.to_string();
    }
    moved().unwrap_or_else(|| companion.to_string())
}

/// Every folder whose trash may hold something: the save folder in use, then each
/// folder a known recording was saved in. A trash lives in the save folder of its
/// day, so after a change of folder the old one was forgotten: its deleted
/// recordings came back in the library as rows without a file, could not be put
/// back, and were never cleared away. `recording_files` are the history's own
/// paths — a trashed recording keeps its row, so its folder is always among them.
pub fn trash_homes(save_dir: &Path, recording_files: &[String]) -> Vec<PathBuf> {
    let mut homes = vec![save_dir.to_path_buf()];
    for file in recording_files {
        let Some(dir) = Path::new(file).parent().filter(|d| is_plain_absolute(d)) else {
            continue;
        };
        if !homes.iter().any(|h| same_place(h, dir)) {
            homes.push(dir.to_path_buf());
        }
    }
    let mut first = true;
    homes.retain(|h| std::mem::take(&mut first) || trash_dir(h).is_dir());
    homes
}

/// [`list`] over every home, newest first.
pub fn list_all(homes: &[PathBuf]) -> Vec<TrashEntry> {
    let mut out: Vec<TrashEntry> = homes.iter().flat_map(|h| list(h)).collect();
    out.sort_by(|a, b| b.deleted_at.total_cmp(&a.deleted_at));
    out
}

/// [`restore`] from whichever home holds the entry.
pub fn restore_from(homes: &[PathBuf], id: &str) -> AppResult<TrashEntry> {
    for home in homes {
        match restore(home, id) {
            Err(AppError::NotFound { .. }) => {}
            other => return other,
        }
    }
    Err(AppError::NotFound {
        entity: "trash entry",
        id: id.to_string(),
    })
}

/// [`purge`] in every home. What was destroyed is always returned, with the first
/// failure beside it: the history rows of the destroyed ones must go either way.
pub fn purge_all(homes: &[PathBuf], ids: &[String]) -> (Vec<TrashEntry>, Option<AppError>) {
    let mut doomed = Vec::new();
    let mut failed = None;
    for home in homes {
        match purge(home, ids) {
            Ok(d) => doomed.extend(d),
            Err(e) => {
                tracing::warn!("trash: could not purge in {}: {e}", home.display());
                failed.get_or_insert(e);
            }
        }
    }
    (doomed, failed)
}

/// Restore one entry to where it came from.
///
/// A path that is occupied again — the operator re-recorded over the same
/// filename while the old take sat in the trash — gets the app's usual `_2`
/// treatment rather than overwriting the newer file.
///
/// Under `MANIFEST_LOCK` for the whole restore, file moves included: a sweep
/// tick that read the manifest between the move and the rewrite would purge an
/// entry whose bytes had already left the trash directory.
pub fn restore(save_dir: &Path, id: &str) -> AppResult<TrashEntry> {
    let _guard = manifest_guard();
    let mut entries = read_manifest_locked(save_dir);
    let idx = entries
        .iter()
        .position(|e| e.id == id)
        .ok_or_else(|| AppError::NotFound {
            entity: "trash entry",
            id: id.to_string(),
        })?;
    let entry = entries.remove(idx);

    let restore_one = |item_from: &str, item_to: &str| -> std::io::Result<String> {
        let to = sundayrec_core::filename::make_unique_path(item_to, |p| Path::new(p).exists());
        move_file(Path::new(item_from), Path::new(&to))?;
        Ok(to)
    };

    // The recording first: if it cannot come back, nothing else should move,
    // and the entry stays in the trash rather than being half-emptied.
    let landed = restore_one(&entry.trashed_path, &entry.original_path).map_err(AppError::Io)?;
    for item in &entry.related {
        if let Err(e) = restore_one(
            &item.trashed_path,
            &companion_target(&entry.original_path, &landed, &item.original_path),
        ) {
            tracing::warn!("trash: could not restore {}: {e}", item.original_path);
        }
    }

    write_manifest_locked(save_dir, &entries)?;
    Ok(TrashEntry {
        original_path: landed,
        ..entry
    })
}

/// Permanently delete entries. An empty `ids` means all of them («Tøm
/// papirkurven»). Returns the entries that were removed so the caller can drop
/// their history rows — the one moment a recording stops existing.
pub fn purge(save_dir: &Path, ids: &[String]) -> AppResult<Vec<TrashEntry>> {
    let _guard = manifest_guard();
    let entries = read_manifest_locked(save_dir);
    let all = ids.is_empty();
    let (targeted, mut kept): (Vec<TrashEntry>, Vec<TrashEntry>) = entries
        .into_iter()
        .partition(|e| all || ids.contains(&e.id));
    let doomed = destroy_entries(targeted, &mut kept);
    write_manifest_locked(save_dir, &kept)?;
    Ok(doomed)
}

/// Permanently delete entries older than `days`. `days <= 0` disables the sweep
/// (nothing is ever purged by age), matching how `autoDeleteDays` behaves.
///
/// This is the whole manifest footprint of `sweep::tick`, which is why the
/// twelve-hourly tick needs no lock of its own: taking `MANIFEST_LOCK` here
/// is what keeps a sweep from landing between a delete's journal write and its
/// file move.
#[cfg(test)]
pub fn purge_older_than(save_dir: &Path, days: i64, now_ms: f64) -> AppResult<Vec<TrashEntry>> {
    if days <= 0 {
        return Ok(Vec::new());
    }
    let _guard = manifest_guard();
    purge_older_than_locked(save_dir, days, now_ms)
}

/// [`purge_older_than`] for a caller that already holds `MANIFEST_LOCK`.
fn purge_older_than_locked(save_dir: &Path, days: i64, now_ms: f64) -> AppResult<Vec<TrashEntry>> {
    let cutoff = now_ms - (days as f64) * 24.0 * 60.0 * 60.0 * 1000.0;
    let entries = read_manifest_locked(save_dir);
    let (targeted, mut kept): (Vec<TrashEntry>, Vec<TrashEntry>) =
        entries.into_iter().partition(|e| e.deleted_at < cutoff);
    if targeted.is_empty() {
        return Ok(Vec::new());
    }
    let doomed = destroy_entries(targeted, &mut kept);
    write_manifest_locked(save_dir, &kept)?;
    Ok(doomed)
}

// ── The clock the sweep trusts ──────────────────────────────────────────────

/// Where the sweep remembers when it last ran, beside the manifest. A file in
/// the trash folder rather than a database row: it belongs to THIS save
/// folder's trash (a different folder has its own entries and its own history),
/// and it needs no migration.
const SWEEP_STATE: &str = "sweep-state.json";

/// The longest gap between two sweeps that is believed to be time that really
/// passed. A machine used on Sundays only is 7 days between launches; a gap
/// beyond this is as likely a clock set forward as a long rest, and the part
/// beyond it is not counted ([`sweep_clock`]).
const MAX_BELIEVED_GAP_MS: f64 = 8.0 * 24.0 * 60.0 * 60.0 * 1000.0;

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SweepState {
    /// Wall clock (epoch ms) at the end of the last sweep.
    last_run_ms: f64,
}

/// What the wall clock says about the time since the last sweep.
#[derive(Debug, Clone, Copy, PartialEq)]
enum SweepClock {
    /// The gap is plausible: age entries by the wall clock.
    Trusted,
    /// No earlier sweep to compare with (the first one after an upgrade, or a
    /// fresh trash). Nothing is purged this time; the next sweep has a baseline.
    NoBaseline,
    /// The clock is earlier than at the last sweep. Entries that carry a
    /// `deleted_at` from the future are pulled back to now; nothing is purged.
    Backwards,
    /// The clock is further ahead than a plausible gap. Every entry is made
    /// younger by `excess_ms` (the part of the gap that is not believed), and
    /// nothing is purged this time.
    Jumped { excess_ms: f64 },
}

fn sweep_clock(last_run_ms: Option<f64>, now_ms: f64) -> SweepClock {
    let Some(last) = last_run_ms.filter(|l| l.is_finite()) else {
        return SweepClock::NoBaseline;
    };
    if !now_ms.is_finite() || now_ms < last {
        return SweepClock::Backwards;
    }
    let gap = now_ms - last;
    if gap > MAX_BELIEVED_GAP_MS {
        SweepClock::Jumped {
            excess_ms: gap - MAX_BELIEVED_GAP_MS,
        }
    } else {
        SweepClock::Trusted
    }
}

fn read_sweep_state(save_dir: &Path) -> Option<f64> {
    let bytes = std::fs::read(trash_dir(save_dir).join(SWEEP_STATE)).ok()?;
    serde_json::from_slice::<SweepState>(&bytes)
        .ok()
        .map(|s| s.last_run_ms)
}

/// Returns whether the state is now on disk.
fn write_sweep_state(save_dir: &Path, now_ms: f64) -> bool {
    let body = serde_json::to_string(&SweepState {
        last_run_ms: now_ms,
    })
    .unwrap_or_default();
    if let Err(e) =
        crate::util::write_atomic(&trash_dir(save_dir).join(SWEEP_STATE), body.as_bytes())
    {
        // Not fatal: the next sweep sees an older baseline, which only makes it
        // more careful.
        tracing::warn!("trash: could not remember when the sweep ran: {e}");
        return false;
    }
    true
}

/// The earliest wall clock the app can have been built under. A clock before
/// it (a dead CMOS battery resets to 2000 or 1970) is wrong.
const CLOCK_FLOOR_MS: f64 = 1_793_491_200_000.0; // 2026-11-01T00:00:00Z
/// And one this far out is not a believable "now" either (2100-01-01).
const CLOCK_CEILING_MS: f64 = 4_102_444_800_000.0;

/// The sweep's last tick in THIS process, per save folder: the baseline that
/// survives a state file that cannot be written (E2). Lost on exit, which is
/// why the first tick of a process falls back to [`clock_looks_sane_without_state`].
static LAST_RUN_IN_PROCESS: Mutex<Vec<(PathBuf, f64)>> = Mutex::new(Vec::new());

fn remembered_run(save_dir: &Path) -> Option<f64> {
    lock_recover(&LAST_RUN_IN_PROCESS)
        .iter()
        .find(|(p, _)| p == save_dir)
        .map(|(_, t)| *t)
}

fn remember_run(save_dir: &Path, now_ms: f64) {
    if !now_ms.is_finite() {
        return;
    }
    let mut all = lock_recover(&LAST_RUN_IN_PROCESS);
    match all.iter_mut().find(|(p, _)| p == save_dir) {
        Some(slot) => slot.1 = now_ms,
        None => all.push((save_dir.to_path_buf(), now_ms)),
    }
}

/// With no readable or writable baseline, the purge may go ahead only when the
/// clock passes every check that needs no file: it is inside the believable
/// range, and no trashed entry is dated later than now (a clock that is behind
/// the app's own records is wrong). A forward jump this cannot see is the
/// accepted cost: it is bounded to the first tick of one launch, because every
/// later tick has the in-process baseline.
fn clock_looks_sane_without_state(save_dir: &Path, now_ms: f64) -> bool {
    if !now_ms.is_finite() || !(CLOCK_FLOOR_MS..CLOCK_CEILING_MS).contains(&now_ms) {
        return false;
    }
    read_manifest_locked(save_dir)
        .iter()
        .all(|e| e.deleted_at <= now_ms)
}

/// The 30-day sweep, with a check that the wall clock can be believed.
///
/// `purge_older_than` trusts `now_ms - deleted_at`. A clock set a year ahead (a
/// dead CMOS battery corrected the other way, a VM resumed, a hand-set date)
/// makes every recording in the Papirkurv look a year old, and the next tick
/// destroys files that were deleted yesterday. So the sweep remembers when it
/// last ran, and when the clock has gone backwards, or forward by more than
/// [`MAX_BELIEVED_GAP_MS`], it purges NOTHING that time and re-ages the entries
/// ([`SweepClock`]) so the jump does not count towards their 30 days. A skipped
/// sweep costs a day of disk; a wrong one costs a recording. Returns what was
/// purged, like `purge_older_than`.
pub fn purge_older_than_guarded(
    save_dir: &Path,
    days: i64,
    now_ms: f64,
) -> AppResult<Vec<TrashEntry>> {
    if days <= 0 {
        return Ok(Vec::new());
    }
    let _guard = manifest_guard();
    if !trash_dir(save_dir).is_dir() {
        return Ok(Vec::new()); // nothing has ever been trashed here
    }
    // Can this folder remember anything? Probe before deciding (E2): re-write
    // what is already there (or, with no readable state, the baseline itself,
    // which is harmless: that tick purges nothing anyway). A volume that refuses
    // the atomic rename, a read-only folder, a full disk or an unreplaceable
    // corrupt file fails here, and the purge must not then wait for a baseline
    // that can never be written.
    let from_file = read_sweep_state(save_dir);
    let persisted = write_sweep_state(save_dir, from_file.unwrap_or(now_ms));
    let from_memory = remembered_run(save_dir);
    let verdict = if persisted {
        sweep_clock(from_file, now_ms)
    } else {
        // The file is not to be believed (it is stale by construction). Use
        // this process's own memory of the last tick; with none (the first
        // tick since launch), only the checks that need no file.
        match from_memory {
            Some(last) => sweep_clock(Some(last), now_ms),
            None if clock_looks_sane_without_state(save_dir, now_ms) => SweepClock::Trusted,
            None => SweepClock::Backwards,
        }
    };
    let doomed = match verdict {
        SweepClock::Trusted => purge_older_than_locked(save_dir, days, now_ms)?,
        SweepClock::NoBaseline => Vec::new(),
        SweepClock::Backwards | SweepClock::Jumped { .. } => {
            let excess = match verdict {
                SweepClock::Jumped { excess_ms } => excess_ms,
                _ => 0.0,
            };
            tracing::warn!(
                ?verdict,
                "trash: the clock jumped — skipping the purge this time"
            );
            let mut entries = read_manifest_locked(save_dir);
            let mut changed = false;
            for e in &mut entries {
                // Never later than now, so an entry cannot sit in the future for ever.
                let rebased = (e.deleted_at + excess).min(now_ms);
                if rebased != e.deleted_at {
                    e.deleted_at = rebased;
                    changed = true;
                }
            }
            if changed {
                write_manifest_locked(save_dir, &entries)?;
            }
            Vec::new()
        }
    };
    remember_run(save_dir, now_ms);
    write_sweep_state(save_dir, now_ms);
    Ok(doomed)
}

/// Delete the files of `targeted`; the entries that are really gone are
/// returned, and any whose files could NOT be removed are pushed back onto
/// `kept` so the manifest still points at them (a Windows handle held by a
/// player or an indexer would otherwise leave an orphan in `.sundayrec-trash`
/// that nothing — not the list, not the 30-day sweep — ever finds again).
fn destroy_entries(targeted: Vec<TrashEntry>, kept: &mut Vec<TrashEntry>) -> Vec<TrashEntry> {
    let mut doomed = Vec::new();
    for entry in targeted {
        if remove_files_of(&entry) {
            doomed.push(entry);
        } else {
            kept.push(entry);
        }
    }
    doomed
}

/// Remove an entry's files; `true` when every one is gone (already missing
/// counts). The sidecars go FIRST and the recording last: an entry that is
/// kept for a retry must still have its media file, because [`list`] drops an
/// entry whose `trashed_path` is missing — and with it any sidecar left behind.
fn remove_files_of(entry: &TrashEntry) -> bool {
    let mut all_gone = true;
    for path in entry
        .related
        .iter()
        .map(|r| &r.trashed_path)
        .chain(std::iter::once(&entry.trashed_path))
    {
        if !all_gone && path == &entry.trashed_path {
            break; // keep the recording so the entry stays listed for a retry
        }
        if let Err(e) = std::fs::remove_file(path)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!("trash: could not purge {path}: {e}");
            all_gone = false;
        }
    }
    all_gone
}

/// The files the history knows about — [`trash_homes`]'s second argument.
pub async fn history_files(pool: &sqlx::SqlitePool) -> AppResult<Vec<String>> {
    Ok(store::list_recordings(pool)
        .await?
        .into_iter()
        .map(|r| r.file_path)
        .collect())
}

/// Drop the history rows of entries that were just destroyed — the moment a
/// recording stops existing. An entry journalled with its row id deletes THAT
/// row; an older one (no id) can only be matched by path.
pub async fn drop_history_rows(pool: &sqlx::SqlitePool, purged: &[TrashEntry]) -> AppResult<u64> {
    let mut ids: Vec<String> = Vec::new();
    let mut paths: Vec<String> = Vec::new();
    for e in purged {
        match &e.recording_id {
            Some(id) => ids.push(id.clone()),
            None => paths.push(e.original_path.clone()),
        }
    }
    let mut removed = store::delete_recordings_by_ids(pool, &ids).await?;
    removed += store::delete_recordings_for_paths(pool, &paths).await?;
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// A save folder holding one recording, its video sibling and a full set of
    /// sidecars.
    fn fixture() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().expect("tempdir");
        let media = dir.path().join("2026-08-02 Gudstjeneste.mp3");
        fs::write(&media, b"audio bytes").unwrap();
        for suffix in SIDECAR_SUFFIXES {
            fs::write(
                dir.path().join(format!("2026-08-02 Gudstjeneste{suffix}")),
                b"{}",
            )
            .unwrap();
        }
        (dir, media)
    }

    /// The list above is hand-written; the enum is the source of truth. A new
    /// `Sidecar` arm that never reaches `SIDECAR_SUFFIXES` is invisible until a
    /// user restores a recording and finds their work missing — so bind the two.
    #[test]
    fn sidecar_suffixes_cover_every_editor_sidecar() {
        for kind in sundayrec_core::editor::Sidecar::all() {
            assert!(
                SIDECAR_SUFFIXES.contains(&kind.suffix()),
                "{kind:?} ({}) does not travel with its recording — add it to \
                 SIDECAR_SUFFIXES",
                kind.suffix()
            );
        }
    }

    /// The save folder is changed after something was deleted: the old trash is still
    /// listed, restorable and emptied — the history knows where it is.
    #[test]
    fn the_trash_of_the_previous_save_folder_is_still_found() {
        let (old, media) = fixture();
        let new = tempfile::tempdir().unwrap();
        let file = media.to_string_lossy().into_owned();
        let rows = [("rec-1".to_string(), file.clone())];
        let id = move_rows_into_trash(old.path(), &rows).unwrap()[0]
            .id
            .clone();

        let homes = trash_homes(new.path(), std::slice::from_ref(&file));
        assert_eq!(homes.len(), 2, "{homes:?}");
        assert_eq!(list_all(&homes).len(), 1);
        assert_eq!(restore_from(&homes, &id).unwrap().original_path, file);
        assert!(media.exists());
        assert!(matches!(
            restore_from(&homes, &id),
            Err(AppError::NotFound { .. })
        ));

        move_rows_into_trash(old.path(), &rows).unwrap();
        let (gone, failed) = purge_all(&homes, &[]);
        assert_eq!(gone.len(), 1);
        assert!(failed.is_none());
        assert!(list_all(&homes).is_empty());

        // A folder that never had a trash is left alone, and gets none.
        let plain = tempfile::tempdir().unwrap();
        let other = plain.path().join("x.mp3").to_string_lossy().into_owned();
        assert_eq!(trash_homes(new.path(), &[other]).len(), 1);
    }

    /// A new recording has taken the old name: the restored one lands beside it, and
    /// its cuts must follow it — not lie down on the new recording.
    #[test]
    fn restored_companions_follow_a_recording_that_got_a_new_name() {
        let (dir, media) = fixture();
        let id = move_into_trash(dir.path(), &[media.to_string_lossy().into_owned()]).unwrap()[0]
            .id
            .clone();
        fs::write(&media, b"another recording").unwrap();

        let back = restore(dir.path(), &id).unwrap();
        let landed = PathBuf::from(&back.original_path);
        assert_ne!(landed, media);
        assert_eq!(sidecars_of(&landed).len(), SIDECAR_SUFFIXES.len());
        assert!(sidecars_of(&media).is_empty());
    }

    #[test]
    fn a_recording_and_its_sidecars_move_and_come_back() {
        let (dir, media) = fixture();
        let entries = move_into_trash(dir.path(), &[media.to_string_lossy().into_owned()]).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].related.len(), SIDECAR_SUFFIXES.len());
        assert!(!media.exists(), "the recording left its folder");
        for suffix in SIDECAR_SUFFIXES {
            assert!(
                !dir.path()
                    .join(format!("2026-08-02 Gudstjeneste{suffix}"))
                    .exists(),
                "{suffix} should have moved too"
            );
        }
        assert!(Path::new(&entries[0].trashed_path).is_file());

        let back = restore(dir.path(), &entries[0].id).unwrap();
        assert_eq!(back.original_path, media.to_string_lossy());
        assert!(media.is_file(), "the recording came home");
        for suffix in SIDECAR_SUFFIXES {
            assert!(
                dir.path()
                    .join(format!("2026-08-02 Gudstjeneste{suffix}"))
                    .is_file()
            );
        }
        assert!(list(dir.path()).is_empty(), "restoring empties the entry");
    }

    #[test]
    fn the_video_pair_travels_together_without_double_claiming_sidecars() {
        let (dir, media) = fixture();
        let video = dir.path().join("2026-08-02 Gudstjeneste.mp4");
        fs::write(&video, b"video bytes").unwrap();

        let entries = move_into_trash(
            dir.path(),
            &[
                media.to_string_lossy().into_owned(),
                video.to_string_lossy().into_owned(),
            ],
        )
        .unwrap();

        assert_eq!(entries.len(), 2);
        // Both files share a stem; the sidecars belong to exactly one entry.
        assert_eq!(entries[0].related.len(), SIDECAR_SUFFIXES.len());
        assert!(entries[1].related.is_empty());
        assert!(!video.exists());
    }

    #[test]
    fn a_path_that_no_longer_exists_is_skipped_not_fatal() {
        let (dir, media) = fixture();
        let ghost = dir.path().join("never-recorded.mp3");
        let entries = move_into_trash(
            dir.path(),
            &[
                ghost.to_string_lossy().into_owned(),
                media.to_string_lossy().into_owned(),
            ],
        )
        .unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "2026-08-02 Gudstjeneste.mp3");
    }

    #[test]
    fn restoring_onto_an_occupied_name_does_not_overwrite_the_newer_file() {
        let (dir, media) = fixture();
        let entries = move_into_trash(dir.path(), &[media.to_string_lossy().into_owned()]).unwrap();
        fs::write(&media, b"a NEW recording under the old name").unwrap();

        let back = restore(dir.path(), &entries[0].id).unwrap();
        assert_ne!(back.original_path, media.to_string_lossy());
        assert_eq!(
            fs::read(&media).unwrap(),
            b"a NEW recording under the old name",
            "the newer take is untouched"
        );
        assert_eq!(fs::read(&back.original_path).unwrap(), b"audio bytes");
    }

    #[test]
    fn the_cross_volume_fallback_moves_the_bytes_and_unlinks_the_source() {
        // `rename` succeeds inside one temp dir, so the fallback is exercised
        // directly — it is the branch that only fires on a real mount boundary.
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("a.wav");
        let to = dir.path().join("nested/deep/b.wav");
        fs::write(&from, b"payload").unwrap();
        copy_then_delete(&from, &to).unwrap();
        assert!(!from.exists());
        assert_eq!(fs::read(&to).unwrap(), b"payload");
    }

    #[test]
    fn purge_by_age_takes_the_old_and_leaves_the_rest() {
        let (dir, media) = fixture();
        let second = dir.path().join("fresh.mp3");
        fs::write(&second, b"x").unwrap();
        move_into_trash(dir.path(), &[media.to_string_lossy().into_owned()]).unwrap();

        // Age the first entry by 40 days, then sweep at 30.
        let mut entries = read_manifest(dir.path());
        entries[0].deleted_at -= 40.0 * 24.0 * 60.0 * 60.0 * 1000.0;
        let old_file = entries[0].trashed_path.clone();
        write_manifest(dir.path(), &entries).unwrap();
        move_into_trash(dir.path(), &[second.to_string_lossy().into_owned()]).unwrap();

        let purged = purge_older_than(dir.path(), 30, store::now_ms()).unwrap();
        assert_eq!(purged.len(), 1);
        assert!(!Path::new(&old_file).exists(), "the old bytes are gone");
        assert_eq!(list(dir.path()).len(), 1, "the fresh one stayed");
    }

    /// The sweep's baseline: one sweep, one more at a normal distance.
    const HALF_DAY: f64 = 12.0 * 60.0 * 60.0 * 1000.0;
    const DAY: f64 = 24.0 * 60.0 * 60.0 * 1000.0;

    /// A trash with one entry deleted at `deleted_at` (epoch ms).
    fn trash_with_entry_deleted_at(deleted_at: f64) -> (tempfile::TempDir, String) {
        let (dir, media) = fixture();
        move_into_trash(dir.path(), &[media.to_string_lossy().into_owned()]).unwrap();
        let mut entries = read_manifest(dir.path());
        entries[0].deleted_at = deleted_at;
        let file = entries[0].trashed_path.clone();
        write_manifest(dir.path(), &entries).unwrap();
        (dir, file)
    }

    /// SOMMER-2026-11 etterprøving (#444). The guarded purge only purges on a
    /// `Trusted` clock, and the baseline is `sweep-state.json`. When that file
    /// can never be written (here: a directory in its place stands in for a
    /// read-only trash folder or a volume that refuses the atomic rename), every
    /// tick is `NoBaseline` and the trash is never emptied again — a recording
    /// trashed 60 days ago stays forever. Before #444 the purge did not depend
    /// on any state file. (Fixed, E2: with no state that can be persisted, the
    /// purge falls back to the in-process baseline and, on a process's first
    /// tick, to the clock checks that need no file.)
    #[test]
    fn sommer_poc_444_a_sweep_state_that_cannot_be_written_stops_the_purge_for_good() {
        let t0 = 1_800_000_000_000.0;
        let (dir, file) = trash_with_entry_deleted_at(t0 - 60.0 * DAY);
        std::fs::create_dir_all(trash_dir(dir.path()).join(SWEEP_STATE)).unwrap();
        let mut purged_any = false;
        for tick in 0..20 {
            let now = t0 + f64::from(tick) * HALF_DAY;
            if !purge_older_than_guarded(dir.path(), 30, now)
                .unwrap()
                .is_empty()
            {
                purged_any = true;
            }
        }
        assert!(
            purged_any && !Path::new(&file).exists(),
            "a recording trashed 60 days ago was never purged over 10 days of ticks: \
             the purge waits for a baseline it can never write"
        );
    }

    /// E2 fallback: a clock before the app's own build date is wrong, and with
    /// no persistable baseline nothing is purged on it.
    #[test]
    fn an_unwritable_state_never_purges_on_a_clock_before_the_floor() {
        let t_bad = 1_000_000_000_000.0; // 2001
        let (dir, file) = trash_with_entry_deleted_at(t_bad - 60.0 * DAY);
        std::fs::create_dir_all(trash_dir(dir.path()).join(SWEEP_STATE)).unwrap();
        assert!(
            purge_older_than_guarded(dir.path(), 30, t_bad)
                .unwrap()
                .is_empty()
        );
        assert!(Path::new(&file).exists());
    }

    /// E2 fallback: an entry dated later than "now" means the clock is behind
    /// the app's own records.
    #[test]
    fn an_unwritable_state_never_purges_when_an_entry_is_from_the_future() {
        let t0 = 1_800_000_000_000.0;
        let (dir, future_file) = trash_with_entry_deleted_at(t0 + DAY);
        // An old entry sits beside it: it must wait too.
        let second = dir.path().join("old.mp3");
        fs::write(&second, b"x").unwrap();
        move_into_trash(dir.path(), &[second.to_string_lossy().into_owned()]).unwrap();
        let mut entries = read_manifest(dir.path());
        let old = entries
            .iter_mut()
            .find(|e| e.trashed_path != future_file)
            .unwrap();
        old.deleted_at = t0 - 60.0 * DAY;
        let file = old.trashed_path.clone();
        write_manifest(dir.path(), &entries).unwrap();
        std::fs::create_dir_all(trash_dir(dir.path()).join(SWEEP_STATE)).unwrap();
        assert!(
            purge_older_than_guarded(dir.path(), 30, t0)
                .unwrap()
                .is_empty()
        );
        assert!(Path::new(&file).exists());
    }

    /// E2 fallback: after the first tick the process remembers when it ran, so a
    /// clock that then leaps a year ahead is caught even though nothing can be
    /// written to disk — and the entry is made younger, not purged.
    #[test]
    fn an_unwritable_state_still_catches_a_clock_jump_in_the_same_process() {
        let t0 = 1_800_000_000_000.0;
        let (dir, file) = trash_with_entry_deleted_at(t0 - DAY);
        std::fs::create_dir_all(trash_dir(dir.path()).join(SWEEP_STATE)).unwrap();
        assert!(
            purge_older_than_guarded(dir.path(), 30, t0)
                .unwrap()
                .is_empty()
        );
        let purged = purge_older_than_guarded(dir.path(), 30, t0 + 365.0 * DAY).unwrap();
        assert!(purged.is_empty(), "a year-ahead clock purged the trash");
        assert!(Path::new(&file).exists());
    }

    #[test]
    fn a_clock_jump_forward_does_not_empty_the_trash() {
        let t0 = 1_800_000_000_000.0;
        let (dir, file) = trash_with_entry_deleted_at(t0);
        // The sweep has run (and found nothing yet) a day after.
        assert!(
            purge_older_than_guarded(dir.path(), 30, t0 + DAY)
                .unwrap()
                .is_empty()
        );
        assert!(
            purge_older_than_guarded(dir.path(), 30, t0 + DAY + HALF_DAY)
                .unwrap()
                .is_empty()
        );
        // The clock is set a year ahead: the file is a day and a half old, not a year.
        let a_year_on = t0 + 365.0 * DAY;
        let purged = purge_older_than_guarded(dir.path(), 30, a_year_on).unwrap();
        assert!(
            purged.is_empty(),
            "nothing purged on the tick that saw the jump"
        );
        assert!(Path::new(&file).exists());
        // And not on the ticks after it either: the jump did not count as age.
        for step in 1..=50 {
            let now = a_year_on + f64::from(step) * HALF_DAY;
            let purged = purge_older_than_guarded(dir.path(), 30, now).unwrap();
            // 1.5 days really old + the 8 days of the gap that are believed.
            if now - a_year_on < 20.0 * DAY {
                assert!(
                    purged.is_empty(),
                    "purged at step {step}, long before 30 days"
                );
            }
        }
        // 25 days of ticks later it IS gone: real time still expires the trash.
        assert!(!Path::new(&file).exists(), "real elapsed time still purges");
    }

    #[test]
    fn a_clock_jump_backwards_purges_nothing_and_pulls_the_future_back() {
        let t0 = 1_800_000_000_000.0;
        // Trashed while the clock was a year AHEAD of what it later says.
        let (dir, file) = trash_with_entry_deleted_at(t0 + 365.0 * DAY);
        write_sweep_state(dir.path(), t0 + 365.0 * DAY);
        let purged = purge_older_than_guarded(dir.path(), 30, t0).unwrap();
        assert!(purged.is_empty());
        let entry = &read_manifest(dir.path())[0];
        assert!(
            entry.deleted_at <= t0,
            "an entry from the future ages from now"
        );
        // It is not immortal: 31 days on it goes.
        let mut now = t0;
        while now < t0 + 31.0 * DAY {
            now += HALF_DAY;
            purge_older_than_guarded(dir.path(), 30, now).unwrap();
        }
        assert!(!Path::new(&file).exists());
    }

    #[test]
    fn the_first_sweep_has_nothing_to_compare_with_and_purges_nothing() {
        let t0 = 1_800_000_000_000.0;
        let (dir, file) = trash_with_entry_deleted_at(t0 - 40.0 * DAY);
        assert!(
            purge_older_than_guarded(dir.path(), 30, t0)
                .unwrap()
                .is_empty()
        );
        assert!(Path::new(&file).exists());
        // The next one, a normal distance on, purges what is really old.
        let purged = purge_older_than_guarded(dir.path(), 30, t0 + HALF_DAY).unwrap();
        assert_eq!(purged.len(), 1);
        assert!(!Path::new(&file).exists());
    }

    #[test]
    fn a_week_between_launches_is_believed() {
        // A church machine switched on for Sundays only.
        let t0 = 1_800_000_000_000.0;
        let (dir, file) = trash_with_entry_deleted_at(t0 - 20.0 * DAY);
        write_sweep_state(dir.path(), t0);
        assert!(
            purge_older_than_guarded(dir.path(), 30, t0 + 7.0 * DAY)
                .unwrap()
                .is_empty()
        );
        let purged = purge_older_than_guarded(dir.path(), 30, t0 + 14.0 * DAY).unwrap();
        assert_eq!(purged.len(), 1, "27 + 7 days: real time, purged");
        assert!(!Path::new(&file).exists());
    }

    #[test]
    fn sweep_clock_tells_a_believable_gap_from_a_jump() {
        let t = 1_800_000_000_000.0;
        assert_eq!(sweep_clock(None, t), SweepClock::NoBaseline);
        assert_eq!(sweep_clock(Some(f64::NAN), t), SweepClock::NoBaseline);
        assert_eq!(sweep_clock(Some(t), t + HALF_DAY), SweepClock::Trusted);
        assert_eq!(sweep_clock(Some(t), t - 1.0), SweepClock::Backwards);
        assert_eq!(
            sweep_clock(Some(t), t + 10.0 * DAY),
            SweepClock::Jumped {
                excess_ms: 2.0 * DAY
            }
        );
    }

    #[test]
    fn a_purge_whose_file_cannot_be_removed_keeps_the_entry_for_a_retry() {
        // A directory where the file should be makes `remove_file` fail with
        // something other than NotFound — the stand-in for a Windows handle
        // held open by a player or an indexer.
        let (dir, media) = fixture();
        let entries = move_into_trash(dir.path(), &[media.to_string_lossy().into_owned()]).unwrap();
        let stuck = PathBuf::from(&entries[0].trashed_path);
        fs::remove_file(&stuck).unwrap();
        fs::create_dir(&stuck).unwrap();

        let purged = purge(dir.path(), &[]).unwrap();
        assert!(
            purged.is_empty(),
            "nothing was destroyed, so nothing is reported"
        );
        assert_eq!(
            read_manifest(dir.path()).len(),
            1,
            "the entry is still journalled"
        );

        // Same through the age sweep.
        let mut old = read_manifest(dir.path());
        old[0].deleted_at -= 40.0 * 24.0 * 60.0 * 60.0 * 1000.0;
        write_manifest(dir.path(), &old).unwrap();
        assert!(
            purge_older_than(dir.path(), 30, store::now_ms())
                .unwrap()
                .is_empty()
        );
        assert_eq!(read_manifest(dir.path()).len(), 1);

        // Once the obstacle is gone the next purge finishes the job.
        fs::remove_dir(&stuck).unwrap();
        fs::write(&stuck, b"x").unwrap();
        assert_eq!(purge(dir.path(), &[]).unwrap().len(), 1);
        assert!(read_manifest(dir.path()).is_empty());
    }

    #[test]
    fn a_sidecar_that_cannot_be_removed_keeps_the_recording_listed() {
        let (dir, media) = fixture();
        let entries = move_into_trash(dir.path(), &[media.to_string_lossy().into_owned()]).unwrap();
        let side = PathBuf::from(&entries[0].related[0].trashed_path);
        fs::remove_file(&side).unwrap();
        fs::create_dir(&side).unwrap();

        assert!(purge(dir.path(), &[]).unwrap().is_empty());
        assert!(
            Path::new(&entries[0].trashed_path).is_file(),
            "the recording stays, so `list` keeps showing the entry"
        );
        assert_eq!(list(dir.path()).len(), 1);
    }

    #[test]
    fn rows_are_journalled_with_their_ids_and_old_manifests_still_read() {
        let (dir, media) = fixture();
        let entries = move_rows_into_trash(
            dir.path(),
            &[("row-1".into(), media.to_string_lossy().into_owned())],
        )
        .unwrap();
        assert_eq!(entries[0].recording_id.as_deref(), Some("row-1"));
        assert_eq!(
            read_manifest(dir.path())[0].recording_id.as_deref(),
            Some("row-1"),
            "the id survives the manifest round trip"
        );

        // A manifest written before the field existed.
        let mut json: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(manifest_path(dir.path())).unwrap()).unwrap();
        json["entries"][0]
            .as_object_mut()
            .unwrap()
            .remove("recordingId");
        fs::write(manifest_path(dir.path()), json.to_string()).unwrap();
        let old = read_manifest(dir.path());
        assert_eq!(old.len(), 1, "an entry without the field is not dropped");
        assert_eq!(old[0].recording_id, None);
    }

    #[test]
    fn a_known_row_from_an_earlier_save_folder_can_still_be_trashed() {
        // After a folder change the library still lists the old recordings; the
        // delete must work, landing in the CURRENT folder's trash.
        let (dir, _inside) = fixture();
        let elsewhere = tempfile::tempdir().unwrap();
        let old = elsewhere.path().join("old.mp3");
        fs::write(&old, b"x").unwrap();

        let entries = move_rows_into_trash(
            dir.path(),
            &[("row-old".into(), old.to_string_lossy().into_owned())],
        )
        .unwrap();
        assert_eq!(entries.len(), 1);
        assert!(!old.exists(), "the file left the old folder");
        assert!(Path::new(&entries[0].trashed_path).starts_with(trash_dir(dir.path())));

        let back = restore(dir.path(), &entries[0].id).unwrap();
        assert_eq!(back.original_path, old.to_string_lossy());
        assert!(old.is_file(), "and an undo brings it home");
    }

    #[test]
    fn purge_of_zero_days_is_off_not_everything() {
        let (dir, media) = fixture();
        move_into_trash(dir.path(), &[media.to_string_lossy().into_owned()]).unwrap();
        assert!(
            purge_older_than(dir.path(), 0, store::now_ms())
                .unwrap()
                .is_empty()
        );
        assert_eq!(list(dir.path()).len(), 1);
    }

    #[test]
    fn an_empty_id_list_empties_the_whole_trash() {
        let (dir, media) = fixture();
        move_into_trash(dir.path(), &[media.to_string_lossy().into_owned()]).unwrap();
        let purged = purge(dir.path(), &[]).unwrap();
        assert_eq!(purged.len(), 1);
        assert!(list(dir.path()).is_empty());
        // Sidecars go with it — a purge that left nine JSON files behind would
        // quietly fill the folder it was asked to clean.
        let left: Vec<_> = fs::read_dir(trash_dir(dir.path()))
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n != MANIFEST)
            .collect();
        assert!(left.is_empty(), "trash still holds {left:?}");
    }

    #[test]
    fn one_corrupt_manifest_entry_does_not_hide_the_others() {
        let (dir, media) = fixture();
        move_into_trash(dir.path(), &[media.to_string_lossy().into_owned()]).unwrap();
        let raw = fs::read_to_string(manifest_path(dir.path())).unwrap();
        let mut file: serde_json::Value = serde_json::from_str(&raw).unwrap();
        file["entries"]
            .as_array_mut()
            .unwrap()
            .insert(0, serde_json::json!({ "id": "half-written" }));
        fs::write(manifest_path(dir.path()), file.to_string()).unwrap();

        let listed = list(dir.path());
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].name, "2026-08-02 Gudstjeneste.mp3");
    }

    #[test]
    fn a_manifest_entry_that_names_files_outside_the_trash_is_dropped() {
        // Audit 2026-10 (83): a hand-edited manifest must not make the sweep
        // delete a file outside the trash directory, or the trash itself.
        let (dir, media) = fixture();
        let victim = dir.path().join("keep-me.mp3");
        fs::write(&victim, b"precious").unwrap();
        move_into_trash(dir.path(), &[media.to_string_lossy().into_owned()]).unwrap();
        let raw = fs::read_to_string(manifest_path(dir.path())).unwrap();
        let mut file: serde_json::Value = serde_json::from_str(&raw).unwrap();
        let evil = |trashed: String, related: Vec<(String, String)>| {
            serde_json::json!({
                "id": format!("evil-{trashed}"),
                "originalPath": dir.path().join("x.mp3").to_string_lossy(),
                "trashedPath": trashed,
                "name": "x.mp3",
                "deletedAt": 1.0,
                "related": related.iter().map(|(o, t)| serde_json::json!({
                    "originalPath": o, "trashedPath": t })).collect::<Vec<_>>(),
                "byteSize": null,
            })
        };
        let trash = trash_dir(dir.path());
        let entries = file["entries"].as_array_mut().unwrap();
        // Outside the trash, a `..` detour out of it, the manifest itself, and
        // a sidecar that points at an unrelated file.
        entries.push(evil(victim.to_string_lossy().into_owned(), vec![]));
        entries.push(evil(
            trash
                .join("..")
                .join("keep-me.mp3")
                .to_string_lossy()
                .into_owned(),
            vec![],
        ));
        entries.push(evil(
            manifest_path(dir.path()).to_string_lossy().into_owned(),
            vec![],
        ));
        entries.push(evil(
            trash.join("1-x.mp3").to_string_lossy().into_owned(),
            vec![(
                dir.path().join("x.json").to_string_lossy().into_owned(),
                victim.to_string_lossy().into_owned(),
            )],
        ));
        fs::write(manifest_path(dir.path()), file.to_string()).unwrap();

        // Both the sweep and a full purge only ever see the honest entry.
        let swept = purge_older_than(dir.path(), 1, f64::MAX).unwrap();
        assert_eq!(swept.len(), 1, "{swept:#?}");
        assert!(victim.exists(), "a file outside the trash was deleted");
        assert!(manifest_path(dir.path()).exists());
        assert!(purge(dir.path(), &[]).unwrap().is_empty());
        assert!(victim.exists());
    }

    #[test]
    fn a_manifest_that_is_not_json_at_all_reads_as_empty() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(trash_dir(dir.path())).unwrap();
        fs::write(manifest_path(dir.path()), b"\x00\x01 not json").unwrap();
        assert!(list(dir.path()).is_empty());
    }

    // ── F1-M2: the four invariants ──────────────────────────────────────────

    /// Every `manifest.json.corrupt-*` sitting in the trash directory.
    fn quarantined(save_dir: &Path) -> Vec<PathBuf> {
        fs::read_dir(trash_dir(save_dir))
            .map(|rd| {
                rd.filter_map(Result::ok)
                    .map(|e| e.path())
                    .filter(|p| {
                        p.file_name()
                            .map(|n| n.to_string_lossy().starts_with("manifest.json.corrupt-"))
                            .unwrap_or(false)
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    #[test]
    fn an_unreadable_manifest_is_moved_aside_and_never_written_over() {
        // Invariant 4. The bytes are the ONLY record of what was in the trash;
        // the old code read them as "empty" and then wrote a fresh manifest
        // straight on top, destroying the last clue in the act of recovering.
        let (dir, media) = fixture();
        fs::create_dir_all(trash_dir(dir.path())).unwrap();
        let garbage = b"{\"entries\": [ half a manifest, truncated by a power cut";
        fs::write(manifest_path(dir.path()), garbage).unwrap();

        let created = move_into_trash(dir.path(), &[media.to_string_lossy().into_owned()]).unwrap();
        assert_eq!(created.len(), 1, "the delete still went through");

        let aside = quarantined(dir.path());
        assert_eq!(aside.len(), 1, "expected one quarantined manifest");
        assert_eq!(
            fs::read(&aside[0]).unwrap(),
            garbage,
            "the corrupt bytes were preserved verbatim"
        );

        // …and the trash works again, from a fresh manifest.
        let listed = list(dir.path());
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].name, "2026-08-02 Gudstjeneste.mp3");
    }

    #[test]
    fn the_quarantine_raises_the_stable_warning_code() {
        // The renderer localises on the CODE (`notify.trashManifestUnreadable`);
        // `app/state/backend-warning.test.ts` reads `code::ALL` out of the core
        // and fails if its table does not cover this one.
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(trash_dir(dir.path())).unwrap();
        fs::write(manifest_path(dir.path()), b"not json").unwrap();

        let w = quarantine_unreadable(dir.path(), 1_700_000_000_000, "expected value");
        assert_eq!(w.code, code::TRASH_MANIFEST_UNREADABLE);
        assert!(
            w.msg.is_some(),
            "the backend's own sentence is the fallback"
        );
        assert_eq!(
            w.params.get("file").map(String::as_str),
            Some("manifest.json.corrupt-1700000000000")
        );
        assert!(!manifest_path(dir.path()).exists(), "the bad file moved");
        assert_eq!(quarantined(dir.path()).len(), 1);
    }

    #[test]
    fn a_missing_manifest_is_an_empty_trash_not_a_broken_one() {
        // The distinction invariant 4 rests on: no file at all is the normal
        // state of a fresh install and must NOT quarantine anything.
        let dir = tempfile::tempdir().unwrap();
        assert!(parse_manifest(dir.path()).unwrap().is_empty());
        assert!(read_manifest(dir.path()).is_empty());
        assert!(quarantined(dir.path()).is_empty());
    }

    #[test]
    fn eight_threads_trashing_at_once_all_land_in_the_manifest() {
        // Invariant 2. Every entry point runs on its own `spawn_blocking`
        // thread (`commands::trash`) or on the sweep's task. Without the lock
        // each of these reads the same manifest, adds its own entry and writes
        // it back — last writer wins and seven deletes report success while
        // leaving no trace, which is the worst answer this module can give.
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let paths: Vec<String> = (0..8)
            .map(|i| {
                let p = root.join(format!("take-{i}.mp3"));
                fs::write(&p, format!("bytes {i}")).unwrap();
                p.to_string_lossy().into_owned()
            })
            .collect();

        std::thread::scope(|s| {
            for path in &paths {
                s.spawn(move || {
                    move_into_trash(root, std::slice::from_ref(path)).unwrap();
                });
            }
        });

        let mut names: Vec<String> = list(root).into_iter().map(|e| e.name).collect();
        names.sort();
        let want: Vec<String> = (0..8).map(|i| format!("take-{i}.mp3")).collect();
        assert_eq!(names, want, "a concurrent delete was lost");
    }

    #[test]
    fn nothing_in_the_trash_directory_is_ever_a_leftover_scratch_file() {
        // Same guard `crash.rs` carries over its own ring: an atomic write that
        // forgets to clean up turns the trash into a directory of `.tmp`
        // corpses that nothing lists and nothing purges.
        let (dir, media) = fixture();
        let entries = move_into_trash(dir.path(), &[media.to_string_lossy().into_owned()]).unwrap();
        list(dir.path());
        restore(dir.path(), &entries[0].id).unwrap();
        move_into_trash(dir.path(), &[media.to_string_lossy().into_owned()]).unwrap();
        purge(dir.path(), &[]).unwrap();

        let scratch: Vec<String> = fs::read_dir(trash_dir(dir.path()))
            .unwrap()
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".tmp"))
            .collect();
        assert!(scratch.is_empty(), "trash still holds {scratch:?}");
    }

    #[test]
    #[cfg(unix)]
    fn a_move_that_fails_strands_nothing_the_listing_will_show() {
        // Invariant 3, the half that is only reachable when the move refuses.
        // The entry IS written before the move, so a failure leaves it in the
        // manifest naming a file that is not there — and `list()` is what
        // makes that harmless: it drops the entry and rewrites, and the
        // recording is still in the library where the volunteer left it.
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let locked = dir.path().join("locked");
        fs::create_dir(&locked).unwrap();
        let media = locked.join("take.mp3");
        fs::write(&media, b"audio bytes").unwrap();
        // Its cuts, which CAN be moved on their own as far as reading goes.
        let cuts = locked.join("take.cuts-draft.json");
        fs::write(&cuts, b"{}").unwrap();

        // Unreadable file (so the copy fallback cannot open it) in an
        // unwritable directory (so `rename` cannot unlink it).
        fs::set_permissions(&media, fs::Permissions::from_mode(0o000)).unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).unwrap();

        // Root ignores mode bits; there is nothing to prove in that case.
        let enforced = fs::File::open(&media).is_err();
        if enforced {
            let err = move_into_trash(dir.path(), &[media.to_string_lossy().into_owned()]);
            assert!(err.is_err(), "the move should have refused");
            assert!(
                read_manifest(dir.path()).is_empty(),
                "the entry was journalled before the move and taken back after it failed"
            );
            assert!(list(dir.path()).is_empty());
            assert!(cuts.is_file(), "the cuts never left the recording's side");
        }

        // Put the modes back or the temp dir cannot clean itself up.
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        fs::set_permissions(&media, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(media.is_file(), "the recording never left the library");
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn a_recording_that_will_not_move_keeps_its_cuts_beside_it() {
        // The Windows shape: ONLY the recording is held (a player has it open),
        // its sidecars are free. An immutable file is the same on macOS. The cuts
        // used to go to the trash first and were stranded there, unlisted.
        let (dir, media) = fixture();
        let flag = |f: &str| {
            std::process::Command::new("chflags")
                .arg(f)
                .arg(&media)
                .status()
                .is_ok_and(|s| s.success())
        };
        assert!(flag("uchg"));
        let moved = move_into_trash(dir.path(), &[media.to_string_lossy().into_owned()]);
        assert!(flag("nouchg"));
        assert!(moved.is_err(), "the recording is held");
        assert!(media.is_file());
        assert_eq!(
            sidecars_of(&media).len(),
            SIDECAR_SUFFIXES.len(),
            "every sidecar is still beside the recording"
        );
        assert!(read_manifest(dir.path()).is_empty());
    }

    #[test]
    fn a_copy_that_fails_leaves_no_half_file_at_the_target() {
        // A directory as the source: `copy` refuses it, whatever it had created.
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("not-a-file");
        fs::create_dir(&from).unwrap();
        let to = dir.path().join("trash").join("take.mp3");
        assert!(copy_then_delete(&from, &to).is_err());
        assert!(!to.exists());
        assert!(from.is_dir());
    }

    #[test]
    #[cfg(unix)]
    fn a_copy_that_lands_but_cannot_unlink_its_source_leaves_no_trace() {
        // F2-5: the OTHER half of the fallback failing. Here the COPY succeeds
        // (the file itself is readable) and only the unlink refuses (the
        // directory it lives in is not writable) — the shape a Windows handle
        // still open on the source produces. Before the fix this stranded a
        // real file at `trashed_path`: `list()` kept the entry because the
        // file was really there, hiding the history row while the original
        // sat untouched and unlisted in its folder.
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let locked = dir.path().join("locked");
        fs::create_dir(&locked).unwrap();
        let media = locked.join("take.mp3");
        fs::write(&media, b"audio bytes").unwrap();

        // Readable file (so the copy succeeds) in an unwritable directory (so
        // the unlink that follows is refused).
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).unwrap();

        // Root ignores directory write bits; there is nothing to prove there.
        let enforced = fs::write(locked.join("probe.tmp"), b"x").is_err();
        if enforced {
            let entries = move_into_trash(dir.path(), &[media.to_string_lossy().into_owned()]);
            assert!(entries.is_err(), "the move should have refused");
            assert!(
                read_manifest(dir.path()).is_empty(),
                "journalled before the move, taken back after it failed"
            );
            assert!(list(dir.path()).is_empty());
            // The load-bearing assertion: the fix undoes the copy. Without it
            // the trash directory holds a real file the (now-empty) manifest
            // no longer names — exactly the leak F2-5 reported.
            let leftovers: Vec<String> = fs::read_dir(trash_dir(dir.path()))
                .unwrap()
                .filter_map(Result::ok)
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n != MANIFEST)
                .collect();
            assert!(
                leftovers.is_empty(),
                "the copy should have been undone, found {leftovers:?}"
            );
        }

        // Put the mode back or the temp dir cannot clean itself up.
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(media.is_file(), "the recording never left the library");
    }

    #[test]
    fn a_two_hundred_entry_manifest_does_not_make_the_retention_pass_slow() {
        // The retention pass (`commands::db::recordings_prune`) runs at startup
        // and calls `move_into_trash` ONCE PER RECORDING, so every one of them
        // re-reads and re-writes a manifest that is growing under it. This is
        // the timing floor for that shape: a full trash must not turn a
        // start-up into a stall.
        //
        // The budget is deliberately loose — CI machines are shared, and what
        // this catches is a CLASS change (a read per path, an fsync per entry,
        // an accidental quadratic), not a constant factor.
        let dir = tempfile::tempdir().unwrap();
        let trash = trash_dir(dir.path());
        fs::create_dir_all(&trash).unwrap();

        let mut seed: Vec<TrashEntry> = Vec::with_capacity(200);
        for i in 0..200 {
            let trashed = trash.join(format!("old-{i}.mp3"));
            fs::write(&trashed, b"x").unwrap();
            seed.push(TrashEntry {
                id: format!("seed-{i}"),
                original_path: dir
                    .path()
                    .join(format!("old-{i}.mp3"))
                    .to_string_lossy()
                    .into_owned(),
                trashed_path: trashed.to_string_lossy().into_owned(),
                name: format!("old-{i}.mp3"),
                deleted_at: store::now_ms(),
                related: Vec::new(),
                byte_size: Some(1),
                recording_id: None,
            });
        }
        write_manifest(dir.path(), &seed).unwrap();

        let fresh: Vec<String> = (0..20)
            .map(|i| {
                let p = dir.path().join(format!("new-{i}.mp3"));
                fs::write(&p, b"audio").unwrap();
                p.to_string_lossy().into_owned()
            })
            .collect();

        let started = std::time::Instant::now();
        for path in &fresh {
            move_into_trash(dir.path(), std::slice::from_ref(path)).unwrap();
        }
        let elapsed = started.elapsed();

        assert_eq!(list(dir.path()).len(), 220);
        assert!(
            elapsed < std::time::Duration::from_secs(5),
            "20 deletes against a 200-entry manifest took {elapsed:?}"
        );
    }

    #[test]
    fn an_entry_whose_file_vanished_drops_out_of_the_listing() {
        let (dir, media) = fixture();
        let entries = move_into_trash(dir.path(), &[media.to_string_lossy().into_owned()]).unwrap();
        fs::remove_file(&entries[0].trashed_path).unwrap();
        assert!(list(dir.path()).is_empty());
        // …and stays out: the manifest was rewritten, not just filtered.
        assert!(read_manifest(dir.path()).is_empty());
    }

    #[test]
    fn restoring_an_unknown_id_says_so() {
        let dir = tempfile::tempdir().unwrap();
        match restore(dir.path(), "nope") {
            Err(AppError::NotFound { entity, .. }) => assert_eq!(entity, "trash entry"),
            other => panic!("expected NotFound, got {other:?}"),
        }
    }

    #[test]
    fn the_user_triggered_delete_path_never_unwraps_a_file_name() {
        // Source ratchet for the R3 guard in `move_into_trash`: an `.unwrap()`
        // on `file_name()` in this module is a panic waiting inside a
        // user-triggered delete. (The guard's Err arm is unreachable through
        // today's `sidecars_of`, so a behavioural test cannot pin it — this
        // pins the shape instead.)
        let src = include_str!("mod.rs");
        let needle = concat!("file_name().", "unwrap()");
        assert!(
            !src.contains(needle),
            "guard file_name() with skip-with-log instead of unwrapping"
        );
    }
}
