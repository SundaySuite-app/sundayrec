import { describe, expect, it } from "vitest";

import {
  barStep,
  formatPeak,
  holdStep,
  meterPos,
  meterZone,
  NO_HOLD,
  PEAK_HOLD_MS,
  toDb,
  ZONE_POS,
} from "./meter-core";

describe("nivåmåler: dB → plassering og sone", () => {
  it("skalaen er −60…0 dBFS", () => {
    expect(meterPos(-60)).toBe(0);
    expect(meterPos(0)).toBe(1);
    expect(meterPos(-30)).toBeCloseTo(0.5);
    expect(meterPos(-90)).toBe(0);
    expect(meterPos(6)).toBe(1);
    expect(meterPos(-Infinity)).toBe(0);
  });

  it("sonegrensene ligger på 70 % og 95 % som i skissen", () => {
    expect(ZONE_POS.yellow).toBeCloseTo(0.7);
    expect(ZONE_POS.red).toBeCloseTo(0.95);
  });

  it("grønn til −18, gul til −3, rød over", () => {
    expect(meterZone(-40)).toBe("ok");
    expect(meterZone(-18)).toBe("ok");
    expect(meterZone(-17.9)).toBe("hot");
    expect(meterZone(-3)).toBe("hot");
    expect(meterZone(-2.9)).toBe("over");
    expect(meterZone(0)).toBe("over");
  });

  it("lineær amplitude til dB", () => {
    expect(toDb(1)).toBeCloseTo(0);
    expect(toDb(0.5)).toBeCloseTo(-6.02, 1);
    expect(toDb(0)).toBe(-Infinity);
    expect(toDb(NaN)).toBe(-Infinity);
  });
});

describe("nivåmåler: stolpe og toppmarkør", () => {
  it("stolpen stiger med én gang og faller jevnt", () => {
    expect(barStep(0.2, 0.8, 16)).toBe(0.8);
    const down = barStep(0.8, 0.1, 100);
    expect(down).toBeLessThan(0.8);
    expect(down).toBeGreaterThan(0.1);
    expect(barStep(0.2, 0.1, 10_000)).toBe(0.1);
  });

  it("toppmarkøren står i 1,5 s, og en høyere verdi tar over", () => {
    let hold = holdStep(NO_HOLD, -10, 1000);
    expect(hold).toEqual({ db: -10, at: 1000 });
    hold = holdStep(hold, -20, 1000 + PEAK_HOLD_MS - 1);
    expect(hold.db).toBe(-10);
    hold = holdStep(hold, -4, 1200);
    expect(hold).toEqual({ db: -4, at: 1200 });
    hold = holdStep(hold, -30, 1200 + PEAK_HOLD_MS + 1);
    expect(hold.db).toBe(-30);
  });

  it("stops when idle: silence never re-arms the hold", () => {
    let hold = holdStep(NO_HOLD, -10, 1000);
    // Silent while the marker is still held: unchanged.
    hold = holdStep(hold, -Infinity, 1000 + PEAK_HOLD_MS - 1);
    expect(hold).toEqual({ db: -10, at: 1000 });
    // Expired and silent: cleared, but `at` stays — so `now - at` keeps growing.
    hold = holdStep(hold, -Infinity, 1000 + PEAK_HOLD_MS + 1);
    expect(hold).toEqual({ db: -Infinity, at: 1000 });
    const again = holdStep(hold, -Infinity, 9000);
    expect(again.at).toBe(1000);
    // A fresh start from nothing and silence stays at nothing.
    expect(holdStep(NO_HOLD, -Infinity, 5000)).toEqual(NO_HOLD);
  });

  it("tallet: «−0,2 dB», komma som standard, «–» uten lyd", () => {
    expect(formatPeak(-0.2)).toBe("−0,2 dB");
    expect(formatPeak(-0.24, ".")).toBe("−0.2 dB");
    expect(formatPeak(0)).toBe("0,0 dB");
    expect(formatPeak(1.3)).toBe("+1,3 dB");
    expect(formatPeak(-Infinity)).toBe("–");
    expect(formatPeak(-60)).toBe("–");
  });
});
