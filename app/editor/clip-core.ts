/**
 * Klippmerkene — ren logikk («Låst skjerm»).
 *
 * Bakenden (`editor_clip_scan`) sier hvor OPPTAKET selv nådde full utstyring. Her avgjøres hvilke
 * av dem som vises (ikke de som ligger i et kutt) og hvor «Klipper · N» hopper til.
 */

export interface CutRange {
  start: number;
  end: number;
}

/** Merkene som ikke ligger inne i et fjernet område. Stigende rekkefølge beholdes. */
export function visibleMarks(
  marks: readonly number[],
  cuts: readonly CutRange[],
): number[] {
  return marks.filter((m) => !cuts.some((c) => m >= c.start && m < c.end));
}

/** Margen mot spillehodet: et merke man står på regnes ikke som «neste». */
export const NEXT_EPSILON_SEC = 0.05;

/**
 * Neste merke etter spillehodet. Er det ingen igjen, går det rundt til det første.
 * `null` når det ikke finnes noen merker.
 */
export function nextMark(marks: readonly number[], at: number): number | null {
  if (marks.length === 0) return null;
  for (const m of marks) if (m > at + NEXT_EPSILON_SEC) return m;
  return marks[0] ?? null;
}
