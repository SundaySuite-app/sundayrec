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
 * ## Én flate
 *
 * Klipp og Lyd er ÉN arbeidsflate, ikke to steg: bildet (hvis det er video), bølgeformen,
 * transporten med «Før | Etter», og under den verktøyraden — kuttverktøyene til venstre, lyden
 * (Auto-nivå, «Podkastklar lyd») til høyre. Det som spilles er alltid ferdig lyd, så ingenting
 * må «besøkes» før eksport, og det finnes ingen «Neste».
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
import { Toggle } from "../ui/Toggle/Toggle";
import {
  canRedo,
  canUndo,
  clearCuts,
  deleteCut,
  redoCut,
  undoCut,
} from "./cuts";
import { deadChannel } from "./channel-check";
import { confirmDiscard } from "./discard";
import { exactSpan, keptSeconds, timecode } from "./editor-core";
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
  startedAtMs,
} from "./model";
import { byTestId, focusAfterRender } from "./focus";
import { teardownPlayback } from "./playback";
import {
  REDO_KEYS_ARIA,
  redoShortcutHint,
  UNDO_KEYS_ARIA,
  undoShortcutHint,
} from "./shortcut-labels";
import {
  acceptAllSuggestions,
  suggestions,
  suggestionsEmpty,
  suggestSilences,
} from "./silence-suggest";
import { LevelControl } from "./LevelControl";
import {
  ensureSoundAnalysis,
  podcastAudio,
  setPodcastAudio,
  taleSaid,
  watchListenPrepare,
} from "./sound";
import { taleSaidKeys } from "./sound-recipe";
import { spanLabel } from "./span";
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

  // Arket lever bare så lenge fila er åpen: lukkes fila, rives hele
  // arbeidsflaten (og arket med den), og signalet må ikke stå sant til neste
  // fil.
  useEffect(() => () => void (exportSheetOpen.value = false), []);

  useEffect(() => {
    // «Tale»-analysen er memoisert per fil. Den startes HER og ikke ved filåpning: der
    // konkurrerer topputtrekket og segmentanalysen allerede om den samme fila.
    void ensureSoundAnalysis();
    // Gjør «Etter» klar i bakgrunnen: programmet og nivået måles nå, og på nytt når valget
    // eller kuttene endres, så første trykk på spill som regel finner målingen ferdig.
    const unwatch = watchListenPrepare();
    // Å rive arbeidsflaten (fila lukkes, en ny åpnes) stopper avspillingen, av samme grunn som
    // å gå til en annen SIDE gjør det: lyd som går videre på en skjerm ingen ser er den ene
    // formen for feil som ikke ser ut som en feil.
    return () => {
      unwatch();
      teardownPlayback();
    };
  }, []);

  return (
    <>
      <div
        class={styles.workspace}
        data-testid="editor-workspace"
        // `inert` bak arket: fokus og klikk kommer ikke ut av det.
        inert={sheet}
      >
        <Head />
        <DeadChannelNotice />
        <PlaybackNotice />
        {video ? <VideoStage /> : null}
        <WaveformHost compact={video} />
        <Transport />
        <div class={styles.toolRow} data-testid="editor-toolrow">
          <CutTools />
          <SoundTools />
        </div>
      </div>
      <ExportSheet open={sheet} />
    </>
  );
}

/**
 * Lyden, til høyre i verktøyraden: Auto-nivå med glider, «Podkastklar lyd», og en linje om
 * hva som ble fjernet. Verdiene er de samme som eksportarket og avspillingen leser.
 */
function SoundTools() {
  const on = podcastAudio.value;
  return (
    <div
      class={styles.soundTools}
      data-testid="editor-sound"
      data-podcast={on ? "on" : "off"}
    >
      <LevelControl />
      <div class={styles.podcastRow}>
        <b id="editor-podcast-label" class={styles.podcastLabel}>
          {t("app.editor.podcastAudio")}
        </b>
        <Toggle
          testId="editor-podcast-toggle"
          checked={on}
          labelId="editor-podcast-label"
          onChange={setPodcastAudio}
        />
      </div>
      <TaleSaid />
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

const REMOVE_SELECTOR = '[data-testid="editor-cut-remove"]';

/** «Ferdig lengde: 28 min av 1 t 20 min» — resultatet av kuttene. */
function ResultLine() {
  const total = duration.value;
  const kept = keptSeconds(cuts.value, total);
  return (
    <span data-testid="editor-result" class={styles.result}>
      {tf("app.editor.result", {
        kept: spanLabel(exactSpan(kept)),
        total: spanLabel(exactSpan(total)),
      })}
    </span>
  );
}

/** Kuttverktøyene: angre, gjør om, fjern alle, og lista over kutt. */
function CutTools() {
  const list = cuts.value;
  const suggested = suggestions.value;
  const emptyResult = suggestionsEmpty.value;

  return (
    <div data-testid="editor-tools" class={styles.tools}>
      <p class={styles.hint}>{t("editor.dragHint")}</p>
      <ResultLine />
      <div class={styles.toolbar}>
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
          variant="secondary"
          testId="editor-silence"
          icon={<Icon name="wand" size={18} />}
          onClick={suggestSilences}
        >
          {t("app.editor.silence")}
        </Button>
        {suggested.length > 0 ? (
          <Button
            variant="primary"
            testId="editor-silence-all"
            onClick={() => {
              acceptAllSuggestions();
              focusAfterRender(byTestId('[data-testid="editor-silence"]'));
            }}
          >
            {tf("app.editor.silenceAll", { n: suggested.length })}
          </Button>
        ) : null}
        <Button
          variant="ghost"
          testId="editor-clear-cuts"
          disabled={list.length === 0}
          disabledReason={t("app.editor.nothingToUndo")}
          onClick={clearCuts}
        >
          {t("editor.cutsNone")}
        </Button>
      </div>
      {suggested.length === 0 && emptyResult ? (
        <p data-testid="editor-silence-none" class={styles.hint}>
          {t("app.editor.silenceNone")}
        </p>
      ) : null}
      {list.length === 0 ? null : (
        <>
          <span class={styles.label}>{t("editor.cutsTitle")}</span>
          <ul data-testid="editor-cut-list" class={styles.cutList}>
            {list.map((cut, index) => (
              <li
                key={`${cut.start}:${cut.end}`}
                data-testid="editor-cut-row"
                class={styles.cutRow}
              >
                <span data-testid="editor-cut-range" class={styles.cutRange}>
                  {`${timecode(cut.start)} – ${timecode(cut.end)}`}
                </span>
                <span class={styles.cutSpan}>
                  {spanLabel(exactSpan(cut.end - cut.start))}
                </span>
                <Button
                  variant="ghost"
                  testId="editor-cut-remove"
                  onClick={() => {
                    deleteCut(index);
                    // Raden er borte: neste rads «Fjern», ellers forrige,
                    // ellers «Fjern alle» — aldri `<body>`.
                    focusAfterRender(
                      () =>
                        document.querySelectorAll(REMOVE_SELECTOR)[index] ??
                        null,
                      () =>
                        document.querySelectorAll(REMOVE_SELECTOR)[index - 1] ??
                        null,
                      byTestId('[data-testid="editor-clear-cuts"]'),
                    );
                  }}
                >
                  {t("editor.deleteCut")}
                </Button>
              </li>
            ))}
          </ul>
        </>
      )}
    </div>
  );
}
