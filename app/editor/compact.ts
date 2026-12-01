/** Er vinduet komprimert (`layout-core.ts`)? Et signal som følger vinduets størrelse. */

import { signal } from "@preact/signals";

import { isCompact } from "./layout-core";

function now(): boolean {
  // Node (prøvene av skallet) har ingen vindu: romslig er standard.
  if (typeof window === "undefined") return false;
  return isCompact(window.innerWidth, window.innerHeight);
}

export const compactLayout = signal(now());

/** Følg vinduet så lenge flaten står. Returnerer avmeldingen. */
export function watchCompact(): () => void {
  const update = (): void => {
    const next = now();
    if (compactLayout.peek() !== next) compactLayout.value = next;
  };
  update();
  window.addEventListener("resize", update);
  return () => window.removeEventListener("resize", update);
}
