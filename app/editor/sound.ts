/**
 * LYD i editoren. Tilstanden, analysen og kjeden i avspillingsmotoren.
 *
 * Det som sendes med eksporten («Podkastklar lyd» og nivåvalget Auto-nivå) bor i
 * `sound-recipe.ts` og `level-core.ts` og er rent. Her er alt som har en bivirkning: et signal
 * per ting treet viser, ÉN memoisert kanalanalyse per fil, nivåmålingen, og kjeden på
 * avspillingsmotoren. Selve «spill» eies av `playback.ts`: det finnes ÉN transport, og den
 * spiller «Etter» (standard) eller «Før».
 *
 * ## «Før» og «Etter» er en bryter, ikke en gjengivelse (B5b)
 *
 * Lyttingen gikk før gjennom `editor_master_preview`: en tjuesekunders mp3 gjengitt
 * av ffmpeg for hvert valg, spilt av i et eget `<audio>`. Nå spiller Rust opptaket
 * selv, på lydkortet, med kuttene (`playback/`, B5a), og har BÅDE programmet slik
 * det er («Før») og programmet gjennom kjeden («Etter») klare i det samme øyeblikket.
 * Å velge side er en melding som lydtråden krysstoner på 20 ms; ingenting gjengis og
 * ingen fil skrives. Spillehodet er det motoren sier (`editor-listen`, `Position`),
 * ikke noe vi regner ut her.
 *
 * To ting venter fortsatt, og begge er målingen av programmet, ikke lyden:
 *
 *   - kjeden for «Etter» trenger nivået eksporten ville gitt programmet (ett helt
 *     kjedepass, første gang for hvert valg og hver kuttliste). `watchListenPrepare`
 *     gjør den ferdig i bakgrunnen mens steget er åpent, så den som trykker «Etter»
 *     som regel ikke venter;
 *   - «Før» venter på ingenting: økta åpnes uten kjede, og kjeden settes inn når den er klar.
 *
 * Slår man bryteren av og på mens det spiller, bygger motoren den nye kjeden ved
 * siden av den gamle og krysstoner (`playback/producer.rs`): ingen klikk, ingen pause,
 * og den nye høres etter høyst et halvt sekund.
 *
 * ## Økta
 *
 * Én økt om gangen, åpnet av første «spill» og lukket når steget forlates eller fila
 * byttes (`stopListen`). Økta eier lydkortet, så den holdes ikke åpen lenger enn steget.
 *
 * ## Klipp-steget bruker den samme økta (B5c)
 *
 * `<audio>`-elementet er borte: avspillingen i Klipp-steget (`playback.ts`) åpner den samme
 * motoren gjennom `openEngine`, lytter på de samme hendelsene (`subscribeEngine`) og lukker den
 * gjennom `stopListen`. Det finnes aldri to økter, og et steg som ikke eier lydkortet kan ikke
 * åpne det. Klipp-steget ber ikke om noen kjede: det lytter til opptaket slik det er, med kuttene.
 */

import { computed, effect, signal } from "@preact/signals";
import type { MasterPreviewParams } from "@lib/pages/editor/export-params";
import type { LevelPlan } from "@legacy/bindings/LevelPlan";

import type { EditorTaleSaid } from "@legacy/bindings/EditorTaleSaid";
import { isRecording } from "../state/recording";
import type { EditorListenEvent } from "@legacy/bindings/EditorListenEvent";
import { resetChannelCheck } from "./channel-check";
import { feedMeter, resetMeter } from "./meter-state";
import { cuts, E } from "./model";
import {
  DEFAULT_LEVEL,
  effectiveGainDb,
  GAIN_MAX_DB,
  GAIN_MIN_DB,
  levelExportFields,
  needsChain,
  snapDb,
  TRIM_MAX_DB,
  TRIM_MIN_DB,
} from "./level-core";
import {
  DEFAULT_PODCAST_AUDIO,
  LISTEN_SPAN_SEC,
  soundExportFields,
} from "./sound-recipe";

