/**
 * Steg 3 — EKSPORTER. Valgene, kjøringen og kvitteringen.
 *
 * Nyttelasten bygges av `buildExportRequest` fra
 * `@lib/pages/editor/export-params` — uendret, importert, allerede
 * enhetstestet. To ting der er lærepenger noen har betalt for: det finnes
 * ikke noe `mode`-felt, fordi «Erstatt original» stille oppførte seg som «ny
 * fil» i årevis — og mappen er ALDRI en sti herfra (funn A2).
 *
 * ## Mappen er en lapp fra Rust, ikke en sti
 *
 * «Velg mappe …» åpner mappevelgeren i RUST (`editor_pick_output_folder`), og
 * svaret hit er en ugjennomsiktig LAPP (`token`) og mappens navn — aldri
 * stien. Eksporten sender lappen tilbake (`outputFolderToken`), og Rust slår
 * opp og sjekker mappen på nytt i det øyeblikket den brukes. Før sendte
 * skallet stien velgeren svarte, og et kompromittert webview kunne sende en
 * hvilken som helst mappe uten at noen valgte den. `null` = «Samme mappe som
 * opptaket», som bakenden løser opp akkurat som før.
 *
 * Ingenting av dette lagres: lappen gjelder bare denne økten (Rust glemmer
 * den ved omstart), og valget nullstilles uansett når en ny fil åpnes
 * (`resetExport`). Det finnes ingen «sist brukte mappe» å gjenoppta, så ingen
 * sti trengs tilbake til Rust.
 *
 * ## Fremdriften er bakendens egen
 *
 * `editor-export-progress` bærer `{ pct, phase }`, og fasen er en av to
 * ledningskoder som er festet mot Rust-siden med en test på hvert sted
 * (`EXPORT_PHASE_MEASURING` / `EXPORT_PHASE_ENCODING`). Mastringens
 * måle-passering har ingen prosent av seg selv — den melder 0 — og en bar som
 * står på null i to minutter leses som «hengt». Derfor er baren UBESTEMT
 * (`fraction === null`) helt til et ekte tall kommer, og ETA-estimatoren fôres
 * ikke med en brøk som ikke er en brøk.
 *
 * ## Abonnementet varer så lenge eksporten varer
 *
 * Ett abonnement per kjøring, revet ned i `finally`. Et modulnivå-abonnement
 * ville skrevet videre til en bar som ikke står der lenger — legacys egen
 * kommentar, og legacys egen feil.
 */

import { signal } from "@preact/signals";
import { buildExportRequest } from "@lib/pages/editor/export-params";
import { createEtaEstimator } from "@lib/ui/progress-core";
import type { EditorExportProgress } from "@legacy/bindings/EditorExportProgress";
import type { EditorExportLoudness } from "@legacy/bindings/EditorExportLoudness";
import type { ChosenPlace } from "@legacy/bindings/ChosenPlace";

import { isRecording } from "../state/recording";
import { patchSettings, settings } from "../state/settings";
import {
  bitrateKbps,
  exportErrorKey,
  isCancelled,
  localIsoDate,
  parseSavedContent,
  VIDEO_CODEC,
  VIDEO_FORMAT,
  type ExportContent,
  type ExportFormat,
} from "./export-core";
import { DEFAULT_EXPORT_FORMAT } from "./export-core";
import { jingleFlags, jinglePatch, type JingleSlot } from "./jingles-core";
import { clearDirty, E, mediaInfo } from "./model";
import { clearDraft } from "./cuts";
import { levelChoice, podcastAudio } from "./sound";
import { soundExportFields } from "./sound-recipe";

// ── Valgene ─────────────────────────────────────────────────────────────────

export const exportFormat = signal<ExportFormat>(DEFAULT_EXPORT_FORMAT);
/**
 * `null` = «Samme mappe som opptaket». En valgt mappe er Rusts lapp for den og
 * navnet som vises — aldri stien (se filhodet).
 */
export const exportFolder = signal<ChosenPlace | null>(null);
/** MP4-kortet er valgt (E7). Bare mulig når kilden HAR et videospor. */
export const includeVideo = signal(false);

/**
 * Intro og outro er på eller av for denne økta (E7). Fila ligger i
 * innstillingene uansett; «av» betyr bare at eksporten ikke bruker den. Aldri
 * lagret, og tilbake til «på» for hvert opptak.
 */
export const introOn = signal(true);
export const outroOn = signal(true);

