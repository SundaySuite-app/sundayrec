// Events from the backend, and the updater events the shim makes itself.

import { listen, type UnlistenFn } from "@tauri-apps/api/event";

// Old Electron `on(channel)` → Tauri event name. Channels with no Rust emitter
// (tray-*, update-*, …) fall through to a no-op subscription.
//
// `backend-warning` was the one entry deliberately left OUT by the 2026-08-05
// channel audit: its consumer in pages/home.ts was live, but no src-tauri
// emitter existed under any name, and mapping it to the nearest-looking channel
// would only have manufactured wrong warnings. As of Fase 2 the backend really
// does emit — `crate::notify::warn` on `backend://warning`, from four sources
// (pre-roll gave up, crash recovery skipped a file, the configured device is
// missing, the disk is filling) — so the channel is mapped for real.
const EVENT_MAP: Record<string, string> = {
  // The format the camera actually delivers (`CameraFormat`,
  // `ui/CameraPreview/camera-format-core.ts`).
  "camera-format": "camera://format",
  "backend-warning": "backend://warning",
  "recording-overlay-start": "recording://started",
  "recording-overlay-stop": "recording://state",
  "recording-finished": "recording://finished",
  "recording-error": "recording://error",
  "recording-warning": "recording://warning",
  // Non-terminal: the stop-on-silence detector's early warning, ahead of the
  // auto-stop timeout. Was emitted by the backend (RecordingEvent {code:
  // "silence_detected", …} from both capture engines) but unmapped here, so
  // users with stop-on-silence enabled got no warning before the auto-stop —
  // consumed in pages/recording.ts alongside recording-warning.
  "recording-silence": "recording://silence",
  "recording-quality": "recording://quality",
  "recording-progress": "recording://progress",
  "recording-levels": "recording://levels",
  "vu-levels": "vu://levels",
  "recording-reconnecting": "recording://reconnecting",
  "recording-reconnected": "recording://reconnected",
  "recording-device-substituted": "recording://device-substituted",
  "editor-export-progress": "editor://export-progress",
  // B5b: what the playback engine tells the sound step (position, end, underrun, …).
  "editor-listen": "editor://listen",
  // Fase 9: the editor pass that used to run for minutes behind a spinner. Carries
  // `EditorDecodeProgress { fraction }` and drives the loading screen.
  "editor-peaks-progress": "editor://peaks-progress",
};

// Per-event payload ADAPTERS: the Tauri backend emits typed Rust structs whose
// field names (snake_case) / shapes differ from the old Electron IPC payloads
// the ported handlers expect. Each adapter reshapes the payload to what the
// legacy handler reads. (Found by the IPC-seam audit.)
const EVENT_ADAPTERS: Record<string, (p: unknown) => unknown> = {
  // RecordingProgress { bytes_written } → handler reads `bytes`.
  "recording-progress": (p) => {
    const d = (p ?? {}) as { bytes_written?: number };
    return { ...d, bytes: d.bytes_written };
  },
  // RecordingFinished { file_path, has_video } → handler reads `path`. There's no
  // split-restart signal in the Tauri event, so a finished recording always
  // hides the overlay + offers "open in editor" (splitRestart: false).
  "recording-finished": (p) => {
    const d = (p ?? {}) as { file_path?: string };
    return { ...d, path: d.file_path, splitRestart: false };
  },
  // RecordingEvent { code, message } → handler also reads `error` for the
  // localized native-error mapping.
  "recording-error": (p) => {
    const d = (p ?? {}) as { code?: string; message?: string };
    return { ...d, error: d.code };
  },
  // Same payload shape as recording-error — a NON-terminal classified error
  // (the backend reconnect policy retries; the session continues).
  "recording-warning": (p) => {
    const d = (p ?? {}) as { code?: string; message?: string };
    return { ...d, error: d.code };
  },
};

const off = () => {}; // unsubscribe stub

