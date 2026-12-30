#![cfg(test)]

// ── The programme plan: one measurement per key (M2R #3 follow-up) ──────────────────────
fn some_plan(gain_db: f64) -> sundayrec_core::loudness::GainPlan {
    sundayrec_core::loudness::GainPlan {
        gain_db,
        limiter: None,
        target_lufs: 0.0,
        ceiling_dbtp: 0.0,
        peak_overshoot_db: 0.0,
        measurable: true,
    }
}

async fn yield_a_few() {
    for _ in 0..16 {
        tokio::task::yield_now().await;
    }
}

#[tokio::test]
async fn two_asks_for_the_same_programme_measure_it_once() {
    let book = PlanBook::new();
    let runs = std::sync::atomic::AtomicUsize::new(0);
    let gate = tokio::sync::Notify::new();
    let ask = || {
        book.get_or_measure(Some("k".into()), || async {
            runs.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            gate.notified().await;
            Ok(some_plan(3.0))
        })
    };
    // The second ask arrives while the first is still measuring; the gate opens after both
    // are in. No clock: the order is the single task's poll order.
    let (a, b, ()) = tokio::join!(ask(), ask(), async {
        yield_a_few().await;
        gate.notify_waiters();
        gate.notify_one();
    });
    assert_eq!(a.unwrap().gain_db, 3.0);
    assert_eq!(b.unwrap().gain_db, 3.0);
    assert_eq!(runs.load(std::sync::atomic::Ordering::SeqCst), 1);
}

/// M2R #10: «Tale»'s analysis, asked twice at once (the sound step's sentence and the
/// «Etter» preview open together), runs once, and both get the same decision.
#[tokio::test]
async fn two_concurrent_asks_for_the_same_analysis_read_the_file_once() {
    let book = TaleBook::with_keep(|c| c.is_some());
    let runs = std::sync::atomic::AtomicUsize::new(0);
    let gate = tokio::sync::Notify::new();
    let decision = || sundayrec_core::tale::SpeechClean {
        hum: None,
        denoise: true,
        dereverb: None,
        declick: false,
        floor_db: -60.0,
    };
    let ask = || {
        book.get_or_measure(Some("f".into()), || async {
            runs.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            gate.notified().await;
            Ok(Some(decision()))
        })
    };
    let (a, b, ()) = tokio::join!(ask(), ask(), async {
        yield_a_few().await;
        gate.notify_waiters();
        gate.notify_one();
    });
    assert_eq!(a.unwrap(), Some(decision()));
    assert_eq!(b.unwrap(), Some(decision()));
    assert_eq!(runs.load(std::sync::atomic::Ordering::SeqCst), 1);
    // And a later ask is served from the cache.
    let c = book
        .get_or_measure(Some("f".into()), || async { panic!("read again") })
        .await;
    assert_eq!(c.unwrap(), Some(decision()));
}

/// An analysis that could not read the file is shared with those already waiting, but is
/// not kept: the next ask tries again (the export is never lost to a failed analysis).
#[tokio::test]
async fn a_failed_analysis_is_not_kept() {
    let book = TaleBook::with_keep(|c| c.is_some());
    let runs = std::sync::atomic::AtomicUsize::new(0);
    for _ in 0..2 {
        let r = book
            .get_or_measure(Some("f".into()), || async {
                runs.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Ok(None)
            })
            .await;
        assert_eq!(r.unwrap(), None);
    }
    assert_eq!(runs.load(std::sync::atomic::Ordering::SeqCst), 2);
}

