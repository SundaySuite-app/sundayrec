/**
 * Lyttingen gjøres klar i bakgrunnen (M2R #3, oppfølger).
 *
 * Første «Etter» venter ellers på et helt kjedepass over programmet. Lyd-steget ber derfor
 * bakenden måle programmet med en gang det åpnes, og på nytt (med ventetid) når valget eller
 * kuttene endres — og aldri under et opptak.
 *
 * MUTASJONSPRØVEN: ta `isRecording.peek()` ut av `prepareNow`, og «under et opptak»-testen
 * blir rød; ta ventetiden ut av `watchListenPrepare` (første argument alltid 0), og
 * «hurtige endringer»-testen blir rød.
 */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { isRecording } from "../state/recording";
import { E, resetFileState } from "./model";
import { startPlay, teardownPlayback } from "./playback";
import {
  PREPARE_DEBOUNCE_MS,
  autoLevel,
  listenPreparing,
  listenSide,
  podcastAudio,
  resetSound,
  setTrimDb,
  watchListenPrepare,
} from "./sound";
import { fakeListen, type FakeListen } from "./test-support/fake-listen-api";

const TOKEN = "22222222-2222-4222-8222-222222222222";

type Req = Record<string, unknown>;
let prepareCalls: Req[];
let engine: FakeListen;
/** Når satt, venter `prepareListen` på at testen åpner porten. */
let gate: Promise<boolean> | null;
let stop: (() => void) | null;

/** La tidtakerne og lovnadene kjøre ferdig; `ms` er fakeklokka, ikke veggklokka. */
const settle = async (ms = 0): Promise<void> => {
  await vi.advanceTimersByTimeAsync(ms);
};

beforeEach(() => {
  vi.useFakeTimers();
  prepareCalls = [];
  engine = fakeListen();
  gate = null;
  stop = null;
  resetFileState();
  isRecording.value = false;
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
      prepareListen: (_token: string, listen: Req) => {
        prepareCalls.push(listen);
        return gate ?? Promise.resolve(true);
      },
    },
  };
  resetSound();
  E.filePath = "/Opptak/2026-08-23.flac";
  E.sourceToken = TOKEN;
  E.duration = 3600;
  E.cuts = [{ start: 10, end: 20 }] as typeof E.cuts;
  listenSide.value = "after";
  E.playStartSec = 1800;
  podcastAudio.value = true;
});

afterEach(() => {
  stop?.();
  teardownPlayback();
  resetSound();
  resetFileState();
  isRecording.value = false;
  vi.useRealTimers();
  const g = globalThis as unknown as Record<string, unknown>;
  delete g.window;
});