// ── Valget ──────────────────────────────────────────────────────────────────

/** «Podkastklar lyd». Av betyr at fila eksporteres slik den ble tatt opp. */
export const podcastAudio = signal(DEFAULT_PODCAST_AUDIO);

/** Bryteren «Podkastklar lyd». */
export function setPodcastAudio(on: boolean): void {
  podcastAudio.value = on;
}

// ── Nivået: Auto-nivå ───────────────────────────────────────────────────────

/** «Auto-nivå»: løft (eller senk) programmet til målet, som Premiere. På som standard. */
export const autoLevel = signal(DEFAULT_LEVEL.autoLevel);
/** Finjusteringen rundt målet når Auto-nivå er på (±6 dB). */
export const trimDb = signal(DEFAULT_LEVEL.trimDb);
/** Rå gevinst når Auto-nivå er av (−12…+24 dB). */
export const gainDb = signal(DEFAULT_LEVEL.gainDb);
/** Målingen fra `editor_level_plan`, eller `null` før svaret er inne (og når bakenden ikke kan). */
export const levelPlan = signal<LevelPlan | null>(null);
/** Målingen pågår: knappen sier «Måler lydnivå …». */
export const levelMeasuring = signal(false);
/** Bakenden sa `level_plan_busy` (opptak eller eksport går foran): vi prøver igjen senere. */
export const levelBusy = signal(false);
/** «Gjør klar lyd … NN %»: kjeden for «Etter» bygges (`chainProgress`), `null` ellers. */
export const chainPct = signal<number | null>(null);

/** Målingen slik eksporten og oppsummeringen skal vise den: `null` mens en ny måling pågår
 *  (eller bakenden er opptatt), så et utdatert tall aldri står som endelig. */
export const levelPlanFresh = computed(() =>
  levelMeasuring.value || levelBusy.value ? null : levelPlan.value,
);

/** Gevinsten «Etter» har akkurat nå — det avspillingen, bølgeformen og eksporten leser. */
export const effectiveGain = computed(() =>
  effectiveGainDb(
    {
      autoLevel: autoLevel.value,
      trimDb: trimDb.value,
      gainDb: gainDb.value,
    },
    // Stille opptak (`measurable: false`) har ingenting å normalisere: ingen gevinst.
    levelPlan.value?.measurable ? levelPlan.value.plannedGainDb : null,
  ),
);

/** Trengs det en kjede? Et boolsk signal, så en glider som dras ikke vekker målingen. */
const chainWanted = computed(() =>
  needsChain(
    podcastAudio.value,
    {
      autoLevel: autoLevel.value,
      trimDb: trimDb.value,
      gainDb: gainDb.value,
    },
    effectiveGain.value,
  ),
);

export function setAutoLevel(on: boolean): void {
  autoLevel.value = on;
}

/** Finjusteringen (Auto på). Klemmes og rundes til halve dB. */
export function setTrimDb(db: number): void {
  trimDb.value = snapDb(db, TRIM_MIN_DB, TRIM_MAX_DB);
}

/** Rå gevinst (Auto av). Klemmes og rundes til halve dB. */
export function setGainDb(db: number): void {
  gainDb.value = snapDb(db, GAIN_MIN_DB, GAIN_MAX_DB);
}

/** Nivåvalget slik det sendes med en eksport eller en lytting. */
export function levelChoice() {
  return levelExportFields({
    autoLevel: autoLevel.peek(),
    trimDb: trimDb.peek(),
    gainDb: gainDb.peek(),
  });
}

let planFor = "";
let planRun: Promise<void> | null = null;
let planRetry = 0;
/** Ventetid før en måling som bakenden avviste (opptak/eksport går) bestilles på nytt. */
export const LEVEL_BUSY_RETRY_MS = 4000;