// ── Updater bridge ──────────────────────────────────────────────────────────
// The Tauri updater commands are POLLED (update_status / update_check /
// update_download_install / update_relaunch) rather than event-emitting, so the
// shim synthesizes the Electron-style `update-*` events the renderer listens for
// (see general-page.ts). These channels have no Rust emitter, so `on()` keeps
// their callbacks in this local registry and `checkForUpdates`/`installUpdate`
// drive them.
export type UpdateStatus =
  | { phase: "idle" | "checking" | "upToDate" }
  | { phase: "available"; version: string; notes?: string | null }
  | { phase: "downloading"; version: string; percent: number }
  | { phase: "readyToInstall"; version: string; notes?: string | null }
  | { phase: "error"; message?: string };
const LOCAL_CHANNELS = new Set([
  "update-checking",
  "update-available",
  "update-not-available",
  "update-download-progress",
  "update-downloaded",
  "update-restarting",
  "update-error",
]);
const localListeners: Record<string, Array<(p: unknown) => void>> = {};
export function emitLocal(channel: string, payload?: unknown): void {
  for (const fn of localListeners[channel] ?? []) {
    try {
      fn(payload);
    } catch {
      /* a listener error must not break the updater flow */
    }
  }
}

/**
 * `listen()` failed for a channel — say so ONCE, then stay quiet.
 *
 * `listen` from `@tauri-apps/api/event` reaches `__TAURI_INTERNALS__` DIRECTLY,
 * so OUTSIDE Tauri (a plain `vite --mode app` browser, or any page without the
 * e2e harness) every subscription rejects. Until now the `.then()` carried no
 * `.catch`, which made each one an unhandled promise rejection: four of them on
 * boot, in red, in a console people are supposed to be reading for real
 * problems — and, since `app/state/global-error.ts` listens for
 * `unhandledrejection`, a shell that reported a global error before it had
 * finished waking up.
 *
 * Inside Tauri `listen` does not reject, so this changes NOTHING about the
 * shipped app. The only visible difference is that a browser boot stops
 * shouting, and that `window.api.on()` keeps its promise either way: it always
 * returns an unsubscribe that is safe to call.
 *
 * Once per CHANNEL, not once per call: a component that mounts and unmounts
 * twenty times would otherwise log twenty identical lines and bury the one
 * channel that is genuinely missing an emitter.
 */
const listenFailedChannels = new Set<string>();
export function warnListenFailedOnce(channel: string, err: unknown): void {
  if (listenFailedChannels.has(channel)) return;
  listenFailedChannels.add(channel);
  // `warn`, not `error`: without a Tauri backend this is the EXPECTED state,
  // not a failure — the same call `status/next-recording.ts` already makes.
  console.warn(
    `[api-shim] listen("${channel}") feilet — ingen hendelser kommer fram`,
    err,
  );
}

/** Test-only: forget which channels have already warned. */
export function __resetListenWarnings(): void {
  listenFailedChannels.clear();
}

/** This file's part of `window.api`. */
export const eventsApi: Record<string, unknown> = {
  // ── Event subscriptions ─────────────────────────────────────────────────
  // Map the old Electron channel to its Tauri event and forward the payload.
  // Unknown channels (no Rust emitter yet) return a harmless no-op unsubscribe.
  on: (channel: string, fn: (...args: unknown[]) => void) => {
    // Frontend-synthesized updater channels (no Rust emitter) — keep locally.
    if (LOCAL_CHANNELS.has(channel)) {
      (localListeners[channel] ??= []).push(fn as (p: unknown) => void);
      return () => {
        localListeners[channel] = (localListeners[channel] ?? []).filter(
          (g) => g !== fn,
        );
      };
    }
    const evt = EVENT_MAP[channel];
    if (!evt) return off;
    let unlisten: UnlistenFn | undefined;
    let cancelled = false;
    const adapt = EVENT_ADAPTERS[channel];
    const ready = listen(evt, (e) => fn(adapt ? adapt(e.payload) : e.payload))
      .then((u) => {
        if (cancelled) u();
        else unlisten = u;
      })
      .catch((err) => warnListenFailedOnce(channel, err));
    const unsubscribe = () => {
      cancelled = true;
      unlisten?.();
    };
    // Registration is asynchronous: a caller that must not miss anything
    // between «subscribed» and «asked» awaits this (never rejects).
    unsubscribe.ready = ready;
    return unsubscribe;
  },
};
