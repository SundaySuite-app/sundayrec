/**
 * Auto-nivå, de rene tingene: gevinsten, stolpene i bølgeformen og hvordan tallet leses.
 *
 * MUTASJONSPRØVEN: la `effectiveGainDb` legge til `gainDb` også når Auto er på, og «Auto på»-testen
 * blir rød. La `scaledBar` sammenligne mot 1 i stedet for begrensertaket, og kant-testen blir rød.
 */

import { describe, expect, it } from "vitest";

import {
  DEFAULT_LEVEL,
  effectiveGainDb,
  formatDb,
  GAIN_MAX_DB,
  GAIN_MIN_DB,
  gainLinear,
  LIMITER_CEILING_LIN,
  levelExportFields,
  needsChain,
  scaledBar,
  snapDb,
  TRIM_MAX_DB,
  TRIM_MIN_DB,
  formatLevelNumber,
  measuredAfter,
} from "./level-core";

describe("valget", () => {
  it("Auto-nivå er på som standard, uten finjustering og uten rå gevinst", () => {
    expect(DEFAULT_LEVEL).toEqual({ autoLevel: true, trimDb: 0, gainDb: 0 });
  });

  it("sendes med som tre felt", () => {
    expect(
      levelExportFields({ autoLevel: false, trimDb: 1, gainDb: -2 }),
    ).toEqual({ autoLevel: false, trimDb: 1, gainDb: -2 });
  });
});

describe("effektiv gevinst", () => {
  it("Auto på: planlagt gevinst pluss finjustering, aldri den rå gevinsten", () => {
    expect(
      effectiveGainDb({ autoLevel: true, trimDb: -1.5, gainDb: 12 }, 9.5),
    ).toBe(8);
  });

  it("Auto på uten plan ennå: bare finjusteringen", () => {
    expect(
      effectiveGainDb({ autoLevel: true, trimDb: 2, gainDb: 12 }, null),
    ).toBe(2);
    expect(
      effectiveGainDb({ autoLevel: true, trimDb: 0, gainDb: 0 }, Number.NaN),
    ).toBe(0);
  });

  it("Auto av: den rå gevinsten, aldri planen eller finjusteringen", () => {
    expect(
      effectiveGainDb({ autoLevel: false, trimDb: 5, gainDb: -4 }, 9.5),
    ).toBe(-4);
  });
});

describe("glideren", () => {
  it("klemmer til området og runder til halve dB", () => {
    expect(snapDb(7.2, TRIM_MIN_DB, TRIM_MAX_DB)).toBe(TRIM_MAX_DB);
    expect(snapDb(-9, TRIM_MIN_DB, TRIM_MAX_DB)).toBe(TRIM_MIN_DB);
    expect(snapDb(1.3, TRIM_MIN_DB, TRIM_MAX_DB)).toBe(1.5);
    expect(snapDb(30, GAIN_MIN_DB, GAIN_MAX_DB)).toBe(24);
    expect(snapDb(-20, GAIN_MIN_DB, GAIN_MAX_DB)).toBe(-12);
  });

  it("et ikke-tall blir 0, og null er aldri −0", () => {
    expect(snapDb(Number.NaN, -6, 6)).toBe(0);
    expect(Object.is(snapDb(-0.2, -6, 6), -0)).toBe(false);
  });
});

describe("bølgeformen med gevinst", () => {
  it("0 dB er ingen endring", () => {
    expect(gainLinear(0)).toBe(1);
    expect(scaledBar(0.4, 1, 100)).toEqual({ height: 40, over: false });
  });

  it("+6 dB dobler stolpen (omtrent) og −6 dB halverer den", () => {
    expect(scaledBar(0.2, gainLinear(6), 100).height).toBeCloseTo(39.9, 1);
    expect(scaledBar(0.2, gainLinear(-6), 100).height).toBeCloseTo(10.0, 1);
  });

  it("høyden klemmes til lerretet, og toppen over taket (−1 dBTP) får advarselskant", () => {
    const loud = scaledBar(0.9, gainLinear(3), 100);
    expect(loud.height).toBe(100);
    expect(loud.over).toBe(true);
    // Rett under taket: ingen kant. Rett over: kant.
    expect(scaledBar(LIMITER_CEILING_LIN - 0.01, 1, 100).over).toBe(false);
    expect(scaledBar(LIMITER_CEILING_LIN + 0.01, 1, 100).over).toBe(true);
  });

  it("taket er −1 dBTP som lineær amplitude", () => {
    expect(LIMITER_CEILING_LIN).toBeCloseTo(0.891, 3);
  });
});

describe("tallet slik det leses", () => {
  it("norsk desimalkomma, ekte minustegn, og null uten fortegn", () => {
    expect(formatDb(9.5)).toBe("+9,5 dB");
    expect(formatDb(-3)).toBe("−3 dB");
    expect(formatDb(0)).toBe("0 dB");
    expect(formatDb(0.04)).toBe("0 dB");
    expect(formatDb(9.5, ".")).toBe("+9.5 dB");
    expect(formatDb(Number.NaN)).toBe("");
  });
});

describe("trengs det en kjede for «Etter»?", () => {
  const auto = { autoLevel: true, trimDb: 0, gainDb: 0 };
  const off = { autoLevel: false, trimDb: 0, gainDb: 0 };
  it("ja når lyden behandles, Auto er på eller nivået flyttes", () => {
    expect(needsChain(true, off, 0)).toBe(true);
    expect(needsChain(false, auto, 0)).toBe(true);
    expect(needsChain(false, off, 3)).toBe(true);
  });
  it("nei når «Etter» er lik «Før»", () => {
    expect(needsChain(false, off, 0)).toBe(false);
  });
});

describe("«Målt»: programmet etter nivåtrinnet", () => {
  const plan = {
    integratedLufs: -25.5,
    truePeakDb: -8,
    measurable: true,
  };
  it("legger gevinsten på lydstyrke og topp", () => {
    const m = measuredAfter(plan, 9.5);
    expect(m?.lufs).toBeCloseTo(-16);
    expect(m?.peakDbtp).toBe(-1);
    expect(m?.limited).toBe(true);
  });
  it("uten begrenser når toppen holder seg under −1 dBTP", () => {
    const m = measuredAfter({ ...plan, truePeakDb: -20 }, 9.5);
    expect(m?.peakDbtp).toBeCloseTo(-10.5);
    expect(m?.limited).toBe(false);
  });
  it("stille opptak har ingen tall", () => {
    expect(measuredAfter({ ...plan, measurable: false }, 0)).toBeNull();
  });
  it("tallformat: komma og ekte minus", () => {
    expect(formatLevelNumber(-25.54)).toBe("−25,5");
    expect(formatLevelNumber(-16, ".")).toBe("−16.0");
    expect(formatLevelNumber(3)).toBe("3,0");
    expect(formatLevelNumber(Number.NaN)).toBe("");
  });
});
