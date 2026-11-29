/**
 * Musa og styreflaten på bølgeformen.
 *
 * Portet fra `legacy/renderer/pages/editor/canvas-input.ts`. Algoritmene er
 * legacys — måle-cachen, snappingen mot analysens grenser, hjul-zoomens
 * forankring — og de tre tingene som er byttet ut er oppkoblingen:
 *
 *   1. **Peker-hendelser, ikke muse-hendelser.** Et drag som forlater lerretet
 *      må fortsatt følges, og legacy løser det med `mouseleave` som AVSLUTTER
 *      draget. Her fanges pekeren i stedet, så et drag som går tre piksler
 *      utenfor kanten fortsetter i stedet for å bli avbrutt midt i.
 *   2. **Lytterne monteres og demonteres av `WaveformHost`.** Legacy binder
 *      dem én gang for appens levetid og har en egen kommentar om hvordan man
 *      unngår å lekke dem ved gjentatte oppsett. Her rydder unmount.
 *   3. **Kuttene går gjennom `cuts.ts`**, som speiler signalet. Legacy tegner
 *      selv i hver håndterer.
 *
 * ## Måle-cachen er ikke mikro-optimering
 *
 * `getBoundingClientRect()` tvinger en stil- og layout-gjennomgang, og
 * `pointermove` fyrer så fort pekeren rapporterer (125 Hz på mye maskinvare),
 * med hjulhendelser fra en styreflate enda tettere. Rektangelet endrer seg
 * bare når lerretet flytter eller endrer størrelse, så det måles av
 * `ResizeObserver`-en `WaveformHost` uansett har, og av scroll/resize.
 */

import { commitCutEdges, setKeepWindow } from "./cuts";
import { dragHandle, keepWindow } from "./editor-core";
import { clampToFile, grabThreshold, secToX, xToSec } from "./geometry";
import { dragWindow, E, syncCuts, type Range } from "./model";
import { seekTo, stopPlay } from "./playback";
import { clearSelection, setSelection } from "./selection";
import { centerOn, panBy, zoomAt } from "./viewport";
import { scheduleDraw } from "./waveform";
import { createWheelGesture } from "./wheel-gesture";

/** Lerretets rektangel, målt høyst én gang per layout-endring. */
let cachedRect: DOMRect | null = null;

export function invalidateCanvasRect(): void {
  cachedRect = null;
}

function rect(el: HTMLElement): DOMRect {
  if (!cachedRect) cachedRect = el.getBoundingClientRect();
  return cachedRect;
}

/** Hvor høyt oppe i lerretet linjalstripa er «spillehodets håndtak». */
const RULER_GRAB_PX = 28;

// ── Bølgeformen ─────────────────────────────────────────────────────────────

export function onCanvasPointerDown(event: PointerEvent): void {
  const canvas = E.canvas;
  if (!canvas || !E.peaks || event.button !== 0) return;
  // Én fersk måling per interaksjon: et drag som starter fra et foreldet
  // rektangel søker til feil sekund, og det er ikke en kostnad verdt å spare.
  invalidateCanvasRect();
  const box = rect(canvas);
  const x = event.clientX - box.left;
  const y = event.clientY - box.top;
  const sec = xToSec(x, box.width);
  const threshold = grabThreshold(box.width);

  // En kuttgrense under pekeren → dra den.
  for (let i = 0; i < E.cuts.length; i++) {
    if (Math.abs(sec - E.cuts[i].start) < threshold) {
      startCutEdgeDrag(canvas, event, i, "start");
      return;
    }
    if (Math.abs(sec - E.cuts[i].end) < threshold) {
      startCutEdgeDrag(canvas, event, i, "end");
      return;
    }
  }

  // Spillehodets trekant i linjalen → dra den.
  if (
    y < RULER_GRAB_PX &&
    Math.abs(x - secToX(E.playStartSec, box.width)) < 12
  ) {
    stopPlay();
    E.playheadDragging = true;
    capture(canvas, event, onPlayheadMove, onPlayheadUp);
    return;
  }

  // Ellers: marker en region (E7: den klippes først når «Klipp» trykkes).
  clearSelection();
  E.dragStartSec = clampToFile(sec);
  E.dragEndSec = E.dragStartSec;
  E.isDragging = true;
  capture(canvas, event, onSelectMove, onSelectUp);
  scheduleDraw();
}

export function onCanvasPointerMove(event: PointerEvent): void {
  const canvas = E.canvas;
  if (!canvas || !E.peaks || E.isDragging || E.playheadDragging) return;
  const box = rect(canvas);
  E.hoverSec = xToSec(event.clientX - box.left, box.width);
  scheduleDraw();
}

export function onCanvasPointerLeave(): void {
  if (E.hoverSec === -99999) return;
  E.hoverSec = -99999;
  scheduleDraw();
}

