/** Dra-logikken i ukevisningen: lage, flytte og strekke en blokk med pekeren. */

import type { RefObject, TargetedPointerEvent } from "preact";
import { useRef, useState } from "preact/hooks";
import { t } from "../../i18n";
import {
  createPlacement,
  dayFromX,
  DAY_MINUTES,
  DRAG_THRESHOLD_PX,
  endOf,
  findConflict,
  fitDuration,
  movePlacement,
  pxToMinutes,
  resizeEnd,
  resizeStart,
  sameRef,
  type OccurrenceRef,
  type Placement,
  type Segment,
} from "./plan-core";
import type { Weekday } from "./schedule-core";
import {
  type Preview,
  type Handle,
  type Gesture,
  type Editing,
  currentOccurrences,
  overlapText,
} from "./week-shared";

interface WeekDrag {
  /** Timehøyden i rutenettet (px). */
  hp: number;
  colsRef: RefObject<HTMLDivElement | null>;
  selected: OccurrenceRef | null;
  setSelected: (ref: OccurrenceRef | null) => void;
  editing: Editing | null;
  setEditing: (editing: Editing | null) => void;
  clearMessage: () => void;
  fail: (text: string) => void;
  create: (p: Placement) => boolean;
  apply: (ref: OccurrenceRef, next: Placement) => boolean;
}

export function useWeekDrag({
  hp,
  colsRef,
  selected,
  setSelected,
  editing,
  setEditing,
  clearMessage,
  fail,
  create,
  apply,
}: WeekDrag) {
  const [preview, setPreview] = useState<Preview | null>(null);
  const gesture = useRef<Gesture | null>(null);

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

  function beginCreate(e: TargetedPointerEvent<HTMLDivElement>, day: Weekday) {
    if (e.button !== 0) return;
    if (editing) {
      // Første trykk utenfor lukker redigeringen; det lager ingen ny tid.
      setEditing(null);
      return;
    }
    e.preventDefault();
    clearMessage();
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
    e: TargetedPointerEvent<HTMLElement>,
    seg: Segment,
    kind: Handle,
    el: HTMLElement,
  ) {
    if (e.button !== 0) return;
    e.stopPropagation();
    e.preventDefault();
    clearMessage();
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

  return { preview, beginCreate, beginBlock };
}
