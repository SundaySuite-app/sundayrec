import { describe, expect, it } from "vitest";
import {
  buildNext,
  computeWake,
  emptyState,
  formatWakeHint,
  intlParts,
  parseLocalIso,
  shouldRefreshWake,
  WAKE_LEAD_MINUTES,
  WAKE_REFRESH_REASONS,
  type DateParts,
  type FormatCtx,
  type NextRecordingState,
  type WakeRefreshReason,
} from "./next-recording-core";

// Near-identity translator: `key::fallback`. The key makes assertions
// language-independent; keeping the fallback means the `{n}` / `{time}`
// placeholders are still there to be substituted, so a formatter that forgets
// to replace one is caught. The real `t()` returns the locale string, which
// carries the same placeholders.
const t = (key: string, fallback = ""): string =>
  fallback ? `${key}::${fallback}` : key;

/** Interpolating stub: same near-identity, then real `{param}` substitution —
 *  so a formatter that forgets to pass a param still leaves a visible `{x}`
 *  for the assertions to catch. */
const tf = (
  key: string,
  params: Record<string, string | number>,
  fallback = "",
): string => {
  let out = t(key, fallback);
  for (const [k, v] of Object.entries(params))
    out = out.replaceAll(`{${k}}`, String(v));
  return out;
};

/** Count-aware stub. The CLDR category is appended to the key so an assertion
 *  can still tell singular from plural without knowing any language's words;
 *  nb-NO stands in for "the active language" (the real per-language form
 *  selection is proven against all two catalogues in i18n.test.ts). */
const tn = (
  key: string,
  count: number,
  params: Record<string, string | number> = {},
  fallback = "",
): string =>
  tf(
    `${key}.${new Intl.PluralRules("nb-NO").select(count)}`,
    { n: count, ...params },
    fallback,
  );

// Deterministic date rendering — no ICU, no timezone, no locale data.
const parts = (ms: number): DateParts => ({
  weekdayLong: `LONG@${ms}`,
  weekdayShort: `SHORT@${ms}`,
  time: `TIME@${ms}`,
  dateLong: `DATE@${ms}`,
});

const NOW = 1_000_000;
const ctx = (nowMs = NOW): FormatCtx => ({ t, tf, tn, parts, nowMs });

function stateWith(patch: Partial<NextRecordingState>): NextRecordingState {
  return { ...emptyState(), ...patch };
}

const AT = "2026-06-07T11:00:00";
const AT_MS = new Date(AT).getTime();

describe("parseLocalIso", () => {
  it("reads the backend zone-less ISO as LOCAL wall time", () => {
    const ms = parseLocalIso("2026-06-07T11:00:00");
    const d = new Date(ms);
    expect(d.getHours()).toBe(11);
    expect(d.getMinutes()).toBe(0);
    expect(d.getDate()).toBe(7);
  });
});

describe("buildNext", () => {
  it("returns null for a null/empty payload", () => {
    expect(buildNext(null)).toBeNull();
    expect(buildNext(undefined)).toBeNull();
    expect(buildNext("")).toBeNull();
  });

  it("returns null for an unparseable payload instead of NaN", () => {
    expect(buildNext("not-a-date")).toBeNull();
  });

  it("is the timestamp, parsed once", () => {
    expect(buildNext(AT)).toEqual({ at: AT, atMs: AT_MS });
  });
});

describe("computeWake", () => {
  it("is null without a next recording", () => {
    expect(computeWake(null, true)).toBeNull();
  });

  it("uses the BACKEND lead time, not a UI guess", () => {
    const next = buildNext(AT)!;
    const wake = computeWake(next, true)!;
    expect(WAKE_LEAD_MINUTES).toBe(10); // mirrors crates/sundayrec-core/src/wake.rs
    expect(wake.leadMinutes).toBe(10);
    expect(next.atMs - wake.atMs).toBe(10 * 60_000);
  });

  it("carries the disabled flag rather than dropping the info", () => {
    const wake = computeWake(buildNext(AT)!, false)!;
    expect(wake.enabled).toBe(false);
  });
});

