/**
 * Nivåmåleren: en tynn stereomåler mellom bildet og bølgeformen («Låst skjerm»).
 *
 * Den viser det du HØRER — «Før» eller «Etter» — målt der lyden går ut til lydkortet (etter
 * gevinst, begrenser og tone), ikke opptaket. To stolper à 4 px (V og H), grønn til −18 dB, gul
 * til −3 dB og rød over, med en toppmarkør som står i 1,5 s, tallet for høyeste topp, og lampa
 * «Klipper · N» som teller stedene OPPTAKET selv klipper (merkene på bølgeformen) og hopper til
 * neste ved trykk.
 *
 * ## Tegningen er ikke Preact
 *
 * Motoren sender nye tall ~30 ganger i sekundet. Stolper, markør og tall skrives rett til DOM
 * fra en rAF-løkke som starter når det kommer tall og stopper når alt har falt til ro
 * (`subscribeMeter`); ingenting re-rendres per frame, og en løkke som står uten lyd koster ingenting.
 */

import { useEffect, useRef } from "preact/hooks";

import { locale, t, tf } from "../i18n";
import { clipMarks, seekToNextClip } from "./clips";
import {
  barStep,
  formatPeak,
  holdStep,
  meterPos,
  meterZone,
  NO_HOLD,
  toDb,
  type PeakHold,
} from "./meter-core";
import { meterLevel, outputClips, subscribeMeter } from "./meter-state";
import styles from "./editor.module.css";

/** Markørens og stolpens plassering som prosent, avrundet så DOM bare skrives når den endres. */
function pct(pos: number): string {
  return `${(Math.round(pos * 1000) / 10).toFixed(1)}%`;
}

interface Channel {
  cover: HTMLElement | null;
  tick: HTMLElement | null;
  pos: number;
  hold: PeakHold;
  db: number;
}

export function Meter() {
  const root = useRef<HTMLElement | null>(null);
  const readout = useRef<HTMLSpanElement | null>(null);

  useEffect(() => {
    const el = root.current;
    if (!el) return;
    const side = (name: string): Channel => ({
      cover: el.querySelector(`[data-bar-cover="${name}"]`),
      tick: el.querySelector(`[data-bar-hold="${name}"]`),
      pos: 0,
      hold: NO_HOLD,
      db: -Infinity,
    });
    const ch = { l: side("l"), r: side("r") };
    let raf = 0;
    let last = 0;
    let shown = "";

    const paint = (c: Channel, linear: number, now: number, dt: number) => {
      c.db = toDb(linear);
      c.pos = barStep(c.pos, meterPos(c.db), dt);
      c.hold = holdStep(c.hold, c.db, now);
      if (c.cover) c.cover.style.width = pct(1 - c.pos);
      if (c.tick) {
        const holdPos = meterPos(c.hold.db);
        c.tick.style.left = pct(holdPos);
        c.tick.style.opacity = holdPos > 0 ? "1" : "0";
        c.tick.dataset.zone = meterZone(c.hold.db);
      }
    };

    const frame = (): void => {
      raf = 0;
      const now = performance.now();
      const dt = last === 0 ? 16 : Math.min(100, now - last);
      last = now;
      paint(ch.l, meterLevel.l, now, dt);
      paint(ch.r, meterLevel.r, now, dt);
      const peak = Math.max(ch.l.hold.db, ch.r.hold.db);
      const text = formatPeak(peak, locale.value === "en" ? "." : ",");
      if (text !== shown) {
        shown = text;
        if (readout.current) readout.current.textContent = text;
        el.dataset.peak = Number.isFinite(peak) ? peak.toFixed(1) : "";
        el.dataset.zone = meterZone(peak);
      }
      el.dataset.peakL = Number.isFinite(ch.l.db) ? ch.l.db.toFixed(1) : "";
      el.dataset.peakR = Number.isFinite(ch.r.db) ? ch.r.db.toFixed(1) : "";
      // Videre mens noe er i bevegelse: stolpe over null, markør som ikke er utløpt.
      const moving =
        ch.l.pos > 0 ||
        ch.r.pos > 0 ||
        meterLevel.l > 0 ||
        meterLevel.r > 0 ||
        now - ch.l.hold.at <= 1600 ||
        now - ch.r.hold.at <= 1600;
      if (moving) raf = requestAnimationFrame(frame);
      else last = 0;
    };

    const kick = (): void => {
      if (raf === 0) raf = requestAnimationFrame(frame);
    };
    const off = subscribeMeter(kick);
    kick();
    return () => {
      off();
      if (raf !== 0) cancelAnimationFrame(raf);
    };
  }, []);

  const marks = clipMarks.value.length;
  const clipped = outputClips.value;
  return (
    <section
      ref={root}
      class={styles.meter}
      data-testid="editor-meter"
      data-output-clips={clipped}
      aria-label={t("app.editor.meterLabel")}
    >
      <span class={styles.meterChannels} aria-hidden="true">
        <span>L</span>
        <span>R</span>
      </span>
      <div class={styles.meterBars}>
        {(["l", "r"] as const).map((name) => (
          <span
            key={name}
            class={styles.bar}
            data-testid={`editor-meter-${name}`}
          >
            <span class={styles.barCover} data-bar-cover={name} />
            <span class={styles.barHold} data-bar-hold={name} />
          </span>
        ))}
        <span
          class={`${styles.zoneLine} ${styles.zoneYellow}`}
          aria-hidden="true"
        />
        <span
          class={`${styles.zoneLine} ${styles.zoneRed}`}
          aria-hidden="true"
        />
      </div>
      <span
        ref={readout}
        class={styles.meterReadout}
        data-testid="editor-meter-readout"
        title={t("app.editor.meterPeak")}
      >
        –
      </span>
      <button
        type="button"
        class={`${styles.clipLamp} ${marks > 0 ? styles.clipLampOn : ""}`}
        data-testid="editor-clip-lamp"
        data-marks={marks}
        aria-disabled={marks === 0 ? "true" : undefined}
        aria-label={
          marks > 0
            ? tf("app.editor.clipLampAria", { n: marks })
            : t("app.editor.clipLampNone")
        }
        onClick={marks > 0 ? seekToNextClip : undefined}
      >
        <span class={styles.clipDot} aria-hidden="true" />
        {marks > 0
          ? tf("app.editor.clipLamp", { n: marks })
          : t("app.editor.clipLampNone")}
      </button>
    </section>
  );
}
