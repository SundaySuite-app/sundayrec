/**
 * «Etter»-lyttingen sender det eksporten sender (M2R #3), nå til avspillingsmotoren (B5b).
 *
 * Her leses det lyttingen faktisk sender (`window.api.editorListenChain`) mot det eksporten
 * ville sendt for det samme valget: bryteren «Podkastklar lyd», kuttene og lengden.
 *
 * MUTASJONSPRØVEN: la `listenRequest` ignorere `podcastAudio` og «av»-testen blir rød.
 */

import { afterEach, beforeEach, describe, expect, it } from "vitest";

import { E, resetFileState } from "./model";
import { startPlay, teardownPlayback } from "./playback";
import {
  autoLevel,
  gainDb,
  listenRequest,
  listenSide,
  podcastAudio,
  resetSound,
  trimDb,
} from "./sound";
import { soundExportFields } from "./sound-recipe";
import { fakeListen, type FakeListen } from "./test-support/fake-listen-api";

const TOKEN = "11111111-1111-4111-8111-111111111111";

let engine: FakeListen;

/** Spill (som knappen), og la lovnadene kjøre ferdig. */
async function play(): Promise<void> {
  startPlay();
  await new Promise((r) => setTimeout(r, 0));
}

beforeEach(() => {
  engine = fakeListen();
  resetFileState();
  const g = globalThis as unknown as Record<string, unknown>;
  g.requestAnimationFrame = () => 0;
  g.cancelAnimationFrame = () => {};
  g.performance = { now: () => Date.now() };
  g.window = {
    clearTimeout: () => {},
    setTimeout: () => 0,
    api: {
      ...engine.api,
      editorTaleSaid: () => Promise.resolve(null),
    },
  };
  resetSound();
  E.filePath = "/Opptak/2026-08-23.flac";
  E.sourceToken = TOKEN;
  E.duration = 3600;
  E.cuts = [{ start: 10, end: 20 }] as typeof E.cuts;
  listenSide.value = "after";
  E.playStartSec = 1800;
});

afterEach(() => {
  teardownPlayback();
  resetSound();
  resetFileState();
  const g = globalThis as unknown as Record<string, unknown>;
  delete g.window;
});

describe("«Etter» sender det eksporten sender", () => {
  it("på: oppskriften, kuttene og lengden, som eksporten", async () => {
    podcastAudio.value = true;

    await play();

    expect(engine.chains()).toHaveLength(1);
    const sent = engine.chains()[0];
    expect(sent.podcastAudio).toBe(soundExportFields(true).podcastAudio);
    expect(sent.podcastAudio).toBe(true);
    expect(sent.cutRegions).toEqual([{ start: 10, end: 20 }]);
    expect(sent.fullLengthSec).toBe(3600);
  });

  it("økta åpnes med kuttene og stedet man begynner, og ingen gjengivelse bestilles", async () => {
    podcastAudio.value = true;
    await play();

    const open = engine.log.find((c) => c.cmd === "open");
    expect(open).toMatchObject({
      cmd: "open",
      token: TOKEN,
      listen: {
        startSec: 1800,
        cutRegions: [{ start: 10, end: 20 }],
        fullLengthSec: 3600,
      },
    });
    // Ingen `masterPreview`: det finnes ikke engang på api-et i denne testen.
    expect(
      (globalThis as unknown as { window: { api: Record<string, unknown> } })
        .window.api.masterPreview,
    ).toBeUndefined();
  });

  it("samme valg settes ikke inn to ganger", async () => {
    podcastAudio.value = true;
    await play(); // spiller
    startPlay(); // (allerede i gang: ny `gen`, samme kjede)
    await play();
    expect(engine.chains()).toHaveLength(1);
  });

  it("nivåvalget følger med: Auto-nivå, finjustering og rå gevinst", async () => {
    podcastAudio.value = true;
    trimDb.value = 1.5;
    gainDb.value = 4;
    await play();
    expect(engine.chains()[0]).toMatchObject({
      autoLevel: true,
      trimDb: 1.5,
      gainDb: 4,
    });
  });

  it("uten behandling og uten nivåendring er det ingenting å høre", () => {
    podcastAudio.value = false;
    autoLevel.value = false;
    expect(listenRequest(0)).toBeNull();
  });

  it("Auto-nivå alene, eller en rå gevinst alene, er noe å høre", () => {
    podcastAudio.value = false;
    expect(listenRequest(0)).toMatchObject({
      podcastAudio: false,
      autoLevel: true,
    });
    autoLevel.value = false;
    gainDb.value = 3;
    expect(listenRequest(0)).toMatchObject({
      podcastAudio: false,
      autoLevel: false,
      gainDb: 3,
    });
  });
});
