/**
 * Klipp og Lyd er ÉN flate: det finnes ingen steg å besøke, og ingenting venter på et besøk.
 *
 * MUTASJONSPRØVEN: legg `activeStep` eller `soundVisited` tilbake i `model.ts`/`sound.ts`, og denne
 * testen blir rød — som er poenget: en hake som venter på at noen har «vært» i Lyd finnes ikke mer.
 */

import { describe, expect, it } from "vitest";

import * as model from "./model";
import * as sound from "./sound";

describe("én flate", () => {
  it("modellen har ingen steg", () => {
    expect("activeStep" in model).toBe(false);
  });

  it("lyden har ingen «besøkt»-hake og ingen egen lytteknapp", () => {
    expect("soundVisited" in sound).toBe(false);
    expect("toggleListen" in sound).toBe(false);
  });

  it("Før/Etter er et signal på transporten, med «Etter» som standard", () => {
    expect(sound.listenSide.value).toBe("after");
  });
});