#[tokio::test]
async fn a_finished_plan_is_not_measured_again() {
    let book = PlanBook::new();
    let runs = std::sync::atomic::AtomicUsize::new(0);
    for _ in 0..3 {
        let p = book
            .get_or_measure(Some("k".into()), || async {
                runs.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Ok(some_plan(-2.0))
            })
            .await
            .unwrap();
        assert_eq!(p.gain_db, -2.0);
    }
    assert_eq!(runs.load(std::sync::atomic::Ordering::SeqCst), 1);
    // Another key is another programme.
    book.get_or_measure(Some("other".into()), || async { Ok(some_plan(1.0)) })
        .await
        .unwrap();
    assert_eq!(book.cached("other").unwrap().gain_db, 1.0);
    assert!(book.flights.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_waiter_takes_over_when_the_measuring_ask_is_dropped() {
    let book = PlanBook::new();
    let runs = std::sync::atomic::AtomicUsize::new(0);
    let never = tokio::sync::Notify::new();
    // The first ask measures and is dropped (a superseded preparation)…
    let mut first = Box::pin(book.get_or_measure(Some("k".into()), || async {
        runs.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        never.notified().await;
        Ok(some_plan(9.0))
    }));
    // …while the second one waits on it, and then measures for itself.
    let mut second = Box::pin(book.get_or_measure(Some("k".into()), || async {
        runs.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(some_plan(4.0))
    }));
    tokio::select! {
        // In order: the first ask must be the one that starts measuring.
        biased;
        _ = &mut first => panic!("the gate never opens"),
        _ = &mut second => panic!("the second ask must wait for the first"),
        () = yield_a_few() => {}
    }
    drop(first);
    assert_eq!(second.await.unwrap().gain_db, 4.0);
    assert_eq!(runs.load(std::sync::atomic::Ordering::SeqCst), 2);
    assert_eq!(book.cached("k").unwrap().gain_db, 4.0);
}

#[tokio::test]
async fn a_failed_measurement_is_not_kept() {
    let book = PlanBook::new();
    let r = book
        .get_or_measure(Some("k".into()), || async {
            Err(AppError::Recording("timeout".into()))
        })
        .await;
    assert!(r.is_err());
    assert!(book.cached("k").is_none());
    assert!(book.flights.lock().unwrap().is_empty());
    let ok = book
        .get_or_measure(Some("k".into()), || async { Ok(some_plan(1.5)) })
        .await;
    assert_eq!(ok.unwrap().gain_db, 1.5);
}

#[tokio::test]
async fn a_newer_preparation_ends_the_older_one() {
    let tx = tokio::sync::watch::channel(0u64).0;
    let never = tokio::sync::Notify::new();
    let old = until_superseded(&tx, never.notified());
    let newer = async {
        yield_a_few().await;
        until_superseded(&tx, async { 7 }).await
    };
    let (old, newer) = tokio::join!(old, newer);
    assert_eq!(old, None, "the older preparation was ended");
    assert_eq!(newer, Some(7));
}

#[cfg(feature = "editor")]
#[test]
fn jingles_are_levelled_when_auto_or_podcast_is_on() {
    let both = resolve_audio_params(true, true, 2.0, 0.0);
    assert_eq!(jingle_level(&both).map(|l| l.trim_db), Some(2.0));
    let auto = resolve_audio_params(false, true, 0.0, 0.0);
    assert!(jingle_level(&auto).is_some_and(|l| l.auto_level));
    let podcast_only = resolve_audio_params(true, false, 0.0, 9.0);
    let l = jingle_level(&podcast_only).unwrap();
    assert!(
        l.auto_level && l.trim_db == 0.0,
        "−16 LUFS, not the raw gain"
    );
    let neither = resolve_audio_params(false, false, 0.0, 9.0);
    assert!(jingle_level(&neither).is_none());
}

fn a_plan() -> LevelPlan {
    LevelPlan {
        integrated_lufs: -20.0,
        planned_gain_db: 4.0,
        true_peak_db: -6.0,
        limiter_needed: false,
        measurable: true,
    }
}

#[tokio::test]
async fn a_newer_level_plan_supersedes_the_older_one() {
    let tx = tokio::sync::watch::channel(0u64).0;
    let never = tokio::sync::Notify::new();
    let old = superseding_level_plan(&tx, async {
        never.notified().await;
        Ok(a_plan())
    });
    let newer = async {
        yield_a_few().await;
        superseding_level_plan(&tx, async { Ok(a_plan()) }).await
    };
    let (old, newer) = tokio::join!(old, newer);
    assert!(matches!(old, Err(AppError::Validation(m)) if m == "level_plan_superseded"));
    assert!(newer.is_ok());
}

#[tokio::test]
async fn an_export_or_recording_cancel_aborts_a_running_level_plan() {
    // The same bump `cancel_listen_prepare` does (export start / recording start).
    let tx = tokio::sync::watch::channel(0u64).0;
    let never = tokio::sync::Notify::new();
    let run = superseding_level_plan(&tx, async {
        never.notified().await;
        Ok(a_plan())
    });
    let cancel = async {
        yield_a_few().await;
        tx.send_modify(|v| *v += 1);
    };
    let (run, ()) = tokio::join!(run, cancel);
    assert!(matches!(run, Err(AppError::Validation(m)) if m == "level_plan_superseded"));
}

#[tokio::test]
async fn cancel_listen_prepare_bumps_the_level_epoch() {
    let before = *level_epoch().borrow();
    cancel_listen_prepare();
    assert!(*level_epoch().borrow() > before);
}

#[tokio::test]
async fn a_cancel_ends_a_running_preparation() {
    let tx = tokio::sync::watch::channel(0u64).0;
    let never = tokio::sync::Notify::new();
    let prep = until_superseded(&tx, never.notified());
    let cancel = async {
        yield_a_few().await;
        tx.send_modify(|v| *v += 1);
    };
    let (prep, ()) = tokio::join!(prep, cancel);
    assert_eq!(prep, None);
}

use super::*;

// The DTOs + the sidecar/inline/cleanup fs seam compile in both feature
// states and ARE exercised in the gate (real tempdir round-trips). The
// ffmpeg-driven entry points are HARDWARE-UNVERIFIED — feature-off they
// return `feature_disabled` (tested here), feature-on they are proven only
// in the smoke test.

/// The cuts draft is hand work: it is replaced by rename, never truncated in
/// place (a new inode proves the former), and no temp is left behind.
#[cfg(unix)]
#[test]
fn write_sidecar_replaces_the_file_atomically() {
    use std::os::unix::fs::MetadataExt;
    let dir = tempfile::tempdir().unwrap();
    let media = dir.path().join("preken.wav").to_string_lossy().into_owned();
    let first = serde_json::json!({ "cuts": [1] });
    assert!(write_sidecar(&media, EditorSidecar::CutsDraft, &first));
    let path = resolve_sidecar(&media, EditorSidecar::CutsDraft).unwrap();
    let ino_before = std::fs::metadata(&path).unwrap().ino();

    let second = serde_json::json!({ "cuts": [1, 2] });
    assert!(write_sidecar(&media, EditorSidecar::CutsDraft, &second));
    assert_ne!(
        std::fs::metadata(&path).unwrap().ino(),
        ino_before,
        "truncated in place instead of replaced by rename"
    );
    assert_eq!(
        read_sidecar(&media, EditorSidecar::CutsDraft).unwrap(),
        Some(second)
    );
    let names: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names.len(), 1, "a temp was left behind: {names:?}");
}

/// Drive `pump_export_progress` with a writer that emits `ticks` progress
/// blocks `every` apart, then (if `then_hang`) goes silent without closing.
#[cfg(feature = "editor")]
async fn pump_with(
    stall_ms: u64,
    ticks: &[f64],
    every_ms: u64,
    then_hang: bool,
) -> (PumpEnd, std::time::Duration) {
    use tokio::io::AsyncWriteExt;
    let (mut tx, mut rx) = tokio::io::duplex(1024);
    let ticks = ticks.to_vec();
    let writer = tokio::spawn(async move {
        for t in ticks {
            let us = (t * 1_000_000.0) as u64;
            let block = format!("out_time_ms={us}\nprogress=continue\n");
            if tx.write_all(block.as_bytes()).await.is_err() {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(every_ms)).await;
        }
        if then_hang {
            tokio::time::sleep(std::time::Duration::from_secs(30)).await;
        }
        // Dropping `tx` closes the stream.
    });
    let started = std::time::Instant::now();
    let end = pump_export_progress(
        &mut rx,
        std::time::Duration::from_millis(stall_ms),
        100.0,
        (0.0, 99.0),
        "encoding",
        &|_, _| {},
    )
    .await;
    writer.abort();
    (end, started.elapsed())
}

// `mock_app` is not built on Windows (see Cargo.toml), nor is `sleep`.
#[cfg(all(feature = "editor", unix))]
#[tokio::test]
async fn a_starting_recording_kills_the_running_export() {
    use tauri::Manager;
    let app = tauri::test::mock_app();
    let handle = app.handle();
    // No engine managed / nothing running: a quiet no-op.
    assert!(!cancel_export_for_recording(handle).await);

    handle.manage(ExportEngine::new());
    assert!(!cancel_export_for_recording(handle).await);

    let child = tokio::process::Command::new("sleep")
        .arg("30")
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    handle.state::<ExportEngine>().hold(child);
    assert!(cancel_export_for_recording(handle).await);
    // The render is gone and the export's own cancel check sees why.
    assert!(handle.state::<ExportEngine>().take().is_none());
    assert!(handle.state::<ExportEngine>().is_cancelled());
}

#[cfg(feature = "editor")]
#[tokio::test]
async fn a_slow_but_moving_export_is_never_killed() {
    // 8 ticks 80 ms apart = ~640 ms in all: far past the 300 ms stall
    // budget, but the output time advances every tick. The old wall-clock
    // cap would have fired.
    let ticks: Vec<f64> = (1..=8).map(f64::from).collect();
    let (end, took) = pump_with(300, &ticks, 80, false).await;
    assert_eq!(end, PumpEnd::Eof);
    assert!(took.as_millis() >= 560, "{took:?}");
}

#[cfg(feature = "editor")]
#[tokio::test]
async fn a_wedged_export_is_killed_after_the_stall_budget() {
    let (end, took) = pump_with(200, &[1.0, 2.0], 20, true).await;
    assert_eq!(end, PumpEnd::Stalled);
    assert!(took.as_millis() < 2_000, "{took:?}");
}

#[cfg(feature = "editor")]
#[tokio::test]
async fn progress_lines_that_do_not_advance_still_stall() {
    // ffmpeg keeps printing but the output time is frozen.
    let (end, _) = pump_with(250, &[5.0; 40], 30, true).await;
    assert_eq!(end, PumpEnd::Stalled);
}

#[cfg(not(feature = "editor"))]
#[tokio::test]
async fn load_is_disabled_without_the_feature() {
    let err = load_recording("/x.mp4").await.unwrap_err();
    assert_eq!(err.code(), "validation");
    assert!(err.to_string().contains("feature_disabled"));
}

#[cfg(not(feature = "editor"))]
#[tokio::test]
async fn peaks_mastering_export_disabled_without_feature() {
    assert!(
        peaks("/x.mp4", |_| {})
            .await
            .unwrap_err()
            .to_string()
            .contains("feature_disabled")
    );
    let req = EditorExportRequest {
        source_token: "t".into(),
        cut_regions: vec![],
        duration: 10.0,
        format: "mp3".into(),
        output_folder_token: None,
        bitrate: None,
        bit_depth: None,
        podcast_audio: false,
        use_intro: false,
        use_outro: false,
        auto_level: false,
        trim_db: 0.0,
        gain_db: 0.0,
        title: None,
        speaker: None,
        description: None,
        album: None,
        date: None,
        video_codec: None,
    };
    let engine = ExportEngine::new();
    let inputs = ResolvedExport {
        source: "/x.mp4".into(),
        intro: None,
        outro: None,
        folder: ExportFolder::Picked("/tmp".into()),
    };
    assert!(
        export(&engine, &req, &inputs, false, |_, _| {})
            .await
            .unwrap_err()
            .to_string()
            .contains("feature_disabled")
    );
}

/// The asset-scope grant is gated like the rest of the editor: feature-off
/// it must refuse WITHOUT running the grant closure, so a build without the
/// editor can never widen the webview's filesystem reach.
#[cfg(not(feature = "editor"))]
#[test]
fn allow_asset_path_disabled_without_feature() {
    let mut granted = false;
    let err = allow_asset_path("/x.wav", |_| {
        granted = true;
        Ok(())
    })
    .unwrap_err();
    assert_eq!(err.code(), "validation");
    assert!(err.to_string().contains("feature_disabled"));
    assert!(!granted, "the grant closure must not run when disabled");
}

/// Feature-on the grant runs for a real file and is refused for a missing
/// one — we never hand the webview a path that isn't there.
#[cfg(feature = "editor")]
#[test]
fn allow_asset_path_grants_existing_file_only() {
    let (_dir, media) = tmp_media();
    let mut granted: Option<std::path::PathBuf> = None;
    allow_asset_path(&media, |p| {
        granted = Some(p.to_path_buf());
        Ok(())
    })
    .expect("existing file is granted");
    assert_eq!(granted.as_deref(), Some(Path::new(&media)));

    let mut ran = false;
    let err = allow_asset_path("/no/such/file.wav", |_| {
        ran = true;
        Ok(())
    })
    .unwrap_err();
    assert_eq!(err.code(), "validation");
    assert!(!ran, "the grant closure must not run for a missing file");
}

/// F2-A-A: the hardware-retry guard must match the bare `cancelled`/
/// `timeout` codes EXACTLY, not a substring of the rendered message —
/// the OTHER failure arm (`ffmpeg failed: <stderr tail>`) can carry up to
/// 500 characters of raw ffmpeg text, and the old `.contains(...)` read
/// either word showing up there as ordinary prose as OUR own code, and
/// silently skipped a software retry the render was entitled to.
#[cfg(feature = "editor")]
#[test]
fn hard_abort_matches_the_bare_code_not_prose_that_mentions_it() {
    assert!(is_hard_abort(&Err(AppError::Recording("cancelled".into()))));
    assert!(is_hard_abort(&Err(AppError::Recording("timeout".into()))));
    assert!(!is_hard_abort(&Err(AppError::Recording(
        "ffmpeg failed: Connection timeout while probing filter graph".into()
    ))));
    assert!(!is_hard_abort(&Err(AppError::Recording(
        "ffmpeg failed: operation cancelled by remote peer".into()
    ))));
    assert!(!is_hard_abort(&Err(AppError::Recording(
        "disk_full: No space left on device".into()
    ))));
    assert!(!is_hard_abort(&Ok("stderr tail".into())));
}

// ── sidecar fs round-trip (gated to neither feature — pure fs) ────────────────

fn tmp_media() -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().expect("tempdir");
    let media = dir.path().join("service.mp3");
    std::fs::write(&media, b"not really audio").expect("write media");
    let p = media.to_string_lossy().into_owned();
    (dir, p)
}