/** Kuttene slik bakenden leser dem: de bestemmer programmet nivået måles på. */
function planCuts(): {
  cutRegions: Array<{ start: number; end: number }>;
  fullLengthSec: number;
} {
  return {
    cutRegions: E.cuts.map((c) => ({ start: c.start, end: c.end })),
    fullLengthSec: E.duration,
  };
}

/**
 * Mål nivået ÉN gang per fil, «Podkastklar lyd»-valg og kuttliste. Kjeden foran målingen og
 * kuttene avgjør hva programmet blir, så et bytte av en av dem måler på nytt. En feilet eller
 * manglende måling er ikke en feil å vise: Auto-nivå står der likevel, bare uten tall. Er
 * bakenden opptatt (opptak/eksport), sies det rolig og målingen prøves igjen etter en stund.
 */
export function ensureLevelPlan(): Promise<void> {
  const token = E.sourceToken;
  if (!token) return Promise.resolve();
  const podcast = podcastAudio.peek();
  const cutsNow = planCuts();
  const key = `${token}|${podcast}|${JSON.stringify(cutsNow)}`;
  if (planFor === key && planRun) return planRun;
  planFor = key;
  window.clearTimeout(planRetry);
  planRetry = 0;
  levelMeasuring.value = true;
  levelBusy.value = false;
  const run = (async () => {
    const answer = await Promise.resolve(
      window.api.editorLevelPlan(token, podcast, cutsNow),
    ).catch(() => null);
    // Et nyere valg eller en annen fil tok over: svaret gjelder ikke lenger det som står på skjermen.
    if (planFor !== key) return;
    levelMeasuring.value = false;
    if (answer === "busy") {
      levelBusy.value = true;
      // Glem nøkkelen så neste forsøk faktisk spør igjen.
      planFor = "";
      planRun = null;
      planRetry = window.setTimeout(() => {
        planRetry = 0;
        void ensureLevelPlan();
      }, LEVEL_BUSY_RETRY_MS);
      return;
    }
    levelPlan.value = answer;
  })();
  planRun = run;
  return run;
}

// ── «Tale»-analysen ─────────────────────────────────────────────────────────

const analyzingSound = signal(false);
/** B3b: hva «Podkastklar lyd» gjorde med fila — kodene fra `editor_tale_said`, eller `null`
 *  før svaret er inne (og når analysen ikke kunne kjøres). */
export const taleSaid = signal<EditorTaleSaid | null>(null);

let analysisFor = "";
let analysis: Promise<void> | null = null;

/**
 * Be om «Tale»-analysen ÉN gang per fil, og la alle vente på den samme.
 *
 * Analysen deles med forhåndslytting og eksport i bakenden (én lesing av fila), og startes
 * når lyd-steget åpnes, ikke ved filåpning: der konkurrerer bølgeform-uttrekket og
 * segmentanalysen allerede om den samme fila. En feilet analyse er ikke en feiltilstand: da
 * står det ingen setning om hva som ble gjort, og lyden behandles likevel.
 */
export function ensureSoundAnalysis(): Promise<void> {
  // Lappen, ikke stien: Rust slår opp opptaket med den (A2).
  const token = E.sourceToken;
  if (!token) return Promise.resolve();
  if (analysisFor === token && analysis) return analysis;
  analysisFor = token;
  analyzingSound.value = true;
  analysis = (async () => {
    try {
      const said = await window.api.editorTaleSaid(token);
      // En annen fil rakk å bli åpnet mens vi analyserte: svaret gjelder
      // ikke lenger noe som står på skjermen.
      if (E.sourceToken === token) taleSaid.value = said;
    } catch {
      /* ingen forklaring er et gyldig svar */
    } finally {
      if (E.sourceToken === token) analyzingSound.value = false;
    }
  })();
  return analysis;
}

// ── Før/etter-lyttingen ─────────────────────────────────────────────────────

export type ListenSide = "before" | "after";

