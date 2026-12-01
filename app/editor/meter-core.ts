/**
 * Nivåmåleren — ren logikk («Låst skjerm»).
 *
 * Måleren viser det du HØRER (Før eller Etter): toppverdien per kanal som når lydkortet, etter
 * gevinst og begrenser. Skalaen er −60…0 dBFS; sonene er grønn til −18 dB, gul til −3 dB og rød
 * over (70 % og 95 % av bredden — samme tall som skissen).
 */

/** Bunnen av skalaen, dBFS. */
export const METER_MIN_DB = -60;
/** Grønn til og med denne verdien. */
export const METER_YELLOW_DB = -18;
/** Gul til og med denne verdien; over den er det rødt. */
export const METER_RED_DB = -3;
/** Hvor lenge toppmarkøren står, millisekunder. */
export const PEAK_HOLD_MS = 1500;
/** Hvor fort stolpen faller når lyden blir svakere, skala-deler (0…1) per sekund. */
export const METER_FALL_PER_SEC = 1.2;
/** Fullt utslag (≥ −0,01 dBFS) regnes som klipp. Samme grense som motoren. */
export const CLIP_DB = -0.01;

export type MeterZone = "ok" | "hot" | "over";

/** Lineær amplitude → dBFS. 0 (og alt under −∞) gir `-Infinity`. */
export function toDb(linear: number): number {
  if (!Number.isFinite(linear) || linear <= 0) return -Infinity;
  return 20 * Math.log10(linear);
}

/** Plassering på skalaen, 0 (−60 dB eller lavere) … 1 (0 dB eller høyere). */
export function meterPos(db: number): number {
  if (!Number.isFinite(db)) return db > 0 ? 1 : 0;
  const pos = (db - METER_MIN_DB) / -METER_MIN_DB;
  return Math.min(1, Math.max(0, pos));
}

/** Sonen en verdi hører til. */
export function meterZone(db: number): MeterZone {
  if (db > METER_RED_DB) return "over";
  if (db > METER_YELLOW_DB) return "hot";
  return "ok";
}

/** Gul og rød sone som deler av bredden, til gradienten. */
export const ZONE_POS = {
  yellow: meterPos(METER_YELLOW_DB),
  red: meterPos(METER_RED_DB),
} as const;

/**
 * Stolpens utslag i dette bildet: stiger med én gang, faller med fast hastighet.
 * `prev` og resultatet er skalaplasseringer (0…1).
 */
export function barStep(prev: number, target: number, dtMs: number): number {
  if (target >= prev) return target;
  return Math.max(target, prev - (METER_FALL_PER_SEC * dtMs) / 1000);
}

/** Toppmarkøren: høyeste verdi og når den ble satt. */
export interface PeakHold {
  db: number;
  at: number;
}

export const NO_HOLD: PeakHold = { db: -Infinity, at: 0 };

/** Neste tilstand: en høyere verdi (eller en utløpt markør) setter markøren på nytt. */
export function holdStep(
  prev: PeakHold,
  db: number,
  now: number,
  holdMs = PEAK_HOLD_MS,
): PeakHold {
  // Stille (`-Infinity`) skal aldri forlenge markøren: ellers ser «utløpt»
  // ut som «nettopp satt» i hvert bilde, og animasjonsløkka stopper aldri.
  if (Number.isFinite(db) && (db >= prev.db || now - prev.at > holdMs)) {
    return { db, at: now };
  }
  if (now - prev.at > holdMs) return { db: -Infinity, at: prev.at };
  return prev;
}

/** «−0,2 dB» for en toppverdi, eller «–» når det ikke er noe å vise. */
export function formatPeak(db: number, decimalSeparator = ","): string {
  if (!Number.isFinite(db) || db <= METER_MIN_DB) return "–";
  const rounded = Math.round(db * 10) / 10;
  const body = Math.abs(rounded).toFixed(1).replace(".", decimalSeparator);
  return `${rounded < 0 ? "−" : rounded > 0 ? "+" : ""}${body} dB`;
}