#[test]
fn sidecar_write_read_delete_round_trip() {
    let (_dir, media) = tmp_media();
    // Nothing there yet → read is None.
    assert!(read_sidecar(&media, EditorSidecar::Meta).unwrap().is_none());
    // Write then read back the same JSON.
    let value = serde_json::json!({ "title": "Søndag", "chapters": [] });
    assert!(write_sidecar(&media, EditorSidecar::Meta, &value));
    let back = read_sidecar(&media, EditorSidecar::Meta).unwrap().unwrap();
    assert_eq!(back, value);
    // The sidecar sits next to the media with the dropped-extension stem.
    let expected = std::path::Path::new(&media)
        .parent()
        .unwrap()
        .join("service.meta.json");
    assert!(expected.exists());
    // Delete removes it; a second delete is a clean false.
    assert!(delete_sidecar(&media, EditorSidecar::Meta));
    assert!(!delete_sidecar(&media, EditorSidecar::Meta));
    assert!(read_sidecar(&media, EditorSidecar::Meta).unwrap().is_none());
}

#[test]
fn cuts_draft_and_meta_use_distinct_files() {
    let (_dir, media) = tmp_media();
    let cuts = serde_json::json!({ "cuts": [{ "start": 1.0, "end": 2.0 }], "ts": 5 });
    let meta = serde_json::json!({ "title": "Søndag" });
    assert!(write_sidecar(&media, EditorSidecar::CutsDraft, &cuts));
    assert!(write_sidecar(&media, EditorSidecar::Meta, &meta));
    assert_eq!(
        read_sidecar(&media, EditorSidecar::CutsDraft)
            .unwrap()
            .unwrap(),
        cuts
    );
    assert_eq!(
        read_sidecar(&media, EditorSidecar::Meta).unwrap().unwrap(),
        meta
    );
}

#[test]
fn cleanup_temp_files_removes_only_editor_leftovers() {
    let dir = tempfile::tempdir().expect("tempdir");
    let d = dir.path();
    std::fs::write(d.join("service.mp3"), b"keep").unwrap();
    std::fs::write(d.join("service.mp3.__editor_tmp"), b"x").unwrap();
    std::fs::write(d.join("service.mp3.__editor_bak"), b"x").unwrap();
    std::fs::write(d.join("clip.__editor_tmp.mp4"), b"x").unwrap();
    let removed = cleanup_temp_files(
        &[d.to_string_lossy().into_owned()],
        &export_journal::RenderInFlight::default(),
    );
    assert_eq!(removed, 3);
    assert!(d.join("service.mp3").exists());
    assert!(!d.join("service.mp3.__editor_tmp").exists());
    assert!(!d.join("clip.__editor_tmp.mp4").exists());
}

#[test]
fn the_startup_sweep_removes_stale_delivery_scratch_files_and_spares_a_running_one() {
    let dir = tempfile::tempdir().expect("tempdir");
    let d = dir.path();
    let hidden = d.join(".service_deliver_tmp.mp4");
    let visible = d.join("old_deliver_tmp.mp3"); // the spelling before the dot
    let running = d.join(".live_deliver_tmp.mp3");
    for f in [&hidden, &visible, &running] {
        std::fs::write(f, b"x").unwrap();
    }
    std::fs::write(d.join("service.mp4"), b"keep").unwrap();
    let two_hours_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(7200);
    for f in [&hidden, &visible] {
        std::fs::File::options()
            .write(true)
            .open(f)
            .unwrap()
            .set_modified(two_hours_ago)
            .unwrap();
    }
    let removed = cleanup_temp_files(
        &[d.to_string_lossy().into_owned()],
        &export_journal::RenderInFlight::default(),
    );
    assert_eq!(removed, 2);
    assert!(!hidden.exists() && !visible.exists());
    assert!(
        running.exists(),
        "a file written to just now belongs to a live delivery"
    );
    assert!(d.join("service.mp4").exists());
}

/// The sweep removes ONLY `sundayrec-master-preview-*.mp3`, `sundayrec-playback-proxy-*.m4a`
/// and the staged PCM, and leaves every neighbour in the temp dir untouched — including near
/// misses: the right prefix with the wrong extension, and the right
/// extension without the prefix. Mutation check: neutering
/// `is_preview_temp_name` to `true` deletes the neighbours and fails the
/// keep-assertions; to `false`, the count assertion.
#[test]
fn preview_sweep_removes_only_master_preview_leftovers() {
    let dir = tempfile::tempdir().expect("tempdir");
    let d = dir.path();
    std::fs::write(d.join("sundayrec-master-preview-abc123.mp3"), b"x").unwrap();
    std::fs::write(d.join("sundayrec-master-preview-def456.mp3"), b"x").unwrap();
    // …and the proxy m4a of the versions that transcoded one for the `<audio>` element.
    std::fs::write(d.join("sundayrec-playback-proxy-0192abc.m4a"), b"x").unwrap();
    std::fs::write(d.join("sundayrec-playback-proxy-0192abc.wav"), b"keep").unwrap();
    // Near misses and innocent bystanders that must survive:
    std::fs::write(d.join("sundayrec-master-preview-half.wav"), b"keep").unwrap();
    std::fs::write(d.join("unrelated-preview.mp3"), b"keep").unwrap();
    std::fs::write(d.join("service.mp3"), b"keep").unwrap();
    std::fs::create_dir(d.join("sundayrec-master-preview-imadir.mp3")).unwrap();
    // …and the staged PCM of a crashed mastered export goes too, but only by its exact shape.
    std::fs::write(d.join("sundayrec-export-pcm-0192abc.f32"), b"x").unwrap();
    std::fs::write(d.join("sundayrec-export-pcm-0192abc.wav"), b"keep").unwrap();
    std::fs::write(d.join("somebody-elses.f32"), b"keep").unwrap();

    let removed = cleanup_preview_temp_files(d);
    assert_eq!(removed, 4);
    assert!(!d.join("sundayrec-playback-proxy-0192abc.m4a").exists());
    assert!(d.join("sundayrec-playback-proxy-0192abc.wav").exists());
    assert!(!d.join("sundayrec-export-pcm-0192abc.f32").exists());
    assert!(d.join("sundayrec-export-pcm-0192abc.wav").exists());
    assert!(d.join("somebody-elses.f32").exists());
    assert!(!d.join("sundayrec-master-preview-abc123.mp3").exists());
    assert!(!d.join("sundayrec-master-preview-def456.mp3").exists());
    assert!(d.join("sundayrec-master-preview-half.wav").exists());
    assert!(d.join("unrelated-preview.mp3").exists());
    assert!(d.join("service.mp3").exists());
    // remove_file on a directory fails; the sweep must shrug, not panic.
    assert!(d.join("sundayrec-master-preview-imadir.mp3").exists());

    // Idempotent: a second pass finds nothing.
    assert_eq!(cleanup_preview_temp_files(d), 0);
    // A nonexistent dir is a no-op, not a panic.
    assert_eq!(cleanup_preview_temp_files(&d.join("no-such-dir")), 0);
}

