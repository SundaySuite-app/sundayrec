/**
 * Nivåvalget i `sound.ts`: signalene, målingen og live-gevinsten.
 *
 * MUTASJONSPRØVEN: la `setTrimDb` ikke klemme, og «klemmes»-testen blir rød. La glideren bestille
 * en ny kjede (ta `trimDb` ut av `programKey`-fjerningen), og «glideren er en live melding» blir rød.
 */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { cuts, E, resetFileState } from "./model";
import { startPlay, teardownPlayback } from "./playback";
import {
  autoLevel,
  effectiveGain,
  ensureLevelPlan,
  gainDb,
  levelChoice,
  chainPct,
  levelBusy,
  levelMeasuring,
  levelPlan,
  levelPlanFresh,
  liveOffsetDb,
  podcastAudio,
  resetSound,
  setAutoLevel,
  setGainDb,
  setTrimDb,
  trimDb,
  watchListenPrepare,
  LEVEL_BUSY_RETRY_MS,
  PREPARE_DEBOUNCE_MS,
} from "./sound";
import { fakeListen, type FakeListen } from "./test-support/fake-listen-api";

const TOKEN = "55555555-5555-4555-8555-555555555555";
const PLAN = {
  integratedLufs: -25.5,
  plannedGainDb: 9.5,
  truePeakDb: -8,
  limiterNeeded: false,
  measurable: true,
};

let engine: FakeListen;
let stop: (() => void) | null;
const settle = async (ms = 0): Promise<void> => {
  await vi.advanceTimersByTimeAsync(ms);
};

beforeEach(() => {
  vi.useFakeTimers();
  engine = fakeListen();
  stop = null;
  resetFileState();
  const g = globalThis as unknown as Record<string, unknown>;
  g.requestAnimationFrame = () => 0;
  g.cancelAnimationFrame = () => {};
  g.performance = { now: () => Date.now() };
  g.window = {
    setTimeout: (fn: () => void, ms: number) => setTimeout(fn, ms),
    clearTimeout: (id: number) => clearTimeout(id),
    api: {
      ...engine.api,
      editorTaleSaid: () => Promise.resolve(null),
      prepareListen: () => Promise.resolve(true),
    },
  };
  resetSound();
  E.filePath = "/Opptak/2026-08-23.flac";
  E.sourceToken = TOKEN;
  E.duration = 3600;
});

afterEach(() => {
  stop?.();
  teardownPlayback();
  resetSound();
  resetFileState();
  vi.useRealTimers();
  delete (globalThis as unknown as Record<string, unknown>).window;
});

describe("valget", () => {
  it("har standardene Auto på, 0 og 0", () => {
    expect(levelChoice()).toEqual({ autoLevel: true, trimDb: 0, gainDb: 0 });
  });

  it("klemmes og rundes: finjusteringen ±6, den rå gevinsten −12…+24", () => {
    setTrimDb(9);
    expect(trimDb.value).toBe(6);
    setTrimDb(-2.26);
    expect(trimDb.value).toBe(-2.5);
    setGainDb(40);
    expect(gainDb.value).toBe(24);
    setGainDb(-40);
    expect(gainDb.value).toBe(-12);
  });

  it("effektiv gevinst følger modusen", async () => {
    engine.setPlan(PLAN);
    await ensureLevelPlan();
    setTrimDb(-1);
    expect(effectiveGain.value).toBe(8.5);
    setAutoLevel(false);
    setGainDb(3);
    expect(effectiveGain.value).toBe(3);
  });

  it("glemmes når fila byttes", () => {
    setAutoLevel(false);
    setGainDb(5);
    setTrimDb(2);
    levelPlan.value = PLAN;
    resetSound();
    expect(levelChoice()).toEqual({ autoLevel: true, trimDb: 0, gainDb: 0 });
    expect(levelPlan.value).toBeNull();
  });
});

