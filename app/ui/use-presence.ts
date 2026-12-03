/**
 * Kroken rundt `presence-core.ts`: holder et element montert mens det
 * animerer ut, og gir det ett bilde i start-tilstanden før det animerer inn.
 *
 * Ut-animasjonen avsluttes på en fast tidsfrist (`exitMs`), ikke på
 * `transitionend`: hendelsen kommer aldri når animasjonen er slått av
 * (`prefers-reduced-motion`) eller elementet er skjult, og et element som
 * aldri forsvinner er verre enn et som forsvinner et øyeblikk for tidlig.
 */

import { useEffect, useRef, useState } from "preact/hooks";

import {
  initialPresence,
  isMounted,
  isShown,
  presenceStep,
  type PresenceEvent,
  type PresenceState,
} from "./presence-core";

export interface Presence {
  /** Skal elementet stå i treet? */
  mounted: boolean;
  /** Er elementet i sin synlige slutt-tilstand? (`false` = animer mot skjult) */
  shown: boolean;
}

export function usePresence(on: boolean, exitMs: number): Presence {
  const [state, setState] = useState<PresenceState>(() => initialPresence(on));
  const first = useRef(true);
  const send = (event: PresenceEvent): void =>
    setState((s) => presenceStep(s, event));

  useEffect(() => {
    if (first.current) {
      first.current = false;
      return;
    }
    send(on ? "on" : "off");
  }, [on]);

  useEffect(() => {
    if (state === "entering") {
      // To bilder: det første tegner start-tilstanden, det andre starter
      // overgangen. Ett er ikke nok i WebKit — da hopper den rett til målet.
      let inner = 0;
      const outer = requestAnimationFrame(() => {
        inner = requestAnimationFrame(() => send("frame"));
      });
      return () => {
        cancelAnimationFrame(outer);
        cancelAnimationFrame(inner);
      };
    }
    if (state === "leaving") {
      const timer = setTimeout(() => send("done"), exitMs);
      return () => clearTimeout(timer);
    }
    return undefined;
  }, [state, exitMs]);

  return { mounted: isMounted(state), shown: isShown(state) };
}
