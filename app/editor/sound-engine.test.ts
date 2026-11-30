/**
 * Transporten på avspillingsmotoren (B5b/B5c): Før/Etter er en melding, ikke en gjengivelse; en
 * endret kuttliste eller nivåvalg midt i avspilling setter inn en ny kjede uten pause; spillehodet
 * er det motoren sier. Det finnes ÉN transport (`playback.ts`), og den spiller «Etter» som standard.
 *
 * Motoren er `fakeListen()`: det den ble bedt om, i rekkefølge, og det den ville sagt tilbake.
 *
 * MUTASJONSPRØVEN: la `setListenSide("after")` ringe `installChain()` også når kjeden er inne
 * (altså bestille en ny kjede for hvert bytte), og «bytte er én melding»-testen blir rød. Ta
 * `if (e.gen < maxGen) return` ut av `onListenEvent`, og «en forsinket posisjon»-testen blir rød.
 */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { isRecording } from "../state/recording";
import { cuts, E, playbackSource, playing, resetFileState } from "./model";
import { startPlay, teardownPlayback, togglePlay } from "./playback";
import {
  PREPARE_DEBOUNCE_MS,
  autoLevel,
  listenError,
  listenPreparing,
  listenStopped,
  listenSide,
  resetSound,
  setListenSide,
  podcastAudio,
  watchListenPrepare,
} from "./sound";
import { fakeListen, type FakeListen } from "./test-support/fake-listen-api";

const TOKEN = "33333333-3333-4333-8333-333333333333";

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
      prepareListen: () => Promise.resolve(true),
    },
  };
  resetSound();
  E.filePath = "/Opptak/2026-08-23.flac";
  E.sourceToken = TOKEN;
  E.duration = 3600;
  E.cuts = [] as typeof E.cuts;
  listenSide.value = "after";
  E.playStartSec = 1800;
  podcastAudio.value = true;
});

afterEach(() => {
  stop?.();
  teardownPlayback();
  resetSound();
  resetFileState();
  vi.useRealTimers();
  delete (globalThis as unknown as Record<string, unknown>).window;
});

/** Trykk på spill/pause og la lovnadene kjøre ferdig. */
async function press(): Promise<void> {
  togglePlay();
  await settle();
}

/** Åpne økta og spill «Etter» til kjeden er inne. */
async function playingAfter(): Promise<void> {
  stop = watchListenPrepare();
  await settle();
  await press();
  expect(playing.value).toBe(true);
}

describe("Før og Etter er et bytte", () => {
  it("bytte side mens det spiller er én melding til motoren, uten ny kjede og uten pause", async () => {
    await playingAfter();
    const before = engine.log.length;

    setListenSide("before");
    await settle();
    setListenSide("after");
    await settle();

    // To meldinger, ingenting annet: ikke åpning, ikke kjede (ingenting å måle eller gjengi),
    // ikke pause. Det er derfor det er hørt med en gang.
    expect(engine.log.slice(before)).toEqual([
      { cmd: "transport", action: { kind: "side", after: false } },
      { cmd: "transport", action: { kind: "side", after: true } },
    ]);
    expect(playing.value).toBe(true);
  });

  it("«Etter» velges i motoren først når kjeden er inne", async () => {
    stop = watchListenPrepare();
    await settle();
    const release = engine.holdChain();
    togglePlay();
    await settle();
    expect(engine.actions().filter((a) => a.kind === "side")).toEqual([]);
    release(true);
    await settle();
    // Spillet startet tørt med én gang; «Etter» kommer inn når kjeden er det.
    expect(engine.actions()).toEqual([
      { kind: "play" },
      { kind: "side", after: true },
    ]);
  });

  it("er ikke kjeden inne når man trykker «Etter» under «Før», velges «Etter» når den kommer", async () => {
    listenSide.value = "before";
    stop = watchListenPrepare();
    await settle();
    const release = engine.holdChain();
    await press(); // spiller «Før» mens kjeden gjøres klar
    expect(playing.value).toBe(true);

    setListenSide("after");
    await settle();
    expect(listenPreparing.value).toBe(true);
    // Fortsatt «Før» i motoren: kjeden er ikke inne.
    expect(
      engine.actions().filter((a) => a.kind === "side" && a.after === true),
    ).toEqual([]);

    release(true);
    await settle();
    expect(listenPreparing.value).toBe(false);
    expect(engine.actions().at(-1)).toEqual({ kind: "side", after: true });
  });
});

/** Nye kutt er et nytt program: kjeden må måles på nytt mens den gamle spiller. */
const setCuts = (start: number): void => {
  E.cuts = [{ start, end: start + 10 }] as typeof E.cuts;
  cuts.value = E.cuts.slice();
};

