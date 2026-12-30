// The way into the backend: `invoke` with the fixture seam in front of it, the
// failure ring, and what a caller gets when a command fails. The ONE file that
// imports `@tauri-apps/api/core`.

import {
  invoke as tauriInvoke,
  convertFileSrc,
  isTauri,
} from "@tauri-apps/api/core";
import { t } from "./i18n";
import { createIpcFailureState, recordFailure } from "./ipc-failures-core";
import {
  FIXTURE_GLOBAL,
  FIXTURE_QUERY_PARAM,
  fixturesHonored,
  lookupFixture,
  readFixture,
  type FixtureGate,
  type FixtureMap,
} from "./fixtures-core";
import { createNotifierSlot, type ShimNotifier } from "./shim-notifier-core";

// The camera preview needs the class; it goes through here so that this stays
// the only file that imports the package.
export { Channel } from "@tauri-apps/api/core";

// ── Host services (toast / navigate / translate) ────────────────────────────
//
// The shim needs three things from whatever shell sits on top of it: a way to
// SAY something went wrong, a way to NAVIGATE (the `?goto=` hook), and a way to
// TRANSLATE the copy for the first. They used to be three hard imports of the
// legacy renderer's own `ui/toast` + `ui/navigate`, which was fine while there
// was one shell and wrong the moment there were two — so S0 put them behind a
// slot with those modules as the defaults.
//
// Fase B deleted the modules with the shell. The defaults are now what is
// TRUE before a host installs its own surfaces: there is no toast stack and no
// router yet, so the only honest thing to do with a message is put it in the
// console, and the only honest thing to do with a navigation is decline it
// loudly. `app/main.tsx` calls `setShimNotifier` as its second act — before
// anything can invoke — so in the shipped app these are unreachable. They exist
// for the window between this module evaluating and that call, and for a
// browser boot with no host at all; a default that threw, or one that reached for a `document` that has no
// toast root, would turn that window into a crash.
//
// `t` is real, because i18n is not a surface: it is the catalogue, and the
// catalogue is loaded either way. The slot itself (and the partial-override
// merge) is the pure, unit-tested `shim-notifier-core`.
export const notifier = createNotifierSlot({
  toast: (kind, msg) => {
    console[kind === "error" ? "error" : "warn"](`[api-shim] ${kind}: ${msg}`);
  },
  navigate: (page, opts) => {
    console.warn(
      `[api-shim] navigate(${page}${opts?.tab ? ":" + opts.tab : ""}) before a host installed a router — ignored`,
    );
  },
  t,
});

/**
 * Install host-provided toast/navigate/translate services. Call it BEFORE the
 * first backend call so an early failure is surfaced by the right shell; a
 * partial override keeps the legacy default for whatever it leaves out, and
 * `null` restores the defaults.
 */
export function setShimNotifier(override: Partial<ShimNotifier> | null): void {
  notifier.set(override);
}

/** Convert a local filesystem path to an `asset://` URL WKWebView can load in an
 *  <audio>/<video>/<img> `src`. The OLD Electron renderer used `file://` (and a
 *  custom `media://` protocol), which WKWebView blocks — every editor preview /
 *  mastering playback that set `file://…` was silently dead. The asset protocol
 *  is enabled in tauri.conf with an allow-list scope (the user media roots —
 *  $DOCUMENT/$DOWNLOAD/$VIDEO/$AUDIO/$DESKTOP/$APPDATA/$APPLOCALDATA — plus the
 *  OS temp dir for previews/proxies), so this is the supported path. */
export function toAssetUrl(path: string): string {
  return path ? convertFileSrc(path) : "";
}