export const listenSide = signal<ListenSide>("after");
export const listenError = signal(false);
/** Backenden stoppet lyttingen fordi et opptak startet (M4R #8). Ikke en feil: opptaket går
 *  foran, og neste «spill» åpner en ny økt. */
export const listenStopped = signal(false);
/** Økta er åpen og kjeden for det som er valgt NÅ er ikke inne i den ennå: «Etter» venter
 *  på målingen av programmet (første gang for dette valget og disse kuttene), ikke på lyd.
 *  Teksten under knappen sier det. */
const listenStale = signal(false);
export const listenPreparing = computed(
  () => listenStale.value && listenSide.value === "after",
);

/** Hull i lyden motoren har telt (ringen gikk tom mens det spilte). Til diagnose. */
const listenUnderruns = signal(0);

/** Økta, når den er åpen: hvilken fil den hører til, og avmeldingen fra motorens hendelser. */
let session: { token: string; unlisten: () => void } | null = null;
let opening: Promise<boolean> | null = null;
let openSeq = 0;
let closing: Promise<void> | null = null;
/** Halen av åpningene som er sendt til Rust: en ny åpning venter på den forrige (se `ensureSession`). */
let openTail: Promise<unknown> = Promise.resolve();
/** Høyeste generasjon sett: en posisjon fra en eldre er forsinket og ignoreres. */
let maxGen = 0;
/** Nøkkelen til kjeden som ligger i motoren, og telling av forespørsler om en ny. */
let installedKey: string | null = null;
let chainSeq = 0;
let chainInflight: { key: string; promise: Promise<ChainResult> } | null = null;

type ChainResult = "ok" | "superseded" | "failed";

/** Hvem som vil ha motorens hendelser (Klipp-steget, B5c). */
const engineListeners = new Set<(e: EditorListenEvent) => void>();

/** Lytt på motorens hendelser: posisjonen (eldre generasjoner er allerede sortert bort), slutten,
 *  hull og feil. Returnerer avmeldingen. */
export function subscribeEngine(
  fn: (e: EditorListenEvent) => void,
): () => void {
  engineListeners.add(fn);
  return () => {
    engineListeners.delete(fn);
  };
}

/** Er økta åpen nå? */
export function engineIsOpen(): boolean {
  return session !== null;
}

/** Stopp lyttingen og slipp lydkortet. Kalles når steget forlates og når fila lukkes. */
export function stopListen(): void {
  const had = session;
  session = null;
  opening = null;
  openSeq++;
  installedKey = null;
  maxGen = 0;
  chainSeq++;
  chainInflight = null;
  listenStale.value = false;
  chainPct.value = null;
  lastSentGain = null;
  resetMeter();
  // Feilen hørte til steget man forlot; den skal ikke stå igjen når man kommer tilbake.
  listenError.value = false;
  if (!had) return;
  had.unlisten();
  // Neste åpning venter på denne: lydkortet har én eier om gangen.
  closing = Promise.resolve(window.api.editorListenClose()).then(() => {
    closing = null;
  });
}

function onListenEvent(raw: unknown): void {
  const e = raw as EditorListenEvent;
  switch (e.kind) {
    case "position":
      if (e.gen < maxGen) return;
      maxGen = e.gen;
      break;
    case "ended":
      break;
    case "underrun":
      listenUnderruns.value = e.total;
      break;
    case "error":
      listenError.value = true;
      break;
    case "meter":
      // Måleren tegner seg selv; ingen andre lytter på den.
      feedMeter(e);
      return;
    case "chainProgress":
      // Bare mens kjeden for det som er valgt nå ventes på; en eldre målings fremdrift er støy.
      if (listenStale.peek()) chainPct.value = Math.round(e.pct);
      return;
    case "chainReady":
      chainPct.value = null;
      // Kjeden er bakt på nøytralt punkt: forskyvningen må sendes på nytt etter den.
      lastSentGain = null;
      sendLiveGain();
      return;
    case "stopped":
      // Rust har allerede lukket økta og sluppet lydkortet; her slippes bare det som var igjen.
      listenStopped.value = true;
      break;
    default:
      return;
  }
  for (const fn of [...engineListeners]) fn(e);
  if (e.kind === "stopped") stopListen();
}

