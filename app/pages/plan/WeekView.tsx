/**
 * Ukevisningen — PLAN (F6). Mandag–søndag som kolonner, tid nedover, hvert
 * faste opptak som en blokk du drar og strekker. Tidene gjentas hver uke.
 *
 * Erstatter `AutoRecordCard`s ene tid og «Flere tider»-listen: samme data
 * (`settings.slots`), samme skriving, men du ser uka i stedet for å regne den ut.
 *
 * ## Tynt lag
 *
 * Alle regler — piksler↔tid, snapping, minimum, midnatt, overlapp — bor i
 * `plan-core.ts` og er testet der. Denne fila holder bare på pekeren, tastene,
 * og det som skal tegnes. Å lagre går gjennom `patchSettings` +
 * `saveSettingsDebounced` som alt annet, med tilbakerulling hvis lagringen
 * feiler.
 *
 * ## Tre veier til samme endring
 *
 *   • PEKER: dra i en tom flate (ny), i en blokk (flytt), i kantene (strekk).
 *     Et trykk velger blokken (grep og slett-boble); trykk på den valgte, eller
 *     dobbelttrykk, åpner redigeringen.
 *   • TASTATUR: blokkene er fokuserbare. Piler flytter (kvarter/dag),
 *     Skift + opp/ned endrer lengden, Enter åpner redigeringen, Delete fjerner.
 *   • SKJEMA: «Legg til tid» og redigeringen tar eksakte klokkeslett.
 *
 * ## Overlapp forbys
 *
 * Planleggeren tar opp én ting om gangen (se `plan-core.ts`). En flytting som
 * ville lagt to blokker oppå hverandre blir ikke gjort, og linja under
 * rutenettet sier hvilken tid det støtt mot.
 *
 * ## Lagring ved hvert tastetrykk
 *
 * `usePatch` avviser en skriving mens en annen er i lufta; for en pil som
 * holdes nede er det feil svar. Her skrives alltid mot `settings.peek()` —
 * det som gjelder AKKURAT NÅ — og lagringen samles i `saveSettingsDebounced`.
 */

import type { JSX } from "preact";

