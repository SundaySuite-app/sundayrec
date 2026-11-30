/**
 * «Auto-nivå» — lydstyrken, som i Premiere: ett trykk løfter programmet til målet.
 *
 * Knappen er en bryter (på som standard) og sier hva den gjør akkurat nå: «Auto-nivå +9,5 dB →
 * −16 LUFS», eller «Måler lydnivå …» mens bakenden måler. Glideren «Juster» har to former:
 *
 *   Auto på   finjustering rundt målet, ±6 dB
 *   Auto av   rå gevinst, −12 til +24 dB
 *
 * Piltastene flytter 0,5 dB, og dobbeltklikk nullstiller. Tallet er det SAMME som
 * avspillingen, bølgeformen og eksporten bruker (`effectiveGain`).
 */

import type { JSX } from "preact";

import { locale, t, tf } from "../i18n";
import {
  formatDb,
  GAIN_MAX_DB,
  GAIN_MIN_DB,
  LEVEL_STEP_DB,
  TRIM_MAX_DB,
  TRIM_MIN_DB,
} from "./level-core";
import {
  autoLevel,
  effectiveGain,
  gainDb,
  levelBusy,
  levelMeasuring,
  levelPlan,
  setAutoLevel,
  setGainDb,
  setTrimDb,
  trimDb,
} from "./sound";
import styles from "./editor.module.css";

function decimalSeparator(): string {
  return locale.value === "en" ? "." : ",";
}

/** Teksten på knappen etter «Auto-nivå»: tallet og målet, «Måler lydnivå …», eller ingenting. */
export function autoLevelState(): string {
  if (!autoLevel.value) return "";
  if (levelMeasuring.value) return t("app.editor.levelMeasuring");
  if (levelBusy.value) return t("app.editor.levelBusy");
  const plan = levelPlan.value;
  if (plan === null) return "";
  // Stille opptak: ingenting å normalisere, og ingen gevinst å love.
  if (!plan.measurable) return t("app.editor.levelSilent");
  return tf("app.editor.autoLevelState", {
    gain: formatDb(effectiveGain.value, decimalSeparator()),
  });
}

export function LevelControl() {
  const auto = autoLevel.value;
  const state = autoLevelState();
  const value = auto ? trimDb.value : gainDb.value;
  const sep = decimalSeparator();

  const set = (db: number): void => (auto ? setTrimDb(db) : setGainDb(db));

  return (
    <div
      class={styles.level}
      data-testid="editor-level"
      data-auto={auto ? "on" : "off"}
    >
      <button
        type="button"
        aria-pressed={auto ? "true" : "false"}
        data-testid="editor-autolevel"
        class={`${styles.autoBtn} ${auto ? styles.autoBtnOn : ""}`}
        title={t("app.editor.autoLevelDesc")}
        onClick={() => setAutoLevel(!auto)}
      >
        <b>{t("app.editor.autoLevel")}</b>
        {state ? (
          <span data-testid="editor-autolevel-state" class={styles.autoState}>
            {state}
          </span>
        ) : null}
      </button>
      <label class={styles.trim}>
        <span id="editor-level-label">{t("app.editor.levelAdjust")}</span>
        <input
          type="range"
          class={styles.trimRange}
          data-testid="editor-level-slider"
          min={auto ? TRIM_MIN_DB : GAIN_MIN_DB}
          max={auto ? TRIM_MAX_DB : GAIN_MAX_DB}
          step={LEVEL_STEP_DB}
          value={value}
          aria-labelledby="editor-level-label"
          aria-valuetext={formatDb(value, sep) || undefined}
          onInput={(event: JSX.TargetedEvent<HTMLInputElement>) =>
            set(Number(event.currentTarget.value))
          }
          onDblClick={() => set(0)}
        />
        <output data-testid="editor-level-value" class={styles.trimValue}>
          {formatDb(value, sep)}
        </output>
      </label>
    </div>
  );
}
