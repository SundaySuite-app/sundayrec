import { describe, expect, it } from "vitest";

import {
  initialPresence,
  isMounted,
  isShown,
  presenceStep,
  type PresenceEvent,
  type PresenceState,
} from "./presence-core";

function run(start: PresenceState, events: PresenceEvent[]): PresenceState {
  return events.reduce(presenceStep, start);
}

describe("presence-core", () => {
  it("første opptegning animerer ikke", () => {
    expect(initialPresence(true)).toBe("shown");
    expect(initialPresence(false)).toBe("hidden");
  });

  it("inn: montert i start-tilstanden ett bilde, så synlig", () => {
    const entering = presenceStep("hidden", "on");
    expect(entering).toBe("entering");
    expect(isMounted(entering)).toBe(true);
    expect(isShown(entering)).toBe(false);
    expect(presenceStep(entering, "frame")).toBe("shown");
  });

  it("ut: blir stående montert til animasjonen er ferdig", () => {
    const leaving = presenceStep("shown", "off");
    expect(leaving).toBe("leaving");
    expect(isMounted(leaving)).toBe(true);
    expect(isShown(leaving)).toBe(false);
    expect(presenceStep(leaving, "done")).toBe("hidden");
  });

  it("snur midt i en utgang uten å montere på nytt", () => {
    expect(run("shown", ["off", "on"])).toBe("shown");
  });

  it("av før første bilde: rett ut", () => {
    expect(run("hidden", ["on", "off"])).toBe("hidden");
  });

  it("sene hendelser fra en gammel overgang endrer ingenting", () => {
    expect(presenceStep("shown", "done")).toBe("shown");
    expect(presenceStep("hidden", "frame")).toBe("hidden");
    expect(presenceStep("leaving", "frame")).toBe("leaving");
  });
});
