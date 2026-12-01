/**
 * Den låste skjermen har to former («Låst skjerm»): romslig og komprimert.
 *
 * Under disse målene (vinduet, ikke skjermen) strammes avstandene, og Juster, «Podkastklar» og
 * «Ferdig lengde» går ut av verktøyraden — de bor i «Lyd»-gardinet. Tallene står også som
 * `@media` i `editor.module.css`; endres de ene, endres de andre.
 */

/** Lavere vindu enn dette er komprimert. */
export const COMPACT_BELOW_HEIGHT = 760;
/** Smalere vindu enn dette er komprimert. */
export const COMPACT_BELOW_WIDTH = 1300;

export function isCompact(width: number, height: number): boolean {
  return height < COMPACT_BELOW_HEIGHT || width < COMPACT_BELOW_WIDTH;
}
