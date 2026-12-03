/**
 * «Til stede» — en liten tilstandsmaskin for noe som skal animere INN og UT.
 *
 * Preact fjerner et element i samme øyeblikk det slutter å rendres, og da får
 * en ut-animasjon aldri kjørt. Maskinen holder elementet montert gjennom
 * `leaving` til animasjonen er ferdig (`done`), og gir inn-animasjonen ett
 * bilde i `entering` (montert, men i start-tilstanden) før den går til
 * `shown`, så nettleseren har noe å animere FRA.
 *
 * Ren logikk uten DOM, så den kan prøves i vitest; kroken som driver den med
 * `requestAnimationFrame` og en tidsfrist bor i `use-presence.ts`.
 */

export type PresenceState = "hidden" | "entering" | "shown" | "leaving";

export type PresenceEvent =
  /** Eieren vil vise elementet. */
  | "on"
  /** Eieren vil skjule elementet. */
  | "off"
  /** Ett bilde er tegnet etter monteringen — start inn-animasjonen. */
  | "frame"
  /** Ut-animasjonen er ferdig — elementet kan fjernes. */
  | "done";

/** Start-tilstanden: synlig fra første opptegning gir ingen inn-animasjon. */
export function initialPresence(on: boolean): PresenceState {
  return on ? "shown" : "hidden";
}

export function presenceStep(
  state: PresenceState,
  event: PresenceEvent,
): PresenceState {
  switch (event) {
    case "on":
      // Midt i en utgang: snu rett tilbake, uten å montere på nytt.
      if (state === "leaving") return "shown";
      return state === "hidden" ? "entering" : state;
    case "off":
      if (state === "entering") return "hidden";
      return state === "shown" ? "leaving" : state;
    case "frame":
      return state === "entering" ? "shown" : state;
    case "done":
      return state === "leaving" ? "hidden" : state;
  }
}

/** Skal elementet stå i treet? */
export function isMounted(state: PresenceState): boolean {
  return state !== "hidden";
}

/** Står elementet i sin synlige slutt-tilstand (målet for animasjonen)? */
export function isShown(state: PresenceState): boolean {
  return state === "shown";
}
