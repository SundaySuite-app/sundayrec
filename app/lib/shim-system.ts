// The app and the machine: folders, notifications, updates, logs, telemetry, health.

import type { Settings } from "../../legacy/bindings/Settings";
import { recentFailures, type IpcFailure } from "./ipc-failures-core";
import { errorCode } from "./error-code-core";
import {
  notifier,
  invoke,
  ipcFailures,
  call,
  quietAction,
  ipcErrText,
} from "./shim-ipc";
import { emitLocal, type UpdateStatus } from "./shim-events";

/** This file's part of `window.api`. */
export const systemApi: Record<string, unknown> = {
  // ── Observability (E2.4) ─────────────────────────────────────────────────
  // "Siste IPC-feil" for the diagnose surface. Synchronous and local: this is
  // renderer-side memory, not a backend call, so it still answers when the
  // backend is the thing that is broken — which is the only time it matters.
  getRecentIpcFailures: (): IpcFailure[] => recentFailures(ipcFailures),

  // ── File dialogs / the OS file manager ─────────────────────────────────
  //
  // The webview holds NO `opener:` permission: the plugin's reveal had no scope
  // at all, and its open_path had a scope nobody configured, so the tray's
  // «Åpne opptaksmappen» was refused on every click (and the refusal swallowed
  // here). Both now go through Rust commands that decide what may be shown —
  // see `src-tauri/src/commands/recordings_open.rs`.
  // «Velg mappe …» for opptaksmappen: RUST åpner mappevelgeren, sjekker mappa
  // og lagrer `saveFolder` selv — ingen sti går noen vei, og `settings_save`
  // rører ikke mappa (src-tauri/src/commands/settings.rs). Svaret er de
  // lagrede innstillingene (`null` = avbrutt). Kaster aldri: en avvisning
  // reiser som `{ ok: false, error }`, så siden kan si hvilken regel
  // (`save_folder_*`).
  settingsPickSaveFolder: async () => {
    try {
      const settings = await invoke<Settings | null>(
        "settings_pick_save_folder",
      );
      return { ok: true, settings: settings ?? null };
    } catch (e) {
      console.warn("[api-shim] settings_pick_save_folder failed", e);
      return { ok: false, error: ipcErrText(e) };
    }
  },
  // No argument: the backend resolves the recordings folder itself (the
  // configured one, or `<Documents>/SundayRec` — the old call was skipped when
  // no folder was configured, which is the default). Through `call`, so a
  // failure is recorded AND toasted: the tray has no screen of its own to say
  // it on. `()` arrives as `null`; only the fallback is `false`.
  //
  // A folder that does not exist yet is the ordinary first-run case (the
  // recorder creates it on the first recording) or a disk that is not plugged
  // in — said in those words, not as «something did not answer».
  openFolder: async () =>
    (await call<null | false>(
      "recordings_open_folder",
      undefined,
      false,
      (e) =>
        errorCode(e) === "recordings_folder_missing"
          ? notifier
              .current()
              .t(
                "error.recordingsFolderMissing",
                "Opptaksmappen finnes ikke ennå. Den lages når det første opptaket starter. Ligger den på en ekstern disk, må du sjekke at disken er koblet til.",
              )
          : null,
    )) !== false,
  // «Vis i Finder» names a THING Rust knows, never a path (B-family): a history
  // row's id, or the token the export's result carried. The backend looks the
  // file up itself and refuses what it does not know.
  revealRecording: async (recordingId: string) =>
    quietAction("recordings_reveal", { recordingId }),
  revealExport: async (exportToken: string) =>
    quietAction("recordings_reveal_export", { exportToken }),

  // ── OS notifications ────────────────────────────────────────────────────
  //
  // A failed read is "unknown", not "granted": a card that turns green because
  // the question could not be asked would be the one lie this card exists to
  // avoid.
  notificationPermission: async () =>
    call<
      import("../../legacy/bindings/NotificationPermission").NotificationPermission
    >("notification_permission", undefined, "unknown"),
  notificationRequestPermission: async () =>
    call<
      import("../../legacy/bindings/NotificationPermission").NotificationPermission
    >("notification_request_permission", undefined, "unknown"),
  notificationSendTest: async () => {
    try {
      await invoke("notification_send_test");
      return true;
    } catch (e) {
      console.warn("[api-shim] notification_send_test failed", e);
      return false;
    }
  },
  notificationOpenSettings: async () => {
    try {
      await invoke("notification_open_settings");
      return true;
    } catch (e) {
      console.warn("[api-shim] notification_open_settings failed", e);
      return false;
    }
  },

  // ── App / updates ───────────────────────────────────────────────────────
  getAppVersion: async () =>
    (await call<{ version?: string }>("app_info", undefined, {})).version ??
    "—",
  // The menubar tray renders its labels in Rust. Since R4 the backend COULD
  // read `settings.language` from sqlite itself, but the tray must also follow
  // a locale change the moment it happens (and the "follow the OS" null case
  // is resolved renderer-side), so i18n.ts keeps pushing the effective code
  // here on every locale load. Best-effort — a build without the `tray`
  // feature answers with a no-op.
  traySetLanguage: async (code: string) => {
    try {
      await invoke("tray_set_language", { code });
    } catch (e) {
      console.debug("[api-shim] tray_set_language unavailable", e);
    }
  },
  checkForUpdates: async (opts?: { background?: boolean }) => {
    const background = opts?.background === true;
    // The hourly timer does not announce «checking»: it may be refused below
    // without asking anyone, and a phase announced with no answer to follow it
    // would stay on «checking» for good.
    if (!background) emitLocal("update-checking");
    try {
      // `background` is how Rust tells the timer from the owner's button: the
      // timer is refused there while the STORED «auto update» is off, whatever
      // this page believes about the setting.
      const st = await invoke<UpdateStatus>("update_check", { background });
      if (st.phase === "idle") {
        // Refused without a network call (auto update is off): nothing was
        // asked, so there is no answer to show — and none is invented.
        return { available: false };
      }
      if (st.phase === "available") {
        emitLocal("update-available", {
          version: st.version,
          notes: st.notes ?? null,
        });
        return { available: true, version: st.version };
      }
      if (st.phase === "error") {
        emitLocal("update-error", st.message ?? "error");
        return { available: false };
      }
      emitLocal("update-not-available");
      return { available: false };
    } catch (e) {
      emitLocal("update-error", String(e));
      return { available: false };
    }
  },
  installUpdate: async () => {
    // Ask the backend to relaunch, with a visible state and a dead-man's
    // switch: if this process is still alive N seconds after asking, the
    // restart did NOT happen — surface that instead of silence (the recurring
    // 0.4.2→0.4.4 failure mode was precisely a no-op restart button). On a
    // SUCCESSFUL relaunch the process dies and the timer never fires.
    const requestRelaunch = async (): Promise<boolean> => {
      emitLocal("update-restarting");
      const deadMans = setTimeout(
        () => emitLocal("update-error", "restart_failed"),
        6000,
      );
      try {
        await invoke("update_relaunch");
        // macOS: the backend arms the `open`-helper and exits — this promise
        // normally never resolves. If it does, keep the dead-man's switch
        // armed; reaching the timeout means we are provably still running.
        return true;
      } catch (e) {
        clearTimeout(deadMans);
        emitLocal("update-error", String(e));
        return false;
      }
    };
    let timer: ReturnType<typeof setInterval> | undefined;
    try {
      // "Restart & install" after a completed download must RELAUNCH, not
      // re-enter the download pipeline. (The 0.4.2 bug: this always re-ran
      // download_and_install, whose re-check could fail — e.g. the pre-release
      // /releases/latest 404 — and every non-ready outcome returned silently,
      // so clicking the restart button did nothing visible.)
      const cur = await invoke<UpdateStatus>("update_status").catch(() => null);
      if (cur?.phase === "readyToInstall") {
        return await requestRelaunch();
      }
      // Poll the engine status for download progress while the install runs.
      timer = setInterval(() => {
        void invoke<UpdateStatus>("update_status")
          .then((st) => {
            if (st.phase === "downloading")
              emitLocal("update-download-progress", { percent: st.percent });
            else if (st.phase === "readyToInstall")
              emitLocal("update-downloaded", {
                version: st.version,
                notes: st.notes ?? null,
              });
          })
          .catch(() => {});
      }, 400);
      const st = await invoke<UpdateStatus>("update_download_install");
      clearInterval(timer);
      if (st.phase === "readyToInstall") {
        emitLocal("update-downloaded", {
          version: st.version,
          notes: st.notes ?? null,
        });
        return await requestRelaunch();
      }
      if (st.phase === "upToDate") {
        emitLocal("update-not-available");
        return false;
      }
      // Anything else (error / a phase we don't expect here) is a FAILED
      // install attempt — surface it instead of returning a silent success.
      emitLocal(
        "update-error",
        ("message" in st ? st.message : null) ??
          `unexpected update phase: ${st.phase}`,
      );
      return false;
    } catch (e) {
      if (timer !== undefined) clearInterval(timer);
      emitLocal("update-error", String(e));
      return false;
    }
  },
  logsReveal: async () => {
    try {
      await invoke("logs_reveal");
      return true;
    } catch (e) {
      console.warn("[api-shim] logs_reveal failed", e);
      return false;
    }
  },
  // Clamped server-side to logfile::TAIL_MAX_BYTES (512 KB) no matter what is
  // asked for. Empty string is a valid answer ("nothing logged yet"), so this
  // goes through `call()` with an empty-string fallback rather than throwing.
  logsTail: async (maxBytes: number) =>
    call<string>("logs_tail", { maxBytes }, ""),
  // A1b — the notices file the installers ship. A missing file is `null`, not
  // "" : an empty page would read as «there are no licences», which is the one
  // wrong answer here. Logged, not toasted: the caller owns the sentence.
  licensesNotices: async () => {
    try {
      const text = await invoke<string>("licenses_notices");
      return text.length > 0 ? text : null;
    } catch (e) {
      console.warn("[api-shim] licenses_notices failed", e);
      return null;
    }
  },

  // ── Telemetry (E3.6) — opt-in, anonymous, off by default ────────────────
  // Every command here is documented in src-tauri/src/commands/telemetry.rs;
  // none of them takes or returns a path, a name, or anything else that could
  // identify a person, a church or a recording. The rest of the surface
  // (preview payload, queue status, delete-my-data) is wired in E3.7.
  telemetryConsentGet: async () =>
    call<import("../../legacy/bindings/TelemetryConsent").TelemetryConsent>(
      "telemetry_consent_get",
      undefined,
      // The same "absent means no" default the backend's own state machine
      // uses (crates/sundayrec-core/telemetry/consent.rs) — a failed read
      // must never look like an active grant. `version`/`currentVersion` are
      // 0 rather than a guessed real number: this fallback only fires when
      // the IPC itself is broken, and it has no business pretending to know
      // the live schema version.
      {
        status: "never-asked",
        version: 0,
        decidedAt: null,
        currentVersion: 0,
        needsPrompt: true,
        active: false,
      },
    ),
  // `null` on a real IPC failure — NEVER a fabricated TelemetryConsent. The
  // whole point of "ask once" is that a lost answer has to be asked again, so
  // a caller that swallowed this into a fake "recorded" state could tell the
  // user their choice was saved when it was not.
  telemetryConsentSet: async (granted: boolean) => {
    try {
      return await invoke<
        import("../../legacy/bindings/TelemetryConsent").TelemetryConsent
      >("telemetry_consent_set", { granted });
    } catch (e) {
      console.warn("[api-shim] telemetry_consent_set failed", e);
      return null;
    }
  },

  // ── Telemetry (E3.7) — the settings-panel surface: preview, queue, delete ─
  // "Vis hva som sendes" — the REAL next payload as pretty JSON. `null` ONLY
  // on a genuine IPC failure, never a fabricated payload: telemetry_preview_
  // payload's own doc comment (src-tauri/src/commands/telemetry.rs) is
  // explicit that a mock here would be a promise about code that never runs,
  // which is worse than showing nothing.
  telemetryPreviewPayload: async () => {
    try {
      return await invoke<
        import("../../legacy/bindings/TelemetryPreview").TelemetryPreview
      >("telemetry_preview_payload");
    } catch (e) {
      console.warn("[api-shim] telemetry_preview_payload failed", e);
      return null;
    }
  },
  // "Slett mine data", the local half: retires the install id. `false` only
  // on a real failure — the caller must not claim success it cannot back up.
  telemetryRegenerateInstallId: async () => {
    try {
      await invoke("telemetry_regenerate_install_id");
      return true;
    } catch (e) {
      console.warn("[api-shim] telemetry_regenerate_install_id failed", e);
      return false;
    }
  },

  // ── Health probes ───────────────────────────────────────────────────────
  // Two commands that existed since the port and were never called from
  // anywhere. `media_permissions` is the one that matters: a denied microphone
  // makes the device open fail generically and avfoundation emit "Input/output
  // error", so the user was told the device was MISSING when macOS was simply
  // refusing it. AVFoundation knew all along.
  mediaPermissions: async () =>
    call<import("../../legacy/bindings/MediaPermissions").MediaPermissions>(
      "media_permissions",
      undefined,
      { camera: "unknown", microphone: "unknown" },
    ),
  ffmpegHealth: async () =>
    call<import("../../legacy/bindings/FfmpegHealth").FfmpegHealth>(
      "ffmpeg_health",
      undefined,
      {
        available: true, // unknown ⇒ don't manufacture an alarm
        version: null,
        path: "",
      },
    ),

  // Whether the OS login item is REALLY registered. The System tab used to show
  // the stored boolean, which drifts the moment a user removes the login item
  // by hand (or a migration/reinstall drops it) — a checkbox claiming scheduled
  // recordings survive a reboot when they don't.
  getLaunchAtLogin: async () =>
    call<boolean>("get_launch_at_login", undefined, false),
};
