/**
 * Nivåvalget i `sound.ts`: signalene, målingen og live-gevinsten.
 *
 * MUTASJONSPRØVEN: la `setTrimDb` ikke klemme, og «klemmes»-testen blir rød. La glideren bestille
 * en ny kjede (ta `trimDb` ut av `programKey`-fjerningen), og «glideren er en live melding» blir rød.
 */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { E, resetFileState } from "./model";
import { startPlay, teardownPlayback } from "./playback";
import {
  autoLevel,
  effectiveGain,
  ensureLevelPlan,
  gainDb,
  levelChoice,
  levelMeasuring,
  levelPlan,
  podcastAudio,
  resetSound,
  setAutoLevel,
  setGainDb,
  setTrimDb,
  trimDb,
  watchListenPrepare,
} from "./sound";
import { fakeListen, type FakeListen } from "./test-support/fake-listen-api";

const TOKEN = "55555555-5555-4555-8555-555555555555";
const PLAN = {
  integratedLufs: -25.5,
  plannedGainDb: 9.5,
  truePeakDb: -8,
  limiterNeeded: false,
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
    await settle();
    expect(n).toBe(2);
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
    expect(engine.gains().at(-1)).toBe(11);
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

  it("Auto av: den rå gevinsten er det som sendes", async () => {
    await playing();
    setAutoLevel(false);
    setGainDb(-4);
    await settle(1000);
    expect(engine.gains().at(-1)).toBe(-4);
  });
});

it("autoLevel-signalet er det samme som valget", () => {
  autoLevel.value = false;
  expect(levelChoice().autoLevel).toBe(false);
});