describe("endret program midt i avspilling", () => {
  it("setter inn den nye kjeden når den er målt — uten pause, uten ny åpning", async () => {
    await playingAfter();
    const first = engine.chains();
    expect(first).toHaveLength(1);
    expect(first[0].podcastAudio).toBe(true);
    const before = engine.log.length;

    setCuts(100);
    // Kortet venter på den nye kjeden mens den gamle spiller.
    await settle(1);
    expect(listenPreparing.value).toBe(true);
    await settle(PREPARE_DEBOUNCE_MS);

    const chains = engine.chains();
    expect(chains).toHaveLength(2);
    expect(chains[1].cutRegions).toEqual([{ start: 100, end: 110 }]);
    expect(listenPreparing.value).toBe(false);
    const after = engine.log.slice(before);
    expect(after.some((c) => c.cmd === "open" || c.cmd === "close")).toBe(
      false,
    );
    expect(
      after.some((c) => c.cmd === "transport" && c.action.kind === "pause"),
    ).toBe(false);
    expect(playing.value).toBe(true);
  });

  it("hurtige endringer gir én kjede, og en forsinket eldre overstyrer ikke en nyere", async () => {
    await playingAfter();
    const slow = engine.holdChain();
    setCuts(100);
    await settle(PREPARE_DEBOUNCE_MS);
    expect(engine.chains()).toHaveLength(2);

    // Mens den treige måles, velger brukeren en tredje.
    const fast = engine.holdChain();
    setCuts(200);
    await settle(PREPARE_DEBOUNCE_MS);
    expect(engine.chains()).toHaveLength(3);
    const sidesBefore = engine
      .actions()
      .filter((a) => a.kind === "side").length;

    fast(true);
    await settle();
    const sidesAfterFast = engine
      .actions()
      .filter((a) => a.kind === "side").length;
    expect(sidesAfterFast).toBe(sidesBefore + 1);

    slow(true); // den eldre blir ferdig etter den nyere
    await settle();
    expect(engine.actions().filter((a) => a.kind === "side").length).toBe(
      sidesAfterFast,
    );
  });

  it("ingen behandling og ingen nivåendring: avspillingen står, og lyden er «Før»", async () => {
    await playingAfter();
    podcastAudio.value = false;
    autoLevel.value = false;
    await settle(PREPARE_DEBOUNCE_MS);
    expect(playing.value).toBe(true);
    expect(engine.log.some((c) => c.cmd === "close")).toBe(false);
    expect(engine.actions().at(-1)).toEqual({ kind: "side", after: false });
  });

  it("Auto-nivå av og på bestiller en ny kjede, glideren gjør det ikke", async () => {
    await playingAfter();
    const { setTrimDb } = await import("./sound");
    setTrimDb(2);
    await settle(PREPARE_DEBOUNCE_MS);
    expect(engine.chains()).toHaveLength(1);

    autoLevel.value = false;
    await settle(PREPARE_DEBOUNCE_MS);
    expect(engine.chains()).toHaveLength(2);
    expect(engine.chains()[1]).toMatchObject({ autoLevel: false });
  });
});

describe("spillehodet er det motoren sier", () => {
  it("følger Position, og en forsinket posisjon fra en eldre generasjon ignoreres", async () => {
    await playingAfter();
    expect(E.playStartSec).toBe(1800); // der økta ble åpnet

    engine.emit({ kind: "position", gen: 1, programSecs: 5, sourceSecs: 1805 });
    expect(E.playStartSec).toBe(1805);
    engine.emit({ kind: "position", gen: 2, programSecs: 9, sourceSecs: 1900 });
    expect(E.playStartSec).toBe(1900);
    // Etter et hopp kommer det én siste fra før hoppet.
    engine.emit({ kind: "position", gen: 1, programSecs: 6, sourceSecs: 1806 });
    expect(E.playStartSec).toBe(1900);
  });

  it("når programmet er spilt ut, stopper knappen, og neste spill begynner på nytt", async () => {
    await playingAfter();
    engine.emit({ kind: "ended", gen: 1 });
    expect(playing.value).toBe(false);

    await press();
    expect(
      engine
        .actions()
        .slice(-3)
        .map((a) => a.kind),
    ).toEqual(["seekSource", "play", "side"]);
    expect(engine.actions().at(-3)).toEqual({ kind: "seekSource", secs: 0 });
  });

  it("en motorfeil stopper knappen og sier fra", async () => {
    await playingAfter();
    engine.emit({ kind: "error", message: "the output device failed" });
    expect(playing.value).toBe(false);
    expect(listenError.value).toBe(true);
  });

  it("et opptak som starter stopper lyttingen: knappen står, beskjeden vises, neste spill åpner på nytt (M4R #8)", async () => {
    await playingAfter();
    expect(engine.log.filter((c) => c.cmd === "open")).toHaveLength(1);
    // Rust har lukket økta og sier det; vinduet henger ikke.
    engine.emit({ kind: "stopped" });
    expect(playing.value).toBe(false);
    expect(listenStopped.value).toBe(true);
    expect(listenError.value).toBe(false);
    expect(engine.listeners()).toBe(0);
    // Neste trykk åpner en ny økt og fjerner beskjeden.
    await press();
    expect(engine.log.filter((c) => c.cmd === "open")).toHaveLength(2);
    expect(listenStopped.value).toBe(false);
    expect(playing.value).toBe(true);
  });

  it("pause pauser motoren; fortsett spiller der det stod", async () => {
    await playingAfter();
    await press();
    expect(playing.value).toBe(false);
    expect(engine.actions().at(-1)).toEqual({ kind: "pause" });
    await press();
    const kinds = engine.actions().map((a) => a.kind);
    expect(kinds.lastIndexOf("play")).toBeGreaterThan(
      kinds.lastIndexOf("pause"),
    );
    expect(kinds.includes("seekSource")).toBe(false);
  });
});

