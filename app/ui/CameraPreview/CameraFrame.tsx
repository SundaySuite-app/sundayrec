/**
 * Rammen rundt kamerabildet — før og under opptaket, samme flate.
 *
 * Bildet kommer fra bakendens kameraøkt både på Opptak og i overlegget
 * (`CameraPreview.tsx`); en frivillig som har sett bildet på Opptak skal
 * kjenne igjen det samme bildet i overlegget. Derfor eier denne komponenten
 * alt som er FELLES: sideforholdet (og dermed at flaten ikke hopper når det
 * første bildet lander), plassholderteksten og speilvendingen.
 *
 * ## `data-phase` er kontrakten utover
 *
 * e2e leser fasen, ALDRI bildet. En journeytest som venter på piksler venter på
 * maskinvare i en nettleser uten kamera; en som venter på `data-phase="live"`
 * venter på appens egen påstand om at bildet er der. Den første er flakete,
 * den andre er en test.
 */

import type { ComponentChildren } from "preact";
import { useLayoutEffect, useRef, useState } from "preact/hooks";

import type { CameraPhase } from "./camera-preview-core";
import styles from "./CameraFrame.module.css";
import {
  fitContain,
  outsideRoom,
  parseAspect,
  type MonitorFit,
} from "./monitor-fit";

/**
 * Det som står PÅ bildet: navn/klokke øverst til venstre, format nederst til
 * venstre, måler til høyre. Står UTENFOR bildekanten når marginen rommer det,
 * ellers innenfor på en lett skjerm — aldri over bildeinnhold uten skjerm.
 * Bare i `fill`-modus (monitoren); kortet på Opptak har ingen slik flate.
 */
export interface FrameSlots {
  tl?: ComponentChildren;
  bl?: ComponentChildren;
  r?: ComponentChildren;
}

/** Klassen på selve kamerabildet (`<canvas>` / `<img>`): CSS-en treffer bare den, ikke innhold i spor. */
export const pictureClass = styles.picture;

export interface CameraFrameProps {
  /** Grovtilstanden. Havner på `data-phase` og styrer om barnet vises. */
  phase: CameraPhase;
  /** Setningen over plassholderen. Utelates når bildet er der. */
  message?: string;
  /**
   * Sideforholdet som `w / h`, når det er kjent. Settes som
   * `--rec-video-ar`, så rammen har riktig høyde FØR første bilde er dekodet.
   * Uten den står 16:9 fra CSS-en, som er det opptaket leverer.
   */
  aspect?: string | null;
  /** Speilvend bildet, som opptaket (`videoFlip`). Havner på `data-flip`. */
  flip?: boolean;
  /** `<img>`. Skjult av CSS til fasen er `live`. */
  children?: ComponentChildren;
  testId?: string;
  /** Fyll flaten rammen står i (kamerascenen), i stedet for å følge sideforholdet. */
  fill?: boolean;
  slots?: FrameSlots;
}

export function CameraFrame({
  phase,
  message,
  aspect,
  flip,
  children,
  testId,
  fill,
  slots,
}: CameraFrameProps) {
  const root = useRef<HTMLDivElement>(null);
  const [fit, setFit] = useState<MonitorFit | null>(null);
  const ratio = parseAspect(aspect) ?? 16 / 9;

  // Monitoren: bildeboksen er HELE bildet, så stort det får plass (`contain`),
  // og rammen er boksens egen. Målt før første tegning (ingen hopp).
  useLayoutEffect(() => {
    const el = root.current;
    if (!fill || !el) return;
    const measure = (): void => {
      const next = fitContain(el.clientWidth, el.clientHeight, ratio);
      setFit((prev) =>
        prev && prev.w === next.w && prev.h === next.h && prev.mx === next.mx
          ? prev
          : next,
      );
    };
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, [fill, ratio]);

  if (fill) {
    const room = fit ? outsideRoom(fit) : null;
    return (
      <div
        ref={root}
        data-testid={testId}
        data-phase={phase}
        data-flip={flip ? "true" : undefined}
        data-fill="true"
        class={styles.frame}
        style={aspect ? `--rec-video-ar: ${aspect}` : undefined}
      >
        <div
          data-testid={testId ? `${testId}-box` : undefined}
          data-out-top={room?.top ? "true" : undefined}
          data-out-bottom={room?.bottom ? "true" : undefined}
          data-out-right={room?.right ? "true" : undefined}
          class={styles.box}
          style={fit ? `width: ${fit.w}px; height: ${fit.h}px` : undefined}
        >
          {children}
          {slots?.tl ? (
            <div class={`${styles.slot} ${styles.tl}`}>{slots.tl}</div>
          ) : null}
          {slots?.bl ? (
            <div class={`${styles.slot} ${styles.bl}`}>{slots.bl}</div>
          ) : null}
          {slots?.r ? (
            <div class={`${styles.slot} ${styles.r}`}>{slots.r}</div>
          ) : null}
        </div>
        {message ? (
          <p
            data-testid={testId ? `${testId}-message` : undefined}
            class={styles.message}
          >
            {message}
          </p>
        ) : null}
      </div>
    );
  }

  return (
    <div
      data-testid={testId}
      data-phase={phase}
      data-flip={flip ? "true" : undefined}
      data-fill={fill ? "true" : undefined}
      class={styles.frame}
      style={aspect ? `--rec-video-ar: ${aspect}` : undefined}
    >
      {children}
      {message ? (
        <p
          data-testid={testId ? `${testId}-message` : undefined}
          class={styles.message}
        >
          {message}
        </p>
      ) : null}
    </div>
  );
}
