// window.api shim — maps the OLD Electron preload surface onto the Tauri backend.
//
// Loaded as a module script BEFORE ./main.ts in index.html, so `window.api`
// exists before the renderer boots.
//
// Most methods below are wired to real Tauri `invoke()` commands (the contract
// is documented in reference/hooks.ts + reference/bindings). Each wired method
// calls the backend through `call()` and falls back to a safe default on any
// error, so a missing/mismatched command degrades to the old empty-state
// instead of throwing. A handful of methods are still deliberate stubs — no
// Rust command backs them (yet, or ever, for a feature that didn't survive the
// port) — and return a fixed value; those are called out inline where they sit.
//
// Each area has its own file: `shim-ipc` (the way into the backend),
// `shim-events`, `shim-settings`, `shim-plan`, `shim-library`, `shim-record`,
// `shim-system`, `shim-editor` and `shim-drag-drop`. This file puts them
// together as `window.api` and runs what has to happen at boot.
//
// NOTE: NOTHING in the renderer opens an audio input device any more. Audio
// metering and audio-device enumeration are both backend-only:
//   1. Every meter (Home, Direkte, onboarding, the channel grid) reads ONE
//      backend VU session via startVu/stopVu + the `vu-levels` event, shared
//      through audio/vu-feed.ts. getUserMedia capped a device at 2 channels and
//      — worse — left WebKit holding a multi-channel input in that 2-channel
//      format long after the meter was "stopped" (the 2026-07-31 Qu-5 incident).
//   2. The recording overlay's meter is driven by the ACTIVE RECORDING's own
//      `recording://levels` telemetry (see pages/recording.ts), so the mic keeps
//      exactly one owner for the whole take.
//   3. Audio input devices come from `list_audio_devices` (below); only the
//      CAMERA preview is still client-side getUserMedia (pages/home.ts), which
//      is a video device and never contends for the microphone.
import type { Settings } from "../../legacy/bindings/Settings";
import { notifier, invoke } from "./shim-ipc";
import { eventsApi } from "./shim-events";
import { VERIFY_GOTO, syncLaunchAtLogin, settingsApi } from "./shim-settings";
import { libraryApi } from "./shim-library";
import { planApi } from "./shim-plan";
import { recordApi } from "./shim-record";
import { systemApi } from "./shim-system";
import { editorApi } from "./shim-editor";
import { installDragDropBridge } from "./shim-drag-drop";

export { setShimNotifier } from "./shim-ipc";
export { __resetListenWarnings } from "./shim-events";

const api: Record<string, unknown> = {
  ...systemApi,
  ...settingsApi,
  ...planApi,
  ...libraryApi,
  ...recordApi,
  ...editorApi,
  ...eventsApi,
};

(window as unknown as Record<string, unknown>).api = api;

// Keep the OS login item in sync with the persisted launch-at-login flag on
// boot (re-registers if the OS dropped it; idempotent otherwise). Reads the
// backend store — a failed read syncs nothing rather than syncing a guess.
// (The old boot-time settings_save "seed" is gone with the bridge: sqlite IS
// the store now, so there is nothing to push at boot, only to read.)
void (async () => {
  try {
    const s = await invoke<Settings>("settings_get");
    void syncLaunchAtLogin(s);
  } catch {
    /* no backend (browser tier) or broken store — nothing to sync */
  }
})();

void installDragDropBridge();

// Verification navigation (only with `?goto=<page>[:<tab>]`): poll until main.ts
// has installed window.showPage, then navigate. Inert without the query param.
if (VERIFY_GOTO) {
  // The page/tab normalisation lives in the pure `goto-core`; what remains here
  // is the boot-time polling, which is DOM/timing and cannot be pure.
  const { page: gotoPage, tab: gotoTab } = VERIFY_GOTO;
  const tryGoto = (): void => {
    // `window.showPage` is declared as always-present in api.d.ts (it is the
    // shell's ONE global), but it is only INSTALLED once main.tsx boots — so
    // the runtime check below still matters even though the type says
    // otherwise. No `any` needed: the declared type is exactly what is called.
    if (typeof window.showPage !== "function") {
      setTimeout(tryGoto, 50);
      return;
    }
    // No highlight pulse: this path exists to produce clean screenshots, and a
    // 4.4 s glow on the card would be in half of them.
    if (gotoTab)
      notifier.current().navigate(gotoPage, { tab: gotoTab, highlight: false });
    else window.showPage(gotoPage);
  };
  setTimeout(tryGoto, 150);
}