// R3: `refreshWakeArmed()` came OUT of the 60 s reserve poll — a two-hour
// service is ~120 ticks, each one a `pmset` spawn nobody asked for. This is
// the table that pins WHAT replaced it: four named reasons, one absolute veto.
describe("shouldRefreshWake", () => {
  it.each(WAKE_REFRESH_REASONS)(
    "asks the OS for %s when nothing is recording",
    (reason) => {
      expect(shouldRefreshWake(reason, false)).toBe(true);
    },
  );

  it.each(WAKE_REFRESH_REASONS)(
    // The veto a two-hour Sunday recording used to lose to the poll: ~120
    // ticks, each one a `pmset -g batt` + `pmset -g sched`/`-g custom` spawn
    // to re-answer a question that cannot have changed mid-take.
    "NEVER asks the OS for %s while a recording is running",
    (reason) => {
      expect(shouldRefreshWake(reason, true)).toBe(false);
    },
  );

  it("does not know a poll tick as a reason at all", () => {
    // Not "poll is a reason that says no" — the type itself has no `"poll"`
    // member, so `refreshNextRecording`'s 60 s interval cannot pass one in.
    // This is the runtime half of that: an unlisted string is refused too.
    expect(
      shouldRefreshWake("poll" as unknown as WakeRefreshReason, false),
    ).toBe(false);
  });
});

describe("formatWakeHint", () => {
  it("is null without a schedule", () => {
    expect(formatWakeHint(stateWith({}), ctx())).toBeNull();
  });

  it("is null when wake-from-sleep is off", () => {
    const next = buildNext(AT);
    const state = stateWith({ next, wake: computeWake(next, false) });
    expect(formatWakeHint(state, ctx())).toBeNull();
  });

  it("reports the wake POINT and the real lead time — once VERIFIED", () => {
    const next = buildNext(AT);
    const state = stateWith({ next, wake: computeWake(next, true, true) });
    const out = formatWakeHint(state, ctx())!;
    expect(out).toContain(`TIME@${AT_MS - 10 * 60_000}`);
    expect(out).toContain("10");
    expect(out).not.toContain("{time}");
    expect(out).not.toContain("{min}");
  });

  // The setting is an INTENTION; `wake_verify` is the fact. Promising
  // «Maskinen vekkes automatisk kl. 10:50» off the toggle alone is how a
  // machine sleeps through the service while the app says it will not — macOS
  // wants an admin prompt the scheduler cannot show, Windows wants wake timers
  // enabled in the power plan, and the toggle keeps reading «på» through both.
  it.each([
    ["verify says NOT armed", false],
    ["verify has not answered yet", null],
  ] as Array<[string, boolean | null]>)(
    "says the honest thing instead when %s",
    (_name, armed) => {
      const next = buildNext(AT);
      const state = stateWith({ next, wake: computeWake(next, true, armed) });
      const out = formatWakeHint(state, ctx())!;
      expect(out).toContain("home.wakesNotArmed");
      // …and never the promise.
      expect(out).not.toContain("home.wakesBefore");
      expect(out).not.toContain(`TIME@${AT_MS - 10 * 60_000}`);
    },
  );

  it("stays null when the operator turned wake-from-sleep off — armed or not", () => {
    // Off is a decision, not a problem: there is nothing to be honest ABOUT.
    const next = buildNext(AT);
    for (const armed of [true, false, null]) {
      const state = stateWith({ next, wake: computeWake(next, false, armed) });
      expect(formatWakeHint(state, ctx())).toBeNull();
    }
  });
});

describe("intlParts", () => {
  it("produces the four shapes the UI needs", () => {
    const p = intlParts("en-GB")(AT_MS);
    expect(p.weekdayLong.length).toBeGreaterThan(0);
    expect(p.weekdayShort.length).toBeGreaterThan(0);
    expect(p.time).toMatch(/\d{1,2}[.:]\d{2}/);
    expect(p.dateLong.length).toBeGreaterThan(0);
  });
});