/** Når siden sist rullet av seg selv (ikke inne i bølgeformen). Brukes til å la en
 *  side-rulling som allerede pågår få slippe gjennom (`wheel-gesture` → «pass»). */
let lastPageScrollAt = -Infinity;
const wheelGesture = createWheelGesture(() => lastPageScrollAt);
/** WebKit-pinch (`gesturestart`…) pågår: `ctrlKey`-hjulet som følger med ignoreres. */
let webkitGestureActive = false;
let gestureLastScale = 1;

/** Scroll-lytteren på dokumentet: nullstill målingen, og noter side-rulling. */
export function onDocumentScroll(event: Event, wave: HTMLElement | null): void {
  invalidateCanvasRect();
  const target = event.target;
  if (wave && target instanceof Node && wave.contains(target)) return;
  lastPageScrollAt = performance.now();
}

/**
 * Hjulet og styreflaten, på HELE bølgeflaten (`.wave`, overlegg og håndtak inkludert —
 * gullvinduet dekker det meste av lerretet, og en lytter bare på `<canvas>` så aldri et
 * sveip over det). Tolkingen er `wheel-gesture`; her er bare utsnittet og `preventDefault`.
 *
 * `preventDefault` alltid når gesten er vår, også i endene av opptaket: ellers kjedes
 * overscroll videre til siden, eller WebView-en tolker et vannrett sveip som «tilbake».
 *
 * Matematikken er synkron per hendelse — det er dét som holder zoomen forankret i
 * sekundet under pekeren. Bare speilet og tegningen er utsatt (til neste frame).
 */
export function onWaveWheel(event: WheelEvent): void {
  const canvas = E.canvas;
  if (!canvas || !E.peaks) return;
  const box = rect(canvas);
  if (box.width <= 0) return;
  // Pinch i WKWebView sender både gesture* og ctrl-hjul: bare én av dem får zoome.
  if (webkitGestureActive && (event.ctrlKey || event.metaKey)) {
    event.preventDefault();
    return;
  }
  const action = wheelGesture.handle(event, box.width);
  if (action.kind === "pass") return;
  event.preventDefault();
  const span = E.vpEnd - E.vpStart;
  if (action.kind === "pan") {
    panBy((action.px * span) / box.width, { defer: true });
  } else if (action.kind === "zoom") {
    zoomAt(xToSec(event.clientX - box.left, box.width), action.factor, {
      defer: true,
    });
  }
}

/** WebKits pinch (WKWebView, Safari): `scale` er kumulativ fra `gesturestart`. */
export function onWaveGesture(event: Event): void {
  const canvas = E.canvas;
  if (!canvas || !E.peaks) return;
  event.preventDefault();
  if (event.type === "gestureend") {
    webkitGestureActive = false;
    return;
  }
  const g = event as Event & { scale?: number; clientX?: number };
  const scale = typeof g.scale === "number" && g.scale > 0 ? g.scale : 1;
  if (event.type === "gesturestart") {
    webkitGestureActive = true;
    gestureLastScale = scale;
    return;
  }
  const box = rect(canvas);
  const x = Number.isFinite(g.clientX) ? (g.clientX as number) : NaN;
  const at = Number.isFinite(x)
    ? xToSec(x - box.left, box.width)
    : (E.vpStart + E.vpEnd) / 2;
  // Fingrene fra hverandre (scale øker) = zoom inn = faktor under 1.
  zoomAt(at, gestureLastScale / scale, { defer: true });
  gestureLastScale = scale;
}

// ── Minimapet ───────────────────────────────────────────────────────────────

export function onMinimapPointerDown(event: PointerEvent): void {
  const map = E.minimap;
  if (!map || E.duration <= 0 || event.button !== 0) return;
  E.minimapDragging = true;
  const jump = (e: PointerEvent): void => {
    const box = map.getBoundingClientRect();
    const frac = Math.max(0, Math.min(1, (e.clientX - box.left) / box.width));
    centerOn(frac * E.duration);
  };
  jump(event);
  capture(map, event, jump, () => {
    E.minimapDragging = false;
  });
}

// ── Håndtakene på vinduet ─────────────────────────────────────────────

/**
 * Et gullhåndtak ble tatt tak i.
 *
 * Kalles fra `WaveformHost` — håndtakene er ekte DOM-knapper og ikke tegnede
 * piksler, slik at en tastaturbruker også kan flytte dem.
 */
/** Drar musa et vindushåndtak akkurat nå? Tastaturet deler `dragWindow`
 *  med musa og må vite hvem som eier det. */
let windowPointerDrag = false;
export function isWindowPointerDrag(): boolean {
  return windowPointerDrag;
}

