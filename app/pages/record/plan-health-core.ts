/**
 * Planhelsen — de rene reglene bak prikken og arket (planlegger-tillit fase B).
 *
 * Bakenden (`sundayrec_core::plan_report`) avgjør HVA som er galt og hvilken
 * knapp som retter det; her bor bare det skallet trenger for å si det: tonen på
 * prikken, hvilke ord hver kode får, og setningen i kvitteringen. Ingen
 * DOM, ingen invoke — alt er testet i `plan-health-core.test.ts`.
 */

import type { HealthFix } from "@legacy/bindings/HealthFix";
import type { PlanHealthReport } from "@legacy/bindings/PlanHealthReport";
import type { TakeOutcome } from "@legacy/bindings/TakeOutcome";
import type { TestReceipt } from "@legacy/bindings/TestReceipt";

/** Prikkens tre tilstander. `none` = ingenting å si (ikke spurt, eller ingen plan). */
export type DotTone = "none" | "ok" | "problem";

/**
 * Grønn/gul. `planOn` er stripas eget «Auto på OG minst én tid»: med planen av
 * finnes det ingenting å være frisk om, og en grønn prikk ville lovet noe uten
 * grunnlag. En rapport vi ikke fikk er `none`, aldri grønn.
 */
export function dotTone(
  report: PlanHealthReport | null,
  planOn: boolean,
): DotTone {
  if (!planOn || report === null) return "none";
  return report.items.length > 0 ? "problem" : "ok";
}

/** Skal banneret «varsler er av» stå på TA OPP? */
export function notificationsOff(report: PlanHealthReport | null): boolean {
  return report?.items.some((i) => i.code === "notifications_off") ?? false;
}

/** Katalognøkkel under `app.strip.health.fix.` for en knapp. */
export function fixKey(fix: HealthFix): string {
  return fix;
}

/** Ordet for hvordan et planlagt opptak endte (`app.strip.health.outcome.*`). */
export function outcomeKey(outcome: TakeOutcome): string {
  return outcome;
}

/** `true` for utfall som er en feil å se på (rød/gul i loggen). */
export function outcomeIsBad(outcome: TakeOutcome): boolean {
  return (
    outcome === "silent" ||
    outcome === "failed" ||
    outcome === "missed" ||
    outcome === "test_fail"
  );
}

/** Grunnene en savnet-linje kan bære i `detail`. Alt annet er rå tekst (en feil). */
const WHY_CODES = new Set(["app_closed", "asleep"]);

/**
 * Hva `detail` er i loggen: en kjent grunn (oversettes), en feiltekst (vises
 * som den er), eller ingenting. `late_start` er en merkelapp, ikke en forklaring.
 */
export function detailOf(
  detail: string | null,
): { kind: "why"; code: string } | { kind: "text"; text: string } | null {
  if (!detail || detail === "late_start") return null;
  if (WHY_CODES.has(detail)) return { kind: "why", code: detail };
  return { kind: "text", text: detail };
}

/** Nøkkel + variabler til kvitteringssetningen. */
export interface ReceiptWords {
  key:
    | "receiptOk"
    | "receiptSilent"
    | "receiptNotGrowing"
    | "receiptUnconfirmed"
    | "receiptNoStart";
  vars: Record<string, string | number>;
  ok: boolean;
}

/**
 * «Startet 11:02:00, 60 s, lyd OK» (grønn) eller hvorfor ikke (rød). Grønn bare
 * når bakenden sa `ok` — vi regner ikke om verdiktet her.
 */
export function receiptWords(r: TestReceipt): ReceiptWords {
  const vars: Record<string, string | number> = {
    time: r.startedAt ?? "—",
    s: r.seconds,
    detail: r.detail ?? "",
  };
  if (r.startedAt === null) {
    return { key: "receiptNoStart", vars, ok: false };
  }
  if (r.ok) return { key: "receiptOk", vars, ok: true };
  switch (r.sound) {
    case "silent":
      return { key: "receiptSilent", vars, ok: false };
    case "not_growing":
      return { key: "receiptNotGrowing", vars, ok: false };
    default:
      return { key: "receiptUnconfirmed", vars, ok: false };
  }
}

/** Grunnen en test ble avvist med, som nøkkel under `app.strip.health.test.`. */
export function refusalKey(reason: string | null): string {
  switch (reason) {
    case "recording":
      return "refusedRecording";
    case "take_near":
      return "refusedNear";
    case "already_planned":
      return "refusedPlanned";
    default:
      return "refusedError";
  }
}
