/** Redigeringen av én tid: klokkeslett, gjentakelse og egne valg. */

import type { ScheduleSlot } from "@legacy/bindings/ScheduleSlot";
import {
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "preact/hooks";
import { t, tDyn, tf } from "../../i18n";
import {
  audioDevices,
  loadAudioDevices,
  loadVideoDevices,
  videoDevices,
} from "../../state/devices";
import { isRecording, scheduledStopMs } from "../../state/recording";
import { settings } from "../../state/settings";
import { Button } from "../../ui/Button/Button";
import { Icon } from "../../ui/Icon/Icon";
import { RadioCards } from "../../ui/RadioCards/RadioCards";
import { Segmented } from "../../ui/Segmented/Segmented";
import { Select } from "../../ui/Select/Select";
import { PREROLL_CHOICES, SPLIT_CHOICES } from "../record/SheetMore";
import {
  clamp,
  DAY_MINUTES,
  endOf,
  findConflict,
  minutesOfDate,
  MAX_DURATION,
  MIN_DURATION,
  placementActiveAt,
  type Placement,
} from "./plan-core";
import {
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
  optionsOf,
  recurrenceOf,
  sameOptions,
  skipDatesOnDays,
  type Recurrence,
  type SlotPatch,
} from "./slot-options-core";
import styles from "./plan.module.css";
import {
  type Editing,
  currentOccurrences,
  dayName,
  overlapText,
  dateText,
  metaOfPatch,
} from "./week-shared";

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
export function SlotEditor({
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
      // Preact's types don't list `dialog` for <form>; the attribute is unchanged.
      role={"dialog" as never}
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
