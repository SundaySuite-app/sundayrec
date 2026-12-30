/** Det ukevisningen, blokken, redigeringen og dra-logikken deler. */

import type { ScheduleSlot } from "@legacy/bindings/ScheduleSlot";
import { locale, tDyn, tf } from "../../i18n";
import { settings } from "../../state/settings";
import {
  occurrencesOf,
  rangeLabel,
  type DateMeta,
  type Occurrence,
  type OccurrenceRef,
  type Placement,
  type Segment,
} from "./plan-core";
import type { Weekday } from "./schedule-core";
import {
  optionsOf,
  parseIso,
  sameOptions,
  type SlotPatch,
} from "./slot-options-core";

export const HINT_ID = "plan-keys-hint";

/** Timehøyden i ukestripa (px). 32 gir drøyt ti timer i synsfeltet; et kvarter
 *  er 8 px, som snappingen i `plan-core` tåler. */
export const STRIP_HOUR_PX = 32;

export type MessageKind = "info" | "error";

/** Det som tegnes mens en gest pågår. */
export type Preview =
  | { kind: "move"; ref: OccurrenceRef; placement: Placement; bad: boolean }
  | { kind: "create"; placement: Placement; bad: boolean };

export type Handle = "move" | "start" | "end";

export type Gesture =
  | {
      kind: "create";
      day: Weekday;
      fromMinutes: number;
      x0: number;
      y0: number;
      moved: boolean;
    }
  | {
      kind: Handle;
      ref: OccurrenceRef;
      origin: Placement;
      part: Segment["part"];
      x0: number;
      y0: number;
      moved: boolean;
      el: HTMLElement;
    };

export interface Editing {
  /** `null` = en ny tid fra «Legg til». */
  ref: OccurrenceRef | null;
  initial: Placement;
  anchor: HTMLElement;
}

/** Gjeldende opptredener — alltid fra det som er lagret NÅ. */
export function currentOccurrences(): Occurrence[] {
  return occurrencesOf(settings.peek().slots);
}

export function dayName(day: number): string {
  return tDyn("app.setup.days", String(day));
}

export function overlapText(conflict: Occurrence): string {
  return tf("app.plan.errOverlap", {
    day: dayName(conflict.day),
    range: rangeLabel(conflict),
  });
}

/** «7. des.» — en dato slik den leses i brukerens språk (lokal dato, ikke UTC). */
export function dateText(iso: string): string {
  const d = parseIso(iso);
  if (!d) return iso;
  return new Intl.DateTimeFormat(locale.value, {
    day: "numeric",
    month: "short",
  }).format(d);
}

/** Det kollisjonsregelen trenger å vite om en redigering: datoen og de
 *  hoppede datoene den skriver. */
export function metaOfPatch(patch: SlotPatch): DateMeta {
  return {
    ...(patch.date ? { date: patch.date } : {}),
    ...(patch.skipDates && patch.skipDates.length > 0
      ? { skip: patch.skipDates }
      : {}),
  };
}

/** Endrer `patch` noe på sloten? (Lik patch = ingenting å skrive.) */
export function patchChangesSlot(
  slot: ScheduleSlot | undefined,
  patch: SlotPatch | undefined,
): boolean {
  if (!slot || !patch) return false;
  if (patch.options && !sameOptions(patch.options, optionsOf(slot))) {
    return true;
  }
  if ("date" in patch && (patch.date ?? null) !== (slot.date ?? null)) {
    return true;
  }
  if (patch.skipDates) {
    const a = [...patch.skipDates].sort().join(",");
    const b = [...(slot.skipDates ?? [])].sort().join(",");
    if (a !== b) return true;
  }
  return false;
}
