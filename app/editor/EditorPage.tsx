/**
 * Editoren — arbeidsflaten når et opptak er åpent på OPPTAK-siden.
 *
 * Canvasens sett 4: bølgeformen, to håndtak for hvor det du beholder begynner
 * og slutter, og kuttverktøyene — og et lydsteg. ÉN skjerm i stedet for
 * legacys 47 kontroller i tre faner pluss en eksportmodal.
 *
 * ## Hvem monterer denne, og når
 *
 * `Shell` gjør det, og bare når det er en fil på gang: OPPTAK viser LISTA til
 * `loadState` forlater `idle`. Pilen øverst til venstre («Opptak») lukker fila
 * og lista står der igjen — samme side, ingen navigering.
 *
 * ## Eksporter er et ark (F5)
 *
 * Eksporten var en egen destinasjon (D3). Nå er den knappen «Eksporter» nederst,
 * som åpner `ExportSheet` over editoren. Arket og editoren deler signalene på
 * modulnivå (`export.ts`, `model.ts`), så en eksport som går overlever at
 * arket lukkes. Editoren bak settes `inert` mens arket er åpent.
 *
 * ## Én flate, og den ruller aldri («Låst skjerm»)
 *
 * Klipp og Lyd er ÉN arbeidsflate, ikke to steg. Flaten er et rutenett som fyller høyden:
 * topplinje, bildet (hvis det er video), nivåmåleren, bølgeformen (tar resten), transporten med
 * «Før | Etter», og nederst verktøyraden — Angre, Gjør om, Klipp, Stillhet og Ferdig lengde til
 * venstre; Auto-nivå, Juster, Podkastklar og «Lyd» til høyre. Hvert verktøy har en fast plass, og
 * ingenting skyves ned under kanten: i et lavt eller smalt vindu (`layout-core.ts`) går Juster,
 * Podkastklar og Ferdig lengde ut av raden og bor i «Lyd»-gardinet (`SoundCurtain.tsx`). Det som
 * spilles er alltid ferdig lyd, så ingenting må «besøkes» før eksport, og det finnes ingen «Neste».
 *
 * ## Bredden
 *
 * Mens et opptak er åpent får `<main>` `data-editor` (`PageShell`): ingen lesebredde, og
 * bølgeformen tar vinduets bredde. Bildet er dimensjonert etter høyden som er til rådighet.
 *
 * ## Slippsonen er alltid montert
 *
 * Tauri fanger OS-drag selv, og api-shimmen sender dem tilbake inn i DOM-en
 * som syntetiske `dragover`/`drop` mot `document.elementFromPoint(…)`, med
 * `File.path` satt. Sonen er derfor et element som ALLTID står — ikke en
 * overlay som dukker opp ved `dragenter`, for den finnes ikke å treffe når
 * hendelsen kommer.
 *
 * Filtypen sjekkes ikke her. Lasteren PRØVER fila og sier ærlig fra når den
 * ikke kunne leses — en fjerde kopi av lista over lydformater (api-shimmen har
 * én, legacys editor to) ville vært en fjerde ting å drifte fra hverandre.
 */

import { useEffect } from "preact/hooks";

import { locale, t, tDyn, tf } from "../i18n";
import { spanOfSeconds } from "../pages/record/record-core";
import { spanText } from "../pages/record/span-text";
import { Banner } from "../ui/Banner/Banner";
import { Button } from "../ui/Button/Button";
import { Icon } from "../ui/Icon/Icon";
import { ensureClipScan, resetClipScan } from "./clips";
import { compactLayout, watchCompact } from "./compact";
import { Meter } from "./Meter";
import {
  ResultLine,
  SoundCurtain,
  openSoundCurtain,
  soundCurtainOpen,
} from "./SoundCurtain";
import { Toggle } from "../ui/Toggle/Toggle";
import { canRedo, canUndo, redoCut, undoCut } from "./cuts";
import { timecode } from "./editor-core";
import { deadChannel } from "./channel-check";
import { confirmDiscard } from "./discard";
import { exporting } from "./export";
import { ExportSheet, exportSheetOpen, openExportSheet } from "./ExportSheet";
import { Loading, LoadFailed } from "./LoadStates";
import { closeFile } from "./loader";
import {
  cuts,
  dirty,
  duration,
  fileName,
  loadError,
  loadState,
  playbackSource,
  selection,
  startedAtMs,
} from "./model";
import { byTestId, focusAfterRender } from "./focus";
import { cutSelection } from "./selection";
import { teardownPlayback } from "./playback";
import {
  REDO_KEYS_ARIA,
  redoShortcutHint,
  UNDO_KEYS_ARIA,
  undoShortcutHint,
} from "./shortcut-labels";
import {
  acceptAllSuggestions,
  rejectAllSuggestions,
  suggestions,
  suggestionsEmpty,
  suggestSilences,
} from "./silence-suggest";
import { AutoLevelChip, LevelSlider } from "./LevelControl";
import {
  ensureSoundAnalysis,
  autoLevel,
  podcastAudio,
  setPodcastAudio,
  watchListenPrepare,
} from "./sound";
import { Transport, VideoStage, hasVideo } from "./Transport";
import { WaveformHost } from "./WaveformHost";
import { longDateTitle } from "@lib/ui/date-title";
import { DOT } from "@lib/ui/dot";
import styles from "./editor.module.css";