/// E6.5: the startup sweep really does reach the folders the editor writes
/// into — the configured save folder AND the folder of a recording that
/// lives somewhere else entirely (imported, or moved after the fact).
///
/// Before this, `cleanup_temp_files` was reachable only through a Tauri
/// command with zero callers, so a crashed export left a full-size copy of
/// the service on disk forever.
#[tokio::test]
async fn startup_sweep_reaches_the_save_folder_and_every_history_folder() {
    let db_dir = tempfile::tempdir().expect("tempdir");
    let pool = crate::db::store::open_pool(&db_dir.path().join("t.sqlite"))
        .await
        .expect("open_pool");

    let save = tempfile::tempdir().expect("save dir");
    let elsewhere = tempfile::tempdir().expect("imported dir");
    let untouched = tempfile::tempdir().expect("unrelated dir");

    // Litter in all three, plus a real recording that must survive.
    for d in [save.path(), elsewhere.path(), untouched.path()] {
        std::fs::write(d.join("service.mp3"), b"keep").unwrap();
        std::fs::write(d.join("service.mp3.__editor_tmp"), b"x").unwrap();
        std::fs::write(d.join("service.mp3.__editor_bak"), b"x").unwrap();
    }

    let mut settings = crate::settings::load(&pool).await.unwrap();
    settings.save_folder = Some(save.path().to_string_lossy().into_owned());
    crate::settings::save(&pool, settings).await.unwrap();
    // A recording that lives OUTSIDE the save folder.
    crate::db::store::insert_recording(
        &pool,
        crate::db::store::RecordingRow {
            integrated_lufs: None,
            id: String::new(),
            file_path: elsewhere
                .path()
                .join("service.mp3")
                .to_string_lossy()
                .into_owned(),
            device_name: None,
            started_at: 0.0,
            duration_ms: None,
            byte_size: Some(4),
            created_at: 0.0,
            note: None,
        },
    )
    .await
    .unwrap();

    // A private temp dir: the real one is shared with every process on the
    // machine, and its preview sweep would count their files too.
    let temp = tempfile::tempdir().expect("temp dir");
    let removed = startup_sweep_in(&pool, &ExportEngine::new(), temp.path().to_path_buf()).await;
    assert_eq!(removed, 4, "two leftovers in each of the two known folders");
    for d in [save.path(), elsewhere.path()] {
        assert!(d.join("service.mp3").exists(), "the recording survives");
        assert!(!d.join("service.mp3.__editor_tmp").exists());
        assert!(!d.join("service.mp3.__editor_bak").exists());
    }
    // A folder the app knows nothing about is never touched.
    assert!(
        untouched.path().join("service.mp3.__editor_tmp").exists(),
        "the sweep must not wander into folders it was never told about"
    );
}

// ── F2-4b: the export journal reaches the folders the scan cannot ──────────
//
// The scan above is told about two kinds of folder. These tests put the
// file somewhere it was NOT told about — the hand-picked export folder —
// and give the sweep only the journal to find it by.

/// A fresh, migrated pool in its own temp dir.
async fn journal_pool() -> (sqlx::SqlitePool, tempfile::TempDir) {
    let db_dir = tempfile::tempdir().expect("tempdir");
    let pool = crate::db::store::open_pool(&db_dir.path().join("t.sqlite"))
        .await
        .expect("open_pool");
    (pool, db_dir)
}

/// The paths in `pool`'s export journal, oldest first. (Creates the
/// runtime table first, so a journal nothing was ever written to reads as
/// empty rather than as "no such table".)
async fn journalled_paths(pool: &sqlx::SqlitePool) -> Vec<String> {
    export_journal::ensure_table(pool)
        .await
        .expect("the export journal's table");
    export_journal::oldest(pool, 1_000)
        .await
        .expect("read the export journal")
        .into_iter()
        .map(|r| r.path)
        .collect()
}

/// The render temp an export to `dir` would write, as the export builds it.
fn render_temp_in(dir: &std::path::Path, stem: &str, ext: &str) -> String {
    sundayrec_core::editor::editor_tmp_path(&dir.to_string_lossy(), stem, ext)
}

#[tokio::test]
async fn startup_sweep_reaps_a_journalled_temp_in_a_folder_it_would_never_scan() {
    let (pool, _db) = journal_pool().await;
    // Not the save folder (none is set), not a recording's folder (the
    // library is empty): the folder scan has no way to get here.
    let picked = tempfile::tempdir().expect("hand-picked export folder");
    let temp = render_temp_in(picked.path(), "2026-09-27 Preken", "mp3");
    std::fs::write(&temp, b"half a sermon").unwrap();
    // Neighbours that are not the temp: an earlier delivered export, and
    // whatever else the volunteer keeps on that stick.
    std::fs::write(picked.path().join("2026-09-27 Preken.mp3"), b"keep").unwrap();
    std::fs::write(picked.path().join("notater.txt"), b"keep").unwrap();
    export_journal::record(&pool, &temp, crate::util::now_ms())
        .await
        .expect("journal row");

    let os_temp = tempfile::tempdir().expect("private temp dir");
    let removed = startup_sweep_in(&pool, &ExportEngine::new(), os_temp.path().to_path_buf()).await;

    assert_eq!(removed, 1, "exactly the crashed render's temp");
    assert!(!std::path::Path::new(&temp).exists());
    assert!(picked.path().join("2026-09-27 Preken.mp3").exists());
    assert!(picked.path().join("notater.txt").exists());
    assert!(
        journalled_paths(&pool).await.is_empty(),
        "a reaped temp's row is done"
    );

    // A row whose file is already gone — the export cleaned up after all —
    // is dropped too, quietly.
    export_journal::record(&pool, &temp, crate::util::now_ms())
        .await
        .expect("journal row");
    let removed = startup_sweep_in(&pool, &ExportEngine::new(), os_temp.path().to_path_buf()).await;
    assert_eq!(removed, 0);
    assert!(journalled_paths(&pool).await.is_empty());
}

/// The folder scan runs in the background at startup, and an export into
/// the save folder can already be rendering under the same deterministic
/// temp name a crashed render left there. Before the in-flight guard
/// reached the folder scan, the scan deleted the live render, and the
/// export failed with "export produced no output file" (macOS; on Windows
/// an open file cannot be deleted).
///
/// The mutation proof aims here: drop the `unless_claimed_name` around the
/// scan's `remove_file` and the claimed temp is gone.
#[tokio::test]
async fn the_folder_scan_spares_the_temp_a_running_export_renders_into() {
    let (pool, _db) = journal_pool().await;
    let save = tempfile::tempdir().expect("save folder");
    let mut settings = crate::settings::load(&pool).await.unwrap();
    settings.save_folder = Some(save.path().to_string_lossy().into_owned());
    crate::settings::save(&pool, settings).await.unwrap();

    let live = render_temp_in(save.path(), "service_redigert", "mp3");
    std::fs::write(&live, b"being written").unwrap();
    // Litter beside it, which the scan must still take.
    std::fs::write(save.path().join("service.mp3.__editor_bak"), b"x").unwrap();

    // The export claims the path as IT spells the folder — here with a `.`
    // in it, standing in for `/var/…` against the scan's canonical
    // `/private/var/…` (which a macOS temp dir already differs by).
    let engine = ExportEngine::new();
    engine.render_temp.claim(&render_temp_in(
        &save.path().join("."),
        "service_redigert",
        "mp3",
    ));

    let os_temp = tempfile::tempdir().expect("private temp dir");
    let removed = startup_sweep_in(&pool, &engine, os_temp.path().to_path_buf()).await;
    assert_eq!(removed, 1, "the backup, and not the live render");
    assert_eq!(
        std::fs::read(&live).ok().as_deref(),
        Some(&b"being written"[..]),
        "the folder scan must not delete a render that is being written"
    );
    assert!(!save.path().join("service.mp3.__editor_bak").exists());

    // Once the export has let go, the same file is ordinary litter.
    engine.render_temp.release();
    let removed = startup_sweep_in(&pool, &engine, os_temp.path().to_path_buf()).await;
    assert_eq!(removed, 1);
    assert!(!std::path::Path::new(&live).exists());
}

/// The claim that keeps both sweeps away from a render in flight is taken
/// by `TempRender::armed` and given back only once the guard has dropped —
/// AFTER the file it removes is gone. (The real-ffmpeg half of this is in
/// `export_cancel_leaves_no_half_file_or_skips`.)
#[cfg(feature = "editor")]
#[test]
fn temp_render_claims_its_path_until_it_drops() {
    let picked = tempfile::tempdir().expect("hand-picked export folder");
    let temp = render_temp_in(picked.path(), "service_redigert", "mp3");
    std::fs::write(&temp, b"half").unwrap();
    let engine = ExportEngine::new();
    let name = "service_redigert.__editor_tmp.mp3";

    let render = TempRender::armed(&engine, &temp);
    assert!(engine.render_temp.is_claimed_name(name));
    drop(render);
    assert!(!engine.render_temp.is_claimed_name(name));
    assert!(
        !std::path::Path::new(&temp).exists(),
        "and the file is gone"
    );

    // A delivered render gives the claim back too.
    let mut render = TempRender::armed(&engine, &temp);
    render.delivered();
    assert!(engine.render_temp.is_claimed_name(name));
    drop(render);
    assert!(!engine.render_temp.is_claimed_name(name));
}