describe("målingen", () => {
  it("måler én gang per fil og valg, og sier at den måler", async () => {
    engine.setPlan(PLAN);
    const run = ensureLevelPlan();
    expect(levelMeasuring.value).toBe(true);
    await run;
    expect(levelMeasuring.value).toBe(false);
    expect(levelPlan.value).toEqual(PLAN);
    await ensureLevelPlan();
    expect(levelMeasuring.value).toBe(false);
  });

  it("måler på nytt når «Podkastklar lyd» byttes", async () => {
    let n = 0;
    (
      globalThis as unknown as { window: { api: Record<string, unknown> } }
    ).window.api.editorLevelPlan = () => {
      n++;
      return Promise.resolve(PLAN);
    };
    stop = watchListenPrepare();
    await settle();
    expect(n).toBe(1);
    podcastAudio.value = false;
    await settle(PREPARE_DEBOUNCE_MS + 10);
    expect(n).toBe(2);
  });

  it("sender kuttene og lengden, og måler på nytt (med ventetid) når kuttene endres", async () => {
    const calls: Array<{ cutRegions: unknown; fullLengthSec: number }> = [];
    (
      globalThis as unknown as { window: { api: Record<string, unknown> } }
    ).window.api.editorLevelPlan = (
      _t: string,
      _p: boolean,
      c: { cutRegions: unknown; fullLengthSec: number },
    ) => {
      calls.push(c);
      return Promise.resolve(PLAN);
    };
    stop = watchListenPrepare();
    await settle();
    expect(calls).toEqual([{ cutRegions: [], fullLengthSec: 3600 }]);
    E.cuts = [{ id: "c1", start: 10, end: 20 } as never];
    cuts.value = E.cuts.slice();
    await settle(PREPARE_DEBOUNCE_MS + 10);
    expect(calls.at(-1)).toEqual({
      cutRegions: [{ start: 10, end: 20 }],
      fullLengthSec: 3600,
    });
  });

  it("opptatt (opptak/eksport): stille tilstand uten plan, og nytt forsøk senere", async () => {
    let n = 0;
    (
      globalThis as unknown as { window: { api: Record<string, unknown> } }
    ).window.api.editorLevelPlan = () => {
      n++;
      return Promise.resolve(n === 1 ? "busy" : PLAN);
    };
    await ensureLevelPlan();
    expect(levelBusy.value).toBe(true);
    expect(levelPlan.value).toBeNull();
    expect(effectiveGain.value).toBe(0);
    await settle(LEVEL_BUSY_RETRY_MS + 10);
    expect(levelBusy.value).toBe(false);
    expect(levelPlan.value).toEqual(PLAN);
  });

  it("stille opptak (measurable: false): ingen gevinst", async () => {
    engine.setPlan({ ...PLAN, plannedGainDb: 0, measurable: false });
    await ensureLevelPlan();
    expect(effectiveGain.value).toBe(0);
    setTrimDb(1);
    expect(effectiveGain.value).toBe(1);
  });

  it("en bakende uten kommandoen gir stille «ingen plan», ikke en feil", async () => {
    engine.setPlan(null);
    await ensureLevelPlan();
    expect(levelPlan.value).toBeNull();
    expect(levelMeasuring.value).toBe(false);
    expect(effectiveGain.value).toBe(0);
  });
});

