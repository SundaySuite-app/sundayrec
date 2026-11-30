/**
 * Formatet fra bakenden som signal: `camera_current_format` ved montering, så
 * `camera://format` (kanalen `camera-format` i api-shim) for hver endring.
 * Reglene står i `camera-format-core.ts`.
 *
 * Begge bærer `{ seq, format }`, og bare det med høyest `seq` teller: hendelsen
 * og spørringen kan lande i hvilken som helst rekkefølge uten at et eldre svar
 * overskriver noe nyere. `format: null` rydder (kameraøkta er borte).
 *
 * Tåler at kommandoen ikke finnes (eldre bakende, nettleser uten Tauri):
 * svaret er da `null`, som ignoreres, og bildet står uten chip.
 */

import { signal } from "@preact/signals";
import { useEffect } from "preact/hooks";

import {
  NO_FORMAT,
  nextFormatState,
  type CameraFormat,
  type FormatState,
} from "./camera-format-core";

const state = signal<FormatState>(NO_FORMAT);
export const cameraFormat = signal<CameraFormat | null>(null);

function apply(raw: unknown): void {
  const next = nextFormatState(state.peek(), raw);
  if (next === state.peek()) return;
  state.value = next;
  cameraFormat.value = next.format;
}

/** Test-only: glem alt som er sett. */
export function __resetCameraFormat(): void {
  state.value = NO_FORMAT;
  cameraFormat.value = null;
}

/**
 * Abonner. `on` registrerer lytteren asynkront, så spørringen venter til den
 * er på plass (ellers kunne en endring mellom spørring og registrering gå
 * tapt); `seq` sørger uansett for at det nyeste vinner.
 */
export function watchCameraFormat(): () => void {
  let live = true;
  const off = window.api.on("camera-format", (raw) => {
    if (live) apply(raw);
  });
  void (async () => {
    try {
      await off?.ready;
    } catch {
      /* ingen hendelser kommer; spørringen står alene */
    }
    try {
      const raw = await window.api.cameraCurrentFormat?.();
      if (live) apply(raw);
    } catch {
      /* ukjent format ⇒ ingen chip */
    }
  })();
  return () => {
    live = false;
    off?.();
  };
}

/** Formatet kameraet gir nå, eller `null` (ukjent ⇒ ingen chip). */
export function useCameraFormat(): CameraFormat | null {
  useEffect(() => watchCameraFormat(), []);
  return cameraFormat.value;
}
