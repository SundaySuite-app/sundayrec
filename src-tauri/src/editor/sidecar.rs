//! The small files next to a recording (cuts, metadata, peaks): where they are,
//! and reading and writing them.

use super::*;

/// Which sidecar a read/write/delete targets, mirroring the Electron suffixes.
/// Maps 1:1 to [`sundayrec_core::editor::Sidecar`].
#[derive(Debug, Clone, Copy, Serialize, Deserialize, TS, PartialEq, Eq)]
#[ts(export, export_to = "EditorSidecar.ts")]
#[serde(rename_all = "camelCase")]
pub enum EditorSidecar {
    Meta,
    CutsDraft,
    // (`Transcript` left this renderer-facing enum in v0.15 with whisper; the
    // core `Sidecar::Transcript` stays so old files still travel with their
    // recording.)
    /// `<stem>.peaks.json` — the waveform cache (P3). Written/read by the seam
    /// itself, never by the renderer, but it shares the same path policy.
    Peaks,
    // (`Segments` and `Feedback` left this renderer-facing enum in F1 with the
    // sermon search and the correction capture; the core `Sidecar` kinds stay
    // so old files still travel with their recording.)
}

// ── Sidecar fs seam (P1 parity) — pure decisions in core, fs here ────────────────
//
// These compile in BOTH feature states (no ffmpeg) — the per-recording JSON
// sidecars are the editor's reopen-ability and must always work. The *path*
// (incl. the `..`-escape guard) is the tested core; this layer is the read /
// write / delete. INFRA-UNVERIFIED only in that the real on-disk round-trip
// is exercised by the smoke test, not the gate (the gate uses a tempdir test).

/// Split a media path into `(dir, stem)` for the core's [`sidecar_path`], using
/// the host path APIs. Returns `None` if the path has no usable parent/stem.
fn split_dir_stem(media_path: &str) -> Option<(String, String)> {
    let p = Path::new(media_path);
    let dir = p.parent()?.to_string_lossy().into_owned();
    let stem = p.file_stem()?.to_string_lossy().into_owned();
    Some((dir, stem))
}

/// Resolve the on-disk sidecar path for a media file + sidecar kind, applying
/// the core's escape guard. `None` when the path is unusable / would escape.
pub(super) fn resolve_sidecar(media_path: &str, sidecar: EditorSidecar) -> Option<String> {
    let (dir, stem) = split_dir_stem(media_path)?;
    sundayrec_core::editor::sidecar_path(&dir, &stem, sidecar.into())
}

/// Read a sidecar's JSON, mirroring `editor-read-meta`/`-cuts-draft`/`-transcript`:
/// parse the file as arbitrary JSON, returning `None` when it is missing or
/// unparseable (the editor treats "no sidecar" and "corrupt sidecar" the same —
/// start fresh). The returned value is the raw `serde_json::Value` the renderer
/// shapes per sidecar.
pub fn read_sidecar(
    media_path: &str,
    sidecar: EditorSidecar,
) -> AppResult<Option<serde_json::Value>> {
    let Some(path) = resolve_sidecar(media_path, sidecar) else {
        return Ok(None);
    };
    match std::fs::read_to_string(&path) {
        Ok(raw) => Ok(serde_json::from_str(&raw).ok()),
        Err(_) => Ok(None),
    }
}

/// Write a sidecar's JSON (pretty, 2-space — matches the Electron
/// `JSON.stringify(_, null, 2)`). Returns whether the write succeeded; a bad
/// path (escape guard) or an fs error is a clean `false`, never a throw, so the
/// autosave can fail silently exactly as the Electron handlers did.
///
/// Atomic (temp + rename): these are the sidecars a person fills in by hand —
/// the cuts DRAFT and the metadata — and an autosave killed mid-write must not
/// leave a truncated file where the last good one was.
pub fn write_sidecar(media_path: &str, sidecar: EditorSidecar, value: &serde_json::Value) -> bool {
    match serde_json::to_string_pretty(value) {
        Ok(json) => write_sidecar_atomic(media_path, sidecar, &json),
        Err(_) => false,
    }
}

