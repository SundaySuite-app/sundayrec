// The plan: next recording, plan health, the test plan, and waking the machine.

import type { TestWakeResult } from "../../legacy/bindings/TestWakeResult";
import type { WakeFailureEntry } from "../../legacy/bindings/WakeFailureEntry";
import type { WakeResult } from "../../legacy/bindings/WakeResult";
import type { WakeStatus } from "../../legacy/bindings/WakeStatus";
import type { WakeFixResult } from "../../legacy/bindings/WakeFixResult";
import type { PlanHealthReport } from "../../legacy/bindings/PlanHealthReport";
import type { PlanTestStarted } from "../../legacy/bindings/PlanTestStarted";
import type { TakeLogEntry } from "../../legacy/bindings/TakeLogEntry";
import { call } from "./shim-ipc";

/** This file's part of `window.api`. */
export const planApi: Record<string, unknown> = {
  // ── Schedule / next recording ───────────────────────────────────────────
  // scheduler_status → { next: ISO string | null }; old getNextRecording returns
  // { date } | null.
  getNextRecording: async () => {
    const s = await call<{ next: string | null }>(
      "scheduler_status",
      undefined,
      {
        next: null,
      },
    );
    return s.next ? { date: s.next } : null;
  },

  // ── Plan health (planlegger-tillit fase B) ───────────────────────────────
  // `scheduler_status` carries the health block; a failed read is `null`
  // («unknown»), never an empty report that would paint the dot green.
  getPlanHealth: async (refresh = false) => {
    const s = await call<{ health?: PlanHealthReport | null }>(
      "scheduler_status",
      refresh ? { refresh: true } : undefined,
      { health: null },
    );
    return s.health ?? null;
  },
  getTakeLog: async () => call<TakeLogEntry[]>("plan_take_log", undefined, []),
  planTestStart: async () =>
    call<PlanTestStarted>("plan_test_start", undefined, {
      ok: false,
      startAt: null,
      reason: "error",
    }),
  planTestCancel: async () =>
    call<boolean>("plan_test_cancel", undefined, false),
  wakeFixTimers: async () =>
    call<WakeFixResult>("wake_fix_timers", undefined, {
      ok: false,
      message: null,
    }),

  // ── Wake from sleep (wake_* commands) ───────────────────────────────────
  // Fallbacks must match the real WakeCapabilities / WakeStatus shapes — the
  // schedule-page reads caps.knownIssues.length / status.expectedWakes.length, so a
  // wrong-shape fallback ({canWake}/{scheduled}) made the reliability card throw and
  // silently disappear whenever the command errored.
  wakeDetectCapabilities: async () =>
    call("wake_capabilities", undefined, {
      platform: "other",
      canWakeFromSleep: false,
      canWakeFromOff: false,
      needsAdmin: false,
      knownIssues: [],
      recommendations: [],
    }),
  // `wake_reschedule` and `wake_verify` came BACK in the settings/status review
  // round. Fase B dropped them with the legacy schedule page — which was the
  // right call for the six-panel diagnostics card that was their only caller,
  // and the wrong one for these two, because between them they are the whole
  // difference between the app SAYING the machine will wake up and the machine
  // actually being armed to:
  //
  //   • `wake_reschedule` is the only user-initiated way to register the OS
  //     wake timers (it may prompt for admin — which is precisely why it can
  //     not live inside the scheduler's own silent pass). Without it the
  //     «Vekk maskinen fra dvale» toggle wrote a boolean nobody could act on.
  //   • `wake_verify` is the only way to know whether the timers are REALLY
  //     there. The hero's «Maskinen vekkes automatisk kl. 10:50» was rendered
  //     off the stored setting alone, i.e. off an intention, not a fact.
  //
  // A FAILED reschedule must report `ok:false` — the Electron shim's old
  // `{ ok:true }` fallback painted a silent failure as success, which is the
  // exact lie this pair exists to end. Same for verify: an unanswered command
  // means "no wakes confirmed", never "all good".
  wakeReschedule: async () =>
    call<WakeResult>("wake_reschedule", undefined, {
      ok: false,
      count: null,
      nextWake: null,
      reason: "error",
      message: null,
      // `null`, og det er ikke en formalitet: `idleReason` svarer på «hvorfor
      // armerte en VELLYKKET reschedule ingenting?». Denne reserven er
      // `ok: false` — kommandoen svarte ikke i det hele tatt — så det finnes
      // ingen tomgangsgrunn å oppgi. Å finne på en her ville vært å forklare
      // bort en feil som en tilstand.
      idleReason: null,
    }),
  wakeVerifyScheduled: async () =>
    call<WakeStatus>("wake_verify", undefined, {
      expectedWakes: [],
      observedWakes: [],
      hasMismatch: false,
      onBattery: null,
      standbyEnabled: null,
      armed: null,
    }),
  // `wake_test` / `wake_cancel_test` / `wake_failure_history` /
  // `wake_clear_failure_history` — the four commands the fase-B door closed
  // (see api.d.ts's file header) and W6 reopened: «Test vekking» in Avansert
  // lets a volunteer schedule a real OS wake two minutes out — without
  // waiting for Sunday — cancel it, and read (or clear) the log the backend
  // has kept for it all along. HARDWARE-UNVERIFIED like the rest of `wake*`:
  // scheduling the OS timer is proven, the machine actually resuming is not
  // (docs/SMOKE-TEST.md §11).
  //
  // Fallbacks match `wakeReschedule`'s doctrine: an unanswered command must
  // never read as a success. `wakeTest`'s `reason: "error"` mirrors
  // `wakeReschedule`'s own fallback for the same reason — the command did not
  // even answer, so there is no `WakeIdleReason` (or here, no OS reason) to
  // report; inventing one would explain away a failure as a state.
  wakeTest: async (secondsAhead: number) =>
    call<TestWakeResult>(
      "wake_test",
      { secondsAhead },
      { ok: false, jobId: null, scheduledAt: null, reason: "error" },
    ),
  // Best-effort by contract (src-tauri/src/wake/mod.rs, `WakeEngine::cancel_test`) —
  // `false` says "we cannot confirm the cancel ran", never "it definitely
  // did not"; the row clears its own armed state on click regardless (a
  // stray test wake firing later is a harmless no-op, not a correctness bug).
  wakeCancelTest: async () =>
    call<boolean>("wake_cancel_test", undefined, false),
  wakeFailureHistory: async () =>
    call<WakeFailureEntry[]>("wake_failure_history", undefined, []),
  wakeClearFailureHistory: async () =>
    call<boolean>("wake_clear_failure_history", undefined, false),
};
