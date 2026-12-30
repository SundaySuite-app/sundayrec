/** Signal-presence hysteresis: on above −50 dBFS, off below −55 — a channel
 *  hovering at the threshold must not flicker. */
export function nextSignalState(prev: boolean, db: number): boolean {
  if (db > -50) return true;
  if (db < -55) return false;
  return prev;
}
