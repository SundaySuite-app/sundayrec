/**
 * Hvor stort bildet står i flaten: HELE bildet, aldri beskåret (`contain`),
 * og rammen er bildets egen — ingen svarte stolper inni den.
 *
 * Flata som er til overs rundt bildet (marginene) er der chips og måler kan stå
 * UTENFOR bildet; er marginen for liten, står de innenfor på en lett skjerm.
 */

export interface MonitorFit {
  w: number;
  h: number;
  /** Margin til venstre og høyre (hver side). */
  mx: number;
  /** Margin over og under (hver side). */
  my: number;
}

/** `"1920 / 1080"` → 1,777…; `null` ved ugyldig. */
export function parseAspect(aspect: string | null | undefined): number | null {
  if (!aspect) return null;
  const m = /^\s*(\d+(?:\.\d+)?)\s*\/\s*(\d+(?:\.\d+)?)\s*$/.exec(aspect);
  if (!m) return null;
  const r = Number(m[1]) / Number(m[2]);
  return Number.isFinite(r) && r > 0 ? r : null;
}

/** Størst mulig boks med forholdet `ratio` inni `boxW × boxH`, hele piksler. */
export function fitContain(
  boxW: number,
  boxH: number,
  ratio: number,
): MonitorFit {
  if (!(boxW > 0 && boxH > 0 && ratio > 0)) {
    return { w: 0, h: 0, mx: 0, my: 0 };
  }
  let w = boxW;
  let h = w / ratio;
  if (h > boxH) {
    h = boxH;
    w = h * ratio;
  }
  w = Math.floor(w);
  h = Math.floor(h);
  return { w, h, mx: (boxW - w) / 2, my: (boxH - h) / 2 };
}

/** Minste margin som rommer elementet (høyde/bredde + 6 px luft). */
export const ROOM = { top: 44, bottom: 40, right: 36 } as const;

export interface OutsideRoom {
  top: boolean;
  bottom: boolean;
  right: boolean;
}

export function outsideRoom(fit: MonitorFit): OutsideRoom {
  return {
    top: fit.my >= ROOM.top,
    bottom: fit.my >= ROOM.bottom,
    right: fit.mx >= ROOM.right,
  };
}