/**
 * Overskriften Rediger skal ha.
 *
 * Datoen, som i Bibliotek — det er den frivillige kjenner opptaket sitt på.
 * Uten en dato er filnavnet tittelen, og uten en fil er det destinasjonens
 * eget ord for flaten.
 */
export function editorHeading(): string {
  const at = startedAtMs.value;
  const name = fileName.value;
  if (at === null) return name || t("nav.editor");
  return longDateTitle(at, locale.value);
}

export function EditorPage() {
  const state = loadState.value;

  // Å gå et annet sted STOPPER avspillingen, men lukker ikke fila. Legacys
  // `deactivateEditor` gjør nøyaktig det, og kommentaren over den sier hvorfor
  // den andre halvdelen ikke skjer: å slippe topper, kutt og forslag ved et
  // sidebytte ga en tom bølgeform når man kom tilbake, og brukeren måtte lukke
  // og åpne fila på nytt for å se noe (rapportert feil, mai 2026). Uten den
  // FØRSTE halvdelen ville lyden gått videre i bakgrunnen på en side ingen ser. Motoren lukkes
  // også: lydkortet har én eier om gangen, og den eieren er den siden som er synlig.
  useEffect(() => teardownPlayback, []);

  return (
    <div
      data-testid="editor"
      data-state={state}
      // Grunnen til at åpningen feilet, som et attributt: den er en NØKKEL og
      // ikke en setning, så den hører ikke hjemme i treet der en skjermleser
      // ville lest den opp. Banneret sier det samme på norsk.
      data-reason={loadError.value ?? undefined}
      class={styles.page}
    >
      {state === "ready" ? (
        <Workspace />
      ) : state === "loading" ? (
        <Loading />
      ) : (
        // `idle` kommer aldri hit: skallet viser biblioteket da. Feilen er
        // derfor den eneste andre muligheten, og en `else` som het `idle`
        // ville vært en gren ingen kan nå og ingen kan teste.
        <LoadFailed />
      )}
    </div>
  );
}

// ── Arbeidsflaten ───────────────────────────────────────────────────────────

function Workspace() {
  const sheet = exportSheetOpen.value;
  const video = hasVideo();
  const compact = compactLayout.value;

  // Arket lever bare så lenge fila er åpen: lukkes fila, rives hele
  // arbeidsflaten (og arket med den), og signalet må ikke stå sant til neste
  // fil.
  useEffect(
    () => () => {
      exportSheetOpen.value = false;
      soundCurtainOpen.value = false;
    },
    [],
  );

  // Flaten har to former (romslig og komprimert) etter vinduets størrelse.
  useEffect(() => watchCompact(), []);

  useEffect(() => {
    // «Tale»-analysen er memoisert per fil. Den startes HER og ikke ved filåpning: der
    // konkurrerer topputtrekket og segmentanalysen allerede om den samme fila.
    void ensureSoundAnalysis();
    // Klippmerkene: ett skann av fila, uavhengig av kutt og lydvalg.
    ensureClipScan();
    // Gjør «Etter» klar i bakgrunnen: programmet og nivået måles nå, og på nytt når valget
    // eller kuttene endres, så første trykk på spill som regel finner målingen ferdig.
    const unwatch = watchListenPrepare();
    // Å rive arbeidsflaten (fila lukkes, en ny åpnes) stopper avspillingen, av samme grunn som
    // å gå til en annen SIDE gjør det: lyd som går videre på en skjerm ingen ser er den ene
    // formen for feil som ikke ser ut som en feil.
    return () => {
      unwatch();
      resetClipScan();
      teardownPlayback();
    };
  }, []);

  return (
    <>
      <div
        class={`${styles.workspace} ${video ? styles.withVideo : ""}`}
        data-testid="editor-workspace"
        data-compact={compact ? "true" : "false"}
        // `inert` bak arket: fokus og klikk kommer ikke ut av det.
        inert={sheet}
      >
        <div class={styles.top}>
          <Head />
          <DeadChannelNotice />
          <PlaybackNotice />
        </div>
        {video ? <VideoStage /> : null}
        <Meter />
        <WaveformHost />
        <Transport />
        <div
          class={styles.toolRow}
          data-testid="editor-toolrow"
          role="group"
          aria-label={t("app.editor.toolsAria")}
        >
          <CutTools compact={compact} />
          <SoundTools compact={compact} />
        </div>
      </div>
      <ExportSheet open={sheet} />
      <SoundCurtain />
    </>
  );
}

