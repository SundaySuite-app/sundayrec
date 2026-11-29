/**
 * `LevelPlan` — svaret fra `editor_level_plan` (Auto-nivå).
 *
 * ⚠️ Håndskrevet midlertidig: Rust-siden skrives parallelt, og ts-rs-bindingen
 * (`legacy/bindings/LevelPlan.ts`) finnes ikke før `npm run bindings` er kjørt mot
 * den. Når den finnes: slett denne typen og importer bindingen i stedet. Feltene
 * og navnene er kontrakten, ikke en gjetning.
 */
export interface LevelPlan {
  /** Programmets integrerte lydstyrke slik det er (LUFS), etter kuttene. */
  integratedLufs: number;
  /** Forsterkningen som flytter programmet til målet (dB). Positiv = skrur opp. */
  plannedGainDb: number;
  /** Sann topp (dBTP) slik programmet er, før forsterkningen. */
  truePeakDb: number;
  /** Planen trenger begrenseren: sann topp + forsterkning når over taket. */
  limiterNeeded: boolean;
}
