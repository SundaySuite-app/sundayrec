/**
 * Formatet fra bakenden som signal: `camera_current_format` ved montering, så
 * `camera://format` (kanalen `camera-format` i api-shim) for hver endring.
 * Reglene står i `camera-format-core.ts`.
 *
 * Tåler at kommandoen ikke finnes (eldre bakende, nettleser uten Tauri):
 * svaret er da `null`, og bildet står uten chip.
 */

import { signal } from "@preact/signals";
import { useEffect } from "preact/hooks";

import { parseCameraFormat, type CameraFormat } from "./camera-format-core";

export const cameraFormat = signal<CameraFormat | null>(null);

/**
 * Abonner (hendelsen først, så spørringen: en hendelse som lander mens
 * spørringen er på vei er nyere enn svaret, og svaret får ikke overskrive den).
 */
export function watchCameraFormat(): () => void {
  let live = true;
  let sawEvent = false;
  const off = window.api.on("camera-format", (raw) => {
    if (!live) return;
    sawEvent = true;
    cameraFormat.value = parseCameraFormat(raw);
  });
  void (async () => {
    let initial: CameraFormat | null;
    try {
      initial = parseCameraFormat(await window.api.cameraCurrentFormat?.());
    } catch {
      initial = null;
    }
    if (live && !sawEvent) cameraFormat.value = initial;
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