/**
 * Lyden, til høyre i verktøyraden: Auto-nivå, Juster og «Podkastklar» (de to siste bare i et
 * romslig vindu) og «Lyd», som åpner gardinet med resten. Verdiene er de samme som eksportarket
 * og avspillingen leser.
 */
function SoundTools({ compact }: { compact: boolean }) {
  const on = podcastAudio.value;
  return (
    <div
      class={styles.soundTools}
      data-testid="editor-sound"
      data-podcast={on ? "on" : "off"}
    >
      <div
        class={styles.levelRow}
        data-testid="editor-level"
        data-auto={autoLevel.value ? "on" : "off"}
      >
        <AutoLevelChip />
        {compact ? null : <LevelSlider />}
      </div>
      {compact ? null : (
        <div class={styles.podcastRow}>
          <b id="editor-podcast-label" class={styles.podcastLabel}>
            {t("app.editor.soundPodcast")}
          </b>
          <Toggle
            testId="editor-podcast-toggle"
            checked={on}
            labelId="editor-podcast-label"
            onChange={setPodcastAudio}
          />
        </div>
      )}
      <Button
        variant="secondary"
        testId="editor-sound-open"
        expanded={soundCurtainOpen.value}
        icon={<Icon name="chevron-up" size={16} strokeWidth={2} />}
        onClick={openSoundCurtain}
      >
        {compact ? t("app.editor.soundMore") : t("app.editor.sound")}
      </Button>
    </div>
  );
}

function Head() {
  const total = duration.value;
  // Bibliotekets form, ikke resultatlinjas: «hvor lenge varte opptaket» er
  // ikke et sekundspørsmål, og raden i Bibliotek sier det samme om det samme
  // opptaket. Sekundene hører hjemme i RESULTATET, der ti sekunder er
  // forskjellen på å ha med velsignelsen eller ikke.
  //
  // Filnavnet står bare her når overskriften er noe annet (datoen): er det
  // selve overskriften, er det å gjenta det støy.
  const name = fileName.value;
  const sub = [
    name && name !== editorHeading() ? name : "",
    spanText(spanOfSeconds(total)),
  ]
    .filter(Boolean)
    .join(DOT);

  return (
    <div class={styles.head}>
      {/*
        Pila tilbake til lista. `closeFile` stiller selv eksport-spørsmålet
        (F2-3) og kan svare nei, så den er ventet på og ikke fyrt av. Lista
        står på samme side i samme øyeblikk fila lukkes — ingen `navigate`.
      */}
      <Button
        variant="ghost"
        testId="editor-close"
        icon={<span aria-hidden="true">←</span>}
        onClick={() => {
          void confirmDiscard().then((ok) => {
            if (ok) void closeFile();
          });
        }}
      >
        {t("app.editor.toLibrary")}
      </Button>
      {/* Låst skjerm: sidens <h1> er visuelt skjult over editoren, så navnet
          står synlig her i hoderaden. Skjult for skjermleser (h1 sier det). */}
      <p class={styles.title} data-testid="editor-title" aria-hidden="true">
        {editorHeading()}
      </p>
      <p data-testid="editor-sub" class={styles.sub}>
        <span>{sub}</span>
        {dirty.value ? (
          <span
            data-testid="editor-dirty"
            class={styles.dot}
            title={t("tooltip.unsavedChanges")}
            role="img"
            aria-label={t("tooltip.unsavedChanges")}
          />
        ) : null}
      </p>
      {/* Gullpillen oppe til høyre: eksporten er det siste man gjør, og
          knappen står der øyet ender. Åpner `ExportSheet` over editoren. */}
      <button
        type="button"
        class={styles.exportBtn}
        data-testid="editor-export-open"
        onClick={openExportSheet}
      >
        <Icon name="download" size={20} strokeWidth={2} />
        <span>
          {exporting.value
            ? t("editor.exportExporting")
            : t("app.editor.exportOpen")}
        </span>
      </button>
    </div>
  );
}

