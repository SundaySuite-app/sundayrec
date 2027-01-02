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
 * `plan-core.ts` og er testet der. Pekeren bor i `use-week-drag.ts`, blokken i
 * `WeekBlock.tsx` og redigeringen i `SlotEditor.tsx`; denne fila holder på
 * tastene, skrivingen og rutenettet. Å lagre går gjennom `patchSettings` +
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

import type { TargetedKeyboardEvent } from "preact";
import type { ScheduleSlot } from "@legacy/bindings/ScheduleSlot";
import {
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "preact/hooks";
import { t, tf } from "../../i18n";
import { useReceipt } from "../../settings/use-receipt";
import { nextRecording } from "../../state/next-recording";
import {
  patchSettings,
  saveSettingsDebounced,
  settings,
  type Settings,
} from "../../state/settings";
import { Icon } from "../../ui/Icon/Icon";
import { toast } from "../../ui/toast";
import {
  appendPlacement,
  dayHeightPx,
  DAY_MINUTES,
  deleteOccurrence,
  endOf,
  findConflict,
  initialTopMinutes,
  keyPlacement,
  minutesOfDate,
  minutesToPx,
  missedKeysThisWeek,
  nextKey,
  occurrenceKey,
  occurrencesOf,
  pxToMinutes,
  rangeLabel,
  replaceOccurrence,
  samePlacement,
  sameRef,
  segmentsOf,
  suggestPlacement,
  weekdayOf,
  type Occurrence,
  type OccurrenceRef,
  type Placement,
  type PlacementKey,
  type Segment,
} from "./plan-core";
import {
  DEFAULT_PLAN,
  minutesOfDay,
  timeOfDay,
  WEEKDAYS,
  type Weekday,
} from "./schedule-core";
import {
  extrasOf,
  skippedInWeek,
  visibleInWeek,
  weekDates,
  type SlotPatch,
} from "./slot-options-core";
import styles from "./plan.module.css";
import {
  HINT_ID,
  STRIP_HOUR_PX,
  type MessageKind,
  type Editing,
  currentOccurrences,
  dayName,
  overlapText,
  dateText,
  metaOfPatch,
  patchChangesSlot,
} from "./week-shared";
import { Block, DragHint, GhostSegments, GhostTail } from "./WeekBlock";
import { SlotEditor } from "./SlotEditor";
import { useWeekDrag } from "./use-week-drag";

/** Hvor mange piksler rutenettet rulles tilbake så første timeetikett er synlig. */
const HOUR_LABEL_CLEARANCE_PX = 12;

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

  const { preview, beginCreate, beginBlock } = useWeekDrag({
    hp,
    colsRef,
    selected,
    setSelected,
    editing,
    setEditing,
    clearMessage: () => setMessage(null),
    fail,
    create,
    apply,
  });

  // ── Tastaturet ────────────────────────────────────────────────────────────

  function onBlockKey(e: TargetedKeyboardEvent<HTMLDivElement>, seg: Segment) {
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