// ── The fixture seam (E5.1) ─────────────────────────────────────────────────
//
// EVERY `invoke` in the shim goes through the wrapper below rather than
// `@tauri-apps/api`'s directly (the real one is imported as `tauriInvoke`), so
// the seam covers `call()`, `editorCall()` AND the ~45 direct call sites with
// one hook instead of 45.
//
// Precedence — an honoured fixture > the real invoke > the caller's fallback —
// and the honour rules live in the pure `fixtures-core`; read its header for the
// reasoning. The two properties that matter here:
//
//   1. With no fixtures installed this is inert. `lookupFixture` misses and the
//      wrapper is a straight pass-through to `tauriInvoke`, so `call()` and
//      everything downstream behave exactly as they did before E5.
//   2. A fixture HIT is not a failure. It short-circuits before `tauriInvoke`,
//      so E2.4's failure ring never sees it and no toast fires. (A fixture that
//      THROWS is a different thing entirely: that rejection travels the normal
//      path and does land in the ring — which is how a test drives the toast.)
//
// Install fixtures before the renderer boots, e.g. from Playwright:
//
//   await page.addInitScript(() => {
//     (window as any).__SUNDAYREC_FIXTURES__ = {
//       app_info: { version: "0.10.0" },             // a value
//       recordings_list: (args) => rowsFor(args),    // or a function of the args
//     };
//   });
//
// Settings are covered like everything else since R4: `getSettings`/`saveSettings`
// are `settings_get`/`settings_save` invokes, so `e2e/harness.ts` seeds them
// with a fixture-backed store — no localStorage involved on either side.
//
const FIXTURE_GATE: FixtureGate = {
  inTauri: isTauri(),
  // Vite inlines this as the literal `false` in a production build, so
  // `FIXTURES_HONORED` below is a constant `false` inside a shipped Tauri
  // bundle — the branch still exists in `fixturesHonored`, but nothing can
  // make it answer `true` here. A shipped SundayRec cannot be driven by
  // fixtures.
  devBuild: !!import.meta.env?.DEV,
  requested: new URLSearchParams(location.search).has(FIXTURE_QUERY_PARAM),
};
const FIXTURES_HONORED = fixturesHonored(FIXTURE_GATE);

/** The installed fixture map, read fresh on every call so a test can swap the
 *  canned answers mid-journey (e.g. "now the list has one more row"). */
function installedFixtures(): FixtureMap | undefined {
  if (!FIXTURES_HONORED) return undefined;
  return (window as unknown as Record<string, unknown>)[FIXTURE_GLOBAL] as
    FixtureMap | undefined;
}

/** `invoke`, with the fixture seam in front of it. Signature-compatible with
 *  `@tauri-apps/api/core`'s, so every existing call site is unchanged. */
export function invoke<T>(
  cmd: string,
  args?: Record<string, unknown>,
): Promise<T> {
  const found = lookupFixture(installedFixtures(), cmd);
  if (found.hit) {
    // `Promise.resolve` inside try/catch, not an async fn: a fixture that throws
    // SYNCHRONOUSLY must still reject the promise rather than blow up the caller.
    try {
      return Promise.resolve(readFixture(found.value, args) as T);
    } catch (e) {
      return Promise.reject(e);
    }
  }
  return tauriInvoke<T>(cmd, args);
}

/** Every IPC failure this session, bounded, plus the toast rate-limit state.
 *  The policy is the pure, unit-tested `ipc-failures-core`. */
export const ipcFailures = createIpcFailureState();

/** Invoke a Tauri command, falling back to `fallback` on any error so the UI
 *  never throws while the backend is partially wired.
 *
 *  E2.4: the fallback stays — the renderer must not die because one command is
 *  missing — but a failure is no longer INVISIBLE. Until now a rejected invoke
 *  produced a `console.warn` and the fallback value, which is exactly what "no
 *  data" looks like: a crashed backend rendered as an empty history list, an
 *  empty device dropdown, a diagnose panel saying everything was fine. (And
 *  until E2.1, a Rust panic WAS a rejected invoke.) So now every failure is
 *  remembered in a bounded ring, and the first of a burst is toasted.
 *
 *  Two guards on the toast:
 *
 *  1. `isTauri()` — in a plain browser (the dev/fixture boot) there is no
 *     backend at all, so every wired command legitimately rejects. Toasting
 *     there would turn opening the page in Chrome into an error storm and
 *     teach everyone to ignore the toast that matters.
 *  2. The dedup/rate-limit in `ipc-failures-core`: one toast per command per
 *     minute, at most three per minute overall. A polled command
 *     alone runs ~4×/s; without this a down backend would stack a hundred
 *     toasts a minute over the UI, which is not surfacing a problem, it is a
 *     second outage.
 *
 *  The ring is filled unconditionally either way — the diagnose panel wants the
 *  pattern, not whichever failure happened to win the rate limit.
 *
 *  `explain` lets a caller say what a KNOWN refusal means in words: given the
 *  rejection, it returns the toast text, or `null` for the generic sentence. A
 *  command that answered with a reason did not fail to answer, and «Noe i
 *  bakgrunnen svarte ikke» would be the wrong thing to say about it. Same
 *  guards, same rate limit — only the sentence changes. */
