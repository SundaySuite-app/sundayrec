/** Én blokk i ukevisningen, og skyggen av en som blir laget. */

import type { TargetedKeyboardEvent, TargetedPointerEvent } from "preact";
import { t, tf } from "../../i18n";
import { Icon } from "../../ui/Icon/Icon";
import {
  DAY_MINUTES,
  endOf,
  minutesToPx,
  rangeLabel,
  slotTimes,
  type Occurrence,
  type Placement,
  type Segment,
} from "./plan-core";
import type { BlockExtras } from "./slot-options-core";
import styles from "./plan.module.css";
import { HINT_ID, type Handle, dayName } from "./week-shared";

/** Under denne høyden står ikke engang klokkeslettet i blokka (én linje). */
const TIME_MIN_PX = 20;
/** Merkelappen («Neste», «Ikke tatt opp») trenger en hel linje under tiden. */
const BADGE_MIN_PX = 44;

function blockLabel(occ: Occurrence): string {
  const times = slotTimes(occ);
  return tf("app.plan.block", {
    day: dayName(occ.day),
    start: times.start,
    stop: times.stop,
  });
}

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
    e: TargetedPointerEvent<HTMLElement>,
    seg: Segment,
    kind: Handle,
    el: HTMLElement,
  ) => void;
  onKeyDown: (e: TargetedKeyboardEvent<HTMLDivElement>, seg: Segment) => void;
}

export function Block({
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
export function DragHint() {
  return (
    <span class={styles.dragHint} data-testid="plan-empty" aria-hidden="true">
      <span class={styles.dragBar} />
      <span class={styles.dragHand} />
      <span class={styles.dragText}>{t("app.strip.holdDrag")}</span>
    </span>
  );
}

export function GhostSegments({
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

export function GhostTail({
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