import type { ScheduleSlot } from "@legacy/bindings/ScheduleSlot";
import {
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "preact/hooks";

import { locale, t, tDyn, tf } from "../../i18n";
import { useReceipt } from "../../settings/use-receipt";
import {
  audioDevices,
  loadAudioDevices,
  loadVideoDevices,
  videoDevices,
} from "../../state/devices";
import { nextRecording } from "../../state/next-recording";
import { isRecording, scheduledStopMs } from "../../state/recording";
import {
  patchSettings,
  saveSettingsDebounced,
  settings,
  type Settings,
} from "../../state/settings";
import { Button } from "../../ui/Button/Button";
import { Icon } from "../../ui/Icon/Icon";
import { RadioCards } from "../../ui/RadioCards/RadioCards";
import { Segmented } from "../../ui/Segmented/Segmented";
import { Select } from "../../ui/Select/Select";
import { toast } from "../../ui/toast";
import { PREROLL_CHOICES, SPLIT_CHOICES } from "../record/SheetMore";
import {
  appendPlacement,
  clamp,
  createPlacement,
  dayFromX,
  dayHeightPx,
  DAY_MINUTES,
  deleteOccurrence,
  DRAG_THRESHOLD_PX,
  endOf,
  findConflict,
  fitDuration,
  initialTopMinutes,
  keyPlacement,
  minutesOfDate,
  minutesToPx,
  MAX_DURATION,
  MIN_DURATION,
  missedKeysThisWeek,
  movePlacement,
  nextKey,
  occurrenceKey,
  occurrencesOf,
  placementActiveAt,
  pxToMinutes,
  rangeLabel,
  replaceOccurrence,
  resizeEnd,
  resizeStart,
  samePlacement,
  sameRef,
  segmentsOf,
  slotTimes,
  suggestPlacement,
  weekdayOf,
  type DateMeta,
  type Occurrence,
  type OccurrenceRef,
  type Placement,
  type PlacementKey,
  type Segment,
} from "./plan-core";
import {
  DEFAULT_PLAN,
  durationBetween,
  isValidTime,
  minutesOfDay,
  timeOfDay,
  WEEKDAYS,
  type Weekday,
} from "./schedule-core";
import {
  anchorDate,
  applyRecurrence,
  emptyOptions,
  extrasOf,
  type BlockExtras,
  optionsOf,
  parseIso,
  recurrenceOf,
  sameOptions,
  skippedInWeek,
  skipDatesOnDays,
  visibleInWeek,
  weekDates,
  type Recurrence,
  type SlotPatch,
} from "./slot-options-core";
import styles from "./plan.module.css";

const HINT_ID = "plan-keys-hint";

/** Timehøyden i ukestripa (px). 32 gir drøyt ti timer i synsfeltet; et kvarter
 *  er 8 px, som snappingen i `plan-core` tåler. */
/** Under denne høyden står ikke engang klokkeslettet i blokka (én linje). */
const TIME_MIN_PX = 20;
/** Merkelappen («Neste», «Ikke tatt opp») trenger en hel linje under tiden. */
const BADGE_MIN_PX = 44;

export const STRIP_HOUR_PX = 32;

/** Hvor mange piksler rutenettet rulles tilbake så første timeetikett er synlig. */
const HOUR_LABEL_CLEARANCE_PX = 12;

type MessageKind = "info" | "error";

/** Det som tegnes mens en gest pågår. */
type Preview =
  | { kind: "move"; ref: OccurrenceRef; placement: Placement; bad: boolean }
  | { kind: "create"; placement: Placement; bad: boolean };

type Handle = "move" | "start" | "end";

type Gesture =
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

interface Editing {
  /** `null` = en ny tid fra «Legg til». */
  ref: OccurrenceRef | null;
  initial: Placement;
  anchor: HTMLElement;
}

/** Gjeldende opptredener — alltid fra det som er lagret NÅ. */
function currentOccurrences(): Occurrence[] {
  return occurrencesOf(settings.peek().slots);
}

function dayName(day: number): string {
  return tDyn("app.setup.days", String(day));
}

function overlapText(conflict: Occurrence): string {
  return tf("app.plan.errOverlap", {
    day: dayName(conflict.day),
    range: rangeLabel(conflict),
  });
}

/** «7. des.» — en dato slik den leses i brukerens språk (lokal dato, ikke UTC). */
function dateText(iso: string): string {
  const d = parseIso(iso);
  if (!d) return iso;
  return new Intl.DateTimeFormat(locale.value, {
    day: "numeric",
    month: "short",
  }).format(d);
}

/** Det kollisjonsregelen trenger å vite om en redigering: datoen og de
 *  hoppede datoene den skriver. */
function metaOfPatch(patch: SlotPatch): DateMeta {
  return {
    ...(patch.date ? { date: patch.date } : {}),
    ...(patch.skipDates && patch.skipDates.length > 0
      ? { skip: patch.skipDates }
      : {}),
  };
}

/** Endrer `patch` noe på sloten? (Lik patch = ingenting å skrive.) */
function patchChangesSlot(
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

function blockLabel(occ: Occurrence): string {
  const times = slotTimes(occ);
  return tf("app.plan.block", {
    day: dayName(occ.day),
    start: times.start,
    stop: times.stop,
  });
}

/**
 * Uka inne i ukestripa på TA OPP — ingen verktøylinje, tapp velger en blokk,
 * slett-boble nede til høyre. (Den eldre `page`-varianten med verktøylinje
 * gikk ut sammen med første-gang-sekvensen i E9.)
 */
export function WeekView() {
  // Timehøyden: stripa viser dagen tett (flere timer i synsfeltet); geometrien
  // i `plan-core` tar høyden som parameter.
  const hp = STRIP_HOUR_PX;
  const s = settings.value;
  const slots = s.slots ?? [];
  const armed = s.autoRecordEnabled !== false;
  const state = nextRecording.value;

  const occs = useMemo(() => occurrencesOf(slots), [slots]);
  const [now, setNow] = useState(() => new Date());
  // Datoene i uka som vises: en engangs-tid tegnes bare i uka datoen ligger i,
  // en hoppet dato dempes akkurat den dagen.
  const dates = useMemo(() => weekDates(now), [now]);
  const skippedHere = (
    slot: ScheduleSlot | undefined,
    day: Weekday,
  ): boolean => (slot ? skippedInWeek(slot, day, dates) : false);
  const visible = useMemo(
    () =>
      occs.filter((o) => {
        const slot = slots[o.index];
        return slot ? visibleInWeek(slot, o.day, dates) : true;
      }),
    [occs, slots, dates],
  );
  const [preview, setPreview] = useState<Preview | null>(null);
  const [editing, setEditing] = useState<Editing | null>(null);
  // Valgt blokk (tapp eller fokus): får gripene og slett-boblen.
  const [selected, setSelected] = useState<OccurrenceRef | null>(null);
  const [message, setMessage] = useState<{
    kind: MessageKind;
    text: string;
  } | null>(null);
  const { show: showReceipt } = useReceipt();

  const wrapRef = useRef<HTMLDivElement>(null);
  const scrollRef = useRef<HTMLDivElement>(null);
  const colsRef = useRef<HTMLDivElement>(null);
  const gesture = useRef<Gesture | null>(null);
  const focusAfter = useRef<OccurrenceRef | null>(null);
  const scrolled = useRef(false);

  // «Nå»-linja og «i dag» følger klokka.
  useEffect(() => {
    const id = setInterval(() => setNow(new Date()), 30_000);
    return () => clearInterval(id);
  }, []);

  // Rutenettet åpner slik at det finnes en tid å se (én gang).
  useLayoutEffect(() => {
    if (scrolled.current || !scrollRef.current) return;
    scrolled.current = true;
    const visible = pxToMinutes(scrollRef.current.clientHeight, hp);
    // Litt luft over første timelinje: etiketten står midt på linja og ville
    // ellers havnet halvt under den klebrige dagsraden.
    scrollRef.current.scrollTop = Math.max(
      0,
      minutesToPx(initialTopMinutes(occs, visible), hp) -
        HOUR_LABEL_CLEARANCE_PX,
    );
  }, [occs]);

  // Etter en tastaturflytting havner fokus på blokken igjen, selv om den bytte
  // dag (og dermed ble en ny DOM-node).
  useEffect(() => {
    const ref = focusAfter.current;
    if (!ref) return;
    focusAfter.current = null;
    const el = wrapRef.current?.querySelector<HTMLElement>(
      `[data-block="${ref.index}-${ref.day}"]`,
    );
    el?.focus({ preventScroll: false });
  }, [slots]);

  const nextAt = state.next?.at ?? null;
  const nextK = nextKey(nextAt);
  const missedKeys = useMemo(
    () => missedKeysThisWeek(state.missed, now),
    [state.missed, now],
  );

  // ── Skriving ──────────────────────────────────────────────────────────────

  async function write(
    patch: Partial<Settings>,
    done: { kind: MessageKind; text: string } | null,
  ): Promise<void> {
    const cur = settings.peek() as Record<string, unknown>;
    const before: Record<string, unknown> = {};
    for (const key of Object.keys(patch)) before[key] = cur[key];
    patchSettings(patch);
    setMessage(done);
    showReceipt("saving");
    const ok = await saveSettingsDebounced(120);
    if (ok) {
      showReceipt("saved");
      return;
    }
    patchSettings(before as Partial<Settings>);
    showReceipt("failed");
    toast("error", t("general.saveFailed"));
  }

  function fail(text: string): void {
    setMessage({ kind: "error", text });
  }

  /** Flytt/strekk en opptreden. `false` = ikke gjort (overlapp eller ingen endring).
   *  `patch` er det «Flere valg» skriver (egne valg, dato, hoppede datoer). */
  function apply(
    ref: OccurrenceRef,
    next: Placement,
    patch?: SlotPatch,
  ): boolean {
    const cur = settings.peek().slots ?? [];
    const occ = occurrencesOf(cur).find((o) => sameRef(o, ref));
    if (!occ) return false;
    if (samePlacement(occ, next) && !patchChangesSlot(cur[ref.index], patch)) {
      return false;
    }
    const conflict = findConflict(
      occurrencesOf(cur),
      next,
      ref,
      patch ? metaOfPatch(patch) : undefined,
    );
    if (conflict) {
      fail(overlapText(conflict));
      return false;
    }
    const out = replaceOccurrence(cur, ref, next, patch);
    focusAfter.current = out.ref;
    setSelected(out.ref);
    void write(
      { slots: out.slots },
      {
        kind: "info",
        text: tf("app.plan.changed", {
          day: dayName(next.day),
          range: rangeLabel(next),
        }),
      },
    );
    return true;
  }

  function create(p: Placement, patch?: SlotPatch): boolean {
    const cur = settings.peek().slots ?? [];
    const out = appendPlacement(cur, p, patch);
    focusAfter.current = out.ref;
    setSelected(out.ref);
    void write(
      // Å legge til en tid ARMERER — som «Legg til» alltid har gjort. En tid
      // som ikke teller er en tid ingen ba om. Den FØRSTE tiden slår dessuten
      // på «Oppstart» (som førstegangssekvensen alltid har gjort): et
      // planlagt opptak som ikke overlever en omstart er et løfte uten dekning.
      {
        slots: out.slots,
        autoRecordEnabled: true,
        ...(cur.length === 0 ? { launchAtLogin: true } : {}),
      },
      {
        kind: "info",
        text:
          patch?.date && !dates.includes(patch.date)
            ? tf("app.plan.options.addedOnce", {
                date: dateText(patch.date),
                range: rangeLabel(p),
              })
            : tf("app.plan.added", {
                day: dayName(p.day),
                range: rangeLabel(p),
              }),
      },
    );
    return true;
  }

  function remove(ref: OccurrenceRef): void {
    const cur = settings.peek().slots ?? [];
    const occ = occurrencesOf(cur).find((o) => sameRef(o, ref));
    if (!occ) return;
    void write(
      { slots: deleteOccurrence(cur, ref) },
      {
        kind: "info",
        text: tf("app.plan.removed", {
          day: dayName(occ.day),
          range: rangeLabel(occ),
        }),
      },
    );
    setEditing(null);
    setSelected(null);
    // Blokken er borte: fokus til knappen som alltid finnes.
    queueMicrotask(() =>
      wrapRef.current
        ?.querySelector<HTMLElement>('[data-testid="plan-add"]')
        ?.focus(),
    );
  }

  // ── Pekeren ───────────────────────────────────────────────────────────────

  function colsRect(): DOMRect | null {
    return colsRef.current?.getBoundingClientRect() ?? null;
  }

  function minutesAt(clientY: number): number {
    const rect = colsRect();
    return rect ? pxToMinutes(clientY - rect.top, hp) : 0;
  }

  function dayAt(clientX: number): Weekday {
    const rect = colsRect();
    return rect ? dayFromX(clientX - rect.left, rect.width) : 0;
  }

  function listen(): void {
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onCancel);
    document.addEventListener("keydown", onEscape, true);
  }

  function unlisten(): void {
    window.removeEventListener("pointermove", onMove);
    window.removeEventListener("pointerup", onUp);
    window.removeEventListener("pointercancel", onCancel);
    document.removeEventListener("keydown", onEscape, true);
  }

  function onEscape(event: KeyboardEvent): void {
    if (event.key !== "Escape") return;
    // Esc avbryter DRAGET og ingenting annet: stripa rundt lukker seg ikke.
    event.preventDefault();
    onCancel();
  }

  function onCancel(): void {
    gesture.current = null;
    unlisten();
    setPreview(null);
  }

  function previewFor(g: Gesture, e: PointerEvent): Preview {
    const all = currentOccurrences();
    if (g.kind === "create") {
      const placement = createPlacementFrom(g, e);
      return {
        kind: "create",
        placement,
        bad: findConflict(all, placement) !== null,
      };
    }
    const dMin = pxToMinutes(e.clientY - g.y0, hp);
    let placement: Placement;
    if (g.kind === "move") {
      placement = movePlacement(g.origin, dayAt(e.clientX) - dayAt(g.x0), dMin);
    } else if (g.kind === "start") {
      placement = resizeStart(g.origin, g.origin.start + dMin);
    } else {
      placement = resizeEnd(
        g.origin,
        endOf(g.origin) + dMin,
        g.part === "tail" ? undefined : DAY_MINUTES,
      );
    }
    return {
      kind: "move",
      ref: g.ref,
      placement,
      bad: findConflict(all, placement, g.ref) !== null,
    };
  }

  function createPlacementFrom(
    g: Extract<Gesture, { kind: "create" }>,
    e: PointerEvent,
  ): Placement {
    return createPlacement(
      g.day,
      g.fromMinutes,
      minutesAt(e.clientY),
      !g.moved,
    );
  }

  function onMove(e: PointerEvent): void {
    const g = gesture.current;
    if (!g) return;
    if (!g.moved) {
      if (Math.hypot(e.clientX - g.x0, e.clientY - g.y0) < DRAG_THRESHOLD_PX) {
        return;
      }
      g.moved = true;
    }
    setPreview(previewFor(g, e));
  }

  function onUp(e: PointerEvent): void {
    const g = gesture.current;
    gesture.current = null;
    unlisten();
    setPreview(null);
    if (!g) return;

    if (g.kind === "create") {
      const wanted = createPlacementFrom(g, e);
      const all = currentOccurrences();
      if (g.moved) {
        const conflict = findConflict(all, wanted);
        if (conflict) fail(overlapText(conflict));
        else create(wanted);
        return;
      }
      // Et trykk: standardvarigheten, men kortet til det som får plass.
      const fitted = fitDuration(all, wanted);
      if (fitted) create(fitted);
      else fail(t("app.plan.errNoRoom"));
      return;
    }

    if (!g.moved) {
      // Første tapp velger blokken; tapp på den valgte (eller dobbelttrykk)
      // åpner redigeringen med eksakte klokkeslett.
      if (selected && sameRef(selected, g.ref)) {
        setEditing({ ref: g.ref, initial: g.origin, anchor: g.el });
      } else {
        setSelected(g.ref);
      }
      return;
    }
    const p = previewFor(g, e);
    if (p.kind === "move" && p.bad) {
      const conflict = findConflict(currentOccurrences(), p.placement, g.ref);
      if (conflict) fail(overlapText(conflict));
      return;
    }
    if (p.kind === "move") apply(g.ref, p.placement);
  }

  function beginCreate(
    e: JSX.TargetedPointerEvent<HTMLDivElement>,
    day: Weekday,
  ) {
    if (e.button !== 0) return;
    if (editing) {
      // Første trykk utenfor lukker redigeringen; det lager ingen ny tid.
      setEditing(null);
      return;
    }
    e.preventDefault();
    setMessage(null);
    setSelected(null);
    gesture.current = {
      kind: "create",
      day,
      fromMinutes: minutesAt(e.clientY),
      x0: e.clientX,
      y0: e.clientY,
      moved: false,
    };
    listen();
  }

  function beginBlock(
    e: JSX.TargetedPointerEvent<HTMLElement>,
    seg: Segment,
    kind: Handle,
    el: HTMLElement,
  ) {
    if (e.button !== 0) return;
    e.stopPropagation();
    e.preventDefault();
    setMessage(null);
    setEditing(null);
    const ref = { index: seg.occ.index, day: seg.occ.day };
    gesture.current = {
      kind,
      ref,
      origin: {
        day: seg.occ.day,
        start: seg.occ.start,
        duration: seg.occ.duration,
      },
      part: seg.part,
      x0: e.clientX,
      y0: e.clientY,
      moved: false,
      el,
    };
    listen();
  }

  // ── Tastaturet ────────────────────────────────────────────────────────────

  function onBlockKey(
    e: JSX.TargetedKeyboardEvent<HTMLDivElement>,
    seg: Segment,
  ) {
    if (e.target !== e.currentTarget) return;
    const ref = { index: seg.occ.index, day: seg.occ.day };
    const occ = currentOccurrences().find((o) => sameRef(o, ref));
    if (!occ) return;

    let move: PlacementKey | null;
    switch (e.key) {
      case "ArrowUp":
        move = e.shiftKey ? "shrink" : "up";
        break;
      case "ArrowDown":
        move = e.shiftKey ? "grow" : "down";
        break;
      case "ArrowLeft":
        move = e.shiftKey ? null : "left";
        break;
      case "ArrowRight":
        move = e.shiftKey ? null : "right";
        break;
      case "Enter":
      case " ":
        e.preventDefault();
        setEditing({ ref, initial: occ, anchor: e.currentTarget });
        return;
      case "Delete":
      case "Backspace":
        e.preventDefault();
        remove(ref);
        return;
      default:
        return;
    }
    e.preventDefault();
    if (move === null) return;
    const next = keyPlacement(occ, move);
    if (samePlacement(occ, next)) return;
    setEditing(null);
    apply(ref, next);
  }

  // ── «Legg til tid» ────────────────────────────────────────────────────────

  function openAdd(anchor: HTMLElement): void {
    setMessage(null);
    const suggestion = suggestPlacement(currentOccurrences(), {
      day: DEFAULT_PLAN.day,
      start: minutesOfDay(DEFAULT_PLAN.start) ?? 660,
      duration: DEFAULT_PLAN.minutes,
    });
    if (!suggestion) {
      fail(t("app.plan.errNoRoom"));
      return;
    }
    setEditing({ ref: null, initial: suggestion, anchor });
  }

  // ── Tegningen ─────────────────────────────────────────────────────────────

  const shown: Occurrence[] = visible.map((o) =>
    preview?.kind === "move" && sameRef(o, preview.ref)
      ? { ...o, ...preview.placement }
      : o,
  );
  const segments = shown.flatMap(segmentsOf);
  const todayDay = weekdayOf(now);
  const nowMinutes = minutesOfDate(now);

  const selectedOcc = selected
    ? (visible.find((o) => sameRef(o, selected)) ?? null)
    : null;

  // Engangs-tider som ikke ligger i denne uka: ellers ser en tid man nettopp la
  // til for 24. desember ut til å ha forsvunnet.
  const elsewhere = slots
    .map((slot, index) => ({ slot, index }))
    .filter(({ slot }) => {
      const d = slot.date;
      return d && !dates.includes(d) && d >= (dates[0] ?? "");
    })
    .sort((a, b) => (a.slot.date ?? "").localeCompare(b.slot.date ?? ""))
    .map(
      ({ slot }) => `${dateText(slot.date ?? "")} ${slot.start}–${slot.stop}`,
    );

  return (
    <section
      ref={wrapRef}
      class={styles.wrap}
      data-variant="strip"
      data-testid="plan-week"
      data-armed={armed ? "true" : "false"}
      aria-label={t("app.plan.gridLabel")}
      title={t("app.plan.keys")}
      style={`--hour-px:${hp}px`}
    >
      {/* Ingen verktøylinje i stripa: «neste» står i stripas topp. Knappen
          under finnes for tastatur og skjermleser (synlig ved fokus), siden
          skissen ikke har noen «+». */}
      <button
        type="button"
        data-testid="plan-add"
        class={styles.addKeys}
        onClick={(e) => openAdd(e.currentTarget)}
      >
        {t("app.plan.add")}
      </button>

      <div class={styles.scroll} ref={scrollRef} data-testid="plan-scroll">
        <div class={styles.head}>
          <div />
          <div class={styles.days}>
            {WEEKDAYS.map((d) => (
              <div
                key={d}
                class={styles.dayHead}
                data-testid={`plan-head-${d}`}
                aria-current={d === todayDay ? "date" : undefined}
              >
                {dayName(d)}
              </div>
            ))}
          </div>
        </div>

        <div class={styles.body} style={{ height: `${dayHeightPx(hp)}px` }}>
          <div class={styles.hours} aria-hidden="true">
            {Array.from({ length: 23 }, (_, i) => i + 1).map((h) => (
              <span
                key={h}
                class={styles.hour}
                style={{ top: `${minutesToPx(h * 60, hp)}px` }}
              >
                {timeOfDay(h * 60)}
              </span>
            ))}
          </div>

          <div class={styles.cols} ref={colsRef} data-testid="plan-cols">
            {WEEKDAYS.map((d) => (
              <div
                key={d}
                class={styles.col}
                data-testid={`plan-col-${d}`}
                data-day={d}
                data-today={d === todayDay ? "true" : "false"}
                onPointerDown={(e) => beginCreate(e, d)}
              >
                {d === todayDay ? (
                  <div
                    class={styles.now}
                    data-testid="plan-now"
                    aria-hidden="true"
                    style={{ top: `${minutesToPx(nowMinutes, hp)}px` }}
                  />
                ) : null}

                {segments
                  .filter((seg) => seg.day === d)
                  .map((seg) => (
                    <Block
                      key={seg.key}
                      seg={seg}
                      armed={armed}
                      hourPx={hp}
                      isNext={
                        seg.part !== "tail" &&
                        nextK === occurrenceKey(seg.occ.day, seg.occ.start)
                      }
                      isMissed={
                        seg.part !== "tail" &&
                        missedKeys.has(
                          occurrenceKey(seg.occ.day, seg.occ.start),
                        )
                      }
                      extras={extrasOf(slots[seg.occ.index])}
                      once={Boolean(slots[seg.occ.index]?.date)}
                      skipped={
                        seg.part !== "tail" &&
                        skippedHere(slots[seg.occ.index], seg.occ.day)
                      }
                      selected={selected !== null && sameRef(seg.occ, selected)}
                      onSelect={() =>
                        setSelected({ index: seg.occ.index, day: seg.occ.day })
                      }
                      dragging={
                        preview?.kind === "move" &&
                        sameRef(seg.occ, preview.ref)
                      }
                      bad={
                        preview?.kind === "move" &&
                        sameRef(seg.occ, preview.ref) &&
                        preview.bad
                      }
                      onPointerDown={beginBlock}
                      onKeyDown={onBlockKey}
                    />
                  ))}

                {preview?.kind === "create" && preview.placement.day === d ? (
                  <GhostSegments
                    placement={preview.placement}
                    bad={preview.bad}
                    hourPx={hp}
                  />
                ) : null}
                {preview?.kind === "create" &&
                endOf(preview.placement) > DAY_MINUTES &&
                (preview.placement.day + 1) % 7 === d ? (
                  <GhostTail
                    placement={preview.placement}
                    bad={preview.bad}
                    hourPx={hp}
                  />
                ) : null}

                {d === 6 && visible.length === 0 && !preview ? (
                  <DragHint />
                ) : null}
              </div>
            ))}
          </div>
        </div>
      </div>

      <p
        class={styles.status}
        role="status"
        aria-live="polite"
        data-testid="plan-message"
        data-kind={message?.kind ?? "idle"}
      >
        {message?.text ?? ""}
      </p>
      <p class="sr-only" id={HINT_ID} data-testid="plan-hint">
        {t("app.plan.keys")}
      </p>
      {elsewhere.length > 0 ? (
        <p class={styles.hint} data-testid="plan-onces">
          {tf("app.plan.options.onces", { list: elsewhere.join(" · ") })}
        </p>
      ) : null}

      {selectedOcc && !editing ? (
        <div class={styles.bubble} data-testid="plan-bubble">
          <button
            type="button"
            class={styles.bubbleBtn}
            data-testid="plan-delete"
            aria-label={t("app.plan.delete")}
            title={t("app.plan.delete")}
            onClick={() =>
              remove({ index: selectedOcc.index, day: selectedOcc.day })
            }
          >
            <Icon name="trash" size={20} />
          </button>
        </div>
      ) : null}

      {editing ? (
        <SlotEditor
          key={editing.ref ? `${editing.ref.index}-${editing.ref.day}` : "new"}
          editing={editing}
          wrap={wrapRef}
          onClose={() => {
            const el = editing.anchor;
            setEditing(null);
            queueMicrotask(() => el.isConnected && el.focus());
          }}
          onSave={(placement, patch) => {
            const ref = editing.ref;
            const meta = metaOfPatch(patch);
            if (ref === null) {
              const conflict = findConflict(
                currentOccurrences(),
                placement,
                null,
                meta,
              );
              if (conflict) return overlapText(conflict);
              create(placement, patch);
            } else {
              const conflict = findConflict(
                currentOccurrences(),
                placement,
                ref,
                meta,
              );
              if (conflict) return overlapText(conflict);
              apply(ref, placement, patch);
            }
            setEditing(null);
            return null;
          }}
          onDelete={
            editing.ref ? () => remove(editing.ref as OccurrenceRef) : null
          }
        />
      ) : null}
    </section>
  );
}

// ── Blokken ─────────────────────────────────────────────────────────────────

interface BlockProps {
  seg: Segment;
  armed: boolean;
  hourPx: number;
  isNext: boolean;
  isMissed: boolean;
  /** Egne valg: navn og video (kameraikonet). */
  extras: BlockExtras;
  /** En engangs-tid (bare denne datoen). */
  once: boolean;
  /** Hoppes over akkurat denne dagen i uka. */
  skipped: boolean;
  selected: boolean;
  onSelect: () => void;
  dragging: boolean;
  bad: boolean;
  onPointerDown: (
    e: JSX.TargetedPointerEvent<HTMLElement>,
    seg: Segment,
    kind: Handle,
    el: HTMLElement,
  ) => void;
  onKeyDown: (
    e: JSX.TargetedKeyboardEvent<HTMLDivElement>,
    seg: Segment,
  ) => void;
}

function Block({
  seg,
  armed,
  hourPx,
  isNext,
  isMissed,
  extras,
  once,
  skipped,
  selected,
  onSelect,
  dragging,
  bad,
  onPointerDown,
  onKeyDown,
}: BlockProps) {
  const { occ } = seg;
  const times = slotTimes(occ);
  const heightPx = Math.max(minutesToPx(seg.to - seg.from, hourPx), 6);
  const short = heightPx < 30;
  // Tekst står bare når den får plass HELT — aldri «IKKE TATT O…». Merkelappen
  // trenger en egen linje under tiden; under én linje går også tiden ut. Alt
  // står uansett i verktøytipset og `aria-label` (detaljrunden 12-07).
  const showTime = heightPx >= TIME_MIN_PX;
  const showBadge = heightPx >= BADGE_MIN_PX;
  const status = isNext
    ? t("app.plan.next")
    : isMissed
      ? t("app.plan.missed")
      : null;
  const label = [
    blockLabel(occ),
    seg.part === "tail" ? t("app.plan.continues") : null,
    isNext ? t("app.plan.blockNext") : null,
    isMissed ? t("app.plan.blockMissed") : null,
    extras.name,
    extras.video ? t("app.plan.options.blockVideo") : null,
    extras.custom && !extras.video && !extras.name
      ? t("app.plan.options.blockCustom")
      : null,
    once ? t("app.plan.options.blockOnce") : null,
    skipped ? t("app.plan.options.blockSkipped") : null,
  ]
    .filter(Boolean)
    .join(", ");

  return (
    <div
      class={styles.block}
      role="button"
      tabIndex={0}
      aria-label={label}
      title={label}
      aria-describedby={HINT_ID}
      data-testid="plan-block"
      data-block={`${occ.index}-${occ.day}`}
      data-index={occ.index}
      data-day={occ.day}
      data-part={seg.part}
      data-start={times.start}
      data-stop={times.stop}
      data-next={isNext ? "true" : undefined}
      data-missed={isMissed ? "true" : undefined}
      data-skipped={skipped ? "true" : undefined}
      data-once={once ? "true" : undefined}
      data-custom={extras.custom ? "true" : undefined}
      data-off={armed ? undefined : "true"}
      data-short={short ? "true" : undefined}
      data-dragging={dragging ? "true" : undefined}
      data-selected={selected ? "true" : undefined}
      data-bad={bad ? "true" : undefined}
      onFocus={onSelect}
      style={{
        top: `${minutesToPx(seg.from, hourPx)}px`,
        height: `${heightPx}px`,
      }}
      onPointerDown={(e) => onPointerDown(e, seg, "move", e.currentTarget)}
      onKeyDown={(e) => onKeyDown(e, seg)}
    >
      {seg.part !== "tail" ? (
        <span
          class={styles.handle}
          data-handle="start"
          data-testid="plan-handle-start"
          aria-hidden="true"
          onPointerDown={(e) => {
            const block = e.currentTarget.parentElement as HTMLElement;
            onPointerDown(e, seg, "start", block);
          }}
        />
      ) : null}
      {showTime ? (
        // To biter som brytes hver for seg: er blokka smal, går «–12:30» ned
        // på neste linje (eller forsvinner bak kanten) — aldri «11:00–12:…».
        <span class={styles.blockLabel}>
          {rangeLabel(occ)
            .split(/(?=–)/)
            .map((part) => (
              <span key={part} class={styles.labelPart}>
                {part}
              </span>
            ))}
        </span>
      ) : null}
      {status && showBadge ? <span class={styles.badge}>{status}</span> : null}
      {isMissed ? (
        <span class={styles.missMark} data-testid="plan-block-missed-mark">
          <Icon name="alert" size={short ? 12 : 14} strokeWidth={2.25} />
        </span>
      ) : null}
      {seg.part !== "tail" && (extras.custom || once) ? (
        <span class={styles.marks} data-testid="plan-block-marks">
          {extras.video ? (
            <span
              class={styles.mark}
              data-mark="video"
              title={t("app.plan.options.blockVideo")}
            >
              <Icon name="camera" size={short ? 12 : 14} />
            </span>
          ) : null}
          {extras.custom && !extras.video && !extras.name ? (
            <span
              class={styles.mark}
              data-mark="custom"
              title={t("app.plan.options.blockCustom")}
            >
              <Icon name="sliders" size={short ? 12 : 14} />
            </span>
          ) : null}
          {once ? (
            <span
              class={styles.mark}
              data-mark="once"
              title={t("app.plan.options.blockOnce")}
            >
              <Icon name="calendar-check" size={short ? 12 : 14} />
            </span>
          ) : null}
          {extras.name && !short ? (
            <span class={styles.markName} data-mark="name">
              {extras.name}
            </span>
          ) : null}
        </span>
      ) : null}
      {seg.part !== "head" ? (
        <span
          class={styles.handle}
          data-handle="end"
          data-testid="plan-handle-end"
          aria-hidden="true"
          onPointerDown={(e) => {
            const block = e.currentTarget.parentElement as HTMLElement;
            onPointerDown(e, seg, "end", block);
          }}
        />
      ) : null}
    </div>
  );
}

/**
 * «Hold og dra» — hintet i en tom uke: en strek som vokser og en hånd som
 * drar den, i søndagskolonnen. Ren pynt (`aria-hidden`); ordene står i
 * teksten under og i tastaturhintet.
 */
function DragHint() {
  return (
    <span class={styles.dragHint} data-testid="plan-empty" aria-hidden="true">
      <span class={styles.dragBar} />
      <span class={styles.dragHand} />
      <span class={styles.dragText}>{t("app.strip.holdDrag")}</span>
    </span>
  );
}

function GhostSegments({
  placement,
  bad,
  hourPx,
}: {
  placement: Placement;
  bad: boolean;
  hourPx: number;
}) {
  const to = Math.min(endOf(placement), DAY_MINUTES);
  return (
    <div
      class={styles.ghost}
      data-testid="plan-ghost"
      data-bad={bad ? "true" : undefined}
      style={{
        top: `${minutesToPx(placement.start, hourPx)}px`,
        height: `${minutesToPx(to - placement.start, hourPx)}px`,
      }}
    >
      {rangeLabel(placement)}
    </div>
  );
}

function GhostTail({
  placement,
  bad,
  hourPx,
}: {
  placement: Placement;
  bad: boolean;
  hourPx: number;
}) {
  return (
    <div
      class={styles.ghost}
      data-bad={bad ? "true" : undefined}
      style={{
        top: "0px",
        height: `${minutesToPx(endOf(placement) - DAY_MINUTES, hourPx)}px`,
      }}
    />
  );
}

// ── Redigeringen ────────────────────────────────────────────────────────────

interface SlotEditorProps {
  editing: Editing;
  wrap: { current: HTMLDivElement | null };
  onClose: () => void;
  /** Svarer med en feiltekst, eller `null` når den ble lagret. */
  onSave: (placement: Placement, patch: SlotPatch) => string | null;
  onDelete: (() => void) | null;
}

/** Tre-veis valg «Som vanlig / Av / På» ↔ `null / false / true`. */
type Tri = "inherit" | "off" | "on";

function triOf(value: boolean | null | undefined): Tri {
  return value === null || value === undefined
    ? "inherit"
    : value
      ? "on"
      : "off";
}

function boolOf(tri: Tri): boolean | null {
  return tri === "inherit" ? null : tri === "on";
}

/** Verdiene en «på»-bryter med forhåndsvalg kan ha: 0 = av, `null` = som vanlig. */
function triOfNumber(value: number | null | undefined): Tri {
  return value === null || value === undefined
    ? "inherit"
    : value > 0
      ? "on"
      : "off";
}

const VIDEO_QUALITIES = ["720p30", "1080p30", "1080p60"] as const;

const AUDIO_QUALITY_IDS = ["mp3", "flac", "wav"] as const;

/**
 * Den lille redigeringen ved siden av blokken: dag, start og slutt som ekte
 * `<input type="time">` (OS-ets egen tidsvelger og tastatur; et halvskrevet
 * klokkeslett kan ikke sendes inn), «Flere valg» og Slett.
 *
 * Eksakte klokkeslett er lov her også utenfor kvarter-rutenettet — rutenettet
 * er en snarvei, ikke en grense for hva bakenden kan.
 *
 * ## «Flere valg»
 *
 * Dag, start og slutt står øverst, som alltid. Under dem en sammenleggbar
 * seksjon med det denne tiden gjør ANNERLEDES enn innstillingene: navn, video
 * (og kamera og kvalitet), lydkvalitet, lydkilde, gjentakelse og stoppregler.
 * Hvert valg starter på «Som vanlig» — og det er det en slot uten egne valg
 * skriver. Å velge noe annet lagrer bare dette valget; resten følger fortsatt
 * innstillingene.
 */
function SlotEditor({
  editing,
  wrap,
  onClose,
  onSave,
  onDelete,
}: SlotEditorProps) {
  const { initial, ref } = editing;
  const popRef = useRef<HTMLFormElement>(null);
  const startRef = useRef<HTMLInputElement>(null);
  const [day, setDay] = useState<Weekday>(initial.day);
  const [start, setStart] = useState(timeOfDay(initial.start));
  const [stop, setStop] = useState(timeOfDay(endOf(initial)));
  const [error, setError] = useState<string | null>(null);

  // Det sloten har fra før (en ny tid har ingenting).
  const existing: ScheduleSlot | null = ref
    ? (settings.peek().slots?.[ref.index] ?? null)
    : null;
  const startOpts = optionsOf(existing);
  const globalVideo = settings.peek().videoEnabled === true;

  const [name, setName] = useState(startOpts.name ?? "");
  const [video, setVideo] = useState<Tri>(triOf(startOpts.video));
  const [cameraName, setCameraName] = useState(startOpts.camera?.name ?? "");
  const [videoQuality, setVideoQuality] = useState<string>(
    startOpts.videoQuality ?? "inherit",
  );
  const [audioQuality, setAudioQuality] = useState<string>(
    startOpts.audioQuality ?? "inherit",
  );
  const [deviceName, setDeviceName] = useState(
    startOpts.audioDevice?.name ?? "",
  );
  const [silence, setSilence] = useState<Tri>(triOf(startOpts.stopOnSilence));
  const [split, setSplit] = useState<Tri>(triOfNumber(startOpts.splitMinutes));
  const [splitValue, setSplitValue] = useState<number>(
    startOpts.splitMinutes && startOpts.splitMinutes > 0
      ? startOpts.splitMinutes
      : 60,
  );
  const [preRoll, setPreRoll] = useState<Tri>(
    triOfNumber(startOpts.preRollSeconds),
  );
  const [preRollValue, setPreRollValue] = useState<number>(
    startOpts.preRollSeconds && startOpts.preRollSeconds > 0
      ? startOpts.preRollSeconds
      : PREROLL_CHOICES[0],
  );

  const now = useMemo(() => new Date(), []);
  const anchor = anchorDate(existing, day, start, now);
  const [recurrence, setRecurrence] = useState<Recurrence>(
    existing ? recurrenceOf(existing, anchor) : "weekly",
  );
  // Åpen når det allerede finnes noe å se (egne valg eller en annen gjentakelse).
  const [more, setMore] = useState(
    existing
      ? !sameOptions(optionsOf(existing), emptyOptions()) ||
          recurrence !== "weekly"
      : false,
  );

  // Plassér ved siden av blokken: til høyre hvis det er plass, ellers til
  // venstre; aldri utenfor kortet. Måles på nytt når «Flere valg» åpnes — da
  // vokser kortet.
  useLayoutEffect(() => {
    const pop = popRef.current;
    const box = wrap.current;
    if (!pop || !box) return;
    const a = editing.anchor.getBoundingClientRect();
    const w = box.getBoundingClientRect();
    const pw = pop.offsetWidth;
    const ph = pop.offsetHeight;
    const gap = 8;
    let left = a.right - w.left + gap;
    if (left + pw > w.width) left = a.left - w.left - pw - gap;
    left = clamp(left, gap, Math.max(gap, w.width - pw - gap));
    const top = clamp(a.top - w.top, gap, Math.max(gap, w.height - ph - gap));
    pop.style.left = `${left}px`;
    pop.style.top = `${top}px`;
  }, [editing.anchor, wrap, more]);

  useEffect(() => {
    startRef.current?.focus();
  }, []);

  // Enhetslistene leses når noen åpner «Flere valg», også om de er lest før:
  // det som ble koblet til siden sist skal være med.
  useEffect(() => {
    if (!more) return;
    void loadAudioDevices();
    void loadVideoDevices();
  }, [more]);

  const validTimes = isValidTime(start) && isValidTime(stop);
  const duration = validTimes ? durationBetween(start, stop) : 0;
  const lengthOk =
    validTimes &&
    start !== stop &&
    duration >= MIN_DURATION &&
    duration <= MAX_DURATION;
  const placement: Placement | null = lengthOk
    ? { day, start: minutesOfDay(start) ?? 0, duration }
    : null;

  // Hva «Flere valg» skriver. Video «Av» skjuler kamera og kvalitet — og de
  // skrives da ikke (en kvalitet for en video som ikke tas opp er ingen mening).
  const videoShown = video === "on" || (video === "inherit" && globalVideo);
  const cameras = videoDevices.value ?? [];
  const patch: SlotPatch = (() => {
    const camera =
      video === "on" && cameraName !== ""
        ? {
            name: cameraName,
            index: cameras.find((c) => c.name === cameraName)?.index ?? null,
          }
        : null;
    const device = audioDevices.value?.find((d) => d.name === deviceName);
    const options = {
      ...emptyOptions(),
      name: name.trim() === "" ? null : name.trim(),
      video: boolOf(video),
      camera,
      videoQuality:
        videoShown && videoQuality !== "inherit"
          ? (videoQuality as (typeof VIDEO_QUALITIES)[number])
          : null,
      audioQuality:
        audioQuality === "inherit"
          ? null
          : (audioQuality as (typeof AUDIO_QUALITY_IDS)[number]),
      audioDevice:
        deviceName === ""
          ? null
          : {
              id: device?.id ?? startOpts.audioDevice?.id ?? null,
              name: deviceName,
            },
      stopOnSilence: boolOf(silence),
      splitMinutes:
        split === "inherit" ? null : split === "on" ? splitValue : 0,
      preRollSeconds:
        preRoll === "inherit" ? null : preRoll === "on" ? preRollValue : 0,
    };
    const rec = applyRecurrence(
      existing ?? { skipDates: [] },
      recurrence,
      anchor,
    );
    return {
      options,
      date: rec.date,
      // Hoppede datoer som ikke faller på den valgte dagen er et levn etter en
      // dagsbytte — de ville aldri truffet noe.
      skipDates: skipDatesOnDays(rec.skipDates, [day]),
    };
  })();

  const problem = !validTimes
    ? t("app.plan.errTime")
    : !lengthOk
      ? t("app.plan.errLength")
      : placement
        ? (() => {
            const conflict = findConflict(
              currentOccurrences(),
              placement,
              ref,
              metaOfPatch(patch),
            );
            return conflict ? overlapText(conflict) : null;
          })()
        : null;

  // Redigerer du sloten som tar opp akkurat nå, gjelder endringen først neste
  // gang: det løpende stoppet er allerede satt.
  const stopMs = scheduledStopMs.value;
  const runningStopText =
    ref &&
    isRecording.value &&
    stopMs !== null &&
    placementActiveAt(initial, new Date())
      ? timeOfDay(minutesOfDate(new Date(stopMs)))
      : null;

  const crosses = placement ? endOf(placement) > DAY_MINUTES : false;

  function submit(e: Event): void {
    e.preventDefault();
    if (!placement) return;
    setError(onSave(placement, patch));
  }

  const inherit = t("app.plan.options.inherit");
  const triOptions = [
    { value: "inherit", label: inherit, testId: undefined },
    { value: "off", label: t("app.plan.options.off"), testId: undefined },
    { value: "on", label: t("app.plan.options.on"), testId: undefined },
  ];
  const deviceOptions = [
    { value: "", label: inherit },
    ...(audioDevices.value ?? []).map((d) => ({
      value: d.name,
      label: d.name,
    })),
    // En lagret kilde som ikke er tilkoblet nå skal ikke forsvinne fra listen.
    ...(deviceName !== "" &&
    !(audioDevices.value ?? []).some((d) => d.name === deviceName)
      ? [
          {
            value: deviceName,
            label: tf("app.plan.options.deviceMissing", { name: deviceName }),
          },
        ]
      : []),
  ];
  const cameraOptions = [
    { value: "", label: inherit },
    ...cameras.map((c) => ({ value: c.name, label: c.name })),
    ...(cameraName !== "" && !cameras.some((c) => c.name === cameraName)
      ? [
          {
            value: cameraName,
            label: tf("app.plan.options.deviceMissing", { name: cameraName }),
          },
        ]
      : []),
  ];

  return (
    <form
      ref={popRef}
      class={styles.pop}
      data-more={more ? "true" : undefined}
      role="dialog"
      aria-modal="false"
      aria-label={ref ? t("app.plan.editTitle") : t("app.plan.newTitle")}
      data-testid="plan-editor"
      onSubmit={submit}
      onKeyDown={(e) => {
        if (e.key === "Escape") {
          e.stopPropagation();
          onClose();
        }
      }}
    >
      <h3 class={styles.popTitle}>
        {ref ? t("app.plan.editTitle") : t("app.plan.newTitle")}
      </h3>

      <label class={styles.field}>
        {t("app.setup.auto.day")}
        <Select
          value={String(day)}
          options={WEEKDAYS.map((d) => ({
            value: String(d),
            label: dayName(d),
          }))}
          onChange={(next) => setDay(Number(next) as Weekday)}
          testId="plan-editor-day"
        />
      </label>

      <div class={styles.fieldRow}>
        <label class={styles.field}>
          {t("app.setup.auto.start")}
          <input
            ref={startRef}
            type="time"
            class={styles.input}
            value={start}
            data-testid="plan-editor-start"
            onInput={(e) => setStart((e.target as HTMLInputElement).value)}
          />
        </label>
        <label class={styles.field}>
          {t("app.plan.stop")}
          <input
            type="time"
            class={styles.input}
            value={stop}
            data-testid="plan-editor-stop"
            onInput={(e) => setStop((e.target as HTMLInputElement).value)}
          />
        </label>
      </div>

      <button
        type="button"
        class={styles.moreToggle}
        aria-expanded={more}
        aria-controls="plan-editor-more"
        data-testid="plan-editor-more"
        onClick={() => setMore(!more)}
      >
        <span>{t("app.plan.options.more")}</span>
        <span class={styles.chevron} data-open={more ? "true" : undefined}>
          <Icon name="chevron-up" size={18} />
        </span>
      </button>

      {more ? (
        <div
          id="plan-editor-more"
          class={styles.moreBody}
          data-testid="plan-editor-more-body"
        >
          <label class={styles.field}>
            {t("app.plan.options.name")}
            <input
              type="text"
              class={styles.input}
              value={name}
              maxLength={60}
              placeholder={t("app.plan.options.namePlaceholder")}
              data-testid="plan-opt-name"
              onInput={(e) => setName((e.target as HTMLInputElement).value)}
            />
          </label>

          <div class={styles.optRow}>
            <span class={styles.optLabel}>{t("app.plan.options.video")}</span>
            <Segmented
              label={t("app.plan.options.video")}
              value={video}
              options={triOptions.map((o) => ({
                ...o,
                testId: `plan-opt-video-${o.value}`,
              }))}
              onChange={(v) => setVideo(v as Tri)}
              testId="plan-opt-video"
            />
          </div>

          {video === "on" ? (
            <label class={styles.field}>
              {t("app.plan.options.camera")}
              <Select
                value={cameraName}
                options={cameraOptions}
                onChange={setCameraName}
                testId="plan-opt-camera"
              />
              {videoDevices.value !== null && cameras.length === 0 ? (
                <span class={styles.popInfo}>
                  {t("app.plan.options.cameraNone")}
                </span>
              ) : null}
            </label>
          ) : null}

          {videoShown ? (
            <div class={styles.optRow}>
              <span class={styles.optLabel}>
                {t("app.plan.options.videoQuality")}
              </span>
              <Segmented
                label={t("app.plan.options.videoQuality")}
                value={videoQuality}
                options={[
                  {
                    value: "inherit",
                    label: inherit,
                    testId: "plan-opt-vq-inherit",
                  },
                  ...VIDEO_QUALITIES.map((q) => ({
                    value: q,
                    label: tDyn("app.plan.options.vq", q),
                    testId: `plan-opt-vq-${q}`,
                  })),
                ]}
                onChange={setVideoQuality}
                testId="plan-opt-vq"
              />
            </div>
          ) : null}

          <div class={styles.optRow}>
            <span class={styles.optLabel}>
              {t("app.plan.options.audioQuality")}
            </span>
            <Segmented
              label={t("app.plan.options.audioQuality")}
              value={audioQuality}
              options={[
                {
                  value: "inherit",
                  label: inherit,
                  testId: "plan-opt-aq-inherit",
                },
                ...AUDIO_QUALITY_IDS.map((q) => ({
                  value: q,
                  label: tDyn("app.setup.quality", q),
                  testId: `plan-opt-aq-${q}`,
                })),
              ]}
              onChange={setAudioQuality}
              testId="plan-opt-aq"
            />
          </div>

          <label class={styles.field}>
            {t("app.plan.options.audioDevice")}
            <Select
              value={deviceName}
              options={deviceOptions}
              onChange={setDeviceName}
              testId="plan-opt-device"
            />
          </label>

          <div class={styles.optBlock}>
            <span class={styles.optLabel}>{t("app.plan.options.repeat")}</span>
            <RadioCards
              columns={1}
              value={recurrence}
              onChange={(v) => setRecurrence(v as Recurrence)}
              testId="plan-opt-repeat"
              options={[
                { value: "weekly", title: t("app.plan.options.weekly") },
                {
                  value: "once",
                  title: tf("app.plan.options.once", {
                    date: dateText(anchor),
                  }),
                },
                {
                  value: "skipNext",
                  title: tf("app.plan.options.skipNext", {
                    date: dateText(anchor),
                  }),
                },
              ]}
            />
          </div>

          <div class={styles.optBlock}>
            <span class={styles.optLabel}>
              {t("app.plan.options.stopRules")}
            </span>
            <div class={styles.optRow}>
              <span class={styles.optSub}>{t("app.plan.options.silence")}</span>
              <Segmented
                label={t("app.plan.options.silence")}
                value={silence}
                options={triOptions.map((o) => ({
                  ...o,
                  testId: `plan-opt-silence-${o.value}`,
                }))}
                onChange={(v) => setSilence(v as Tri)}
                testId="plan-opt-silence"
              />
            </div>
            <div class={styles.optRow}>
              <span class={styles.optSub}>{t("app.plan.options.split")}</span>
              <Segmented
                label={t("app.plan.options.split")}
                value={split}
                options={triOptions.map((o) => ({
                  ...o,
                  testId: `plan-opt-split-${o.value}`,
                }))}
                onChange={(v) => setSplit(v as Tri)}
                testId="plan-opt-split"
              />
              {split === "on" ? (
                <Select
                  value={String(splitValue)}
                  options={SPLIT_CHOICES.map((m) => ({
                    value: String(m),
                    label: tf("app.sheet.unit.min", { n: m }),
                  }))}
                  onChange={(v) => setSplitValue(Number(v))}
                  testId="plan-opt-split-value"
                />
              ) : null}
            </div>
            <div class={styles.optRow}>
              <span
                class={styles.optSub}
                title={t("app.plan.options.preRollNote")}
              >
                {t("app.plan.options.preRoll")}
              </span>
              <Segmented
                label={t("app.plan.options.preRoll")}
                value={preRoll}
                options={triOptions.map((o) => ({
                  ...o,
                  testId: `plan-opt-preroll-${o.value}`,
                }))}
                onChange={(v) => setPreRoll(v as Tri)}
                testId="plan-opt-preroll"
              />
              {preRoll === "on" ? (
                <Select
                  value={String(preRollValue)}
                  options={PREROLL_CHOICES.map((sec) => ({
                    value: String(sec),
                    label: tf("app.sheet.unit.s", { n: sec }),
                  }))}
                  onChange={(v) => setPreRollValue(Number(v))}
                  testId="plan-opt-preroll-value"
                />
              ) : null}
            </div>
          </div>
        </div>
      ) : null}

      {placement ? (
        <p class={styles.popInfo} data-testid="plan-editor-info">
          {tf("app.setup.auto.minutes", { n: duration })}
          {crosses ? ` · ${t("app.plan.nextDay")}` : ""}
        </p>
      ) : null}
      {runningStopText ? (
        <p class={styles.popInfo} data-testid="plan-editor-running">
          {tf("app.plan.runningNote", { time: runningStopText })}
        </p>
      ) : null}
      {problem || error ? (
        <p class={styles.popError} role="alert" data-testid="plan-editor-error">
          {error ?? problem}
        </p>
      ) : null}

      <div class={styles.popActions}>
        <Button
          variant="primary"
          type="submit"
          disabled={placement === null || problem !== null}
          disabledReason={problem ?? t("app.plan.errTime")}
          testId="plan-editor-save"
        >
          {t("app.setup.save")}
        </Button>
        <Button
          variant="secondary"
          onClick={onClose}
          testId="plan-editor-cancel"
        >
          {t("app.setup.cancel")}
        </Button>
        <span class={styles.popSpacer} />
        {onDelete ? (
          <Button
            variant="danger"
            onClick={onDelete}
            testId="plan-editor-delete"
          >
            {t("app.plan.delete")}
          </Button>
        ) : null}
      </div>
    </form>
  );
}