/** Forespørselen uten lyd: kuttene og lengden og hvor man begynner. Det økta åpnes med. */
function bareRequest(start: number): MasterPreviewParams {
  return {
    podcastAudio: false,
    autoLevel: false,
    trimDb: 0,
    gainDb: 0,
    cutRegions: E.cuts.map((c) => ({ start: c.start, end: c.end })),
    fullLengthSec: E.duration,
    startSec: start,
    durationSec: LISTEN_SPAN_SEC,
  };
}

/** Åpne økta hvis den ikke er åpen. Venter ikke på noe annet enn at lydkortet er åpnet.
 *  `startSec`: hvor den står (kildesekunder) når den åpnes: der spillehodet står. */
export function openEngine(startSec?: number): Promise<boolean> {
  return ensureSession(startSec);
}

async function ensureSession(startSec = E.playStartSec): Promise<boolean> {
  const token = E.sourceToken;
  if (!token) return false;
  if (session && session.token === token) return true;
  if (opening) return opening;
  const mine = ++openSeq;
  const run = (async () => {
    if (closing) await closing;
    // Rust bytter ut en åpen økt med den som åpnes sist. En åpning som ble foreldet av
    // `stopListen` kan fortsatt være på vei der når en ny sendes; ferdig etter den nye ville
    // den (og oppryddingen under) tatt lydkortet fra den nye. Derfor sendes åpningene én og
    // én, og oppryddingen er ferdig før neste åpning går ut.
    const prev = openTail;
    const turn = (async () => {
      await prev;
      const r = await window.api.editorListenOpen(
        token,
        listenRequest(startSec) ?? bareRequest(startSec),
      );
      // Steget ble forlatt, eller en annen fil åpnet, mens lydkortet åpnet.
      if (openSeq !== mine || E.sourceToken !== token) {
        if (r.ok && !session) await window.api.editorListenClose();
        return null;
      }
      return r;
    })();
    openTail = turn.catch(() => {});
    const res = await turn;
    if (!res) return false;
    if (!res.ok) return false;
    maxGen = 0;
    installedKey = null;
    session = {
      token,
      unlisten: window.api.on("editor-listen", onListenEvent) ?? (() => {}),
    };
    listenStale.value = true;
    return true;
  })().finally(() => {
    if (openSeq === mine) opening = null;
  });
  opening = run;
  return run;
}

/** Nøkkelen til et valg: forespørselen uten hvor man lytter, for den avgjør kjeden. */
function chainKey(request: MasterPreviewParams): string {
  return programKey(request);
}

/**
 * Sett kjeden for det som er valgt nå inn i økta. Måler programmet først hvis det ikke er gjort
 * (delt med bakgrunnsmålingen og eksporten). En nyere forespørsel går foran en eldre som blir
 * ferdig senere. Når kjeden er inne og «Etter» er valgt, velges «Etter» i motoren — det er
 * da bryteren skjer, og den er øyeblikkelig.
 */
