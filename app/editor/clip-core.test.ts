import { describe, expect, it } from "vitest";

import { nextMark, visibleMarks } from "./clip-core";

describe("klippmerker", () => {
  it("merker inne i et kutt vises ikke", () => {
    const marks = [10, 50, 90, 130];
    const cuts = [
      { start: 40, end: 60 },
      { start: 120, end: 200 },
    ];
    expect(visibleMarks(marks, cuts)).toEqual([10, 90]);
    expect(visibleMarks(marks, [])).toEqual(marks);
  });

  it("kuttets slutt hører ikke til kuttet", () => {
    expect(visibleMarks([60], [{ start: 40, end: 60 }])).toEqual([60]);
  });

  it("«neste» er første merke etter spillehodet, og går rundt på slutten", () => {
    const marks = [10, 50, 90];
    expect(nextMark(marks, 0)).toBe(10);
    expect(nextMark(marks, 10)).toBe(50);
    expect(nextMark(marks, 49.9)).toBe(50);
    expect(nextMark(marks, 50)).toBe(90);
    expect(nextMark(marks, 90)).toBe(10);
    expect(nextMark(marks, 500)).toBe(10);
    expect(nextMark([], 5)).toBeNull();
  });
});
