/**
 * Auto-nivå — de rene tingene: hva som er gevinsten, hvordan den tegnes og
 * hvordan den leses.
 *
 * Valget er tre tall og en bryter, og de bor i `sound.ts` som signaler. Her er
 * regnestykkene, node-testet, uten signaler og uten DOM:
 *
 *   Auto på   gevinst = planlagt gevinst (fra målingen) + finjustering (±6 dB)
 *   Auto av   gevinst = rå gevinst (−12…+24 dB)
 *
 * Samme funksjon mater avspillingen, bølgeformen og eksporten, så de tre aldri
 * kan være uenige om hvor høyt «Etter» er.
 */

/** Finjusteringen rundt målet når Auto-nivå er på. */
export const TRIM_MIN_DB = -6;
export const TRIM_MAX_DB = 6;
/** Rå gevinst når Auto-nivå er av. */
export const GAIN_MIN_DB = -12;
export const GAIN_MAX_DB = 24;
/** Tastatursteg og glidersteg. */
export const LEVEL_STEP_DB = 0.5;

/** Målet Auto-nivå går mot. Samme tall som «Podkastklar lyd» (−16 LUFS). */
export const TARGET_LUFS = -16;

/** Taket begrenseren holder (−1 dBTP) som lineær amplitude. */
export const LIMITER_CEILING_LIN = 10 ** (-1 / 20);

export interface LevelChoice {
  autoLevel: boolean;
  trimDb: number;
  gainDb: number;
}

export const DEFAULT_LEVEL: LevelChoice = {
  autoLevel: true,
  trimDb: 0,
  gainDb: 0,
};

/** Klem til [min, max] og rund til nærmeste halve dB. Ikke-tall blir 0. */
export function snapDb(value: number, min: number, max: number): number {
  if (!Number.isFinite(value)) return 0;
  const snapped = Math.round(value / LEVEL_STEP_DB) * LEVEL_STEP_DB;
  return Math.min(max, Math.max(min, snapped)) + 0; // + 0: aldri −0
}

/** Gevinsten (dB) lyden får «Etter». Mangler planen, regnes Auto-nivå som 0 dB + finjustering. */
export function effectiveGainDb(
  choice: LevelChoice,
  plannedGainDb: number | null,
): number {
  if (!choice.autoLevel) return choice.gainDb;
  const planned =
    plannedGainDb !== null && Number.isFinite(plannedGainDb)
      ? plannedGainDb
      : 0;
  return planned + choice.trimDb;
}

export function gainLinear(db: number): number {
  return Number.isFinite(db) ? 10 ** (db / 20) : 1;
}

/**
 * En stolpe i bølgeformen med gevinsten på: høyden (0…maxBar) og om toppen går
 * over begrensertaket (da får stolpen en advarselskant).
 */
export function scaledBar(
  peak: number,
  gainLin: number,
  maxBar: number,
): { height: number; over: boolean } {
  const raw = peak * gainLin;
  return {
    height: Math.min(maxBar, raw * maxBar),
    over: raw > LIMITER_CEILING_LIN,
  };
}

/** «+9,5 dB», «−3 dB», «0 dB». Minus er det ekte minustegnet. */
export function formatDb(db: number, decimalSeparator = ","): string {
  if (!Number.isFinite(db)) return "";
  const rounded = Math.round(db * 10) / 10;
  if (rounded === 0) return "0 dB";
  const body = Math.abs(rounded).toFixed(rounded % 1 === 0 ? 0 : 1);
  return `${rounded < 0 ? "−" : "+"}${body.replace(".", decimalSeparator)} dB`;
}

/** Feltene en eksport eller lytting arver fra nivåvalget. */
export interface LevelExportFields {
  autoLevel: boolean;
  trimDb: number;
  gainDb: number;
}

export function levelExportFields(choice: LevelChoice): LevelExportFields {
  return {
    autoLevel: choice.autoLevel,
    trimDb: choice.trimDb,
    gainDb: choice.gainDb,
  };
}

/**
 * Trengs det en kjede i motoren for «Etter»? Ja når lyden behandles
 * («Podkastklar lyd») eller nivået flyttes; ellers er «Etter» lik «Før».
 */
export function needsChain(
  podcastAudio: boolean,
  choice: LevelChoice,
  effectiveDb: number,
): boolean {
  return podcastAudio || choice.autoLevel || effectiveDb !== 0;
}

/** Taket på sann topp etter gevinst (dBTP): begrenseren holder toppene under det. */
export const PEAK_CEILING_DBTP = -1;

/** Det «Måling»-kolonnen i «Lyd»-gardinet viser: programmet etter nivåtrinnet. */
export interface MeasuredAfter {
  lufs: number;
  /** Sann topp etter gevinst og begrenser, dBTP. */
  peakDbtp: number;
  /** Begrenseren må ta toppene (de ville gått over taket uten den). */
  limited: boolean;
}

/**
 * Hva programmet måler ETTER at gevinsten `gainDb` er lagt på målingen `plan` (integrert lydstyrke
 * og sann topp FØR nivåtrinnet). Toppen holdes under `PEAK_CEILING_DBTP`; `limited` sier at
 * begrenseren måtte gripe inn. Stille opptak (`measurable: false`) har ingen tall: `null`.
 */
export function measuredAfter(
  plan: { integratedLufs: number; truePeakDb: number; measurable: boolean },
  gainDb: number,
): MeasuredAfter | null {
  if (!plan.measurable) return null;
  const raw = plan.truePeakDb + gainDb;
  const limited = raw > PEAK_CEILING_DBTP;
  return {
    lufs: plan.integratedLufs + gainDb,
    peakDbtp: limited ? PEAK_CEILING_DBTP : raw,
    limited,
  };
}

/** «−25,5» — ett desimal, ekte minustegn. */
export function formatLevelNumber(
  value: number,
  decimalSeparator = ",",
): string {
  if (!Number.isFinite(value)) return "";
  const rounded = Math.round(value * 10) / 10;
  const body = Math.abs(rounded).toFixed(1).replace(".", decimalSeparator);
  return `${rounded < 0 ? "−" : ""}${body}`;
}