describe("glideren er en live melding", () => {
  async function playing(): Promise<void> {
    engine.setPlan(PLAN);
    stop = watchListenPrepare();
    await settle();
    startPlay();
    await settle();
  }

  it("sender gevinsten uten å bygge kjeden på nytt", async () => {
    await playing();
    const chains = engine.chains().length;
    const before = engine.gains().length;

    setTrimDb(1.5);
    await settle(1000);
    expect(engine.gains().at(-1)).toBe(1.5);
    expect(engine.gains().length).toBeGreaterThan(before);
    expect(engine.chains()).toHaveLength(chains);
  });

  it("sender ikke samme tall to ganger", async () => {
    await playing();
    setTrimDb(2);
    await settle();
    const n = engine.gains().length;
    setTrimDb(2);
    await settle();
    expect(engine.gains()).toHaveLength(n);
  });

  it("uten økta sendes ingenting", async () => {
    engine.setPlan(PLAN);
    stop = watchListenPrepare();
    await settle();
    setTrimDb(3);
    await settle(1000);
    expect(engine.gains()).toEqual([]);
  });

  it("Auto av: den rå gevinsten er det som sendes — etter at en ny kjede er inne", async () => {
    await playing();
    const chains = engine.chains().length;
    setAutoLevel(false);
    setGainDb(-4);
    await settle(1000);
    // Auto på/av er en ny kjede (nytt nøytralpunkt), og forskyvningen sendes på nytt etter den.
    expect(engine.chains().length).toBeGreaterThan(chains);
    expect(engine.chains().at(-1)).toMatchObject({ autoLevel: false });
    expect(engine.gains().at(-1)).toBe(-4);
  });

  it("forskyvningen er trimmen, aldri den absolutte gevinsten", async () => {
    await playing();
    setTrimDb(2);
    await settle(1000);
    expect(effectiveGain.value).toBe(11.5);
    expect(engine.gains()).not.toContain(11.5);
    expect(engine.gains().at(-1)).toBe(2);
  });

  it("venter med forskyvningen mens en kjede av et annet valg ligger i motoren", async () => {
    await playing();
    const release = engine.holdChain();
    setAutoLevel(false);
    setGainDb(5);
    await settle(1000);
    expect(engine.gains()).not.toContain(5);
    release(true);
    await settle();
    expect(engine.gains().at(-1)).toBe(5);
  });

  it("S4: stille opptak sender 0, ikke finjusteringen", async () => {
    engine.setPlan({ ...PLAN, plannedGainDb: 0, measurable: false });
    stop = watchListenPrepare();
    await settle();
    startPlay();
    await settle();
    setTrimDb(3);
    await settle(1000);
    expect(liveOffsetDb()).toBe(0);
    expect(engine.gains().every((g) => g === 0)).toBe(true);
  });

  it("chainReady sender forskyvningen på nytt", async () => {
    await playing();
    setTrimDb(1);
    await settle(1000);
    const n = engine.gains().length;
    engine.emit({ kind: "chainReady" });
    expect(engine.gains().length).toBe(n + 1);
    expect(engine.gains().at(-1)).toBe(1);
  });

  it("chainProgress vises mens kjeden venter, og slukkes av chainReady", async () => {
    stop = watchListenPrepare();
    await settle();
    const release = engine.holdChain();
    startPlay();
    await settle();
    engine.emit({ kind: "chainProgress", pct: 40.4 });
    expect(chainPct.value).toBe(40);
    release(true);
    await settle();
    engine.emit({ kind: "chainReady" });
    expect(chainPct.value).toBeNull();
  });
});

it("N2: mens det måles på nytt er det gamle tallet ikke endelig", async () => {
  engine.setPlan(PLAN);
  await ensureLevelPlan();
  expect(levelPlanFresh.value?.plannedGainDb).toBe(PLAN.plannedGainDb);
  podcastAudio.value = !podcastAudio.value;
  let release: (p: typeof PLAN) => void = () => {};
  (
    globalThis as unknown as { window: { api: Record<string, unknown> } }
  ).window.api.editorLevelPlan = () =>
    new Promise((resolve) => {
      release = resolve as typeof release;
    });
  const run = ensureLevelPlan();
  expect(levelMeasuring.value).toBe(true);
  expect(levelPlan.value).not.toBeNull(); // det gamle ligger der for bølgeformen …
  expect(levelPlanFresh.value).toBeNull(); // … men settes ikke fram som endelig
  release(PLAN);
  await run;
  expect(levelPlanFresh.value?.plannedGainDb).toBe(PLAN.plannedGainDb);
});

it("autoLevel-signalet er det samme som valget", () => {
  autoLevel.value = false;
  expect(levelChoice().autoLevel).toBe(false);
});