/** Av/på-signalet for en jingle-plass. */
export function jingleOnSignal(slot: JingleSlot) {
  return slot === "intro" ? introOn : outroOn;
}

// ── Innholdet ───────────────────────────────────────────────────────────────
//
// Tittel, taler og beskrivelse. Bakenden har tatt imot alle tre siden P2b
// (`EditorExportRequest.title/speaker/description`) og skrevet dem som tagger;
// det var skallet som aldri sendte dem. Med tittel får fila dessuten tittelen
// som navn (`export_stem`), fordi det er navnet et opplastingsskjema foreslår.
//
// Alle tre lagres i opptakets `.meta.json` når eksporten lykkes, og leses
// tilbake ved åpning (`loadExportContent`), så neste eksport av det samme
// opptaket — i morgen, eller etter «Eksporter igjen» — husker hva som ble skrevet.

/** Episodens tittel. Tom = ingen tittel, og fila heter `<navn>_redigert`. */
export const exportTitle = signal("");
/** Hvem som talte. Blir `artist`-taggen. */
export const exportSpeaker = signal("");
/** Fritekst. Blir `comment`-taggen. Les den gjennom `currentDescription()`. */
export const exportDescription = signal("");
/** Beskrivelsen slik den står i feltet og slik den blir sendt. */
export function currentDescription(): string {
  return exportDescription.value;
}

/** Brukeren skrev i beskrivelsen: teksten er deres herfra. */
export function editDescription(next: string): void {
  exportDescription.value = next;
}

// ── Kjøringen ───────────────────────────────────────────────────────────────

export const exporting = signal(false);
/** 0–1, eller `null` for «ingen nevner ennå» (mastringens måle-passering). */
export const exportFraction = signal<number | null>(null);
export const exportEtaMs = signal<number | null>(null);
/** Ledningskoden for fasen som pågår, eller `null`. */
export const exportPhase = signal<string | null>(null);
export const cancelling = signal(false);

/** Kvitteringen: stien bakenden faktisk skrev til. */
export const exportedPath = signal<string | null>(null);
/** Lappen kvitteringens «Vis i Finder» gir tilbake (`recordings_reveal_export`):
 *  Rust la den i svaret da fila var levert. `null` = ingenting å vise. Stien
 *  over er til visning; den tas ikke imot av noen kommando. */
export const exportedRevealToken = signal<string | null>(null);
/** Sekundene som ble eksportert — kvitteringens «28 min 10 s». */
export const exportedSeconds = signal(0);
/** Anslåtte byte for fila som ble skrevet. Anslag, ikke en `stat`. */
export const exportedBytes = signal<number | null>(null);
/** Mappen fila havnet i. */
export const exportedFolder = signal("");
/**
 * Hva mastringen faktisk gjorde med nivået, eller `null`.
 *
 * `null` betyr to ting som ser like ut herfra og skal gjøre det: ingen
 * mastring ble valgt, eller ffmpeg sa ikke fra om hva den gjorde. Begge er
 * «vi har ingenting å love» — og kvitteringen tier heller enn å påstå et
 * nivå ingen har målt. Bakenden avgjør dette (`EditorExportResult.loudness`);
 * her gjettes det ikke.
 */
export const exportedLoudness = signal<EditorExportLoudness | null>(null);
/** Nøkkelen som forklarer hvorfor det ikke gikk, eller `null`. Kan være
 *  `null` MENS `exportFailed` er sann — en kode `exportErrorKey` ikke
 *  kjenner er fortsatt en feil, bare en uten en egen setning. */
export const exportErrorText = signal<string | null>(null);
/** Var «feilen» at brukeren trykte Avbryt? Da er den ikke rød. */
export const exportWasCancelled = signal(false);
/**
 * Gikk eksporten dårlig, uansett om koden er kjent?
 *
 * Skilt fra `exportErrorText` med vilje: FØR dette signalet fantes ble en
 * feil UTEN kjent kode (en USB-pinne trukket ut, full disk, ffmpeg som
 * feiler av en grunn appen ikke har en setning for) til stillhet —
 * `ExportProblem`s vakt så `!exportErrorText.value` og viste ingenting, og
 * den generelle setningen den selv skrev inn som fallback var død kode. Nå
 * er «gikk det dårlig» og «har vi en presis setning for det» to spørsmål,
 * og flaten kan svare «ja» på det første uten det andre.
 */
export const exportFailed = signal(false);

