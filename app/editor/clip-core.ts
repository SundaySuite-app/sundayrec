/**
 * Klippmerkene — ren logikk («Låst skjerm»).
 *
 * Bakenden (`editor_clip_scan`) sier hvor OPPTAKET selv nådde full utstyring, som områder
 * (første til siste treff). Her avgjøres hva som vises (områdene begrenset til det som beholdes)
 * og hvor «Klipper · N» hopper til.
 */

export interface CutRange {
  start: number;
  end: number;
}

/** Et område der opptaket klipper (sekunder); `end === start` for ett enkelt treff. */
export interface ClipRunRange {
  start: number;
  end: number;
}

/**
 * Merkene som vises: hvert klippeområde BEGRENSET til det som beholdes. Et område som starter
 * i et kutt og fortsetter inn i lyd som blir med, viser et merke der den beholdte biten starter
 * (kuttets slutt); et område som er helt kuttet, viser ingenting. Stigende rekkefølge beholdes.
 * Kuttets slutt hører ikke til kuttet (halvåpent), som ellers i redigeringen.
 */
export function visibleMarks(
  runs: readonly ClipRunRange[],
  cuts: readonly CutRange[],
): number[] {
  const sorted = [...cuts].sort((a, b) => a.start - b.start);
  const out: number[] = [];
  for (const run of runs) {
    let at = run.start; // starten på den beholdte biten vi er i
    let open = true;
    for (const c of sorted) {
      if (c.end <= at) continue;
      if (c.start > run.end) break;
      if (c.start > at) out.push(at); // biten [at, c.start) beholdes
      at = Math.max(at, c.end);
      if (at > run.end) {
        open = false;
        break;
      }
    }
    if (open) out.push(at);
  }
  return out;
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