/** «Venstre side er stille — sjekk kabelen», når analysen fant en død side. Ingen reparasjon. */
function DeadChannelNotice() {
  const side = deadChannel.value;
  if (!side) return null;
  return (
    <Banner
      tone="warn"
      testId="editor-dead-channel"
      title={tDyn("app.editor.deadChannel", side)}
    />
  );
}

/**
 * Én ærlig setning om avspillingen, eller ingen.
 *
 * `original` sier ingenting — det er normaltilstanden. `none` betyr at avspillingsmotoren ikke
 * lot seg åpne (ingen lydenhet, eller fila lot seg ikke lese), og da står setningen her i
 * stedet for at knappen ikke gjør noe. I en ren nettleser finnes ingen motor, så det er dét man
 * ser der.
 */
function PlaybackNotice() {
  if (playbackSource.value === "original") return null;
  return (
    <Banner
      tone="warn"
      testId="editor-playback-notice"
      title={t("editor.qualityFallback")}
    />
  );
}

/**
 * Kuttverktøyene, til venstre i verktøyraden: Angre, Gjør om, Klipp (markeringen), Stillhet og —
 * når det finnes forslag — «Godta alle». «Ferdig lengde» står til slutt i et romslig vindu.
 * Kuttene fjernes på bølgeformen (rundknappen i hvert kutt), ikke i en liste: en liste kan vokse,
 * og raden har en fast høyde.
 */
function CutTools({ compact }: { compact: boolean }) {
  const suggested = suggestions.value;
  const emptyResult = suggestionsEmpty.value;
  const marked = selection.value !== null;

  return (
    <div
      data-testid="editor-tools"
      class={styles.tools}
      // Kuttene som fakta for prøvene og hjelpemidler: antallet og tidsrommene (hode og hale har
      // ingen skravert region, bare håndtak).
      data-cuts={cuts.value.length}
      data-cut-ranges={cuts.value
        .map((c) => `${timecode(c.start)} – ${timecode(c.end)}`)
        .join(" | ")}
    >
      <Button
        variant="secondary"
        testId="editor-undo"
        disabled={!canUndo.value}
        disabledReason={t("app.editor.nothingToUndo")}
        shortcutHint={undoShortcutHint()}
        keyShortcuts={UNDO_KEYS_ARIA}
        onClick={undoCut}
      >
        {t("trash.undo")}
      </Button>
      <Button
        variant="secondary"
        testId="editor-redo"
        disabled={!canRedo.value}
        disabledReason={t("app.editor.nothingToRedo")}
        shortcutHint={redoShortcutHint()}
        keyShortcuts={REDO_KEYS_ARIA}
        onClick={redoCut}
      >
        {t("app.editor.redo")}
      </Button>
      <Button
        variant={marked ? "primary" : "secondary"}
        testId="editor-cut"
        icon={<Icon name="scissors" size={18} />}
        disabled={!marked}
        disabledReason={t("app.editor.noSelection")}
        onClick={cutSelection}
      >
        {t("app.editor.cutSelection")}
      </Button>
      <Button
        variant="secondary"
        testId="editor-silence"
        icon={<Icon name="wand" size={18} />}
        onClick={suggestSilences}
      >
        {t("app.editor.silence")}
      </Button>
      {suggested.length > 0 ? (
        // Samme ✓/✕ som på hvert forslag i bølgeformen, bare for alle på én gang.
        <span
          role="group"
          aria-label={t("app.editor.silenceGroup")}
          class={styles.pair}
          data-testid="editor-silence-pair"
        >
          <Button
            variant="primary"
            testId="editor-silence-all"
            icon={<Icon name="check" size={18} strokeWidth={2.4} />}
            ariaLabel={tf("app.editor.silenceAll", { n: suggested.length })}
            hint={tf("app.editor.silenceAll", { n: suggested.length })}
            onClick={() => {
              acceptAllSuggestions();
              focusAfterRender(byTestId('[data-testid="editor-silence"]'));
            }}
          >
            {String(suggested.length)}
          </Button>
          <Button
            variant="secondary"
            testId="editor-silence-reject-all"
            icon={<Icon name="x" size={18} strokeWidth={2.2} />}
            ariaLabel={t("app.editor.silenceRejectAll")}
            hint={t("app.editor.silenceRejectAll")}
            onClick={() => {
              rejectAllSuggestions();
              focusAfterRender(byTestId('[data-testid="editor-silence"]'));
            }}
          />
        </span>
      ) : null}
      {suggested.length === 0 && emptyResult ? (
        <span data-testid="editor-silence-none" class={styles.hint}>
          {t("app.editor.silenceNone")}
        </span>
      ) : null}
      {compact ? null : <ResultLine />}
    </div>
  );
}