export function beginWindowHandleDrag(
  side: "start" | "end",
  event: PointerEvent,
): void {
  const canvas = E.canvas;
  if (!canvas || E.duration <= 0) return;
  const target = event.currentTarget as HTMLElement | null;
  if (!target) return;
  invalidateCanvasRect();
  const box = rect(canvas);
  let window_ = keepWindow({ cuts: E.cuts, duration: E.duration });
  if (!window_) return;
  windowPointerDrag = true;

  const move = (e: PointerEvent): void => {
    const raw = xToSec(e.clientX - box.left, box.width);
    const next = dragHandle(window_ as Range, side, raw, E.duration);
    window_ = next;
    // Under draget skrives bare DRAG-speilet, ikke kuttlista: et kuttflett per
    // pekerhendelse ville lagt et øyeblikksbilde i angrestabelen 125 ganger
    // i sekundet. Speilet er det som gjør at gullvinduet følger fingeren.
    dragWindow.value = next;
    scheduleDraw();
  };

  const up = (): void => {
    windowPointerDrag = false;
    dragWindow.value = null;
    if (window_) setKeepWindow(window_);
  };

  capture(target, event, move, up);
}

// ── Dragene ─────────────────────────────────────────────────────────────────

function startCutEdgeDrag(
  canvas: HTMLCanvasElement,
  event: PointerEvent,
  index: number,
  side: "start" | "end",
): void {
  E.handleDrag = side;
  const box = rect(canvas);
  const move = (e: PointerEvent): void => {
    const cut = E.cuts[index];
    if (!cut) return;
    const raw = xToSec(e.clientX - box.left, box.width);
    const clamped =
      side === "start"
        ? Math.max(0, Math.min(cut.end - 0.1, raw))
        : Math.min(E.duration, Math.max(cut.start + 0.1, raw));
    cut[side] = clamped;
    syncCuts();
    scheduleDraw();
  };
  const up = (): void => {
    E.handleDrag = null;
    // Sorteringen og flettet skjer her, ikke per bevegelse: et drag som drar
    // én grense forbi en annen skal ende opp med ETT kutt, men bare når
    // brukeren slipper.
    commitCutEdges();
  };
  capture(canvas, event, move, up);
}

function onSelectMove(event: PointerEvent): void {
  const canvas = E.canvas;
  if (!canvas) return;
  const box = rect(canvas);
  E.dragEndSec = clampToFile(xToSec(event.clientX - box.left, box.width));
  scheduleDraw();
}

function onSelectUp(event: PointerEvent): void {
  const canvas = E.canvas;
  if (!canvas) return;
  const box = rect(canvas);
  const at = clampToFile(xToSec(event.clientX - box.left, box.width));
  const from = E.dragStartSec;
  E.isDragging = false;
  E.dragStartSec = -1;
  E.dragEndSec = -1;

  if (Math.abs(at - from) > 0.1) {
    // Et drag klipper ikke av seg selv (E7): det lager en markering med en
    // boble over seg, og kuttet går via «Klipp» → `addCut`.
    setSelection(from, at);
    return;
  }
  // Et klikk, ikke et drag: flytt spillehodet dit.
  seekTo(at);
}

function onPlayheadMove(event: PointerEvent): void {
  const canvas = E.canvas;
  if (!canvas) return;
  const box = rect(canvas);
  E.playStartSec = clampToFile(xToSec(event.clientX - box.left, box.width));
  scheduleDraw();
}

function onPlayheadUp(): void {
  E.playheadDragging = false;
  seekTo(E.playStartSec);
}

/**
 * Fang pekeren for hele dragets levetid.
 *
 * `setPointerCapture` gjør at bevegelser utenfor elementet fortsatt kommer
 * hit, og `pointercancel` er med fordi et systemvindu eller en gest kan ta
 * pekeren fra oss midt i — uten den ville draget blitt hengende igjen som
 * «pågår» for alltid.
 */
function capture(
  el: HTMLElement,
  event: PointerEvent,
  move: (e: PointerEvent) => void,
  up: (e: PointerEvent) => void,
): void {
  const id = event.pointerId;
  try {
    el.setPointerCapture(id);
  } catch {
    /* noen nettlesere nekter for en peker som allerede er sluppet */
  }
  const onMove = (e: PointerEvent): void => {
    if (e.pointerId !== id) return;
    move(e);
  };
  const finish = (e: PointerEvent): void => {
    if (e.pointerId !== id) return;
    el.removeEventListener("pointermove", onMove);
    el.removeEventListener("pointerup", finish);
    el.removeEventListener("pointercancel", finish);
    try {
      el.releasePointerCapture(id);
    } catch {
      /* allerede sluppet */
    }
    up(e);
    scheduleDraw();
  };
  el.addEventListener("pointermove", onMove);
  el.addEventListener("pointerup", finish);
  el.addEventListener("pointercancel", finish);
}
