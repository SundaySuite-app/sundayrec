/**
 * «Flere valg» per planlagt opptak — den rene delen (C3).
 *
 * En slot kan avvike fra innstillingene: navn, video (og kamera), videokvalitet,
 * lydkvalitet, lydkilde og stoppregler (`SlotOptions`, alle `null` = «som
 * vanlig»), og den kan gjelde bare én dato (`date`) eller hoppe over enkelte
 * datoer (`skipDates`). Rust holder reglene (`Settings::with_slot_options`,
 * `upcoming_events`); her ligger det skjermen trenger: tomme verdier, datoene
 * som «Bare <dato>» og «Hopp over neste <dato>» betyr, og hva en blokk i uka
 * skal vise.
 *
 * ## Dato-aritmetikk i LOKAL tid
 *
 * Datoene er `YYYY-MM-DD` som i Rust (`NaiveDate`): en dag på veggen, ikke et
 * øyeblikk. Alt her regner med `Date`-objekter laget fra år/måned/dag (lokal
 * midnatt) og leser dem tilbake med lokale tilgangsmetoder — aldri
 * `toISOString()`, som er UTC og ville flyttet en dato en dag hver kveld vest
 * for Greenwich. Sommertid flytter timen, ikke datoen, så «+7 dager» er alltid
 * samme ukedag.
 *
 * ## Eldre former
 *
 * En slot lest fra en eldre profil (eller et testoppsett) kan mangle `options`,
 * `date` og `skipDates`. Alle lesere her tåler det: manglende = «som vanlig».
 */

import type { ScheduleSlot } from "@legacy/bindings/ScheduleSlot";
import type { SlotOptions } from "@legacy/bindings/SlotOptions";

import type { Weekday } from "./schedule-core";

/** Hva en redigering skriver til slotten utover dag og tid. */
export interface SlotPatch {
  options?: SlotOptions;
  date?: string | null;
  skipDates?: string[];
}

/** Alt «som vanlig». */
export function emptyOptions(): SlotOptions {
  return {
    name: null,
    video: null,
    camera: null,
    videoQuality: null,
    audioQuality: null,
    audioDevice: null,
    stopOnSilence: null,
    splitMinutes: null,
    preRollSeconds: null,
  };
}

/** En ny ukentlig slot uten egne valg — én regel for formen. */
export function newSlot(
  days: number[],
  start: string,
  stop: string,
): ScheduleSlot {
  return {
    days,
    start,
    stop,
    max: null,
    options: emptyOptions(),
    date: null,
    skipDates: [],
  };
}

/** Slottens valg, med manglende felt fylt inn som «som vanlig». */
export function optionsOf(
  slot: Pick<ScheduleSlot, "options"> | null | undefined,
): SlotOptions {
  return { ...emptyOptions(), ...(slot?.options ?? {}) };
}

/** Avviker noe fra innstillingene? */
export function hasOverrides(options: SlotOptions | null | undefined): boolean {
  if (!options) return false;
  return Object.values(options).some((v) => v !== null && v !== undefined);
}

/** To valgsett som er like (ordne-uavhengig, `undefined` = `null`). */
export function sameOptions(a: SlotOptions, b: SlotOptions): boolean {
  return JSON.stringify(canonical(a)) === JSON.stringify(canonical(b));
}

function canonical(o: SlotOptions): unknown {
  const full = optionsOf({ options: o });
  return Object.fromEntries(
    Object.entries(full)
      .sort(([x], [y]) => x.localeCompare(y))
      .map(([k, v]) => [k, v ?? null]),
  );
}

/** Det en blokk i uka viser om slottens egne valg. */
export interface BlockExtras {
  /** Navnet, eller `null`. */
  name: string | null;
  /** Video er slått PÅ for denne tiden (ikke bare «som vanlig»). */
  video: boolean;
  /** Noe avviker fra innstillingene. */
  custom: boolean;
}

export function extrasOf(
  slot: Pick<ScheduleSlot, "options"> | null | undefined,
): BlockExtras {
  const o = optionsOf(slot);
  const name = (o.name ?? "").trim();
  return {
    name: name === "" ? null : name,
    video: o.video === true,
    custom: hasOverrides(o),
  };
}

// ── Datoer ──────────────────────────────────────────────────────────────────

const ISO = /^(\d{4})-(\d{2})-(\d{2})$/;

/** `YYYY-MM-DD` → lokal midnatt, eller `null` (også for 2026-02-31). */
export function parseIso(iso: string | null | undefined): Date | null {
  const m = ISO.exec(iso ?? "");
  if (!m) return null;
  const [y, mo, d] = [Number(m[1]), Number(m[2]), Number(m[3])];
  const date = new Date(y, mo - 1, d);
  return date.getFullYear() === y &&
    date.getMonth() === mo - 1 &&
    date.getDate() === d
    ? date
    : null;
}

/** En dato som `YYYY-MM-DD`, i lokal tid. */
export function toIso(date: Date): string {
  const y = String(date.getFullYear()).padStart(4, "0");
  const m = String(date.getMonth() + 1).padStart(2, "0");
  const d = String(date.getDate()).padStart(2, "0");
  return `${y}-${m}-${d}`;
}

