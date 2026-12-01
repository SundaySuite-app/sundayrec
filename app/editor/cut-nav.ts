/**
 * Hopp mellom kuttene med tastaturet (punktum/komma): sentrer utsnittet på kuttet og gi
 * «angre»-knappen fokus. Reglene står i `cut-nav-core.ts`.
 */

import { byTestId, focusAfterRender } from "./focus";
import { neighbourCut } from "./cut-nav-core";
import { cuts, duration, playheadSec } from "./model";
import { centerOn } from "./viewport";

export const RESTORE_SELECTOR = '[data-testid="editor-cut-restore"]';

/** Kuttet («angre»-knappen) som har fokus nå, som indeks i kuttlista. */
function focusedCutIndex(): number | null {
  const el = document.activeElement;
  if (!(el instanceof HTMLElement) || !el.matches(RESTORE_SELECTOR)) {
    return null;
  }
  const n = Number(el.dataset.cutIndex);
  return Number.isInteger(n) ? n : null;
}

/** Fokuser «angre»-knappen til kutt nummer `index`, etter neste tegning. */
export function focusRestoreButton(index: number): void {
  focusAfterRender(
    () =>
      document.querySelector(`${RESTORE_SELECTOR}[data-cut-index="${index}"]`),
    byTestId('[data-testid="editor-silence"]'),
  );
}

/** Kuttet det siste hoppet gikk til. Fokuset kommer først etter to bilder, så et raskt nytt
 *  trykk må regne fra hoppet og ikke fra et fokus som ikke har landet ennå. */
let lastJump: { index: number; at: number } | null = null;
const JUMP_MEMORY_MS = 800;

export function jumpToCut(dir: 1 | -1): void {
  const list = cuts.peek();
  const now = performance.now();
  const recent =
    lastJump && now - lastJump.at < JUMP_MEMORY_MS ? lastJump.index : null;
  const at = neighbourCut(
    list,
    duration.peek(),
    focusedCutIndex() ?? recent,
    playheadSec.peek(),
    dir,
  );
  if (at === null) return;
  const cut = list[at]!;
  lastJump = { index: at, at: now };
  centerOn((cut.start + cut.end) / 2);
  // To bilder: utsnittet skrives ved neste frame, og knappen finnes først da.
  requestAnimationFrame(() => focusRestoreButton(at));
}