/*
 * ⚠️ `exportDone` sto her fram til D3. Den var stegstripas hake på steg 3, og
 * da eksporten ble en egen destinasjon var den ENESTE leseren borte. Et signal
 * som fortsatt skrives og aldri leses er verre enn ingen: det ser ut som en
 * tilstand noen bryr seg om. Kvitteringen (`exportedPath`) er svaret på det
 * samme spørsmålet, og den har en leser.
 */

/** Er kilden en videofil? Fra `editor_load_recording`, uten et ekstra kall. */
export function sourceHasVideo(): boolean {
  return mediaInfo.value?.hasVideo === true;
}

/**
 * Blir dette en VIDEO-eksport?
 *
 * Bare når kilden har bilde OG brukeren ba om å ta det med. En videofil man
 * eksporterer uten bryteren gir en ren lydfil i det valgte formatet — som er
 * hva de aller fleste vil ha med en gudstjeneste-mp4.
 */
export function isVideoExport(): boolean {
  return sourceHasVideo() && includeVideo.value;
}

/** Filendelsen eksporten får. */
export function exportExtension(): string {
  return isVideoExport() ? VIDEO_FORMAT : exportFormat.value;
}

export function resetExport(): void {
  exportFormat.value = DEFAULT_EXPORT_FORMAT;
  exportFolder.value = null;
  includeVideo.value = false;
  introOn.value = true;
  outroOn.value = true;
  exportTitle.value = "";
  exportSpeaker.value = "";
  exportDescription.value = "";
  exporting.value = false;
  exportFraction.value = null;
  exportEtaMs.value = null;
  exportPhase.value = null;
  cancelling.value = false;
  exportedPath.value = null;
  exportedRevealToken.value = null;
  exportedSeconds.value = 0;
  exportedBytes.value = null;
  exportedFolder.value = "";
  exportedLoudness.value = null;
  exportErrorText.value = null;
  exportWasCancelled.value = false;
  exportFailed.value = false;
}

/**
 * Fyll «Innhold» for fila som nettopp ble åpnet.
 *
 * Det som er lagret i `.meta.json` vinner. Finnes det ingenting, står
 * feltene tomme: appen vet ikke hva prekenen het, og en gjettet tittel ville
 * gitt hver eneste eksport et nytt filnavn.
 *
 * `seq` er `E.loadSeq` fra åpningen; en fil som byttes mens vi venter, får
 * ikke den forriges innhold. Og et felt noen rakk å skrive i, overskrives ikke.
 */
export async function loadExportContent(
  sourceToken: string,
  seq: number,
): Promise<void> {
  let saved: ExportContent | null = null;
  try {
    saved = parseSavedContent(await window.api.editorReadContent(sourceToken));
  } catch {
    /* en sidevogn som ikke lot seg lese er ikke en grunn til å ikke åpne fila */
  }
  if (seq !== E.loadSeq) return;
  const untouched = () =>
    !exportTitle.peek() && !exportSpeaker.peek() && !exportDescription.peek();
  if (saved) {
    if (!untouched()) return;
    exportTitle.value = saved.title;
    exportSpeaker.value = saved.speaker;
    exportDescription.value = saved.description;
  }
}

/**
 * Legg innholdet igjen i opptakets `.meta.json` — eller fjern den.
 *
 * Tomt innhold er en sidevogn MINDRE, ikke en tom fil: den som visker ut
 * tittelen, vil ikke få den tilbake ved neste åpning.
 *
 * Svelger alt, også et kast FØR noe løfte finnes: eksporten har alt lyktes, og
 * taggene står i fila uansett. En sidevogn som ikke ble skrevet koster et
 * forhåndsutfylt felt neste gang, og skal aldri koste kvitteringen.
 */
async function keepContent(
  sourceToken: string,
  content: ExportContent,
): Promise<void> {
  const empty =
    content.title === "" &&
    content.speaker === "" &&
    content.description === "";
  try {
    await (empty
      ? window.api.editorDeleteContent(sourceToken)
      : window.api.editorSaveContent(sourceToken, content));
  } catch {
    /* se over */
  }
}

/**
 * «Velg mappe …». Et avbrutt valg lar det forrige stå.
 *
 * Velgeren er Rusts egen; svaret er en lapp og et navn (filhodet). En mappe
 * Rust ikke godtar (en beskyttet mappe, en som forsvant mens vinduet sto
 * åpent) blir en setning i det samme feltet som eksportens egne feil — og det
 * forrige valget blir stående, så ingenting bytter mål i det stille. Et
 * vellykket valg tar bort en feil som sto der: en ny mappe er svaret på den.
 */
