/**
 * Lyd-steget har ÉN oppskrift (F3): «Podkastklar lyd» — `speech-clear` (−16 LUFS, sann topp
 * under taket) med Tales rensing foran — eller ingenting. Bryteren er hele valget.
 *
 * Før F3 het denne fila tabellen over tre profiler («Tale», «Tale og musikk», «Ingen») og
 * hvilket mastring-preset hver av dem sendte. De andre presettene, mikseren og
 * kanalreparasjonen er fjernet; det som er igjen her er de to rene tingene lyd-steget
 * trenger: hva eksporten og lyttingen sender, og utsnittet lyttingen spiller.
 *
 * Ren og node-testet med vilje: en tabell noen har lest gjennom, ikke betingelser spredt
 * utover en eksportfunksjon.
 */

/** Bryteren «Podkastklar lyd» skrur den på som standard. */
export const DEFAULT_PODCAST_AUDIO = true;

/** Feltene en eksport (og en lytting) arver fra lyd-steget. */
export interface SoundExportFields {
  /** Bakenden kjører `speech-clear`-oppskriften. Fraværende = filen slik den ble tatt opp. */
  podcastAudio?: true;
}

/**
 * Lyd-steget → lydfeltene i nyttelasten. To utfall: på gir `podcastAudio`, av gir ingenting
 * og fila kommer ut slik den gikk inn. Gamle verdier (presetnavn, mikser) finnes ikke lenger
 * og leses aldri.
 */
export function soundExportFields(podcastAudio: boolean): SoundExportFields {
  return podcastAudio ? { podcastAudio: true } : {};
}

/**
 * Lengden (sekunder) forespørselen til motoren bærer som utsnitt. Motoren spiller hele
 * programmet fra spillehodet, så tallet er bare det bakenden fortsatt krever i forespørselen.
 */
export const LISTEN_SPAN_SEC = 20;

/**
 * B3b — tre ord til den frivillige: hva «Podkastklar lyd» gjorde med akkurat dette opptaket.
 *
 * Bakenden (`editor_tale_said`) svarer med stabile koder i kjedens rekkefølge,
 * aldri prosa. Her blir de til nøkler under `app.editor.said`:
 *
 *   `hum` `noise` `reverb` `clicks` → én linje hver («Vi fjernet brum fra strømnettet»)
 *   ingenting gjort                 → `clean` («Opptaket var rent.»)
 *   analysen feilet, eller bryteren er av → ingenting. Å si «rent» om en fil vi ikke fikk
 *   lest er en løgn.
 *
 * En ukjent kode (en ny trigger i en nyere bakende) hoppes over, så skjermen
 * aldri maler en råkode.
 */
const SAID_CODES = ["hum", "noise", "reverb", "clicks"] as const;

export function taleSaidKeys(
  podcastAudio: boolean,
  said: { analysed: boolean; said: readonly string[] } | null,
): string[] {
  if (!podcastAudio || !said?.analysed) return [];
  const known = SAID_CODES.filter((c) => said.said.includes(c));
  return known.length > 0 ? known : ["clean"];
}
