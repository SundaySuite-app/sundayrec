/**
 * Planhelse som signal — én lytter, én tilstand, mange lesere (prikken, arket,
 * banneret).
 *
 * Bakenden eier fasiten (`scheduler_status.health`); dette er skallet rundt:
 * en pollende kopi (ett kall i minuttet, billig — bakenden bruker en
 * mellomlagret enhetsavlesning), og to hendelser som gir friske svar mellom
 * pollene:
 *
 *   `plan://health`        noe som kan endre bildet skjedde (en logglinje ble
 *                          skrevet, en test ble planlagt eller avlyst)
 *   `plan://test-receipt`  «Test planen» er ferdig — kvitteringen
 *
 * Eventnavnene er bakendens egne (som `scheduler://next`), så de lyttes på
 * direkte, av samme grunn som i `next-recording.ts`.
 */

import { signal } from "@preact/signals";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { PlanHealthReport } from "@legacy/bindings/PlanHealthReport";
import type { TakeLogEntry } from "@legacy/bindings/TakeLogEntry";
import type { TestReceipt } from "@legacy/bindings/TestReceipt";

const EV_HEALTH = "plan://health";
const EV_RECEIPT = "plan://test-receipt";

const POLL_MS = 60_000;

/** Siste rapport; `null` = ikke spurt eller ikke svart (aldri «grønn»). */
export const planHealth = signal<PlanHealthReport | null>(null);

/** Loggen over de siste planlagte opptakene; `null` = ikke lest. */
export const takeLog = signal<TakeLogEntry[] | null>(null);

/** Kvitteringen fra siste «Test planen», til brukeren lukker den. */
export const testReceipt = signal<TestReceipt | null>(null);

/** Brukeren har lukket «varsler er av»-banneret i denne økten. */
export const notifyBannerDismissed = signal(false);

/** Les rapporten. `refresh` = les enhet/kamera/disk på nytt nå (arket åpnes). */
export async function refreshPlanHealth(refresh = false): Promise<void> {
  try {
    const next = await window.api.getPlanHealth(refresh);
    // En mislykket lesning blanker ikke en rapport vi allerede har.
    if (next) planHealth.value = next;
  } catch (err) {
    console.warn("[plan-health] status read failed:", err);
  }
}

export async function refreshTakeLog(): Promise<void> {
  try {
    takeLog.value = await window.api.getTakeLog();
  } catch (err) {
    console.warn("[plan-health] take log read failed:", err);
  }
}

let dispose: (() => void) | null = null;

/** Koble abonnementene. Idempotent. */
export function initPlanHealth(): () => void {
  if (dispose) return dispose;
  const unlisteners: UnlistenFn[] = [];
  const track = (p: Promise<UnlistenFn>): void => {
    p.then((u) => unlisteners.push(u)).catch((err) =>
      console.warn("[plan-health] listen failed:", err),
    );
  };
  try {
    track(
      listen<null>(EV_HEALTH, () => {
        void refreshPlanHealth();
        void refreshTakeLog();
      }),
    );
    track(
      listen<TestReceipt>(EV_RECEIPT, (e) => {
        testReceipt.value = e.payload;
        void refreshPlanHealth();
        void refreshTakeLog();
      }),
    );
  } catch (err) {
    console.warn("[plan-health] listen threw:", err);
  }
  void refreshPlanHealth();
  const poll = setInterval(() => void refreshPlanHealth(), POLL_MS);
  dispose = () => {
    clearInterval(poll);
    for (const u of unlisteners) u();
    unlisteners.length = 0;
    dispose = null;
  };
  return dispose;
}
