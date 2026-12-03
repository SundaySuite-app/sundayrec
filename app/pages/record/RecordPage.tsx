/**
 * TA OPP — «Én flate»: en stor knapp, kilden som en brikke, og kameraet når
 * det er på. Resten (lydvalg, mappe, kvalitet, opptaksvalg) bor i lydarket
 * (`SourceSheet`), og planen i ukestripa (`WeekStrip`).
 *
 * ## Hvilen
 *
 *   Uten kamera: kilde-brikka øverst, den store knappen med pustende glorie,
 *   «Ta opp», og den vannrette L/R-måleren. Kamerabryteren sitter ved siden av
 *   knappen.
 *   Med kamera: bildet tar flaten (`CameraStage`), den lille opptaksknappen
 *   ligger over bildet og måleren står loddrett i kanten.
 *
 * Opptaksoverlegget (`RecordingOverlay`) er E6 — denne fila eier bare hvilen.
 *
 * ## Regelen hele flaten hviler på
 *
 * Start er sperret til en lydkilde er valgt EKSPLISITT — også når valget er
 * maskinens egen mikrofon. Regelen bor i `record-core.ts` med en tabell rundt
 * seg, og knappen bærer grunnen sin (`aria-disabled` + `title`) i stedet for
 * bare å være grå.
 *
 * ## Måleren, og hvem som eier mikrofonen
 *
 * `StereoMeter` holder den delte bakenden-strømmen (`acquireVuFeed`) mens
 * siden står åpen. Den slippes to steder, og begge er viktige:
 *
 *   - `off` når ingen kilde er valgt: å måle «systemets standardinngang» der
 *     ville vært å åpne nøyaktig den mikrofonen vi finnes for å slutte å ta
 *     opp fra uten å spørre.
 *   - målerne fjernes helt før `start_recording` og mens et opptak går.
 *     ⚠️ `@lib/audio/vu-feed` har ingen egen opptaksvakt, og `app/`
 *     gjenskaper ikke `window.__isRecording` med vilje. Her er det derfor
 *     MONTERINGEN som er vakten: ingen måler i treet, ingen `start_vu`.
 *
 * ## Brikkene «Redigert» / «Eksportert» er ikke med
 *
 * `recordings_list` bærer ingen slik status (se `state/recordings.ts`). Et
 * merke som gjettes er verre enn ingen merke.
 */

import { useEffect, useState } from "preact/hooks";

import { t, tDyn } from "../../i18n";
import {
  consumePendingAction,
  navigate,
  panel,
  pendingAction,
} from "../../router/router";
import {
  audioDevices,
  loadAudioDevices,
  loadVideoDevices,
  videoDevices,
} from "../../state/devices";
import { refreshDiskSpace } from "../../state/disk";
import { prerollActive } from "../../state/preroll";
import { runSilentPreflightOnce } from "../../state/preflight";
import {
  isRecording,
  markSessionStarted,
  recordStarting,
} from "../../state/recording";
import { settings } from "../../state/settings";
import { Chip } from "../../ui/Chip/Chip";
import { Curtain } from "../../ui/Curtain/Curtain";
import { toast } from "../../ui/toast";
import { usePresence } from "../../ui/use-presence";
import { BigButton } from "./BigButton";
import { CameraControls, useCameraToggle } from "./CameraControls";
import { CameraStage } from "./CameraStage";
import { FirstRunHints } from "./FirstRunHints";
import { nativeErrorSuffixFromText, sourceState } from "./record-core";
import { IdleStatus, NoticeLine } from "./notices";
import { recordBannerNotices } from "./RecordBanners";
import { useConsentNotice, useDoneNotice } from "./RecordDone";
import styles from "./RecordPage.module.css";
import { pickForSource } from "./source-pick";
import { SourceControl } from "./SourceChip";
import { SheetMore } from "./SheetMore";
import { SheetSound } from "./SheetSound";
import { stopNow } from "./stop";
import { StereoMeter } from "./StereoMeter";
import { WeekStrip } from "./WeekStrip";

/** Bildets ut-animasjon er `--dur` (250 ms); litt margin før sporet fjernes. */
const CAMERA_EXIT_MS = 320;

