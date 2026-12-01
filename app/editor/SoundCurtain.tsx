/**
 * «Lyd» — gardinet nedenfra («Låst skjerm»). Alt som handler om lyden og ikke trenger å stå i
 * verktøyraden: tre kolonner, NIVÅ, PODKASTKLAR og MÅLT.
 *
 *   NIVÅ          gevinsten «Auto-nivå» har lagt på (mot −16 LUFS) og «Juster»-glideren
 *   PODKASTKLAR   bryteren, og «Fjernet: brum, støy» — hva behandlingen gjorde med akkurat dette opptaket
 *   MÅLT          lydstyrke og sann topp før og etter, og om begrenseren måtte gripe inn
 *
 * Gardinet står OVER verktøyraden, som blir stående: «Lyd»-knappen lukker det igjen. I et
 * komprimert vindu bor Juster, Podkastklar og «Ferdig lengde» bare her.
 */

import { signal } from "@preact/signals";

import { locale, t, tDyn, tf } from "../i18n";
import { Curtain } from "../ui/Curtain/Curtain";
import { Toggle } from "../ui/Toggle/Toggle";
import { formatDb, formatLevelNumber, measuredAfter } from "./level-core";
import { compactLayout } from "./compact";
import { exactSpan, keptSeconds } from "./editor-core";
import { LevelSlider } from "./LevelControl";
import { cuts, duration } from "./model";
import { spanLabel } from "./span";
import {
  autoLevel,
  effectiveGain,
  gainDb,
  levelBusy,
  levelMeasuring,
  levelPlan,
  podcastAudio,
  setPodcastAudio,
  taleSaid,
} from "./sound";
import { taleSaidKeys } from "./sound-recipe";
import styles from "./editor.module.css";

/** Er «Lyd»-gardinet åpent? Modulsignal, som eksportarket. */
export const soundCurtainOpen = signal(false);

export function openSoundCurtain(): void {
  soundCurtainOpen.value = !soundCurtainOpen.peek();
}

function closeSoundCurtain(): void {
  soundCurtainOpen.value = false;
}

function sep(): string {
  return locale.value === "en" ? "." : ",";
}

export function SoundCurtain() {
  const open = soundCurtainOpen.value;
  return (
    // Gardinets lag slutter over verktøyraden (se `.soundHost`).
    <div class={styles.soundHost}>
      <Curtain
        side="bottom"
        open={open}
        onClose={closeSoundCurtain}
        title={t("app.editor.sound")}
        testId="editor-sound-curtain"
        height="var(--editor-sound-h)"
        returnFocus={() =>
          document.querySelector<HTMLElement>(
            '[data-testid="editor-sound-open"]',
          )
        }
      >
        <div class={styles.soundNote}>
          <span>{t("app.editor.soundNote")}</span>
          {/* Komprimert vindu: «Ferdig lengde» står ikke i raden, så den står her. */}
          {compactLayout.value ? <ResultLine /> : null}
        </div>
        <div class={styles.soundCols}>
          <LevelColumn />
          <PodcastColumn />
          <MeasuredColumn />
        </div>
      </Curtain>
    </div>
  );
}

/** «Ferdig lengde: 28 min av 1 t 20 min» — resultatet av kuttene. */
export function ResultLine() {
  const total = duration.value;
  const kept = keptSeconds(cuts.value, total);
  const text = tf("app.editor.result", {
    kept: spanLabel(exactSpan(kept)),
    total: spanLabel(exactSpan(total)),
  });
  return (
    <span data-testid="editor-result" class={styles.result} title={text}>
      {text}
    </span>
  );
}

function LevelColumn() {
  const auto = autoLevel.value;
  const gain = auto ? effectiveGain.value : gainDb.value;
  return (
    <div class={styles.soundCol} data-testid="editor-curtain-level">
      <span class={styles.colLabel}>
        {t("app.editor.soundLevel").toUpperCase()}
      </span>
      <div class={styles.bigNumber}>
        <b data-testid="editor-curtain-gain">{formatDb(gain, sep())}</b>
        <span>
          {auto
            ? t("app.editor.soundLevelTarget")
            : t("app.editor.soundLevelRaw")}
        </span>
      </div>
      <LevelSlider prefix="editor-curtain" />
      <span class={styles.colHint}>{t("app.editor.soundLevelHint")}</span>
    </div>
  );
}