export async function call<T>(
  cmd: string,
  args: Record<string, unknown> | undefined,
  fallback: T,
  explain?: (e: unknown) => string | null,
): Promise<T> {
  try {
    return (await invoke<T>(cmd, args)) as T;
  } catch (e) {
    console.warn(`[api-shim] ${cmd} failed → fallback`, e);
    const surface = recordFailure(ipcFailures, cmd, ipcErrText(e), Date.now());
    if (surface && isTauri()) {
      const n = notifier.current();
      n.toast(
        "error",
        explain?.(e) ??
          `${n.t("error.ipcFailed", "Noe i bakgrunnen svarte ikke, så denne visningen kan være ufullstendig.")} (${cmd})`,
      );
    }
    return fallback;
  }
}

/** A command that DOES something and answers nothing (reveal a file), as a
 *  boolean: `true` = done, `false` = refused or failed.
 *
 *  Goes through `invoke` — the fixture seam — and records a failure in the same
 *  ring `call` fills, so the diagnose panel sees a refused reveal too. Unlike
 *  `call` it does NOT toast: its caller owns the sentence (`app/ui/reveal.ts`
 *  says «Fant ikke fila på disken.»), and `call`'s generic «Noe i bakgrunnen
 *  svarte ikke …» would stack a second, vaguer toast on top of it. */
export async function quietAction(
  cmd: string,
  args?: Record<string, unknown>,
): Promise<boolean> {
  try {
    await invoke<unknown>(cmd, args);
    return true;
  } catch (e) {
    console.warn(`[api-shim] ${cmd} failed`, e);
    recordFailure(ipcFailures, cmd, ipcErrText(e), Date.now());
    return false;
  }
}

/** Human-readable message from a rejected `invoke`. Tauri serializes our
 *  `AppError` to `{ code, message }` (NOT an `Error` instance), so pull `message`
 *  out of the object; fall back to `code`, a string, or JSON. */
export function ipcErrText(e: unknown): string {
  if (typeof e === "string") return e;
  if (e instanceof Error) return e.message;
  if (e && typeof e === "object") {
    const o = e as Record<string, unknown>;
    if (typeof o.message === "string" && o.message) return o.message;
    if (typeof o.code === "string" && o.code) return o.code;
  }
  try {
    return JSON.stringify(e);
  } catch {
    return String(e);
  }
}

/** Editor/mastering commands return BARE Rust result structs (e.g. `{outputPath}`),
 *  but the ported Electron consumers expect the old `{ ok, …, error }` envelope —
 *  they all branch on `result.ok` and show `result.error` on failure. Wrap a
 *  success with `ok: true`; on failure surface the REAL reason (`ipcErrText` →
 *  the AppError message, which carries the granular code consumers switch on, e.g.
 *  "no_audio_remaining"/"disk_full"). Previously a failure returned a bare
 *  `{ ok: false }` with NO error, so every friendly editor/export/mastering error
 *  message was dead code ("✕ Feil" with no detail). (IPC-seam audit.) */
export async function editorCall<T extends object>(
  cmd: string,
  args: Record<string, unknown>,
): Promise<Record<string, unknown>> {
  try {
    const r = await invoke<T>(cmd, args);
    return { ok: true, ...(r as object) };
  } catch (e) {
    return { ok: false, error: ipcErrText(e) };
  }
}