/// Write pre-serialised JSON to a sidecar. Same escape guard + silent-failure
/// contract as [`write_sidecar`]; split out so the DERIVED caches can serialise
/// COMPACTLY. Pretty-printing puts one array element per line, which for a 2 h
/// peaks cache means ~720 000 lines and roughly double the bytes — for a file no
/// human ever opens.
// Only the derived-cache writers (feature-on) call it now that `write_sidecar` is atomic.
#[cfg_attr(not(feature = "editor"), allow(dead_code))]
pub(super) fn write_sidecar_raw(media_path: &str, sidecar: EditorSidecar, json: &str) -> bool {
    let Some(path) = resolve_sidecar(media_path, sidecar) else {
        return false;
    };
    std::fs::write(&path, json).is_ok()
}

/// Write a sidecar through a temp file in the same directory, then rename.
///
/// [`write_sidecar_raw`] truncates the target and streams into it, so a crash,
/// a full disk or a killed process mid-write leaves a TRUNCATED file where a
/// complete one used to be. For the derived caches that is a recompute; for the
/// feedback sidecar it is the loss of something a human did by hand and will
/// never do again. The temp name carries the editor's `.__editor_tmp` marker so
/// the startup sweep collects one that a crash left behind.
fn write_sidecar_atomic(media_path: &str, sidecar: EditorSidecar, json: &str) -> bool {
    let Some(path) = resolve_sidecar(media_path, sidecar) else {
        return false;
    };
    let tmp = format!("{path}{}", sundayrec_core::editor::EDITOR_TMP_SUFFIX);
    if std::fs::write(&tmp, json).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return false;
    }
    if std::fs::rename(&tmp, &path).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return false;
    }
    true
}

/// Read a sidecar straight into `T`, skipping the intermediate
/// `serde_json::Value` (a 2 h peaks cache would otherwise materialise ~720 000
/// boxed `Number`s just to be thrown away). `None` for missing, unreadable, or
/// shape-mismatched JSON — a cache is never allowed to fail an open.
#[cfg(feature = "editor")]
pub(super) fn read_sidecar_typed<T: serde::de::DeserializeOwned>(
    media_path: &str,
    sidecar: EditorSidecar,
) -> Option<T> {
    let path = resolve_sidecar(media_path, sidecar)?;
    let raw = std::fs::read_to_string(&path).ok()?;
    serde_json::from_str::<T>(&raw).ok()
}

/// The cache-key half of a media file's identity: how big it is and when it last
/// changed. `None` when the file can't be stat'd (the caller then errors out —
/// there is nothing to compute peaks from either).
#[cfg(feature = "editor")]
pub(super) fn media_stat(media_path: &str) -> Option<(u64, u64)> {
    let meta = std::fs::metadata(media_path).ok()?;
    let mtime_ms = meta
        .modified()
        .ok()
        .and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    Some((meta.len(), mtime_ms))
}

/// The on-disk waveform cache (`<stem>.peaks.json`). NOT a wire type — it never
/// crosses IPC, so it carries no ts-rs binding; the renderer only ever sees the
/// dequantised [`EditorPeaks`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PeaksCache {
    /// Bumped whenever the payload's meaning changes; a mismatch recomputes.
    pub version: u32,
    pub size_bytes: u64,
    pub mtime_ms: u64,
    /// Peak buckets per second the cache was written at (100).
    pub per_sec: usize,
    /// One byte per peak — `round(peak * 255)`, 255 doubling as the clip marker.
    pub peaks: Vec<u8>,
}

/// Current cache format version for the derived peaks cache.
pub const EDITOR_CACHE_VERSION: u32 = 1;

/// Delete a sidecar, mirroring `editor-delete-cuts-draft`/`-transcript`. A
/// missing file or a bad path is a clean `false`.
pub fn delete_sidecar(media_path: &str, sidecar: EditorSidecar) -> bool {
    match resolve_sidecar(media_path, sidecar) {
        Some(path) => std::fs::remove_file(&path).is_ok(),
        None => false,
    }
}
