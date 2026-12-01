/**
 * Klippmerkene på bølgeformen: hvor OPPTAKET selv nådde full utstyring (`editor_clip_scan`).
 *
 * Skannet går én gang per fil og er uavhengig av kutt og lydvalg (skaden ligger i fila), så
 * kuttene avgjør bare hvilke merker som VISES (`visibleMarks`). Lampa «Klipper · N» teller de
 * synlige, og et trykk på den hopper til neste etter spillehodet.
 */

import { computed, signal } from "@preact/signals";

import { nextMark, visibleMarks, type ClipRunRange } from "./clip-core";
import { cuts, E, playheadSec } from "./model";
import { seekTo } from "./playback";

/** Klippeområdene fra bakenden (sekunder), eller `null` før svaret er inne / når det ikke kan skannes. */
export const clipMarksRaw = signal<ClipRunRange[] | null>(null);

/** Merkene som vises: områdene begrenset til det som beholdes. Tom liste til skannet er ferdig. */
export const clipMarks = computed(() =>
  visibleMarks(clipMarksRaw.value ?? [], cuts.value),
);

let scanFor = "";
let retry = 0;
/** Hvilket skann som er det siste bestilte: bare det kan sette svaret eller bestille på nytt, så
 *  et avløst skann aldri legger et nytt oppå (ett skann i luften, ett ventende forsøk). */
let scanGen = 0;
/** Ventetid før et skann som bakenden avviste (opptak/eksport går) bestilles på nytt. */
export const CLIP_SCAN_RETRY_MS = 4000;

/** Skann fila ÉN gang. En feilet eller manglende skanning er ikke en feil å vise: ingen merker. */
export function ensureClipScan(): void {
  const token = E.sourceToken;
  if (!token || scanFor === token) return;
  scanFor = token;
  window.clearTimeout(retry);
  retry = 0;
  clipMarksRaw.value = null;
  const gen = ++scanGen;
  void Promise.resolve(window.api.editorClipScan(token))
    .catch(() => null)
    .then((answer) => {
      if (gen !== scanGen || scanFor !== token) return;
      if (answer === "busy") {
        scanFor = "";
        retry = window.setTimeout(ensureClipScan, CLIP_SCAN_RETRY_MS);
        return;
      }
      clipMarksRaw.value = answer
        ? answer.runs.map((r) => ({ start: r.startSec, end: r.endSec }))
        : null;
    });
}

/** Slipp skannet (fila lukkes). */
export function resetClipScan(): void {
  scanFor = "";
  scanGen++;
  window.clearTimeout(retry);
  retry = 0;
  clipMarksRaw.value = null;
}

/** «Klipper · N»: hopp til neste merke etter spillehodet (rundt på slutten). */
export function seekToNextClip(): void {
  const at = nextMark(clipMarks.peek(), playheadSec.peek());
  if (at !== null) seekTo(at);
}