export async function pickExportFolder(): Promise<void> {
  const answer = await window.api.editorPickOutputFolder();
  if (!answer.ok) {
    exportWasCancelled.value = false;
    exportErrorText.value = exportErrorKey(answer.error);
    exportFailed.value = true;
    console.warn("[export] mappevalget ble avvist:", answer.error);
    return;
  }
  if (!answer.folder) return;
  exportFolder.value = answer.folder;
  exportErrorText.value = null;
  exportWasCancelled.value = false;
  exportFailed.value = false;
}

/**
 * «Velg lydfil …» for intro eller outro: Rust åpner filvelgeren, sjekker fila
 * og lagrer den i innstillingene — siden sender ingenting og får tilbake de
 * lagrede innstillingene. Avbrutt = ingenting endret. En avvisning blir
 * banneret over valgene, og det forrige valget står (samme form som
 * `pickExportFolder`).
 */
export async function pickJingle(slot: JingleSlot): Promise<void> {
  const answer = await window.api.settingsPickEditorClip(slot);
  if (!answer.ok) {
    exportWasCancelled.value = false;
    exportErrorText.value = exportErrorKey(answer.error);
    exportFailed.value = true;
    console.warn("[export] jingle-valget ble avvist:", answer.error);
    return;
  }
  if (!answer.settings) return;
  patchSettings(jinglePatch(answer.settings));
  // En fil man nettopp har valgt er en fil man vil bruke.
  jingleOnSignal(slot).value = true;
  exportErrorText.value = null;
  exportWasCancelled.value = false;
  exportFailed.value = false;
}

/** «Fjern»: Rust glemmer klippet, og eksporten går uten det til et nytt velges. */
export async function clearJingle(slot: JingleSlot): Promise<void> {
  try {
    const stored = await window.api.settingsClearEditorClip(slot);
    patchSettings(jinglePatch(stored));
  } catch (err) {
    console.warn("[export] kunne ikke fjerne jingelen:", err);
    exportWasCancelled.value = false;
    exportErrorText.value = null;
    exportFailed.value = true;
  }
}

/** Legg kvitteringen bort og kom tilbake til valgene, med dem stående. */
export function exportAgain(): void {
  exportedPath.value = null;
  exportedRevealToken.value = null;
  exportedLoudness.value = null;
  exportErrorText.value = null;
  exportWasCancelled.value = false;
  exportFailed.value = false;
}

export async function cancelExport(): Promise<void> {
  // IKKE deaktivert etter klikk: legacy gjorde det, permanent, og en avbryting
  // som landet i et av eksportens barnløse opphold (kildeprobingen,
  // måle- og planleggingssteget) lot brukeren stirre på «Avbryter…» på en død knapp
  // mens eksporten gikk til ende. Et andre klikk er ufarlig — avbryting er
  // idempotent.
  cancelling.value = true;
  try {
    await window.api.editorCancelExport();
  } catch {
    /* ingenting kjørte, eller bakenden svarte ikke — samme utfall for brukeren */
  }
}

/**
 * Kjør eksporten.
 *
 * Originalen røres ikke: bakenden skriver en NY fil i mappen, med et
 * kollisjonsfritt navn. Lykkes den, slettes kutt-utkastets sidevogn — den
 * finnes for å overleve en krasj midt i en redigering, og redigeringen er nå
 * ute av huset.
 *
 * ## Generasjonsvakten (R8)
 *
 * `openFile` (`loader.ts`) bumper `E.loadSeq` SYNKRONT, før noe annet, i
 * det øyeblikket brukeren åpner en annen fil — også midt i en eksport som
 * fortsatt henger i en `await` her. Uten en vakt landet resultatet likevel:
 * `exportedPath`/`exportedFolder`/`exportedSeconds` ble skrevet som om det
 * var en kvittering for fila som nå står åpen, og — verre — `clearDraft()`
 * leser `E.filePath` PÅ DET TIDSPUNKTET den kalles, som da alt er den NYE
 * fila. En vellykket eksport av fil A slettet dermed kutt-utkastet til fil
 * B, den man faktisk sitter og redigerer.
 *
 * `seq` er `E.loadSeq` slik den var da DENNE kjøringen startet. Sjekket
 * etter HVER `await`, FØR noe skrives — samme mønster som `loader.ts` og
 * `sermon.ts`.
 *
 * ## Vakten står først
 *
 * `exporting`-flagget settes før noe annet skjer, så et andre klikk på «Eksporter» (eller et
 * dobbeltklikk) aldri sender en andre `editor_export` til den samme motoren. Hva to eksporter
 * på én motor gjør med hverandres filer står i `ExportEngine`s `in_flight`-felt.
 */
