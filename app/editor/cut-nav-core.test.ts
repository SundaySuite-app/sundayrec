import { describe, expect, it } from "vitest";

import { innerCutIndexes, neighbourCut, stackedButtons } from "./cut-nav-core";

const CUTS = [
  { start: 0, end: 5 }, // hode
  { start: 100, end: 130 },
  { start: 400, end: 420 },
  { start: 900, end: 1000 }, // hale (total 1000)
];

describe("kuttnavigasjon", () => {
  it("bare kuttene midt i opptaket er med", () => {
    expect(innerCutIndexes(CUTS, 1000)).toEqual([1, 2]);
  });

  it("neste fra spillehodet, og rundt på slutten", () => {
    expect(neighbourCut(CUTS, 1000, null, 0, 1)).toBe(1);
    expect(neighbourCut(CUTS, 1000, null, 150, 1)).toBe(2);
    expect(neighbourCut(CUTS, 1000, null, 500, 1)).toBe(1);
  });

  it("forrige fra spillehodet, og rundt i starten", () => {
    expect(neighbourCut(CUTS, 1000, null, 500, -1)).toBe(2);
    expect(neighbourCut(CUTS, 1000, null, 200, -1)).toBe(1);
    expect(neighbourCut(CUTS, 1000, null, 50, -1)).toBe(2);
  });

  it("fra kuttet som har fokus, ikke fra spillehodet", () => {
    expect(neighbourCut(CUTS, 1000, 1, 999, 1)).toBe(2);
    expect(neighbourCut(CUTS, 1000, 2, 0, 1)).toBe(1);
    expect(neighbourCut(CUTS, 1000, 1, 0, -1)).toBe(2);
  });

  it("ingen kutt gir ingenting", () => {
    expect(neighbourCut([], 1000, null, 0, 1)).toBeNull();
    expect(neighbourCut([{ start: 0, end: 5 }], 1000, null, 0, 1)).toBeNull();
  });

  it("knapper tettere enn en knappebredde stables på den første", () => {
    expect(stackedButtons([100, 110, 120, 140, 400])).toEqual([
      false,
      true,
      true,
      false,
      false,
    ]);
  });
});