/// `TempRender` could not remove the temp — on Windows a file the killed
/// ffmpeg still holds open, or a permission error. The export's clean-up
/// must then KEEP the row: it is the only thing that leads the next launch
/// to a temp in a hand-picked folder.
#[cfg(feature = "editor")]
#[tokio::test]
async fn a_temp_still_on_disk_after_the_export_keeps_its_journal_row() {
    let (pool, _db) = journal_pool().await;
    let picked = tempfile::tempdir().expect("hand-picked export folder");
    let engine = ExportEngine::new();
    engine.attach_journal(pool.clone());

    let stuck = render_temp_in(picked.path(), "service_redigert", "mp3");
    std::fs::write(&stuck, b"could not be removed").unwrap();
    engine.journal_render_temp(&stuck).await;
    engine.forget_render_temp().await;
    assert_eq!(
        journalled_paths(&pool).await,
        vec![stuck.clone()],
        "a temp still on disk keeps its row for the startup sweep"
    );

    // The ordinary case beside it: the temp is gone, so its row goes too.
    let gone = render_temp_in(picked.path(), "annen_redigert", "mp3");
    engine.journal_render_temp(&gone).await;
    engine.forget_render_temp().await;
    assert_eq!(journalled_paths(&pool).await, vec![stuck]);
}

/// The row is a claim, never an instruction: a path that is not exactly a
/// render temp the export could have written is left alone, whatever the
/// row says — and the row is dropped so the question is not asked again.
///
/// The mutation proof aims here: drop the shape gate
/// (`is_editor_render_tmp_path` in `export_journal::is_render_temp_path`)
/// and the recording, the delivered export and the sidecar temp below are
/// deleted.
#[tokio::test]
async fn startup_sweep_never_deletes_a_journalled_path_that_is_not_a_render_temp() {
    let (pool, _db) = journal_pool().await;
    let folder = tempfile::tempdir().expect("folder");
    let names = [
        // The recording itself, and a finished export of it.
        "service.mp3",
        "service_redigert.mp3",
        // The sidecar/mastering temp shape: the folder scan may reap it in
        // a folder it was told about; the journal never names one.
        "service.mp3.__editor_tmp",
        // The marker, but an extension no export produces.
        "service.__editor_tmp.exe",
    ];
    for name in names {
        let path = folder.path().join(name);
        std::fs::write(&path, b"keep").unwrap();
        export_journal::record(&pool, &path.to_string_lossy(), 1)
            .await
            .expect("journal row");
    }

    let os_temp = tempfile::tempdir().expect("private temp dir");
    let removed = startup_sweep_in(&pool, &ExportEngine::new(), os_temp.path().to_path_buf()).await;

    assert_eq!(removed, 0, "nothing the journal named was a render temp");
    for name in names {
        assert_eq!(
            std::fs::read(folder.path().join(name)).ok().as_deref(),
            Some(&b"keep"[..]),
            "{name} must survive a row that names it"
        );
    }
    assert!(
        journalled_paths(&pool).await.is_empty(),
        "a refused row is dropped, not asked about on every launch"
    );
}

/// A temp-shaped NAME is not enough: what is at the path must be a regular
/// file. A symlink is described, never followed — its target survives, and
/// so does the link — and a directory is never touched.
#[cfg(unix)]
#[tokio::test]
async fn startup_sweep_does_not_follow_a_journalled_symlink_or_touch_a_directory() {
    let (pool, _db) = journal_pool().await;
    let folder = tempfile::tempdir().expect("folder");
    let elsewhere = tempfile::tempdir().expect("the link's target folder");

    let target = elsewhere.path().join("precious.wav");
    std::fs::write(&target, b"the only copy").unwrap();
    let link = render_temp_in(folder.path(), "service_redigert", "mp3");
    std::os::unix::fs::symlink(&target, &link).unwrap();

    let dir = render_temp_in(folder.path(), "service_redigert", "wav");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(std::path::Path::new(&dir).join("inside.wav"), b"keep").unwrap();

    for path in [&link, &dir] {
        export_journal::record(&pool, path, 1)
            .await
            .expect("journal row");
    }
    let os_temp = tempfile::tempdir().expect("private temp dir");
    let removed = startup_sweep_in(&pool, &ExportEngine::new(), os_temp.path().to_path_buf()).await;

    assert_eq!(removed, 0);
    assert_eq!(
        std::fs::read(&target).ok().as_deref(),
        Some(&b"the only copy"[..]),
        "the symlink's target must survive"
    );
    assert!(
        std::fs::symlink_metadata(&link).is_ok(),
        "a symlink is not a render temp, so not even the link is removed"
    );
    assert!(std::path::Path::new(&dir).join("inside.wav").exists());
    assert!(journalled_paths(&pool).await.is_empty());
}

/// A failed export journals its temp, and drops the row on the way out —
/// it may not leave a row behind for a file that is not there. No ffmpeg
/// needed: the render fails at the spawn, AFTER the temp was journalled.
#[cfg(feature = "editor")]
#[test]
fn a_failed_export_leaves_no_journal_row() {
    use crate::media::ffmpeg::tests::ENV_LOCK;

    let rt = tokio::runtime::Runtime::new().unwrap();
    let (pool, _db) = rt.block_on(journal_pool());
    let src_dir = tempfile::tempdir().expect("source folder");
    let picked = tempfile::tempdir().expect("hand-picked export folder");
    let src = src_dir.path().join("service.wav");
    std::fs::write(&src, b"not really audio").unwrap();
    let missing = src_dir.path().join("no-such-ffmpeg");

    let engine = ExportEngine::new();
    engine.attach_journal(pool.clone());
    let req = EditorExportRequest {
        source_token: "t".into(),
        cut_regions: Vec::new(),
        duration: 2.0,
        format: "mp3".into(),
        output_folder_token: None,
        bitrate: None,
        bit_depth: None,
        podcast_audio: false,
        use_intro: false,
        use_outro: false,
        auto_level: false,
        trim_db: 0.0,
        gain_db: 0.0,
        title: None,
        speaker: None,
        description: None,
        album: None,
        date: None,
        video_codec: None,
    };
    let err = {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: serialised by ENV_LOCK; removed before releasing it.
        unsafe {
            std::env::set_var("SUNDAYREC_FFMPEG", &missing);
            std::env::set_var("SUNDAYREC_FFPROBE", &missing);
        }
        let inputs = ResolvedExport {
            source: src.to_string_lossy().into_owned(),
            intro: None,
            outro: None,
            folder: ExportFolder::Picked(picked.path().to_string_lossy().into_owned()),
        };
        let result = rt.block_on(export(&engine, &req, &inputs, false, |_, _| {}));
        unsafe {
            std::env::remove_var("SUNDAYREC_FFMPEG");
            std::env::remove_var("SUNDAYREC_FFPROBE");
        }
        result.expect_err("an export with no ffmpeg to run cannot succeed")
    };
    assert!(err.to_string().contains("export spawn"), "{err}");
    assert!(
        rt.block_on(journalled_paths(&pool)).is_empty(),
        "a failed export must not leave a journal row behind"
    );
    assert_eq!(
        std::fs::read_dir(picked.path()).unwrap().count(),
        0,
        "and no file either"
    );
}

// ── One level stage: the level is not in the chain ───────────────────────────
//
// `build_pre_chain` is the clean-up + speech chain only. Pure — no ffmpeg — asserted
// on the returned stages, not on rendered audio.

#[cfg(feature = "editor")]
#[test]
fn build_pre_chain_has_no_level_stage() {
    let preset = sundayrec_core::mastering::podcast_preset();
    assert!(build_pre_chain(None, None).unwrap().is_empty());
    let c = build_pre_chain(Some(&preset), None).unwrap();
    assert_eq!(
        c,
        sundayrec_core::chain::Chain::from_master_preset(&preset).unwrap(),
        "the speech chain, and no gain stage ahead of it"
    );
}

/// Old requests and persisted state carry no level fields (or `gainDb: null`): they mean
/// «Auto-nivå» at −16 LUFS, trim 0 — so the default output loudness is unchanged.
#[test]
fn requests_without_level_fields_mean_auto_level() {
    let old: EditorExportRequest = serde_json::from_value(serde_json::json!({
        "sourceToken": "t", "cutRegions": [], "duration": 60.0, "format": "mp3",
        "bitrate": null, "bitDepth": null, "podcastAudio": true, "gainDb": null,
    }))
    .unwrap();
    assert!(old.auto_level);
    assert_eq!((old.trim_db, old.gain_db), (0.0, 0.0));
    let old: EditorMasterPreviewRequest = serde_json::from_value(serde_json::json!({
        "sourceToken": "t", "startSec": 0.0, "durationSec": 20.0,
    }))
    .unwrap();
    assert!(old.auto_level && !old.podcast_audio);
    assert_eq!((old.trim_db, old.gain_db), (0.0, 0.0));
    // And what the new renderer sends is read as sent.
    let new: EditorExportRequest = serde_json::from_value(serde_json::json!({
        "sourceToken": "t", "cutRegions": [], "duration": 60.0, "format": "mp3",
        "bitrate": null, "bitDepth": null,
        "autoLevel": false, "trimDb": 2.5, "gainDb": 7.0,
    }))
    .unwrap();
    assert!(!new.auto_level);
    assert_eq!((new.trim_db, new.gain_db), (2.5, 7.0));
}