/** Kuttlista som en sammenlignbar verdi. Håndtaksdrag endrer elementene på
 *  stedet, så en referanse-sammenligning ville ikke sett dem. */
function cutsKey(list: readonly { start: number; end: number }[]): string {
  return list.map((c) => `${c.start}:${c.end}`).join(",");
}

export async function runExport(
  keptSeconds: number,
  estimate: number | null,
): Promise<void> {
  if (!E.filePath || exporting.value) return;
  // Eksport UNDER opptak (F2-11): begge er full-fil ffmpeg-arbeid, og CPU-en de
  // konkurrerer om er den samme som capture-tråden trenger. Et stall der er
  // ikke en treg eksport — det er tapte samples i gudstjenesten som tas opp NÅ
  // (målt 2026-07-31: 15–56 % av samplene forsvant da en ffmpeg strupte seg
  // selv). Opptaket vinner, og skjermen sier hvorfor i stedet for at knappen
  // bare ikke gjør noe.
  if (isRecording.peek()) {
    exportedPath.value = null;
    exportedRevealToken.value = null;
    exportWasCancelled.value = false;
    exportErrorText.value = "errRecordingInProgress";
    exportFailed.value = true;
    return;
  }
  const seq = E.loadSeq;

  exporting.value = true;
  cancelling.value = false;
  exportedPath.value = null;
  exportedRevealToken.value = null;
  exportedLoudness.value = null;
  exportErrorText.value = null;
  exportWasCancelled.value = false;
  exportFailed.value = false;
  exportFraction.value = null;
  exportEtaMs.value = null;
  // Fasen er bakendens egen. `null` og ikke «encoding»: den koden skal komme fra Rust,
  // ikke gjettes her.
  exportPhase.value = null;

  const video = isVideoExport();
  const sound = {
    ...soundExportFields(podcastAudio.value),
    ...levelChoice(),
  };

  // Innholdet slik det står NÅ, trimmet i endene. Datoen følger med uansett
  // om noe er skrevet: `date`-taggen er sann for enhver eksport av et opptak
  // vi vet når ble tatt.
  // Lappen peker ut både kilden og sidevognen («Innhold», A3): Rust avleder
  // `<stem>.meta.json` selv. Stien sendes ingen steder.
  const sourceToken = E.sourceToken;
  const content: ExportContent = {
    title: exportTitle.value.trim(),
    speaker: exportSpeaker.value.trim(),
    description: currentDescription().trim(),
  };

  // Kuttene slik eksporten ser dem. Fila står åpen mens den går, og
  // brukeren kan gå tilbake til Klipp og endre noe — da beskriver den
  // ferdige fila IKKE lenger redigeringen, og den skal ikke merkes lagret.
  const cutsAtStart = cutsKey(E.cuts);

  const params = buildExportRequest({
    kind: video ? "video" : "audio",
    sourceToken,
    cutRegions: E.cuts,
    duration: E.duration,
    outputFolderToken: exportFolder.value?.token ?? null,
    format: exportFormat.value,
    bitrate: bitrateKbps(settings.value.bitrate),
    videoFormat: VIDEO_FORMAT,
    videoCodec: VIDEO_CODEC,
    metadata: {
      ...content,
      date: localIsoDate(E.startedAtMs),
    },
    ...sound,
    // Intro og outro er innstillinger Rust leser selv: her sier vi bare JA eller
    // NEI (og alltid nei for video — motoren legger dem rundt lydsporet).
    ...jingleFlags(video, settings.value, {
      intro: introOn.value,
      outro: outroOn.value,
    }),
  });

  // Estimatoren eies av JOBBEN og ikke av stripa: en bar som forsvinner og
  // kommer tilbake skal ikke miste det den har lært om farten.
  const eta = createEtaEstimator();
  const unsub = window.api.on?.(
    "editor-export-progress",
    (payload: unknown) => {
      // `payload` crosses an untyped event channel, so this is still a cast,
      // not a check — but casting to the GENERATED `EditorExportProgress`
      // binding (rather than a hand-typed `{ pct?; phase? }` twin) means a
      // Rust rename of either field fails `npm run typecheck` right here,
      // at the destructure below, instead of leaving the progress bar
      // silently stuck.
      const { pct, phase } = (payload ?? {}) as Partial<EditorExportProgress>;
      if (typeof phase === "string" && phase) exportPhase.value = phase;
      if (typeof pct !== "number" || !Number.isFinite(pct)) return;
      const shown = Math.max(0, Math.min(100, pct));
      // Null prosent er måle-passeringen som melder seg uten en nevner. Navngi
      // fasen, la stripa gli, og ikke fôr estimatoren med en brøk som ikke er en.
      if (shown <= 0) {
        exportFraction.value = null;
        exportEtaMs.value = null;
        return;
      }
      const fraction = shown / 100;
      exportFraction.value = fraction;
      exportEtaMs.value = eta.push(fraction, performance.now()).etaMs;
    },
  );

  // `loudness` er VALGFRITT i `EditorExportResult` og settes bare når en
  // mastring kjørte og ffmpeg sa fra om hva den gjorde — feltet arves derfor
  // fra den genererte bindingen i stedet for å skrives av på nytt her.
  let result: {
    ok: boolean;
    outputPath?: string;
    revealToken?: string;
    loudness?: EditorExportLoudness;
    error?: string;
  };
  try {
    result = video
      ? await window.api.editorExportVideo(params)
      : await window.api.editorExportFile(params);
  } catch (err) {
    result = { ok: false, error: String((err as Error)?.message ?? err) };
  } finally {
    // `unsub` er ALLTID denne kjøringens egen — riv den uansett. De andre
    // fire er DELTE signaler UI-et leser NÅ, for filen som er åpen NÅ; en
    // foreldet kjøring som endelig kommer tilbake skal ikke få lov til å
    // slukke en ekte, pågående eksport av den nye fila.
    unsub?.();
    if (seq === E.loadSeq) {
      exporting.value = false;
      exportFraction.value = null;
      exportEtaMs.value = null;
      exportPhase.value = null;
      cancelling.value = false;
    }
  }
  // Samme vakt igjen, FØR resultatet skrives noe sted: hverken som en
  // kvittering for fila som nå er åpen, eller — det som faktisk skjedde —
  // som en `clearDraft()` av DENS utkast. Se filhodet.
  if (seq !== E.loadSeq) return;

  if (result.ok && result.outputPath) {
    exportedPath.value = result.outputPath;
    exportedRevealToken.value = result.revealToken ?? null;
    // Mappen fila FAKTISK havnet i — stien bakenden svarte med, som også er
    // den «Vis i Finder» viser. For en valgt mappe er det den samme mappen
    // lappen sto for (Rust bygger stien av den), så navnet er det samme.
    exportedFolder.value = result.outputPath.replace(/[/\\][^/\\]*$/, "");
    exportedSeconds.value = keptSeconds;
    exportedBytes.value = video ? null : estimate;
    exportedLoudness.value = result.loudness ?? null;
    // Eksporten lyktes — utkastet har gjort jobben sin. Men bare hvis den
    // eksporterte det som står nå: et kutt lagt til MENS den gikk er ikke i
    // fila, og da må både «ulagrede endringer» og utkastet stå igjen (audit
    // 2026-11-11 🔴 — ellers lukket man uten spørsmål og mistet kuttet).
    if (cutsKey(E.cuts) === cutsAtStart) {
      clearDraft();
      clearDirty();
    }
    // …og innholdet blir stående ved opptaket til neste gang.
    void keepContent(sourceToken, content);
    return;
  }
  exportWasCancelled.value = isCancelled(result.error);
  exportErrorText.value = exportErrorKey(result.error);
  // Avbrutt er brukerens eget valg — ikke en feil, og ikke noe å varsle om.
  // Alt annet er en eksport som gikk dårlig, uansett om `exportErrorText`
  // over fant en kjent kode: `ExportProblem` leser DETTE signalet for om den
  // skal vise noe i det hele tatt, den generelle setningen for om den ikke
  // fant en presis en. Se filhodet for hvorfor de to ikke er det samme.
  exportFailed.value = !exportWasCancelled.value;
  if (exportFailed.value) {
    console.warn("[export] eksport feilet:", result.error);
  }
}