async function installChain(): Promise<ChainResult> {
  await ensureSoundAnalysis();
  const token = E.sourceToken;
  const request = listenRequest(E.playStartSec);
  if (!session || !token || !request) return "failed";
  const key = chainKey(request);
  // Samme forespørsel er allerede på vei: vent på den i stedet for å bestille den en gang til.
  if (chainInflight && chainInflight.key === key) return chainInflight.promise;
  if (!chainInflight && installedKey === key) {
    listenStale.value = false;
    await applySide();
    return "ok";
  }
  // En annen forespørsel er på vei: den ville lagt seg over denne i motoren om den ble ferdig
  // etter, så også et valg motoren allerede har bestilles på nytt (nyere forespørsel vinner).
  const my = ++chainSeq;
  listenStale.value = true;
  const promise = (async (): Promise<ChainResult> => {
    const ok = await window.api.editorListenChain(token, request);
    if (my !== chainSeq) return "superseded";
    if (!ok) {
      listenError.value = true;
      return "failed";
    }
    installedKey = key;
    listenStale.value = false;
    chainPct.value = null;
    await applySide();
    // Kjeden er bakt på nøytralt punkt: send forskyvningen slik den står NÅ (også om glideren
    // ble flyttet mens kjeden bygdes).
    lastSentGain = null;
    sendLiveGain();
    return "ok";
  })();
  chainInflight = { key, promise };
  void promise.finally(() => {
    if (chainInflight?.promise === promise) chainInflight = null;
  });
  return promise;
}

/** Velg siden i motoren: «Etter» bare når kjeden for valget er inne. */
async function applySide(): Promise<void> {
  if (!session) return;
  const request = listenRequest(E.playStartSec);
  const ready = request !== null && installedKey === chainKey(request);
  await window.api.editorListenTransport({
    kind: "side",
    after: listenSide.peek() === "after" && ready,
  });
}

/** Velg side. Er økta åpen og kjeden inne, er det hørt med en gang. */
export function setListenSide(side: ListenSide): void {
  if (listenSide.value === side) return;
  listenSide.value = side;
  listenError.value = false;
  if (!session) return;
  if (side === "before") {
    void applySide();
    return;
  }
  void installChain();
}

/**
 * Gjør kjeden klar i økta som akkurat ble åpnet av «spill» (`playback.ts`). «Etter» venter på at
 * kjeden er inne (målingen av programmet, første gang); «Før» venter ikke, og kjeden settes inn
 * i bakgrunnen så et bytte senere er hørt med en gang. `false` = kjeden lot seg ikke sette inn
 * (feilen er meldt) eller økta er borte; da skal det ikke spilles.
 */
export async function armChain(): Promise<boolean> {
  if (!session) return false;
  // Ingenting å høre «Etter» på: «Etter» er lik «Før». Lå det en kjede i økta fra før, tas den ut.
  if (listenRequest(E.playStartSec) === null) {
    if (installedKey !== null) {
      installedKey = null;
      await applySide();
      sendLiveGain();
    }
    listenStale.value = false;
    return true;
  }
  const chain = installChain();
  if (listenSide.peek() !== "after") return true;
  let result = await chain;
  while (result === "superseded" && chainInflight) {
    result = await chainInflight.promise;
  }
  if (!session) return false;
  if (result !== "ok") {
    listenError.value = true;
    return false;
  }
  return true;
}

/**
 * Forespørselen kjeden bygges av: lydfeltene fra `soundExportFields` og nivåfeltene fra
 * `levelExportFields` — de ENE funksjonene eksporten også leser lyden gjennom — og kuttene og
 * lengden eksporten sender, slik at bakenden kan måle programmet. `null` når valget ikke gir
 * noe å høre (ingen behandling og ingen nivåendring).
 */
export function listenRequest(start: number): MasterPreviewParams | null {
  const fields = soundExportFields(podcastAudio.value);
  if (!chainWanted.value) return null;
  const level = levelExportFields({
    autoLevel: autoLevel.value,
    trimDb: trimDb.value,
    gainDb: gainDb.value,
  });
  return {
    podcastAudio: fields.podcastAudio === true,
    ...level,
    cutRegions: E.cuts.map((c) => ({ start: c.start, end: c.end })),
    fullLengthSec: E.duration,
    startSec: start,
    durationSec: LISTEN_SPAN_SEC,
  };
}

// ── Glideren: gevinsten mens det spiller ────────────────────────────────────

let lastSentGain: number | null = null;

