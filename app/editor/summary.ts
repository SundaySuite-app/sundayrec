/**
 * «Resultat: 28 min 10 s (av 1 t 2 min)» og «Podkastklar lyd» — de to fakta som beskriver
 * det man er i ferd med å lage.
 *
 * De sto som en lokal `Summary` i `EditorPage.tsx` mens EKSPORTER var steg 3
 * der. Etter D3 er eksporten en egen destinasjon med sin egen topplinje, og
 * begge flatene sier fortsatt det samme om den samme fila: hvor mye som blir
 * igjen, og hvilken behandling som følger med.
 *
 * Setningen bygges ETT sted, av samme grunn som alt annet i dette skallet: to
 * steder som regner ut det samme tallet er to steder som kan bli uenige om
 * det, og da er det brukeren som oppdager forskjellen.
 */

import { exportLevelSummary } from "@lib/pages/editor/export-params";
import { DOT } from "@lib/ui/dot";

import { locale, t, tf } from "../i18n";
import { exactSpan, keptSeconds } from "./editor-core";
import { cuts, duration } from "./model";
import { formatDb } from "./level-core";
import {
  autoLevel,
  gainDb,
  levelPlanFresh,
  podcastAudio,
  trimDb,
} from "./sound";
import { spanLabel } from "./span";

/** «Resultat: X (av Y)» — hva som blir igjen etter kuttene. */
export function resultLine(): string {
  const total = duration.value;
  return tf("app.editor.result", {
    kept: spanLabel(exactSpan(keptSeconds(cuts.value, total))),
    total: spanLabel(exactSpan(total)),
  });
}

/** Nivået eksporten gir: «Auto-nivå +9,5 dB», «Nivå +3 dB», eller ingenting. Samme tall som kontrollen i editoren. */
export function levelLabel(): string {
  const sep = locale.value === "en" ? "." : ",";
  const summary = exportLevelSummary(
    autoLevel.value,
    trimDb.value,
    gainDb.value,
    levelPlanFresh.value?.measurable
      ? levelPlanFresh.value.plannedGainDb
      : null,
  );
  switch (summary.kind) {
    case "auto":
      return summary.gainDb === null
        ? t("app.editor.autoLevel")
        : `${t("app.editor.autoLevel")} ${formatDb(summary.gainDb, sep)}`;
    case "manual":
      return `${t("app.editor.levelManual")} ${formatDb(summary.gainDb, sep)}`;
    default:
      return "";
  }
}

/** Hva eksporten gjør med lyden: «Podkastklar lyd» og nivået, eller «Uten lydbehandling». */
export function profileLabel(): string {
  const base = podcastAudio.value
    ? t("app.editor.podcastAudio")
    : t("app.editor.podcastOff");
  return [base, levelLabel()].filter(Boolean).join(DOT);
}