export function RecordPage() {
  const camera = useCameraToggle();
  const sheetOpen = panel.value === "source" || panel.value === "source-more";
  const s = settings.value;
  const devices = audioDevices.value;
  const source = sourceState(s, devices);
  const live = isRecording.value;
  const [starting, setStartingState] = useState(false);
  // Speilet til `recordStarting`: den første-gang-boblen lytter ikke på lyd
  // mens opptaket åpner enheten.
  const setStarting = (value: boolean): void => {
    recordStarting.value = value;
    setStartingState(value);
  };
  useEffect(() => () => void (recordStarting.value = false), []);

  // Enhetslisten og ledig plass leses når SIDEN åpnes, ikke ved oppstart:
  // fakta hentet ved boot er gamle når noen faktisk står foran mikseren. Begge
  // er inndata kilden og bannerne sier noe SANT med.
  useEffect(() => {
    void loadAudioDevices();
    void refreshDiskSpace();
    // Én gang per oppstart, ikke per besøk — se `state/preflight.ts`.
    void runSilentPreflightOnce();
  }, []);

  // Kameralista leses bare når tillegget er på: enumereringen spør OS-et om
  // videoenheter, og det er ingen grunn til å gjøre det for menigheter som bare
  // tar opp lyd. Forhåndsvisningen leser lista for å si hvilket kamera den
  // ber bakenden om — og for å skille «ingen kameraer» fra «lesingen feilet».
  const cameraOn = s.videoEnabled === true;
  // Overgangen lyd ⇄ kamera animeres bare når NOEN trykker på kamera-
  // knappen her: innstillinger som lastes inn eller endres andre steder skal
  // ikke få scenen til å gli. `CAMERA_EXIT_MS` = bildets ut-animasjon
  // (`--dur`) med margin — sporet blir stående montert så lenge.
  const [animate, setAnimate] = useState(false);
  const cameraSlot = usePresence(cameraOn, CAMERA_EXIT_MS);
  useEffect(() => {
    if (cameraOn && videoDevices.peek() === null) void loadVideoDevices();
  }, [cameraOn]);

  /**
   * Start.
   *
   * Gjennom shimmen: `startRecordingNow` → `start_recording`, ett kall. Bare
   * de tre feltene shimmen faktisk videresender settes; ALT annet (mappe,
   * filnavn, format, kanaler, kamera-navn) planlegger Rust selv fra den
   * lagrede profilen, som er den ene sannheten siden R4. Sida sender aldri en
   * sti — hvor opptaket havner, avgjøres i Rust (sikkerhetsfunn E1; før gikk
   * planen hit og tilbake via `plan_recording_opts`, med samme resultat).
   *
   * Ingen `#modal-manual`: kilde, kamera og filnavn er Oppsett-beslutninger
   * (eiervalg, canvas sett 2). Derfor heller ikke `customName` — filnavnet
   * følger mønsteret profilen allerede har.
   */
  async function handleStart(): Promise<void> {
    if (starting || live || !source.canStart) return;
    setStarting(true);
    try {
      // Kameraet trenger ingen forberedelse: bildet kommer fra bakendens
      // egen økt (`ui/CameraPreview/CameraPreview.tsx`), og opptaket tar opp
      // fra den samme — ingen overlevering, ingen ventetid, og bildet står
      // gjennom hele Start. Pinnet i `e2e/record.spec.ts` («bildet blinker ikke»).
      // Gi Preact rammen den trenger til å faktisk avmontere måleren, så
      // VU-strømmen er sluppet FØR opptaksmotoren ber om enheten. Den harde
      // garantien er Rust-sidens eget `vu.stop()` inne i `start_recording`;
      // dette er bare den ryddige veien dit, akkurat som legacy
      // `releaseRendererAudioCaptures()` er det.
      await new Promise<void>((resolve) => setTimeout(resolve, 0));
      const res = await window.api.startRecordingNow({
        maxMinutes: s.manualMaxMinutes || undefined,
        videoEnabled: s.videoEnabled === true,
      });
      if (res?.ok) {
        markSessionStarted();
        return;
      }
      // Den LOKALISERTE grunnen, aldri en rå kode eller «[object Object]» —
      // den historiske feilmodusen på nøyaktig denne stien.
      toast(
        "error",
        tDyn("recording", nativeErrorSuffixFromText(res?.error ?? null)),
      );
    } catch (err) {
      console.error("[record] start feilet:", err);
      toast(
        "error",
        tDyn(
          "recording",
          nativeErrorSuffixFromText(
            err instanceof Error ? err.message : String(err),
          ),
        ),
      );
    } finally {
      setStarting(false);
    }
  }

  // ── Menylinjen ────────────────────────────────────────────────────────────
  //
  // Et SIGNAL, ikke et syntetisk klikk på en knapp som må finnes på en side
  // som må være vist. Bare handlingene som hører hjemme HER plukkes opp; de
  // andre blir stående til flaten sin.
  const armed = pendingAction.value;
  useEffect(() => {
    if (armed === null) return;
    if (armed === "start-recording") {
      consumePendingAction();
      // Er kilden ikke valgt, gjør knappen ingenting — og kortet over den
      // sier hvorfor. Å starte på en kilde ingen har valgt fra menylinjen
      // ville vært den samme løgnen, bare et annet sted.
      if (source.canStart && !live) void handleStart();
      return;
    }
    if (armed === "stop-recording") {
      consumePendingAction();
      if (live) void stopNow();
    }
  }, [armed, source.canStart, live]);

  const consentNotice = useConsentNotice();
  const doneNotice = useDoneNotice();
  const notices = [
    ...recordBannerNotices(),
    ...(consentNotice ? [consentNotice] : []),
    ...(doneNotice ? [doneNotice] : []),
  ];

  const showMeter = !(live || starting);
  const sourceBlocked = source.kind === "no-source";

  return (
    <div class={styles.page} data-record-page>
      <NoticeLine
        notices={notices}
        idle={live || starting || sourceBlocked ? null : <IdleStatus />}
      />

      <div
        class={styles.stage}
        data-camera={cameraOn ? "on" : "off"}
        data-anim={animate ? "true" : undefined}
      >
        <div class={styles.listening}>
          <Listening />
        </div>

        {/* Kamerabryteren står i hjørnet i begge moduser — den hopper aldri. */}
        <div class={styles.camCorner}>
          <CameraControls
            place="bar"
            enabled={camera}
            onToggle={() => setAnimate(true)}
          />
        </div>

        <div class={styles.left}>
          {cameraSlot.mounted ? (
            <CameraStage
              enabled={cameraOn}
              shown={cameraSlot.shown}
              animate={animate}
              picture={!live}
            />
          ) : null}
        </div>

        <div class={styles.col}>
          <SourceControl source={source} meter={showMeter} />

          <BigButton
            onStart={() => void handleStart()}
            busy={starting}
            canStart={source.canStart}
            reason={t("app.record.whyBlocked")}
          />

          <div class={styles.bigLabel}>{t("app.record.bigLabel")}</div>
          {/* Uten valgt kilde sier kortet over hva som mangler, og grunnen
              står som verktøytips og `aria-describedby` på knappen — ingen
              egen linje, og ingen måler som ikke kan vise noe. */}
          {source.kind === "source-missing" ? (
            <p data-testid="record-can-start" class={styles.why}>
              {t("app.record.canStart")}
            </p>
          ) : null}

          {/*
            Måleren er MONTERINGEN som er vakten: ingen måler i treet, ingen
            `start_vu`. Se toppen av fila.
          */}
          {showMeter && !sourceBlocked ? (
            <div class={styles.meter}>
              <StereoMeter
                testId="record-vu"
                deviceName={source.name}
                // Monteres bare med valgt kilde og uten opptak — vakten er
                // monteringen, så måleren selv er aldri av her.
                off={false}
                pick={() => pickForSource(settings.peek(), source)}
              />
            </div>
          ) : null}
        </div>
      </div>

      <WeekStrip />

      <Curtain
        side="right"
        testId="source-sheet"
        closeTestId="sheet-close"
        scrimTestId="sheet-scrim"
        open={sheetOpen}
        onClose={() => navigate("record")}
        title={t("app.sheet.title")}
        icon="sliders"
      >
        <SheetSound />
        <SheetMore initiallyOpen={panel.value === "source-more"} />
      </Curtain>

      {/* Første gang: tre hintbobler oppå flaten, så lenge `onboardingDone` er
          falsk — se `FirstRunHints.tsx`. */}
      <FirstRunHints />
    </div>
  );
}

// ── «Lytter» ────────────────────────────────────────────────────────────────

/**
 * Brikka som sier at forhåndsbufferen faktisk kjører.
 *
 * `prerollActive` er BAKENDENS svar, ikke innstillingen: `preroll_start` kan
 * svare `false` (ingen enhetstreff, eller motorens egen kopi sier av), og en
 * brikke som påsto noe annet ville vært den samme løgnen atlaset fant i §2.6.
 *
 * Og aldri en bryter her — eiervalget er «pre-roll på og usynlig». Sekundene
 * settes under Avansert; her er det bare et faktum.
 */
function Listening() {
  const active = prerollActive.value;
  if (!active) return null;
  return (
    <Chip tone="gold" dot="listen" testId="record-listening">
      {t("app.record.listening")}
    </Chip>
  );
}
