/**
 * Formen på en nivåkilde: den delte VU-strømmen i hvile, og opptaksmotorens
 * egen telemetri mens det tas opp. Alt i dBFS.
 */

/** Én pakke. */
export interface VuPacket {
  /** Nivået stolpene tegner (RMS der kilden har det). */
  l: number;
  r: number;
  /** Toppene — «for høyt» handler om toppene. */
  peakL: number;
  peakR: number;
  /** Kilden har bare én kanal. */
  mono?: boolean;
}

/** Abonnerer, og returnerer en avslutter — samme kontrakt som `acquireVuFeed`. */
export type VuSource = (emit: (packet: VuPacket) => void) => () => void;
