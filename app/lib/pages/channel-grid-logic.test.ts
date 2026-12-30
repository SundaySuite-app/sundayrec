import { describe, expect, it } from "vitest";
import { nextSignalState } from "./channel-grid-logic";

describe("nextSignalState (hysteresis)", () => {
  it("turns on above −50, off below −55, holds in between", () => {
    expect(nextSignalState(false, -45)).toBe(true);
    expect(nextSignalState(true, -60)).toBe(false);
    // The dead band keeps the previous state — no flicker at the threshold.
    expect(nextSignalState(true, -52)).toBe(true);
    expect(nextSignalState(false, -52)).toBe(false);
  });
});