/// The level stage is independent of «Podkastklar lyd»: both modes plan through the same
/// `LevelSpec`, and the request carries it into the audio decisions as sent (clamped).
#[cfg(feature = "editor")]
#[test]
fn the_level_stage_is_independent_of_podcast_audio() {
    for podcast in [false, true] {
        let a = resolve_audio_params(podcast, true, 2.0, 99.0);
        assert!(a.level.auto_level);
        assert_eq!(a.level.trim_db, 2.0);
        assert_eq!(a.level.gain_db, 24.0, "the raw gain clamps to +24");
        assert_eq!(a.preset.is_some(), podcast);
        let a = resolve_audio_params(podcast, false, 9.0, -3.0);
        assert!(!a.level.auto_level);
        assert_eq!((a.level.trim_db, a.level.gain_db), (6.0, -3.0));
    }
    // Off + raw 0 dB is the file as recorded: nothing to measure.
    assert!(
        resolve_audio_params(false, false, 0.0, 0.0)
            .level
            .is_identity()
    );
    assert!(
        !resolve_audio_params(false, true, 0.0, 0.0)
            .level
            .is_identity()
    );
}

/// Export and listening plan the level through ONE function: for any measurement and any
/// choice the preview's plan (`listen_plan`'s `level.plan`) is the export's.
#[cfg(feature = "editor")]
#[test]
fn export_and_preview_plan_the_same_level() {
    use sundayrec_core::loudness::Loudness;
    let m = Loudness {
        integrated_lufs: -27.0,
        range_lu: 6.0,
        true_peak_dbtp: -4.0,
        sample_peak_dbfs: -4.5,
    };
    for (auto, trim, gain) in [(true, 0.0, 0.0), (true, -3.0, 5.0), (false, 0.0, 9.0)] {
        let export = EditorExportRequest {
            auto_level: auto,
            trim_db: trim,
            gain_db: gain,
            ..export_request_for_params()
        };
        let preview = EditorMasterPreviewRequest {
            source_token: "t".into(),
            podcast_audio: false,
            auto_level: auto,
            trim_db: trim,
            gain_db: gain,
            start_sec: 0.0,
            duration_sec: 20.0,
            cut_regions: Vec::new(),
            full_length_sec: None,
        };
        assert_eq!(
            export.audio_params().level.plan(&m),
            preview.audio_params().level.plan(&m),
            "auto={auto} trim={trim} gain={gain}"
        );
    }
    // The listening bakes the neutral point; the slider then supplies trim/gain live.
    let preview = EditorMasterPreviewRequest {
        source_token: "t".into(),
        podcast_audio: false,
        auto_level: true,
        trim_db: 4.0,
        gain_db: 8.0,
        start_sec: 0.0,
        duration_sec: 20.0,
        cut_regions: Vec::new(),
        full_length_sec: None,
    };
    let n = preview.for_listening();
    assert!(n.auto_level);
    assert_eq!((n.trim_db, n.gain_db), (0.0, 0.0));
    // The baked gain (to −16) plus the live trim IS the export's gain (to −16 + trim).
    let baked = n.audio_params().level.plan(&m).gain_db;
    let full = preview.audio_params().level.plan(&m).gain_db;
    assert!((baked + 4.0 - full).abs() < 1e-9, "{baked} + 4 = {full}");
}

/// `editor_level_plan`'s numbers, from a measurement.
#[test]
fn level_plan_reports_gain_peak_and_limiter() {
    use sundayrec_core::loudness::Loudness;
    let m = |i: f64, tp: f64| Loudness {
        integrated_lufs: i,
        range_lu: 5.0,
        true_peak_dbtp: tp,
        sample_peak_dbfs: tp,
    };
    let p = level_plan_from(&m(-30.0, -20.0));
    assert!(p.measurable && !p.limiter_needed);
    assert_eq!(p.integrated_lufs, -30.0);
    assert!((p.planned_gain_db - 14.0).abs() < 1e-9, "−30 LUFS → +14 dB");
    assert_eq!(p.true_peak_db, -20.0);
    let p = level_plan_from(&m(-30.0, -3.0));
    assert!(p.limiter_needed, "−3 + 14 passes −1 dBTP");
    let p = level_plan_from(&m(f64::NEG_INFINITY, f64::NEG_INFINITY));
    assert!(!p.measurable);
    assert_eq!((p.integrated_lufs, p.planned_gain_db), (0.0, 0.0));
    // The wire shape the renderer codes against.
    assert_eq!(
        serde_json::to_value(level_plan_from(&m(-30.0, -20.0))).unwrap(),
        serde_json::json!({
            "integratedLufs": -30.0, "plannedGainDb": 14.0, "truePeakDb": -20.0,
            "limiterNeeded": false, "measurable": true
        })
    );
}

/// M2R #3: the windowed preview and the export decide the chain from the same choice. For
/// each thing the sound step can send — «Podkastklar lyd» off, on, on with cleaning — both
/// request types give the same parameters and, built, the same chain.
#[cfg(feature = "editor")]
#[test]
fn preview_and_export_get_identical_chain_params() {
    use sundayrec_core::tale::{Mains, SpeechClean};
    let clean = SpeechClean {
        hum: Some(Mains::Hz50),
        denoise: true,
        dereverb: None,
        declick: false,
        floor_db: -60.0,
    };
    for on in [false, true] {
        let mut export = export_request_for_params();
        export.podcast_audio = on;
        let preview = EditorMasterPreviewRequest {
            source_token: "t".into(),
            podcast_audio: on,
            auto_level: false,
            trim_db: 0.0,
            gain_db: 0.0,
            start_sec: 0.0,
            duration_sec: 20.0,
            cut_regions: Vec::new(),
            full_length_sec: None,
        };
        let e = export.audio_params();
        let p = preview.audio_params();
        assert_eq!(e, p, "podcast_audio={on}: the parameters differ");
        let build = |a: &AudioParams| {
            let clean = a.tale.then_some(&clean);
            build_pre_chain(a.preset.as_ref(), clean).unwrap()
        };
        assert_eq!(
            build(&e),
            build(&p),
            "podcast_audio={on}: the chains differ"
        );
    }

    // …and each carries what it should, so the test cannot pass by both being empty.
    let mut ex = export_request_for_params();
    let a = ex.audio_params();
    assert!(a.preset.is_none() && !a.tale, "off is the file as recorded");
    assert!(build_pre_chain(a.preset.as_ref(), None).unwrap().is_empty());
    ex.podcast_audio = true;
    let a = ex.audio_params();
    assert!(a.tale, "on is «Tale» plus the speech-clear preset");
    assert_eq!(a.preset.unwrap().id, "speech-clear");
}

/// A bare export request for the parameter tests (nothing but the fields they set).
#[cfg(feature = "editor")]
fn export_request_for_params() -> EditorExportRequest {
    EditorExportRequest {
        source_token: "t".into(),
        cut_regions: Vec::new(),
        duration: 60.0,
        format: "wav".into(),
        output_folder_token: None,
        bitrate: None,
        bit_depth: None,
        podcast_audio: false,
        use_intro: false,
        use_outro: false,
        auto_level: false,
        trim_db: 0.0,
        gain_db: 0.0,
        title: None,
        speaker: None,
        description: None,
        album: None,
        date: None,
        video_codec: None,
    }
}

/// The dead-channel warning names the silent side, and nothing for mono, a healthy pair or
/// a recording with no samples.
#[test]
fn the_dead_side_is_named_from_measured_levels() {
    use sundayrec_core::levels::ChannelLevels;
    let lv = |pl: f64, pr: Option<f64>, rl: f64, rr: Option<f64>| {
        Some(ChannelLevels {
            peak_db_left: pl,
            peak_db_right: pr,
            rms_db_left: Some(rl),
            rms_db_right: rr,
        })
    };
    assert_eq!(
        dead_side_of(lv(-70.0, Some(-6.0), -80.0, Some(-24.0))).as_deref(),
        Some("left")
    );
    assert_eq!(
        dead_side_of(lv(-6.0, Some(-90.0), -24.0, Some(-100.0))).as_deref(),
        Some("right")
    );
    assert_eq!(dead_side_of(lv(-6.0, Some(-8.0), -24.0, Some(-26.0))), None);
    assert_eq!(dead_side_of(lv(-6.0, None, -24.0, None)), None, "mono");
    assert_eq!(dead_side_of(None), None);
}

