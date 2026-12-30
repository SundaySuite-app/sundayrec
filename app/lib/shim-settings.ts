// Settings, the launch-at-login item, and the `?goto=` hook that skips onboarding.

import type { Settings } from "../../legacy/bindings/Settings";
import { SETTINGS_DEFAULTS } from "./settings-defaults";
import { recordFailure } from "./ipc-failures-core";
import { parseGoto } from "./goto-core";
import { invoke, ipcFailures, ipcErrText } from "./shim-ipc";

// ── Settings (R4: sqlite is the ONE store) ──────────────────────────────────
//
// `settings_get`/`settings_save` carry the settings object in the unified
// (Rust-named) vocabulary. What is renderer-side: a loud fallback for a broken
// store, and the launch-at-login OS sync.

// Dev/verification hook (inert in normal use): `?goto=<page>` skips first-run
// onboarding and navigates to the named page after boot, so each screen can be
// screenshotted headlessly. Without the query param this is completely inactive.
//
// Since Fase 7 it also accepts `?goto=<page>:<tab>` for pages with inner tabs —
// `?goto=settings:audio`, `?goto=settings:sharing`. The tab may be written bare
// (`audio`) or fully qualified (`settings-audio`); retired ids from before the
// 7→5 tab fold (`publish`, `notifications`) still work, because
// navigateTo runs them through TAB_ALIASES.
export const VERIFY_GOTO = parseGoto(location.search);

/**
 * `settings_get`, with the one renderer-side responsibility that remains: make
 * a FAILED read loud. The fallback
 * is `SETTINGS_DEFAULTS` so the UI still renders, but never silently — a
 * broken settings store rendered as "everything is default" is exactly the
 * kind of quiet lie E2.4 exists to end.
 *
 * ## Why "loud" is a BANNER here and not a toast
 *
 * This one failure used to say itself TWICE: a `toast("error", …)` from right
 * here, and the shell's own `hydrate-error` banner (`state/settings.ts` reads
 * the failure ring, `Shell.tsx` renders it) — with the SAME sentence, from the
 * same catalogue key. Two copies of one message is bad on its own; this pair
 * was worse, because an `error` toast has `durationMs: 0` (see `ui/toast.ts`:
 * the one message you cannot afford to miss must not vanish while you look
 * away). So the duplicate sat on top of the shell forever, next to a banner
 * saying the same thing, and dismissing it changed nothing.
 *
 * The house rule decides which one survives: a toast is a RECEIPT for
 * something the user just did, a banner is a STATE that stays wrong until
 * something changes. A settings store that could not be read is a state. So
 * the report belongs to the failure ring — which is already recorded below,
 * and which `hydrateSettings` reads to raise the banner — and this function
 * says nothing itself.
 *
 * That is a narrowing of ONE path, not of the shim's failure toasts in
 * general: `call()`'s E2.4 toast for other commands is untouched.
 */
async function loadSettingsFromBackend(): Promise<Settings> {
  let s: Settings;
  try {
    s = await invoke<Settings>("settings_get");
  } catch (e) {
    console.warn("[api-shim] settings_get failed → defaults", e);
    // The ring IS the report: `hydrateSettings` asks it whether this read
    // failed, and the shell's `hydrate-error` banner is the one surface that
    // says so. See the note above for why there is no toast here.
    recordFailure(ipcFailures, "settings_get", ipcErrText(e), Date.now());
    s = { ...SETTINGS_DEFAULTS };
  }
  if (VERIFY_GOTO) {
    // Skip onboarding during verify screenshots (session-only, never saved).
    s = { ...s, onboardingDone: true };
  }
  return s;
}

// Sync the launch-at-login OS login item with the saved setting. The old toggle
// only stored a boolean — scheduled recordings never fired after a reboot because
// the app wasn't actually registered to start. Deduped so a settings_save that
// didn't touch launchAtLogin doesn't re-register the login item.
let lastLaunchAtLogin: boolean | null = null;
export async function syncLaunchAtLogin(s: unknown): Promise<void> {
  const raw = (s as { launchAtLogin?: unknown } | null)?.launchAtLogin;
  // A PATCH that does not name the toggle says nothing about the login item.
  if (raw === undefined) return;
  const enabled = !!raw;
  if (enabled === lastLaunchAtLogin) return;
  lastLaunchAtLogin = enabled;
  try {
    await invoke("set_launch_at_login", { enabled });
  } catch (e) {
    console.warn("[api-shim] set_launch_at_login failed", e);
  }
}

/** This file's part of `window.api`. */
export const settingsApi: Record<string, unknown> = {
  // ── Settings (R4: sqlite is the ONE store) ──────────────────────────────
  getSettings: async () => loadSettingsFromBackend(),
  // WRITE — a PATCH of the fields the page changed (a full object is also
  // accepted: it is a patch naming every field). Rust lays it over the STORED
  // settings, so a field the page did not touch keeps its stored value and a
  // stale page cannot write old values over newer ones. A rejected `settings_save` travels to the caller (R3-B): the
  // debounced saver resolves `false` and the «Lagret ✓» chip stays honest.
  saveSettings: async (s: unknown) => {
    await invoke("settings_save", { settings: s });
    // Wake the scheduler so new/changed slots take effect immediately
    // (settings_save alone doesn't recompute the schedule).
    void invoke("scheduler_reschedule").catch(() => {});
    // Register/remove the OS login item to match the toggle.
    void syncLaunchAtLogin(s);
    return true;
  },
};
