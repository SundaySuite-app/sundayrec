// Recording: disk, start and stop, pre-roll, levels, and the audio and video devices.

import type { RecorderStatePayload } from "../../legacy/bindings/RecorderStatePayload";
import type { ManualStartRequest } from "../../legacy/bindings/ManualStartRequest";
import type { CameraFormatUpdate } from "../../legacy/bindings/CameraFormat";
import { recordFailure } from "./ipc-failures-core";
import {
  Channel,
  invoke,
  ipcFailures,
  call,
  quietAction,
  ipcErrText,
} from "./shim-ipc";

/** This file's part of `window.api`. */
export const recordApi: Record<string, unknown> = {
  // ── Disk / recording ────────────────────────────────────────────────────
  // get_disk_space returns { freeBytes } (camelCase) — exactly what home.ts reads.
  getDiskSpace: async () =>
    call("get_disk_space", undefined, { freeBytes: null, totalBytes: null }),
  // Recording: ONE call, carrying only what the renderer decides — a name, a
  // cap, the video toggle. Rust plans everything else (folder, file name,
  // format, device, channels) from the persisted settings, through the same
  // composition the scheduler uses.
  //
  // ⚠️ Never the recording's opts, and never a path. Until the fix for
  // security finding E1 this asked `plan_recording_opts` for the full opts and
  // handed them straight back to `start_recording` — so the file the recorder
  // wrote was whatever string came over IPC, and a compromised page could
  // have pointed a recording at a login item. `start_recording` now takes a
  // `ManualStartRequest`, which has no field a path could land in, and plans
  // for itself (`src-tauri/src/commands/recorder.rs`); its golden tests prove
  // the engine gets byte-identical opts to the old round trip. The exact body
  // sent here is pinned by `api-shim-record.test.ts` and, from the Rust side,
  // by `the_shims_payload_is_the_request`.
  startRecordingNow: async (opts: unknown) => {
    const o = (opts ?? {}) as {
      customName?: string;
      maxMinutes?: number;
      videoEnabled?: boolean;
    };
    // The same three values, with the same coercions, the old
    // `plan_recording_opts` call sent.
    const request: ManualStartRequest = {
      customName: o.customName || null,
      maxMinutes: o.maxMinutes ?? null,
      video: !!o.videoEnabled,
    };
    try {
      await invoke("start_recording", { request });
      return { ok: true };
    } catch (e) {
      // AppError serializes to {code,message} (NOT an Error), so the old
      // `String(e)` produced "[object Object]". Surface the message — it carries
      // the granular code `translateNativeError` localizes (e.g. "no_save_folder").
      return { ok: false, error: ipcErrText(e) };
    }
  },
  // WRITE — bare invoke, rejection travels (R3-B house rule: a write that
  // fails must REJECT, never answer a fabricated success). The old
  // `call(…, true)` turned a FAILED stop
  // into `true`: recording.ts then waited politely for a terminal event that
  // was never coming instead of running its own teardown catch.
  stopRecordingNow: async () =>
    invoke("stop_recording", undefined).then(() => true),
  // ── Auto-stop, owned by the recorder ───────────────────────────────────
  //
  // The overlay has always SHOWN the deadline («Stopper av seg selv om 12:04»)
  // and never been able to move it: the two commands were registered in Rust,
  // classified as unreachable in the reachability baseline, and had no door.
  // `manualMaxMinutes` defaults to 0, so it only bit a rig that had turned the
  // safety net ON — and then it bit in the middle of the service.
  //
  // WRITES, so rejection travels (same house rule as `stopRecordingNow`): the
  // deadline the UI draws comes back from the engine on `recording://state`,
  // and a fabricated success here would leave the countdown ticking towards a
  // stop the user believes they cancelled.
  recordingExtendAutostop: async (minutes: number) =>
    invoke<void>("recording_extend_autostop", { minutes }),
  recordingCancelAutostop: async () =>
    invoke<void>("recording_cancel_autostop", undefined),
  // A READ, so the `call()` fallback (`null`) is right where the two WRITES
  // above must reject: nothing here can lie about a change that never
  // happened, it can only fail to learn a number the next `recording://state`
  // transition would have supplied anyway.
  //
  // F2-T1: the third command from the "no door" sentence above, and the one
  // the Aug 23 «Frivilligen først» rewrite (#156) dropped without a
  // replacement — the other two got their door back in the paragraph above;
  // this one sat unreachable ever since. Its job, then and now: rehydrate the
  // countdown at the ONE moment `isRecording` flips true with NO
  // `recording://state` payload to read a deadline from — a manual start
  // (before the engine's first transition arrives) and a scheduler/crash-
  // recovery start (`recording-overlay-start`, which carries no payload at
  // all). `RecordingOverlay.tsx`'s mount effect calls this now.
  recordingScheduledStopMs: async () =>
    call<number | null>("recording_scheduled_stop_ms", undefined, null),
  // F2-T5: the WHOLE state, once, at boot.
  //
  // `recording://state` fires on transitions and a stable recording has none,
  // and Tauri's `emit()` only reaches listeners that were already subscribed.
  // A webview reloaded mid-service therefore starts from nothing and stays
  // there until the auto-stop an hour later — «klar» painted over an engine
  // that owns the microphone. This is the one question that fills that gap;
  // the answer goes through the same reduction as the event
  // (`applyStatePayload`, `app/state/recording.ts`).
  //
  // A READ, so `call()`'s fallback is right — and `null` is the PESSIMISTIC
  // one on purpose: it means "we did not learn anything", not "idle". A
  // fabricated `{ state: "idle" }` here would be this file telling the shell
  // that no recording is running, which is the exact lie the command exists to
  // stop. The caller leaves its belief alone on `null`.
  recordingSnapshot: async () =>
    call<RecorderStatePayload | null>("recording_snapshot", undefined, null),
  // ── Pre-roll rolling buffer ────────────────────────────────────────────
  // `start_recording` has always harvested a pre-roll clip, but nothing ever
  // started the loop that produces one — so `preRollSeconds` captured nothing.
  // `preroll_start` answers `false` when the BACKEND's settings say pre-roll is
  // off or no device matched, which is what the Home chip reports (never a
  // claim that the buffer is running when it isn't). See preroll-lifecycle.ts
  // for why this is behind an opt-in.
  prerollStart: async () => call<boolean>("preroll_start", undefined, false),
  prerollStop: async () => {
    try {
      await invoke("preroll_stop");
    } catch (e) {
      console.warn("[api-shim] preroll_stop failed", e);
    }
  },
  prerollStatus: async () =>
    call<import("../../legacy/bindings/PrerollStatus").PrerollStatus>(
      "preroll_status",
      undefined,
      {
        active: false,
        channels: 0,
      },
    ),
  // Engine-side VU metering: starts the cpal stream on the device (negotiated
  // FULL channel count — a Qu-5's 32, not getUserMedia's 2) and streams
  // `vu-levels` events (~30/s, one peak+RMS entry per native channel) until
  // stopVu. Returns the negotiated channel count — the channel grid's width.
  startVu: async (deviceName: string | null) =>
    invoke<number>("start_vu", { deviceName }),
  stopVu: async () => invoke<void>("stop_vu"),
  // run_preflight returns Vec<PreflightFinding> directly; old code reads { findings }.
  runPreflight: async () => ({
    findings: await call<
      import("../../legacy/bindings/PreflightFinding").PreflightFinding[]
    >("run_preflight", undefined, []),
  }),

  // ── Audio / video devices ───────────────────────────────────────────────
  // The unified, backend-tagged input list: ASIO devices first (Windows, when a
  // driver is present), then the host's CoreAudio/WASAPI devices, with the
  // WASAPI stereo-pair shadow of an ASIO interface de-duplicated. This is the
  // ONLY device enumeration the renderer has — `enumerateDevices()` needed a
  // getUserMedia grant to reveal labels, and that blink-open made the webview a
  // microphone owner every time a picker rendered (audio/capture.ts).
  listAudioDevices: async () =>
    call<import("../../legacy/bindings/TaggedAudioInput").TaggedAudioInput[]>(
      "list_audio_devices",
      undefined,
      [],
    ),
  // list_devices → { video_inputs: FfmpegDevice[] }; old renderer wants
  // { name, index }[]. FfmpegDevice already carries both fields.
  //
  // ⚠️ REJECTS on a failed read instead of answering with an empty list.
  //
  // The fallback used to be `{}`, so a command that never answered came back as
  // "no cameras" — and the screen then told a volunteer to check a cable that
  // was fine, when the real answer was a camera permission nobody had granted.
  // Two different problems with two different next steps, rendered identically.
  // `null` is the sentinel (the Rust command returns a struct, never null), so
  // the failure still goes through `call()` — E2.4's ring and its rate-limited
  // toast are unchanged — and the CALLER gets to know. `state/devices.ts` is
  // the one caller: it still lands on an empty list, but it also raises
  // `videoDevicesFailed`, which is what the camera preview reads.
  listVideoDevices: async () => {
    const inv = await call<{
      video_inputs?: { name: string; index: number }[];
    } | null>("list_devices", undefined, null);
    if (inv === null) throw new Error("list_devices did not answer");
    return (inv.video_inputs ?? []).map((d) => ({
      name: d.name,
      index: d.index,
    }));
  },
  // Probe what the selected camera can actually capture, to gate the
  // resolution/fps UI. `token` is the device index (avfoundation) or name.
  // Returns null on failure → caller offers everything.
  getCameraCapabilities: async (token: string) =>
    call("get_camera_capabilities", { deviceToken: token }, null),
  // The live camera picture, made in Rust from the camera session the recording
  // records from (C4a/C4b) — before AND during a recording, one session. Each
  // message on `onFrame` is one JPEG, at most 1280 px wide, up to 30 per second
  // (the camera's own rate; braked under load — see `camera/preview.rs`).
  //
  // ⚠️ NOT through `call()`: a failure here is not "something in the
  // background did not answer" (the generic toast) — the picture says what
  // went wrong itself («Kameratilgang nektet», «svarte ikke»), so the error
  // text is returned for it to read. The failure still lands in the ring.
  // Callers share ONE session (`ui/CameraPreview/camera-feed.ts`).
  cameraPreviewStart: async (
    token: string,
    onFrame: (jpeg: ArrayBuffer) => void,
  ): Promise<{ ok: true } | { ok: false; error: string }> => {
    try {
      const onFrameChannel = new Channel<ArrayBuffer>();
      onFrameChannel.onmessage = onFrame;
      await invoke<void>("camera_preview_start", {
        deviceToken: token,
        onFrame: onFrameChannel,
      });
      return { ok: true };
    } catch (e) {
      console.warn("[api-shim] camera_preview_start failed", e);
      recordFailure(
        ipcFailures,
        "camera_preview_start",
        ipcErrText(e),
        Date.now(),
      );
      return { ok: false, error: ipcErrText(e) };
    }
  },
  cameraPreviewStop: async (): Promise<void> => {
    await quietAction("camera_preview_stop");
  },
  // The format the camera session delivers right now (`CameraFormatUpdate`:
  // `{ seq, format }`), or null.
  // Quiet on purpose — NOT `call()`: a backend without the command (or no
  // session yet) is "format unknown", which the picture handles by showing no
  // chip; a toast about it would be noise.
  cameraCurrentFormat: async (): Promise<CameraFormatUpdate | null> => {
    try {
      return (
        (await invoke<CameraFormatUpdate | null>("camera_current_format")) ??
        null
      );
    } catch {
      return null;
    }
  },
};