/**
 * Forskyvningen motoren skal ha på «Etter»: finjusteringen med Auto-nivå, den rå gevinsten uten.
 * Kjeden har selv bakt det nøytrale punktet (Auto: −16 LUFS ved trim 0; rå: ingen gevinst), så
 * den ABSOLUTTE gevinsten (`effectiveGain`) ville blitt lagt oppå gevinsten som allerede er der.
 */
export function liveOffsetDb(): number {
  if (!autoLevel.peek()) return gainDb.peek();
  // Stille opptak: bakenden legger ingen gevinst på, så en finjustering ville vært en gevinst
  // av ingenting. Ingen forskyvning (samme tall som kjeden bærer i Rust).
  return levelPlan.peek()?.measurable === false ? 0 : trimDb.peek();
}

/** Send forskyvningen «Etter» har nå til motoren — uten å bygge kjeden på nytt. Ligger det en
 *  kjede av et ANNET valg i motoren (Auto/Podkastklar byttet, ny kjede på vei), venter den: da
 *  ville forskyvningen truffet feil nøytralpunkt. Den sendes når den nye kjeden er inne. */
function sendLiveGain(): void {
  if (!session) return;
  const request = listenRequest(E.playStartSec);
  if (
    installedKey !== null &&
    (request === null || installedKey !== chainKey(request))
  ) {
    return;
  }
  const db = liveOffsetDb();
  if (lastSentGain === db) return;
  lastSentGain = db;
  void window.api.editorPlaybackSetGain(db);
}

// ── Lyttingen gjøres klar i bakgrunnen ──────────────────────────────────────

/** Ventetid etter siste endring før målingen starter. Flere kutt på rad gir mange
 *  endringer, og hver av dem ville ellers startet (og avbrutt) et helt kjedepass. */
export const PREPARE_DEBOUNCE_MS = 800;

/** Programmene bakenden har målt ferdig, og målingene som pågår. Nøkkelen er forespørselen
 *  UTEN utsnittet: samme valg og samme kutt er samme program, uansett hvor man lytter. */
const readyPlans = new Set<string>();
const pendingPlans = new Map<string, Promise<boolean>>();
let prepareTimer = 0;
let levelTimer = 0;

function programKey(request: MasterPreviewParams): string {
  // Finjusteringen og den rå gevinsten er ikke en del av programmet: de går som en live
  // melding (`sendLiveGain`), så en glider som dras aldri bestiller en ny måling.
  const {
    startSec: _start,
    durationSec: _span,
    trimDb: _trim,
    gainDb: _gain,
    ...program
  } = request;
  return `${E.sourceToken}|${JSON.stringify(program)}`;
}

/** Be bakenden måle programmet nå — med mindre det er målt, pågår, eller et opptak går.
 *  Bakenden vokter det siste også (opptak og eksport går foran), men det er billigere å ikke
 *  spørre. Er økta åpen når målingen er ferdig, settes den nye kjeden inn i den. */
async function prepareNow(): Promise<void> {
  if (isRecording.peek()) return;
  const token = E.sourceToken;
  if (!token) return;
  const request = listenRequest(E.playStartSec);
  if (!request) {
    // Ingen behandling og ingen nivåendring: «Etter» er lik «Før». En kjede som lå i økta
    // fra før tas ut av lyden, men økta (og avspillingen) står.
    if (session) {
      installedKey = null;
      listenStale.value = false;
      void applySide();
      sendLiveGain();
    }
    return;
  }
  const pk = programKey(request);
  if (!readyPlans.has(pk)) {
    let run = pendingPlans.get(pk);
    if (!run) {
      const started = (async () => {
        try {
          const ready = await window.api.prepareListen(token, request);
          if (ready && E.sourceToken === token) readyPlans.add(pk);
          return ready;
        } catch {
          return false;
        } finally {
          pendingPlans.delete(pk);
        }
      })();
      pendingPlans.set(pk, started);
      run = started;
    }
    await run;
  }
  if (session && readyPlans.has(pk) && E.sourceToken === token) {
    void installChain();
  }
}

