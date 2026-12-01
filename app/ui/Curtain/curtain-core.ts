/**
 * Gardinregisteret — «bare ett gardin om gangen» («Låst skjerm»).
 *
 * Et gardin som åpnes melder seg her; er et annet åpent fra før, lukkes det
 * først (via sitt eget `onClose`, så eieren av tilstanden får vite det).
 * Ren logikk uten DOM, slik at regelen kan testes i node-miljøet.
 */

interface Held {
  id: string;
  close: () => void;
}

let held: Held | null = null;

/** Ta gardin-plassen. Lukker det som holdt den, om det er et annet gardin. */
export function claimCurtain(id: string, close: () => void): void {
  const prev = held;
  held = { id, close };
  if (prev && prev.id !== id) prev.close();
}

/** Gi fra seg plassen — bare hvis den fortsatt er din. */
export function releaseCurtain(id: string): void {
  if (held?.id === id) held = null;
}

/** Hvilket gardin som er åpent nå (til tester og feilsøking). */
export function openCurtainId(): string | null {
  return held?.id ?? null;
}
