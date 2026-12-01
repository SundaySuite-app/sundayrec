import { describe, expect, it } from "vitest";

import { nextMark, visibleMarks } from "./clip-core";

const at = (...t: number[]) => t.map((s) => ({ start: s, end: s }));

describe("klippmerker", () => {
  it("merker inne i et kutt vises ikke", () => {
    const marks = at(10, 50, 90, 130);
    const cuts = [
      { start: 40, end: 60 },
      { start: 120, end: 200 },
    ];
    expect(visibleMarks(marks, cuts)).toEqual([10, 90]);
    expect(visibleMarks(marks, [])).toEqual([10, 50, 90, 130]);
  });

  it("kuttets slutt hører ikke til kuttet", () => {
    expect(visibleMarks(at(60), [{ start: 40, end: 60 }])).toEqual([60]);
    expect(visibleMarks(at(40), [{ start: 40, end: 60 }])).toEqual([]);
  });

  it("et område som starter i et kutt og fortsetter inn i beholdt lyd vises der det beholdes", () => {
    const run = [{ start: 50, end: 80 }];
    expect(visibleMarks(run, [{ start: 40, end: 60 }])).toEqual([60]);
  });

  it("et område som slutter i et kutt vises der det starter; et helt kuttet område ikke", () => {
    expect(
      visibleMarks([{ start: 30, end: 50 }], [{ start: 40, end: 60 }]),
    ).toEqual([30]);
    expect(
      visibleMarks([{ start: 45, end: 55 }], [{ start: 40, end: 60 }]),
    ).toEqual([]);
  });

  it("et langt område gir ett merke per beholdt bit", () => {
    const cuts = [
      { start: 20, end: 30 },
      { start: 50, end: 60 },
    ];
    expect(visibleMarks([{ start: 10, end: 70 }], cuts)).toEqual([10, 30, 60]);
    // Kuttene trenger ikke komme i rekkefølge.
    expect(visibleMarks([{ start: 10, end: 70 }], [...cuts].reverse())).toEqual(
      [10, 30, 60],
    );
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