describe("lyttingen gjøres klar i bakgrunnen", () => {
  it("ber om forberedelse når steget åpnes, med forespørselen «Etter» sender", async () => {
    stop = watchListenPrepare();
    await settle();

    expect(prepareCalls).toHaveLength(1);
    expect(prepareCalls[0]).toMatchObject({
      podcastAudio: true,
      cutRegions: [{ start: 10, end: 20 }],
      fullLengthSec: 3600,
    });
  });

  it("hurtige endringer gir ÉN forberedelse, etter ventetiden", async () => {
    const { cuts } = await import("./model");
    stop = watchListenPrepare();
    await settle();
    expect(prepareCalls).toHaveLength(1);

    const setCuts = (start: number) => {
      E.cuts = [{ start, end: start + 10 }] as typeof E.cuts;
      cuts.value = E.cuts.slice();
    };
    setCuts(30);
    await settle(PREPARE_DEBOUNCE_MS / 4);
    setCuts(40);
    await settle(PREPARE_DEBOUNCE_MS / 4);
    setCuts(50);
    await settle(PREPARE_DEBOUNCE_MS - 1);
    expect(prepareCalls).toHaveLength(1); // ennå ikke: ventetiden gjelder siste endring

    await settle(1);
    expect(prepareCalls).toHaveLength(2);
    expect(prepareCalls[1].cutRegions).toEqual([{ start: 50, end: 60 }]);
  });

  it("nye kutt gir ny forberedelse", async () => {
    const { cuts } = await import("./model");
    stop = watchListenPrepare();
    await settle();

    E.cuts = [{ start: 30, end: 90 }] as typeof E.cuts;
    cuts.value = E.cuts.slice();
    await settle(PREPARE_DEBOUNCE_MS);

    expect(prepareCalls).toHaveLength(2);
    expect(prepareCalls[1].cutRegions).toEqual([{ start: 30, end: 90 }]);
  });

  it("under et opptak spørres det ikke — og det tas igjen når opptaket er over", async () => {
    isRecording.value = true;
    stop = watchListenPrepare();
    await settle(PREPARE_DEBOUNCE_MS * 2);
    expect(prepareCalls).toHaveLength(0);

    podcastAudio.value = false; // en endring under opptaket
    podcastAudio.value = true;
    await settle(PREPARE_DEBOUNCE_MS * 2);
    expect(prepareCalls).toHaveLength(0);

    isRecording.value = false;
    await settle(PREPARE_DEBOUNCE_MS);
    expect(prepareCalls).toHaveLength(1);
  });

  it("et program som er målt eller måles spørres ikke om igjen", async () => {
    gate = new Promise(() => {}); // måler fortsatt
    stop = watchListenPrepare();
    await settle();
    // Et annet utsnitt og en ny planlegging av samme program: samme måling.
    E.playStartSec = 2400;
    podcastAudio.value = true;
    await settle(PREPARE_DEBOUNCE_MS * 2);
    expect(prepareCalls).toHaveLength(1);
  });

  it("ingen behandling og ingen nivåendring har ikke noe å gjøre klart", async () => {
    podcastAudio.value = false;
    autoLevel.value = false;
    stop = watchListenPrepare();
    await settle(PREPARE_DEBOUNCE_MS * 2);
    expect(prepareCalls).toHaveLength(0);
  });

  it("Auto-nivå alene gir en måling; glideren gir ingen ny", async () => {
    podcastAudio.value = false;
    stop = watchListenPrepare();
    await settle();
    expect(prepareCalls).toHaveLength(1);
    expect(prepareCalls[0]).toMatchObject({
      podcastAudio: false,
      autoLevel: true,
    });

    setTrimDb(3);
    await settle(PREPARE_DEBOUNCE_MS * 2);
    expect(prepareCalls).toHaveLength(1);
  });

  it("«Etter» venter på kjeden mens programmet måles, og sier hva den venter på", async () => {
    const release = engine.holdChain();
    stop = watchListenPrepare();
    await settle();

    startPlay();
    await settle();
    expect(listenPreparing.value).toBe(true);
    // Spiller tørt mens kjeden gjøres klar, og «Etter» er ikke valgt i motoren ennå.
    expect(engine.actions().some((a) => a.kind === "play")).toBe(true);
    expect(engine.actions().some((a) => a.kind === "side")).toBe(false);

    release(true);
    await settle();
    expect(listenPreparing.value).toBe(false);
    expect(engine.actions()).toEqual([
      { kind: "play" },
      { kind: "side", after: true },
    ]);
  });

  it("«Før» venter ikke på noe: det spiller mens kjeden gjøres klar", async () => {
    const release = engine.holdChain();
    listenSide.value = "before";
    stop = watchListenPrepare();
    await settle();

    startPlay();
    await settle();
    expect(engine.actions().some((a) => a.kind === "play")).toBe(true);
    // …og «Etter» sies ikke å vente mens «Før» er valgt.
    expect(listenPreparing.value).toBe(false);
    release(true);
    await settle();
  });

  it("er programmet allerede målt, sier «Etter» ikke at den gjør klar", async () => {
    stop = watchListenPrepare();
    await settle(); // forberedelsen svarer «klar» med en gang

    startPlay();
    await settle();
    expect(listenPreparing.value).toBe(false);
    expect(engine.chains()).toHaveLength(1);
  });
});
