/**
 * Hjul- og styreflategesten på tidslinjen, som ren logikk (ingen DOM, ingen klokke).
 *
 * Et sveip på en styreflate er ikke én hendelse men en strøm på 60–120 per sekund, med
 * både `deltaX` og `deltaY` i hver. Å bruke bare `deltaY` (som før) gjør at et vannrett
 * sveip ikke gjør noe, og et skrått sveip ruller siden OG panorerer. Her gjøres strømmen om
 * til en handling per hendelse:
 *
 *   - `pan`  — flytt utsnittet `px` piksler (positivt = framover i tid)
 *   - `zoom` — skaler utsnittet med `factor` (> 1 = zoom ut), forankret under pekeren
 *   - `pass` — gesten er ikke vår; la nettleseren rulle siden
 *   - `none` — gesten er vår, men det er ingenting å gjøre (hendelsen skal likevel
 *     `preventDefault`-es, så den ikke ruller siden eller kjeder overscroll)
 *
 * ## Fortegn
 *
 * Tidslinjen har ETT spor og intet loddrett innhold, så begge akser panorerer i tid.
 * `deltaX > 0` (fingrene mot venstre) og `deltaY > 0` (fingrene opp, «rull ned») flytter
 * begge utsnittet framover. Panoreringen er 1:1 i piksler, så innholdet følger fingeren.
 * Zoom: `deltaY > 0` gir faktor > 1 (zoom ut), som den gamle koden.
 *
 * ## Akselås
 *
 * En gest er hendelser med under `GESTURE_GAP_MS` mellom seg (treghetsrulling
 * etter at fingrene løftes teller med, den er jo samme strøm). Når gesten har samlet mer
 * enn `LOCK_PX` bevegelse låses den til den dominerende aksen (likt → vannrett), og den andre
 * aksen ignoreres resten av gesten. Det er dét som hindrer at et litt skjevt sveip «surrer».
 */

export type WheelAction =
  | { kind: "pan"; px: number }
  | { kind: "zoom"; factor: number }
  | { kind: "pass" }
  | { kind: "none" };

export interface WheelInput {
  deltaX: number;
  deltaY: number;
  /** 0 = piksler, 1 = linjer, 2 = sider. */
  deltaMode: number;
  shiftKey: boolean;
  ctrlKey: boolean;
  metaKey: boolean;
  timeStamp: number;
}

/** Pause som avslutter en gest (ms). */
export const GESTURE_GAP_MS = 150;
/** Akkumulert bevegelse (px) før aksen låses. */
export const LOCK_PX = 4;
/** Piksler per linje i `deltaMode` 1. */
export const LINE_PX = 16;
/** Klemme per hendelse (px) for zoom: et musehakk (3 linjer = 48 px) og en rask pinch
 *  gir samme tak, så ingen hendelse zoomer mer enn ~1,25×. */
export const ZOOM_CLAMP = 25;
/** exp(25 · 0,009) ≈ 1,25. */
export const ZOOM_K = 0.009;

export interface WheelGesture {
  handle(input: WheelInput, widthPx: number): WheelAction;
  /** Er en gest i gang (sist sett under `GESTURE_GAP_MS` før `now`)? */
  active(now: number): boolean;
  reset(): void;
}

/**
 * @param lastPageScroll tidspunktet (samme tidsbase som `timeStamp`) siden siste
 *   side-rulling vi ikke selv forårsaket; `-Infinity` hvis ingen.
 */
export function createWheelGesture(
  lastPageScroll: () => number = () => -Infinity,
): WheelGesture {
  let lastAt = -Infinity;
  let accX = 0;
  let accY = 0;
  let lock: "x" | "y" | null = null;

  const reset = (): void => {
    lastAt = -Infinity;
    accX = 0;
    accY = 0;
    lock = null;
  };

  return {
    reset,
    active: (now) => now - lastAt < GESTURE_GAP_MS,
    handle(input, widthPx) {
      const unit =
        input.deltaMode === 1 ? LINE_PX : input.deltaMode === 2 ? widthPx : 1;
      let dx = input.deltaX * unit;
      let dy = input.deltaY * unit;
      const t = input.timeStamp;
      const zoom = input.ctrlKey || input.metaKey;
      const started = t - lastAt < GESTURE_GAP_MS;

      // Siden ruller allerede (sveipet begynte utenfor bølgeformen): ikke ta det over.
      // `lastAt` røres ikke, så latchingen holder så lenge siden fortsetter å rulle.
      if (!zoom && !started && t - lastPageScroll() < GESTURE_GAP_MS) {
        return { kind: "pass" };
      }

      if (!started) {
        accX = 0;
        accY = 0;
        lock = null;
      }
      lastAt = t;

      if (zoom) {
        if (dy === 0) return { kind: "none" };
        const c = Math.max(-ZOOM_CLAMP, Math.min(ZOOM_CLAMP, dy));
        return { kind: "zoom", factor: Math.exp(c * ZOOM_K) };
      }

      // Shift + musehjul: loddrett hjul betyr «vannrett». (macOS gjør det selv og
      // sender `deltaX`; derfor tas `deltaX` først hvis den finnes.)
      if (input.shiftKey) {
        dx = dx !== 0 ? dx : dy;
        dy = 0;
      }

      accX += Math.abs(dx);
      accY += Math.abs(dy);
      if (!lock && accX + accY > LOCK_PX) lock = accX >= accY ? "x" : "y";
      // Før låsen: den aksen som til nå har mest.
      const axis = lock ?? (accX >= accY ? "x" : "y");
      const px = axis === "x" ? dx : dy;
      return px === 0 ? { kind: "none" } : { kind: "pan", px };
    },
  };
}