function PodcastColumn() {
  const on = podcastAudio.value;
  return (
    <div
      class={styles.soundCol}
      data-testid="editor-curtain-podcast"
      data-podcast={on ? "on" : "off"}
    >
      <div class={styles.colHead}>
        <span id="editor-curtain-podcast-label" class={styles.colLabel}>
          {t("app.editor.soundPodcast").toUpperCase()}
        </span>
        <Toggle
          testId="editor-curtain-podcast-toggle"
          checked={on}
          labelId="editor-curtain-podcast-label"
          onChange={setPodcastAudio}
        />
      </div>
      <TaleSaid />
      <span class={styles.colHint}>{t("app.editor.podcastAudioDesc")}</span>
    </div>
  );
}

/**
 * «Fjernet: brum, støy» — hva «Podkastklar lyd» gjorde med akkurat dette opptaket (B3b).
 *
 * Én kort linje, uten fagord: «brum», «ekko», «klikk», ikke «dehum» eller «RT60». Ble
 * ingenting gjort, står den rolige «Opptaket var rent.» — og ikke noe som helst før analysen
 * har svart, for den som ikke fikk lese fila (`taleSaidKeys`).
 */
function TaleSaid() {
  const keys = taleSaidKeys(podcastAudio.value, taleSaid.value);
  if (keys.length === 0) return null;
  if (keys[0] === "clean") {
    return (
      <p data-testid="editor-tale-said" class={styles.said}>
        <span data-testid="editor-tale-said-clean">
          {t("app.editor.saidClean")}
        </span>
      </p>
    );
  }
  return (
    <p data-testid="editor-tale-said" class={styles.said}>
      {t("app.editor.saidPrefix")}{" "}
      {keys.map((k, i) => (
        <span key={k} data-testid={`editor-tale-said-${k}`}>
          {tDyn("app.editor.saidWord", k)}
          {i < keys.length - 1 ? ", " : ""}
        </span>
      ))}
    </p>
  );
}

function MeasuredColumn() {
  const plan = levelPlan.value;
  const measuring = levelMeasuring.value || levelBusy.value;
  const gain = effectiveGain.value;
  const after = plan ? measuredAfter(plan, gain) : null;
  const s = sep();
  return (
    <div class={styles.soundCol} data-testid="editor-curtain-measured">
      <span class={styles.colLabel}>
        {t("app.editor.soundMeasured").toUpperCase()}
      </span>
      {plan && plan.measurable && after ? (
        <div class={styles.measureGrid}>
          <span class={styles.measureKey}>{t("app.editor.before")}</span>
          <span data-testid="editor-measured-before">
            {`${formatLevelNumber(plan.integratedLufs, s)} LUFS · ${formatLevelNumber(plan.truePeakDb, s)} dBTP`}
          </span>
          <span class={styles.measureKey}>{t("app.editor.after")}</span>
          <span class={styles.measureAfter} data-testid="editor-measured-after">
            {`${formatLevelNumber(after.lufs, s)} LUFS · ${formatLevelNumber(after.peakDbtp, s)} dBTP`}
          </span>
          <span class={styles.measureKey}>{t("app.editor.soundLimiter")}</span>
          <span data-testid="editor-measured-limiter">
            {after.limited
              ? t("app.editor.soundLimiterYes")
              : t("app.editor.soundLimiterNo")}
          </span>
        </div>
      ) : (
        <span class={styles.colHint} data-testid="editor-measured-none">
          {measuring
            ? t("app.editor.soundMeasuring")
            : plan && !plan.measurable
              ? t("app.editor.levelSilent")
              : t("app.editor.soundNoLevel")}
        </span>
      )}
    </div>
  );
}