describe("økta", () => {
  it("åpnes av første spill og lukkes når steget forlates, og hendelsene slutter å komme", async () => {
    stop = watchListenPrepare();
    await settle();
    expect(engine.log.some((c) => c.cmd === "open")).toBe(false);
    await press();
    expect(engine.listeners()).toBe(1);

    teardownPlayback();
    await settle();
    expect(engine.listeners()).toBe(0);
    expect(engine.log.at(-1)).toEqual({ cmd: "close" });
    expect(playing.value).toBe(false);
  });

  it("en åpning som mislykkes sier fra og spiller ikke", async () => {
    engine.failOpen();
    await press();
    expect(playbackSource.value).toBe("none");
    expect(playing.value).toBe(false);
    expect(engine.actions().some((a) => a.kind === "play")).toBe(false);
  });

  it("B1: «spill» sendes FØR kjeden er inne (avspilling venter aldri på målingen)", async () => {
    stop = watchListenPrepare();
    await settle();
    const release = engine.holdChain();
    togglePlay();
    await settle();
    // Kjeden er fortsatt på vei, men motoren har fått «spill» (spiller tørt).
    expect(engine.actions().some((a) => a.kind === "play")).toBe(true);
    expect(engine.actions().some((a) => a.kind === "side")).toBe(false);
    expect(playing.value).toBe(true);
    release(true);
    await settle();
    expect(playing.value).toBe(true);
  });

  it("en kjede som ikke kan settes inn sier fra, og «Etter» spilles ikke", async () => {
    stop = watchListenPrepare();
    await settle();
    const release = engine.holdChain();
    togglePlay();
    await settle();
    release(false);
    await settle();
    expect(listenError.value).toBe(true);
    expect(playing.value).toBe(false);
  });

  it("forlates steget mens lydkortet åpnes, lukkes det som åpnet", async () => {
    stop = watchListenPrepare();
    await settle();
    startPlay();
    teardownPlayback(); // før åpningen er svart
    await settle();
    expect(playing.value).toBe(false);
    expect(engine.listeners()).toBe(0);
    // Den som åpnet etter at steget var forlatt, lukkes.
    expect(engine.log.filter((c) => c.cmd === "close").length).toBeGreaterThan(
      0,
    );
  });
});

describe("foreldede trykk og åpninger (PLAN, audit 2026-11-11)", () => {
  it("forlates steget midt i åpningen, står ikke «kunne ikke spille» igjen", async () => {
    stop = watchListenPrepare();
    await settle();
    startPlay();
    teardownPlayback();
    await settle();
    expect(listenError.value).toBe(false);
  });

  it("dobbeltklikk mens «Etter» måles spiller én gang", async () => {
    stop = watchListenPrepare();
    await settle();
    const release = engine.holdChain();
    startPlay();
    await settle();
    startPlay(); // et nyere trykk gjør det første foreldet
    await settle();
    const playsBefore = engine
      .actions()
      .filter((x) => x.kind === "play").length;
    release(true);
    await settle();
    // Kjeden som kommer inn sender ikke «spill» en gang til.
    expect(engine.actions().filter((x) => x.kind === "play")).toHaveLength(
      playsBefore,
    );
    expect(playing.value).toBe(true);
  });

  it("en foreldet åpning lukker ikke økta til den nye", async () => {
    stop = watchListenPrepare();
    await settle();
    const releaseA = engine.holdOpen();
    const releaseB = engine.holdOpen();
    startPlay();
    await settle();
    teardownPlayback(); // steget forlatt mens A åpnes ...
    startPlay(); // ... og straks tilbake
    await settle();
    releaseA();
    await settle();
    releaseB();
    await settle();
    const log = engine.log.map((c) => c.cmd);
    const lastOpen = log.lastIndexOf("open");
    expect(lastOpen).toBeGreaterThan(-1);
    // Ingen lukking etter den siste åpningen: den ville tatt lydkortet fra den nye økta.
    expect(log.slice(lastOpen)).not.toContain("close");
    expect(playing.value).toBe(true);
  });
});
