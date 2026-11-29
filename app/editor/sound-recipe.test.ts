/**
 * Lyd-steget har én oppskrift: bryteren «Podkastklar lyd» (F3).
 *
 * MUTASJONSPRØVEN: la `soundExportFields(true)` returnere `{}` og eksporten mister
 * oppskriften uten at noe annet i skallet går rødt — de to første testene her gjør det.
 */

import { describe, expect, it } from "vitest";

import {
  DEFAULT_PODCAST_AUDIO,
  soundExportFields,
  taleSaidKeys,
} from "./sound-recipe";

describe("bryteren «Podkastklar lyd»", () => {
  it("er på som standard", () => {
    expect(DEFAULT_PODCAST_AUDIO).toBe(true);
  });

  it("på sender oppskriften og ingenting annet", () => {
    expect(soundExportFields(true)).toEqual({ podcastAudio: true });
  });

  it("av sender ingenting: fila kommer ut slik den gikk inn", () => {
    expect(soundExportFields(false)).toEqual({});
  });
});

describe("tre ord om hva «Podkastklar lyd» gjorde (B3b)", () => {
  const said = (codes: string[], analysed = true) => ({
    analysed,
    said: codes,
  });

  it("én linje per ting, i kjedens rekkefølge, og ukjente koder hoppes over", () => {
    expect(
      taleSaidKeys(true, said(["hum", "noise", "ny_ting", "reverb"])),
    ).toEqual(["hum", "noise", "reverb"]);
    expect(taleSaidKeys(true, said(["clicks"]))).toEqual(["clicks"]);
  });

  it("ingenting gjort på en analysert fil er «rent» — ikke tomt", () => {
    expect(taleSaidKeys(true, said([]))).toEqual(["clean"]);
    expect(taleSaidKeys(true, said(["ny_ting"]))).toEqual(["clean"]);
  });

  it("sier ingenting uten en analyse: «rent» om en fil vi ikke fikk lest er en løgn", () => {
    expect(taleSaidKeys(true, null)).toEqual([]);
    expect(taleSaidKeys(true, said([], false))).toEqual([]);
  });

  it("sier ingenting når bryteren er av", () => {
    expect(taleSaidKeys(false, said(["hum"]))).toEqual([]);
  });
});