/** `iso` pluss `days` hele dager (negativt = bakover). */
export function addDaysIso(iso: string, days: number): string {
  const d = parseIso(iso);
  if (!d) return iso;
  d.setDate(d.getDate() + days);
  return toIso(d);
}

/** Mandag = 0 … søndag = 6, som i `ScheduleSlot.days`. */
export function weekdayOfIso(iso: string): Weekday | null {
  const d = parseIso(iso);
  return d ? (((((d.getDay() + 6) % 7) + 7) % 7) as Weekday) : null;
}

/** `HH:MM` → minutter siden midnatt, eller `null`. */
function minutesOf(time: string): number | null {
  const m = /^(\d{1,2}):(\d{2})$/.exec(time.trim());
  if (!m) return null;
  const h = Number(m[1]);
  const min = Number(m[2]);
  return h < 24 && min < 60 ? h * 60 + min : null;
}

/**
 * Neste dato (fra og med i dag) på ukedagen `day` der klokka `start` ennå ikke
 * har passert — dato-en «Bare <dato>» og «Hopp over neste <dato>» snakker om.
 * Som `next_occurrence` i kjernen: er det samme ukedag og tiden har gått,
 * blir det en uke fram.
 */
export function nextDateFor(day: Weekday, start: string, now: Date): string {
  const today = new Date(now.getFullYear(), now.getMonth(), now.getDate());
  const todayDay = (((today.getDay() + 6) % 7) + 7) % 7;
  let ahead = (((day - todayDay) % 7) + 7) % 7;
  const at = minutesOf(start) ?? 0;
  const nowMin = now.getHours() * 60 + now.getMinutes();
  if (ahead === 0 && at <= nowMin) ahead = 7;
  today.setDate(today.getDate() + ahead);
  return toIso(today);
}

/** Datoene mandag–søndag i uka `now` ligger i. */
export function weekDates(now: Date): string[] {
  const monday = new Date(now.getFullYear(), now.getMonth(), now.getDate());
  monday.setDate(monday.getDate() - ((((now.getDay() + 6) % 7) + 7) % 7));
  return Array.from({ length: 7 }, (_, i) => {
    const d = new Date(monday);
    d.setDate(monday.getDate() + i);
    return toIso(d);
  });
}

// ── Gjentakelse ─────────────────────────────────────────────────────────────

/** «Hver uke», «Bare <dato>», «Hopp over neste <dato>». */
export type Recurrence = "weekly" | "once" | "skipNext";

/** Hva en slot er, sett fra redigeringen. `next` er den neste datoen. */
export function recurrenceOf(
  slot: Pick<ScheduleSlot, "date" | "skipDates">,
  next: string,
): Recurrence {
  if (slot.date) return "once";
  return (slot.skipDates ?? []).includes(next) ? "skipNext" : "weekly";
}

/** `date` og `skipDates` en gjentakelse gir. Andre hoppede datoer står. */
export function applyRecurrence(
  slot: Pick<ScheduleSlot, "skipDates">,
  mode: Recurrence,
  next: string,
): { date: string | null; skipDates: string[] } {
  const others = (slot.skipDates ?? []).filter((d) => d !== next);
  switch (mode) {
    case "weekly":
      return { date: null, skipDates: others };
    case "once":
      return { date: next, skipDates: others };
    case "skipNext":
      return { date: null, skipDates: [...others, next].sort() };
  }
}

/**
 * Datoen redigeringen regner «neste» fra: har slotten en engangsdato på den
 * valgte dagen, er det den (så teksten ikke hopper en uke fram når tiden
 * passerer); ellers neste dato på ukedagen.
 */
export function anchorDate(
  slot: Pick<ScheduleSlot, "date"> | null,
  day: Weekday,
  start: string,
  now: Date,
): string {
  if (slot?.date && weekdayOfIso(slot.date) === day) return slot.date;
  return nextDateFor(day, start, now);
}

/** De hoppede datoene som faller på en av `days` (ukedager). */
export function skipDatesOnDays(
  skipDates: readonly string[] | null | undefined,
  days: readonly number[],
): string[] {
  return (skipDates ?? []).filter((iso) => {
    const wd = weekdayOfIso(iso);
    return wd !== null && days.includes(wd);
  });
}

// ── Uka på skjermen ─────────────────────────────────────────────────────────

/**
 * Tegnes denne opptredenen i uka med disse datoene? En ukentlig slot alltid;
 * en engangs-slot bare i uka datoen ligger i.
 */
export function visibleInWeek(
  slot: Pick<ScheduleSlot, "date">,
  day: Weekday,
  dates: readonly string[],
): boolean {
  return !slot.date || slot.date === dates[day];
}

/** Hopper slotten over akkurat denne dagen i uka? */
export function skippedInWeek(
  slot: Pick<ScheduleSlot, "skipDates">,
  day: Weekday,
  dates: readonly string[],
): boolean {
  const iso = dates[day];
  return iso !== undefined && (slot.skipDates ?? []).includes(iso);
}