/** Planlegg en måling om `delayMs`; en ny planlegging erstatter den forrige. */
function scheduleListenPrepare(delayMs: number): void {
  cancelListenPrepare();
  if (isRecording.peek() || !E.sourceToken) return;
  prepareTimer = window.setTimeout(() => {
    prepareTimer = 0;
    void ensureSoundAnalysis().then(prepareNow, prepareNow);
  }, delayMs);
}

function cancelListenPrepare(): void {
  window.clearTimeout(prepareTimer);
  prepareTimer = 0;
}

/**
 * Hold «Etter» klar mens steget er åpent: mål programmet med en gang, og på nytt (med
 * ventetid) når bryteren eller kuttene endres. Under et opptak
 * startes ingenting, og når opptaket er over, tas det igjen. Er økta åpen, settes den nye
 * kjeden inn når den er målt — det er det som gjør at bryteren virker midt i avspilling.
 * Returnerer en funksjon som avslutter overvåkingen; en måling som alt pågår i bakenden får
 * gå ferdig.
 */
export function watchListenPrepare(): () => void {
  let first = true;
  let firstLevel = true;
  const disposeLevel = effect(() => {
    // Nivået måles på nytt når kjeden foran det eller kuttene endres (med ventetid, så flere
    // kutt på rad ikke bestiller en måling hver); glideren er en live melding.
    void podcastAudio.value;
    void cuts.value;
    void isRecording.value;
    window.clearTimeout(levelTimer);
    levelTimer = 0;
    if (firstLevel) {
      firstLevel = false;
      void ensureLevelPlan();
      return;
    }
    levelTimer = window.setTimeout(() => {
      levelTimer = 0;
      void ensureLevelPlan();
    }, PREPARE_DEBOUNCE_MS);
  });
  const disposeGain = effect(() => {
    void autoLevel.value;
    void trimDb.value;
    void gainDb.value;
    void levelPlan.value;
    sendLiveGain();
  });
  const dispose = effect(() => {
    // Det som avgjør forespørselen. `cuts` er speilet av `E.cuts`; resten er signaler.
    void [
      podcastAudio.value,
      autoLevel.value,
      chainWanted.value,
      cuts.value,
      isRecording.value,
    ];
    // Spiller økta den gamle kjeden, er den nye ikke inne før målingen er ferdig.
    if (session) listenStale.value = true;
    scheduleListenPrepare(first ? 0 : PREPARE_DEBOUNCE_MS);
    first = false;
  });
  return () => {
    dispose();
    disposeLevel();
    disposeGain();
    window.clearTimeout(levelTimer);
    levelTimer = 0;
    cancelListenPrepare();
  };
}

/** Glem alt som hørte til ÉN fil. */
export function resetSound(): void {
  stopListen();
  resetChannelCheck();
  podcastAudio.value = DEFAULT_PODCAST_AUDIO;
  autoLevel.value = DEFAULT_LEVEL.autoLevel;
  trimDb.value = DEFAULT_LEVEL.trimDb;
  gainDb.value = DEFAULT_LEVEL.gainDb;
  levelPlan.value = null;
  levelMeasuring.value = false;
  levelBusy.value = false;
  chainPct.value = null;
  window.clearTimeout(planRetry);
  planRetry = 0;
  window.clearTimeout(levelTimer);
  levelTimer = 0;
  planFor = "";
  planRun = null;
  taleSaid.value = null;
  analyzingSound.value = false;
  listenSide.value = "after";
  listenError.value = false;
  listenStopped.value = false;
  listenUnderruns.value = 0;
  cancelListenPrepare();
  readyPlans.clear();
  pendingPlans.clear();
  analysisFor = "";
  analysis = null;
}
