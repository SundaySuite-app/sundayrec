import { describe, it, expect } from "vitest";
import {
  fixturesHonored,
  lookupFixture,
  readFixture,
  type FixtureGate,
} from "./fixtures-core";

const gate = (over: Partial<FixtureGate> = {}): FixtureGate => ({
  inTauri: false,
  devBuild: true,
  requested: false,
  ...over,
});

describe("fixturesHonored — when an override is allowed at all", () => {
  it("always honours fixtures outside Tauri, dev build or not, param or not", () => {
    // A plain browser has no backend: a fixture shadows nothing, it only decides
    // whether the screen shows canned data or the empty state it would show
    // anyway. This is the Playwright tier's whole foundation.
    for (const devBuild of [true, false]) {
      for (const requested of [true, false]) {
        expect(
          fixturesHonored(gate({ inTauri: false, devBuild, requested })),
        ).toBe(true);
      }
    }
  });

  it("inside Tauri requires BOTH a dev build and ?fixtures=1", () => {
    expect(
      fixturesHonored(gate({ inTauri: true, devBuild: true, requested: true })),
    ).toBe(true);
    expect(
      fixturesHonored(
        gate({ inTauri: true, devBuild: true, requested: false }),
      ),
    ).toBe(false);
    expect(
      fixturesHonored(
        gate({ inTauri: true, devBuild: false, requested: true }),
      ),
    ).toBe(false);
    expect(
      fixturesHonored(
        gate({ inTauri: true, devBuild: false, requested: false }),
      ),
    ).toBe(false);
  });

  it("a shipped in-Tauri build cannot be driven by a page, whatever it asks for", () => {
    // The guarantee E5.1 owes the shipped app: devBuild is the literal `false`
    // Vite inlines in a production build, so in a shipped bundle this branch
    // can only ever answer `false`. (The function itself still ships — it is
    // the CONDITION that is nailed shut, not the code. Which is exactly why
    // this row exists.)
    const shipped = gate({ inTauri: true, devBuild: false, requested: true });
    expect(fixturesHonored(shipped)).toBe(false);
  });
});

describe("lookupFixture", () => {
  it("hits on an own key", () => {
    expect(lookupFixture({ settings_get: { a: 1 } }, "settings_get")).toEqual({
      hit: true,
      value: { a: 1 },
    });
  });

  it("treats an explicit `undefined` as a real fixture (void commands)", () => {
    // `settings_save`-shaped commands return nothing; `map[cmd] !== undefined`
    // would have silently fallen through to a live invoke.
    expect(lookupFixture({ stop_vu: undefined }, "stop_vu")).toEqual({
      hit: true,
      value: undefined,
    });
  });

  it("misses on an absent key", () => {
    expect(lookupFixture({ settings_get: 1 }, "history_list").hit).toBe(false);
  });

  it("does not inherit Object.prototype members as fixtures", () => {
    // A command literally named `toString`/`constructor` must not resolve to a
    // prototype member — that would answer a real command with a function.
    expect(lookupFixture({}, "toString").hit).toBe(false);
    expect(lookupFixture({}, "constructor").hit).toBe(false);
    expect(lookupFixture({}, "hasOwnProperty").hit).toBe(false);
  });

  it("misses safely on a missing or non-object map", () => {
    expect(lookupFixture(undefined, "settings_get").hit).toBe(false);
    expect(lookupFixture("nope" as never, "settings_get").hit).toBe(false);
    expect(lookupFixture(null as never, "settings_get").hit).toBe(false);
  });
});

describe("readFixture", () => {
  it("returns a plain value untouched", () => {
    const v = { rows: [1, 2, 3] };
    expect(readFixture(v)).toBe(v);
  });

  it("calls a function fixture with the invoke args", () => {
    const fx = (args?: Record<string, unknown>) =>
      `saw:${String(args?.deviceName)}`;
    expect(readFixture(fx, { deviceName: "Qu-5" })).toBe("saw:Qu-5");
  });

  it("passes undefined args through to an arg-less invoke", () => {
    expect(
      readFixture((args?: Record<string, unknown>) => args === undefined),
    ).toBe(true);
  });

  it("propagates a throwing fixture — that is how a test simulates a rejection", () => {
    expect(() =>
      readFixture(() => {
        throw new Error("device busy");
      }),
    ).toThrow("device busy");
  });
});
