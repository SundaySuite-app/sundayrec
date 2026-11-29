/**
 * Utsnittet — zoom, panorering og «vis alt».
 *
 * Portet fra `legacy/renderer/pages/editor/viewport.ts` med kommentaren som
 * betyr noe intakt: MATEMATIKKEN er synkron, bare TEGNINGEN er utsatt. En
 * styreflate sender hjulhendelser raskere enn skjermen oppdaterer seg, og en
 * zoom som er forankret under pekeren må regnes ut mot utsnittet slik det er i
 * det øyeblikket hendelsen kom — ellers driver forankringen.
 */

import { E, syncViewport } from "./model";
import { scheduleDraw } from "./waveform";

/** Korteste utsnitt vi lar noen zoome til. Legacys eget tall. */
const MIN_SPAN_SEC = 0.5;

/**
 * Følger utsnittet spillehodet? Brukerens panorering/zoom under avspilling setter den,
 * så `followPlayhead` ikke hopper utsnittet tilbake hver frame mot en bruker som har
 * panorert bort. Den slås av igjen når spillehodet kommer inn i utsnittet, eller ved
 * ny avspilling/søk (`resumeFollow`).
 */
let followSuspended = false;

export function isFollowSuspended(): boolean {
  return followSuspended;
}

export function resumeFollow(): void {
  followSuspended = false;
}

/** En bruker-handling på utsnittet: pause følgingen, men bare mens det spilles. */
function userMovedView(): void {
  if (E.isPlaying) followSuspended = true;
}

/** Hjul-gester sender opptil 120 hendelser i sekundet; speilet (og dermed
 *  Preact-overleggene) skrives bare én gang per frame. Matematikken på `E` er fortsatt
 *  synkron per hendelse. */
let syncFrame = 0;
function syncViewportSoon(): void {
  if (syncFrame) return;
  syncFrame = requestAnimationFrame(() => {
    syncFrame = 0;
    syncViewport();
  });
}

/** Hele opptaket. */
export function fitAll(): void {
  E.vpStart = 0;
  E.vpEnd = E.duration || 1;
  syncViewport();
  scheduleDraw();
}

/** Zoom forankret i sekundet under pekeren. */
export function zoomAt(
  atSec: number,
  factor: number,
  opts: { defer?: boolean } = {},
): void {
  const span = E.vpEnd - E.vpStart;
  if (span <= 0) return;
  const frac = (atSec - E.vpStart) / span;
  const next = span * factor;
  E.vpStart = Math.max(0, atSec - frac * next);
  E.vpEnd = Math.min(E.duration, E.vpStart + next);
  userMovedView();
  enforceMinSpan();
  if (opts.defer) syncViewportSoon();
  else syncViewport();
  scheduleDraw();
}

export function panBy(deltaSec: number, opts: { defer?: boolean } = {}): void {
  const span = E.vpEnd - E.vpStart;
  E.vpStart = Math.max(0, Math.min(E.duration - span, E.vpStart + deltaSec));
  E.vpEnd = E.vpStart + span;
  userMovedView();
  if (opts.defer) syncViewportSoon();
  else syncViewport();
  scheduleDraw();
}

/** Sentrer utsnittet om et sekund — minimapets drag. */
export function centerOn(sec: number): void {
  const half = (E.vpEnd - E.vpStart) / 2;
  E.vpStart = Math.max(0, Math.min(E.duration - half * 2, sec - half));
  E.vpEnd = E.vpStart + half * 2;
  userMovedView();
  syncViewport();
  scheduleDraw();
}

/** Rull etter spillehodet, men bare når det er i ferd med å forsvinne ut. */
export function followPlayhead(sec: number): void {
  const span = E.vpEnd - E.vpStart;
  // Brukeren har panorert bort: la den være i fred til spillehodet er innenfor igjen.
  // «Innenfor» er utenom følgesonen ytterst til høyre — ellers ville en panorering som
  // la spillehodet der, hoppet utsnittet tilbake i neste frame, rett mot brukeren.
  if (followSuspended) {
    if (sec >= E.vpStart && sec <= E.vpEnd - span * 0.1)
      followSuspended = false;
    return;
  }
  if (sec >= E.vpStart && sec <= E.vpEnd - span * 0.1) return;
  E.vpStart = Math.max(0, Math.min(E.duration - span, sec - span * 0.05));
  E.vpEnd = E.vpStart + span;
  syncViewport();
}

function enforceMinSpan(): void {
  if (E.vpEnd - E.vpStart >= MIN_SPAN_SEC) return;
  const mid = (E.vpStart + E.vpEnd) / 2;
  E.vpStart = Math.max(0, mid - MIN_SPAN_SEC / 2);
  E.vpEnd = Math.min(E.duration || MIN_SPAN_SEC, E.vpStart + MIN_SPAN_SEC);
}
