/**
 * Nivåmåleren sin tilstand: det motoren sier om hva som når lydkortet.
 *
 * Rust sender `meter`-hendelser (~30 i sekundet mens det er lyd): høyeste utslag per kanal siden
 * forrige, etter gevinst, begrenser og tone. De skrives til vanlige variabler, IKKE signaler:
 * måleren tegner seg selv i sin egen rAF-løkke (`Meter.tsx`), og et signal skrevet 30 ganger i
 * sekundet ville re-rendret treet for hvert. Det ENE signalet er antall klipp på utgangen, som
 * endres sjelden.
 */

import { signal } from "@preact/signals";
import type { EditorListenEvent } from "@legacy/bindings/EditorListenEvent";

/** Siste toppverdi per kanal, lineær. Leses av tegneløkka. */
export const meterLevel = { l: 0, r: 0 };

/**
 * Hvor mange ganger utgangen har klippet siden økta ble åpnet (en lang overstyring teller én
 * gang). «Etter» går gjennom begrenseren (tak 0,891 ≈ −1 dBFS) og kan aldri nå full utstyring, så
 * tallet er et «Før»-tall: det forteller at kilden selv klipper når den spilles uten bearbeiding.
 * Verdien står som `data-output-clips` på måleren (til prøvene og skjermleseren), ikke som egen
 * lampe — klippmerkene på bølgeformen og «Klipper · N» er brukerens varsel om det samme.
 */
export const outputClips = signal(0);

const wake = new Set<() => void>();

/** Tegneløkka melder seg her og vekkes når det kommer nye tall. */
export function subscribeMeter(fn: () => void): () => void {
  wake.add(fn);
  return () => {
    wake.delete(fn);
  };
}

export function feedMeter(e: Extract<EditorListenEvent, { kind: "meter" }>) {
  meterLevel.l = e.peakL;
  meterLevel.r = e.peakR;
  if (outputClips.peek() !== e.clips) outputClips.value = e.clips;
  for (const fn of [...wake]) fn();
}

/** Stille: økta ble lukket eller fila byttet. */
export function resetMeter(): void {
  meterLevel.l = 0;
  meterLevel.r = 0;
  if (outputClips.peek() !== 0) outputClips.value = 0;
  for (const fn of [...wake]) fn();
}
