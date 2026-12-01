/**
 * Å komme til hvert kutt uten musen — ren logikk.
 *
 * Kuttene midt i opptaket har en «angre»-knapp på bølgeformen; den finnes bare mens kuttet er i
 * utsnittet. Punktum/komma hopper mellom dem (utsnittet sentreres, knappen får fokus) og
 * Enter legger biten tilbake. Hode og hale hører håndtakene til og er ikke med.
 *
 * To knapper som sitter tettere enn én knappebredde kan ikke begge treffes med musen: bare den
 * første i en slik gruppe vises, de andre er skjult men beholder fokus og navn.
 */

export interface CutLike {
  start: number;
  end: number;
}

/** Så nær filkanten (sekunder) regnes et kutt som hode eller hale. */
export const EDGE_SEC = 0.01;
/** Minste avstand mellom to synlige «angre»-knapper, piksler (knappen er 30 px). */
export const RESTORE_MIN_GAP_PX = 34;

/** Indeksene (i kuttlista) til kuttene midt i opptaket, i listens rekkefølge. */
export function innerCutIndexes(
  cuts: readonly CutLike[],
  total: number,
): number[] {
  const out: number[] = [];
  cuts.forEach((c, i) => {
    if (c.start > EDGE_SEC && c.end < total - EDGE_SEC) out.push(i);
  });
  return out;
}

/**
 * Neste (`dir` = 1) eller forrige (−1) kutt, rundt i endene. `current` er kuttet som har fokus nå
 * (indeks i kuttlista) eller `null`; da regnes det fra spillehodet `at`. `null` uten kutt.
 */
export function neighbourCut(
  cuts: readonly CutLike[],
  total: number,
  current: number | null,
  at: number,
  dir: 1 | -1,
): number | null {
  const inner = innerCutIndexes(cuts, total);
  if (inner.length === 0) return null;
  if (current !== null && inner.includes(current)) {
    const pos = inner.indexOf(current);
    return inner[(pos + dir + inner.length) % inner.length] ?? null;
  }
  if (dir === 1) {
    return inner.find((i) => cuts[i]!.start > at) ?? inner[0] ?? null;
  }
  for (let k = inner.length - 1; k >= 0; k--) {
    if (cuts[inner[k]!]!.end < at) return inner[k]!;
  }
  return inner[inner.length - 1] ?? null;
}

/**
 * Hvilke knapper som er «stablet» oppå en forrige: `centersPx` er midtpunktene i stigende
 * rekkefølge; en knapp tettere enn `minGap` på den forrige VISTE er stablet.
 */
export function stackedButtons(
  centersPx: readonly number[],
  minGap = RESTORE_MIN_GAP_PX,
): boolean[] {
  let lastShown = -Infinity;
  return centersPx.map((c) => {
    if (c - lastShown < minGap) return true;
    lastShown = c;
    return false;
  });
}