/// B3a: what the analysis found goes between the channel repair and the preset's own chain,
/// and nothing is added when it found nothing.
#[test]
fn tale_said_carries_the_codes_in_chain_order_and_marks_an_unread_file() {
    use sundayrec_core::tale::{Mains, SpeechClean};
    let all = SpeechClean {
        hum: Some(Mains::Hz50),
        denoise: true,
        dereverb: Some(40.0),
        declick: true,
        floor_db: -60.0,
    };
    let d = tale_said_from(Some(&all));
    assert!(d.analysed);
    assert_eq!(d.said, ["hum", "clicks", "noise", "reverb"]);

    let clean = SpeechClean {
        hum: None,
        denoise: false,
        dereverb: None,
        declick: false,
        floor_db: -60.0,
    };
    let d = tale_said_from(Some(&clean));
    assert!(d.analysed && d.said.is_empty(), "analysed, nothing done");

    let d = tale_said_from(None);
    assert!(!d.analysed && d.said.is_empty(), "unread is not «clean»");
}

#[cfg(feature = "editor")]
#[test]
fn build_pre_chain_puts_the_tale_cleaning_in_front_of_the_preset() {
    use sundayrec_core::chain::Chain;
    use sundayrec_core::tale::{Mains, SpeechClean};
    let preset = sundayrec_core::mastering::podcast_preset();
    let clean = SpeechClean {
        hum: Some(Mains::Hz50),
        denoise: true,
        dereverb: None,
        declick: false,
        floor_db: -60.0,
    };
    let c = build_pre_chain(Some(&preset), Some(&clean)).unwrap();
    let ids: Vec<&str> = c.stages().iter().map(|s| s.id()).collect();
    assert_eq!(&ids[..2], ["dehum", "denoise"]);
    assert_eq!(
        &c.stages()[2..],
        Chain::from_master_preset(&preset).unwrap().stages()
    );
    // Nothing found: the chain is exactly what it was.
    let none = SpeechClean {
        hum: None,
        denoise: false,
        dereverb: None,
        declick: false,
        floor_db: -60.0,
    };
    assert_eq!(
        build_pre_chain(Some(&preset), Some(&none)).unwrap(),
        build_pre_chain(Some(&preset), None).unwrap()
    );
}

// ── derived caches (P3): the peaks sidecar ───────────────────────
//
// The cache KEY is (format version, file size, file mtime). These exercise
// the read/write seam + every miss reason on a real filesystem; the
// compute-then-hit round trip through ffmpeg lives in `ffmpeg_smoke`.

/// The cache-key pair for a path, as the seam derives it.
#[cfg(feature = "editor")]
fn stat_of(path: &str) -> (u64, u64) {
    media_stat(path).expect("the test media file exists")
}

#[cfg(feature = "editor")]
fn peaks_cache_for(media: &str, peaks: Vec<u8>) -> PeaksCache {
    let (size_bytes, mtime_ms) = stat_of(media);
    PeaksCache {
        version: EDITOR_CACHE_VERSION,
        size_bytes,
        mtime_ms,
        per_sec: sundayrec_core::editor::PEAKS_PER_SEC,
        peaks,
    }
}

/// Write a cache struct the way the seam does (compact, via the raw writer).
#[cfg(feature = "editor")]
fn put_cache<T: Serialize>(media: &str, sidecar: EditorSidecar, value: &T) {
    let json = serde_json::to_string(value).expect("cache serialises");
    assert!(write_sidecar_raw(media, sidecar, &json));
}

#[cfg(feature = "editor")]
#[test]
fn peaks_cache_lands_next_to_the_recording_and_round_trips() {
    let (_dir, media) = tmp_media();
    let cache = peaks_cache_for(&media, vec![0, 51, 128, 255]);
    put_cache(&media, EditorSidecar::Peaks, &cache);

    // `<stem>.peaks.json`, beside the media, exactly like the meta sidecar.
    let expected = std::path::Path::new(&media)
        .parent()
        .unwrap()
        .join("service.peaks.json");
    assert!(
        expected.exists(),
        "cache should be at {}",
        expected.display()
    );

    let back: PeaksCache = read_sidecar_typed(&media, EditorSidecar::Peaks).unwrap();
    assert_eq!(back.peaks, vec![0, 51, 128, 255]);
    assert_eq!(back.per_sec, 100);
}

#[cfg(feature = "editor")]
#[test]
fn peaks_cache_is_written_compactly_not_one_line_per_peak() {
    // Pretty-printing a 2 h cache means ~720 000 lines. The raw writer exists
    // precisely to avoid that, so hold it to it.
    let (_dir, media) = tmp_media();
    put_cache(
        &media,
        EditorSidecar::Peaks,
        &peaks_cache_for(&media, vec![7; 500]),
    );
    let path = std::path::Path::new(&media)
        .parent()
        .unwrap()
        .join("service.peaks.json");
    let raw = std::fs::read_to_string(path).unwrap();
    assert_eq!(raw.lines().count(), 1, "the cache must be one compact line");
}

#[cfg(feature = "editor")]
#[test]
fn peaks_cache_hits_only_for_the_exact_same_file() {
    let (_dir, media) = tmp_media();
    let (size, mtime) = stat_of(&media);
    put_cache(
        &media,
        EditorSidecar::Peaks,
        &peaks_cache_for(&media, vec![255, 0, 128]),
    );

    // Same size + mtime + version → hit, dequantised back to 0..1.
    let hit = read_peaks_cache(&media, size, mtime).expect("fresh cache hits");
    assert_eq!(hit.len(), 3);
    assert!((hit[0] - 1.0).abs() < 1e-6);
    assert_eq!(hit[1], 0.0);

    // A different size or a different mtime is a DIFFERENT recording as far
    // as the cache is concerned — re-recorded over the same name, restored
    // from a backup, re-exported in place.
    assert!(read_peaks_cache(&media, size + 1, mtime).is_none());
    assert!(read_peaks_cache(&media, size, mtime + 1).is_none());
}

#[cfg(feature = "editor")]
#[test]
fn peaks_cache_misses_on_a_bumped_mtime_after_a_rewrite() {
    // The realistic invalidation: the file on disk actually changes.
    let (_dir, media) = tmp_media();
    put_cache(
        &media,
        EditorSidecar::Peaks,
        &peaks_cache_for(&media, vec![10, 20, 30]),
    );
    let (size, mtime) = stat_of(&media);
    assert!(read_peaks_cache(&media, size, mtime).is_some());

    // Rewrite the media (different content ⇒ different size and/or mtime).
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(&media, b"a completely different recording").unwrap();
    let (size2, mtime2) = stat_of(&media);
    assert!(
        read_peaks_cache(&media, size2, mtime2).is_none(),
        "a rewritten file must not reuse the old waveform"
    );
}

#[cfg(feature = "editor")]
#[test]
fn peaks_cache_misses_on_corrupt_or_older_format() {
    let (_dir, media) = tmp_media();
    let (size, mtime) = stat_of(&media);
    let path = std::path::Path::new(&media)
        .parent()
        .unwrap()
        .join("service.peaks.json");

    // Truncated / not-JSON-at-all: a half-written cache from a crash.
    std::fs::write(&path, b"{\"version\":1,\"peaks\":[1,2").unwrap();
    assert!(read_peaks_cache(&media, size, mtime).is_none());
    std::fs::write(&path, b"not json").unwrap();
    assert!(read_peaks_cache(&media, size, mtime).is_none());

    // Right shape, older format version → recompute rather than draw garbage.
    let mut old = peaks_cache_for(&media, vec![1, 2, 3]);
    old.version = EDITOR_CACHE_VERSION - 1;
    put_cache(&media, EditorSidecar::Peaks, &old);
    assert!(read_peaks_cache(&media, size, mtime).is_none());

    // Right shape + version, but written at a different peak rate: the
    // waveform would no longer line up with the timeline.
    let mut wrong_rate = peaks_cache_for(&media, vec![1, 2, 3]);
    wrong_rate.per_sec = 50;
    put_cache(&media, EditorSidecar::Peaks, &wrong_rate);
    assert!(read_peaks_cache(&media, size, mtime).is_none());
}

/// The load-bearing claim of the whole phase: on a cache hit `peaks()`
/// returns the cached values and NEVER runs ffmpeg. Proven twice over — the
/// sentinel values come back verbatim, and the "media" here is a text file
/// ffmpeg could not possibly decode, so any spawn would surface as an error.
#[cfg(feature = "editor")]
#[test]
fn peaks_answers_from_the_cache_without_touching_ffmpeg() {
    let (_dir, media) = tmp_media();
    // A shape no decoder would ever produce from "not really audio".
    put_cache(
        &media,
        EditorSidecar::Peaks,
        &peaks_cache_for(&media, vec![255, 0, 255, 0, 17]),
    );

    let got = tokio::runtime::Runtime::new()
        .unwrap()
        .block_on(peaks(&media, |_| {}))
        .expect("a cache hit must not need ffmpeg");
    assert_eq!(got.sample_rate, 8000);
    assert_eq!(got.peaks.len(), 5);
    assert!((got.peaks[0] - 1.0).abs() < 1e-6);
    assert_eq!(got.peaks[1], 0.0);
    assert!((got.peaks[4] - 17.0 / 255.0).abs() < 1e-6);
}

#[cfg(feature = "editor")]
#[test]
fn cache_reads_are_missing_file_errors_not_silent_empties() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    assert!(
        rt.block_on(peaks("/no/such/file.wav", |_| {}))
            .unwrap_err()
            .to_string()
            .contains("file_not_found")
    );
}

#[cfg(feature = "editor")]
#[test]
fn legacy_editor_temp_dirs_are_swept_only_once_stale() {
    // The old peaks path created one of these per editor open and never
    // removed it — each holding a full 8 kHz WAV of the recording.
    let root = tempfile::tempdir().unwrap();
    let leaked = root.path().join("sundayrec-editor-0192deadbeef");
    std::fs::create_dir_all(&leaked).unwrap();
    std::fs::write(leaked.join("peaks.wav"), b"RIFF....").unwrap();
    let mine = root.path().join("sundayrec-playback-proxy-1.m4a");
    std::fs::write(&mine, b"x").unwrap();
    let innocent = root.path().join("com.apple.something");
    std::fs::create_dir_all(&innocent).unwrap();

    // Fresh dirs are left alone — a concurrent older build may still hold one.
    assert_eq!(
        sweep_legacy_editor_temp_dirs_in(root.path(), STALE_TEMP_DIR_AGE),
        0
    );
    assert!(leaked.exists());

    // Past the age threshold it goes, WITH its contents, and nothing else is
    // touched.
    assert_eq!(
        sweep_legacy_editor_temp_dirs_in(root.path(), std::time::Duration::ZERO),
        1
    );
    assert!(!leaked.exists());
    assert!(mine.exists(), "the proxy sweep owns those, not this one");
    assert!(innocent.exists(), "unrelated temp dirs must survive");
}

#[test]
fn cancel_export_with_nothing_running_is_false() {
    // The cancel button is always live in the UI; pressing it with no export
    // in flight must be a calm no-op, not an error.
    let engine = ExportEngine::new();
    let was = tokio::runtime::Runtime::new()
        .unwrap()
        .block_on(cancel_export(&engine))
        .unwrap();
    assert!(!was);
}

/// A cancel that lands BETWEEN two export passes finds an empty child slot.
/// It must still be remembered, or the next pass spawns as if the user had
/// never pressed Avbryt (the mastered export's probe / measure-plan /
/// jingle-probe gaps are seconds wide on a long service).
#[test]
fn cancel_export_is_remembered_when_no_child_is_parked() {
    let engine = ExportEngine::new();
    assert!(!engine.is_cancelled(), "a fresh engine is not cancelled");

    let rt = tokio::runtime::Runtime::new().unwrap();
    // Nothing to kill…
    assert!(!rt.block_on(cancel_export(&engine)).unwrap());
    // …but the intent survives the gap.
    assert!(engine.is_cancelled());

    // And the NEXT export clears it — the engine is long-lived managed
    // state, so a sticky flag would abort every later export instantly.
    engine.reset_cancel();
    assert!(!engine.is_cancelled());
}

// ── F2-A-B: one export at a time ────────────────────────────────────────
//
// The double-click the gransking found: two `editor_export` calls on the
// same engine. B's `reset_cancel()` clears A's cancel, B's `hold()` DROPS
// A's child (and `kill_on_drop(true)` SIGKILLs its ffmpeg), A then takes
// B's child and reports success on a truncated file while B reports
// "cancelled" on a whole one. The claim below is what makes the second call
// never get that far.

#[test]
fn a_second_export_cannot_claim_a_busy_engine() {
    let engine = ExportEngine::new();
    let first = engine.try_begin().expect("a fresh engine is free");
    assert!(
        engine.try_begin().is_none(),
        "a second export must be refused while the first holds the engine"
    );
    // MUTATION PROBE: swap `compare_exchange` for a load-then-store and
    // this line still passes — but drop `try_begin`'s claim entirely and
    // the assert above goes green on a guard that guards nothing.
    drop(first);
}

#[test]
fn the_engine_is_free_again_once_the_slot_drops() {
    let engine = ExportEngine::new();
    {
        let _slot = engine.try_begin().expect("free");
        assert!(engine.try_begin().is_none());
    }
    assert!(
        engine.try_begin().is_some(),
        "an export that ENDED must not leave the engine busy forever"
    );
}

/// The reason the claim is RAII and not an `end()` at the bottom of
/// `export`: that function returns early through `?` a dozen times (a
/// missing input, an unsupported format, an empty cut plan, every cancel
/// check, every ffmpeg failure). A release reachable only by falling off
/// the end would turn the first failed export into an app that refuses to
/// export at all until it is restarted.
#[test]
fn an_export_that_fails_midway_still_frees_the_engine() {
    let engine = ExportEngine::new();

    fn fails_after_claiming(engine: &ExportEngine) -> AppResult<()> {
        let _slot = engine
            .try_begin()
            .ok_or_else(|| AppError::Validation("export_already_running".into()))?;
        Err(AppError::Validation("invalid_format: ogg".into()))
    }

    assert!(fails_after_claiming(&engine).is_err());
    assert!(
        fails_after_claiming(&engine).is_err(),
        "the second attempt must reach the SAME failure, not the busy guard"
    );
    assert!(engine.try_begin().is_some());
}

/// The refusal's wire code. `AppError::Validation` serialises as
/// `"validation: export_already_running"`, and the renderer matches the
/// LEADING snake code (`errorCode`, R3-C) against `EXPORT_ERROR_KEYS` in
/// `app/editor/export-core.ts`, where the row maps it to
/// `editor.errExportAlreadyRunning`. Reword the string here and the
/// sentence a volunteer reads goes silent, so pin it.
#[test]
fn the_busy_refusal_uses_the_code_the_renderer_translates() {
    let engine = ExportEngine::new();
    let _held = engine.try_begin().expect("free");
    let refused: AppResult<()> = engine
        .try_begin()
        .map(|_| ())
        .ok_or_else(|| AppError::Validation("export_already_running".into()));
    assert_eq!(
        refused.unwrap_err().to_string(),
        "validation: export_already_running"
    );
}

/// F2-11: the low-disk refusal crosses IPC with `disk_low_for_export` as
/// the LEADING code, which is the half `exportErrorKey` matches on. The
/// detail after it is free prose for the log — the shell never renders it,
/// and it must not be what decides which sentence is shown.
///
/// The shell's side of this seam is pinned in
/// `app/editor/export-core.test.ts`; each side has its own test, because
/// neither one is wrong alone.
#[test]
fn the_low_disk_refusal_uses_the_code_the_renderer_translates() {
    let refused = AppError::Recording("disk_low_for_export: 120 MB free, ~980 MB needed".into());
    let rendered = refused.to_string();
    assert!(
        rendered.starts_with("recording error: disk_low_for_export:"),
        "the leading code is what the shell matches; got {rendered}"
    );
    // The guard's own decision, on the numbers that sentence reports.
    use sundayrec_core::editor::{EXPORT_DISK_HEADROOM_BYTES, export_disk_is_low};
    assert!(export_disk_is_low(120_000_000, Some(980_000_000)));
    assert!(!export_disk_is_low(
        980_000_000 + EXPORT_DISK_HEADROOM_BYTES,
        Some(980_000_000)
    ));
}

/// The progress phase codes cross the IPC boundary as bare strings and are
/// matched by LITERAL in the renderer (`legacy/renderer/pages/editor/
/// export-params.ts` → `EXPORT_PHASE_MEASURING` / `EXPORT_PHASE_ENCODING`,
/// asserted there by `export-params.test.ts`). Renaming one side silently
/// downgrades the export label to the encoding fallback, which no type
/// checker catches; this pins the wire values so a rename breaks loudly.
#[test]
fn export_phase_codes_match_the_renderer_literals() {
    assert_eq!(EXPORT_PHASE_MEASURING, "measuring");
    assert_eq!(EXPORT_PHASE_ENCODING, "encoding");
}

// ── Real-ffmpeg editor smoke test (feature-on; skips without the sidecar) ─────
//
// Generates a 2 s lavfi A/V file, then drives the editor's REAL `export` seam
// (cut + encode to mp3) against it and ffprobes the result is a valid,
// non-empty mp3 stream. Mirrors `format_matrix_produces_valid_files_or_skips`
// in `media/ffmpeg.rs`: it skips cleanly when the bundled sidecars aren't
// fetched (the sandboxed gate), so it never reddens CI. HARDWARE-FREE — lavfi
// needs no devices — but HARDWARE-UNVERIFIED in that it only runs where the
// real ffmpeg is present.
#[cfg(feature = "editor")]
mod ffmpeg_smoke;
