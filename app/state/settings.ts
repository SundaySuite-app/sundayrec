/**
 * Innstillingene som signal — `app/`s ene kopi av sannheten.
 *
 * ## Hvorfor signaler og ikke en butikk med abonnenter
 *
 * Legacy-skallet har `state.ts`: en mutabel `settings`-variabel og en debounced
 * lagring. Hver flate leser variabelen når den tegnes, og ingenting sier fra
 * når den endres — derfor finnes `applyXSettingsToUI()`, `loadSettings()` på
 * `window`, og `resyncBoundSettings()`, som alle er navn på det samme
 * problemet: to steder som hver for seg tror de vet hva verdien er.
 *
 * Et signal på modulnivå er den nærmeste 1:1-porten av den variabelen som
 * finnes — samme ene forekomst, samme «importer og les» — men lesningen er
 * SPORET. En komponent som leser `settings.value` rendres på nytt når den
 * endres, uten at noen kaller den, og uten at noen kan glemme å kalle den.
 *
 * At det bor på modulnivå (og ikke i en context) er også med vilje: mye av
 * appen lever UTENFOR rendertreet — VU-målerens rAF-løkke, opptaks-events,
 * pre-roll-forliket. De kan lese `settings.peek()` eller sette opp en `effect()`
 * uten å måtte være en komponent, og uten at vi må bygge en bro mellom «inne i
 * React-treet» og «utenfor».
 *
 * ## Aldri stille defaults
 *
 * `api-shim`s `getSettings` svarer med SETTINGS_DEFAULTS hvis `settings_get`
 * feiler, fordi UI-et må rendre noe. Det gjør at en ødelagt innstillingsbase
 * ser NØYAKTIG ut som en fabrikkny app — og en frivillig som «mistet alle
 * innstillingene» har ingen måte å vite at det var en lesefeil. Derfor spør vi
 * IPC-feilringen etterpå: registrerte shimmen en `settings_get`-feil, er
 * `hydrateError` satt, og S1b viser det som et banner.
 *
 * ## Og aldri skriv over det vi ikke fikk lest
 *
 * Mens `hydrateError` er satt er innstillingene SKRIVEBESKYTTET:
 * `saveSettingsDebounced` svarer `false` uten å skrive, og `write()` nekter
 * det som alt ventet. Lagringen sender de ENDREDE feltene, og etter en feilet
 * lesning er «endret» målt mot standardverdier — en skriving her ville lagt
 * standardverdiene over ukeplan, spesialopptak, enhet og kirkenavn i basen.
 * Veien ut er «Prøv igjen» i banneret, som kjører `hydrateSettings` på nytt.
 */

import { signal } from "@preact/signals";
import { errorCode } from "@lib/error-code-core";
import { SETTINGS_DEFAULTS } from "@lib/settings-defaults";
import { SAVE_COALESCE_MS } from "@lib/ui/bind-setting-core";

import {
  IDLE_SAVE_TIMER,
  planFlush,
  planSave,
  patchFor,
  type SaveTimerState,
} from "./settings-save-core";

/**
 * Den genererte ts-rs-typen, nådd gjennom den ene aliasen `app/` har lov til å
 * bruke. `SETTINGS_DEFAULTS` er annotert `: Settings`, så dette ER den typen —
 * og et felt lagt til (eller fjernet) i Rust-strukturen slår ut som en
 * kompileringsfeil her, akkurat som i legacy-skallet.
 */
export type Settings = typeof SETTINGS_DEFAULTS;

/** Innstillingene som gjelder nå. Skriv aldri direkte — bruk `patchSettings`. */
export const settings = signal<Settings>({ ...SETTINGS_DEFAULTS });

/**
 * Det vi tror basen holder: svaret fra siste vellykkede lesing, med hver
 * vellykket skriving lagt oppå. Lagringen sender bare feltene som skiller seg
 * fra denne — Rust fletter dem over det som faktisk er lagret, så en utdatert
 * kopi her aldri kan skrive gamle verdier over felt den ikke har rørt.
 */
let baseline: Settings = { ...SETTINGS_DEFAULTS };

/** Har vi lest fra basen ennå? Falsk betyr «dette er defaults, ikke svaret». */
const hydrated = signal(false);

/**
 * `hydrated` for lesere utenfor denne fila. Første-gang-hintene (`pages/record/
 * first-run-hint.ts`) venter på den: før lesingen er `onboardingDone` den
 * ferdige standardverdien `false`, og en kirke som er ferdig oppsatt ville fått
 * hintene blinket opp i første frame.
 */
export const settingsHydrated = hydrated;

/**
 * Hvorfor lesningen mislyktes, som en katalognøkkel UNDER `error.` — ellers
 * `null`.
 *
 * En nøkkel og ikke en ferdig streng, så banneret oversettes med språket som
 * gjelder når det vises. Og et SUFFIKS og ikke en hel nøkkel, fordi flaten da
 * skriver `tDyn("error", hydrateError.value)`: prefikset er en literal som
 * `check-i18n-keys.mjs` slår opp og krever finnes i både no.json og en.json.
 * En variabel med hele nøkkelen i ville vært usynlig for gaten.
 */
export type HydrateErrorKey = "settingsLoadFailed";
export const hydrateError = signal<HydrateErrorKey | null>(null);

/**
 * Den nyeste registrerte `settings_get`-feilen, eller `undefined`.
 *
 * Feilringen tømmes aldri: en feil blir liggende der etter at en senere lesing
 * lyktes. Derfor sammenlignes den nyeste FØR og ETTER lesingen. Å spørre «finnes
 * det en feil?» gjorde at «Prøv igjen» aldri kunne lykkes før appen ble startet
 * på nytt, og innstillingene sto skrivebeskyttet så lenge.
 */
function newestReadFailure(): unknown {
  const failures = window.api?.getRecentIpcFailures?.() ?? [];
  return failures.find((f) => f.cmd === "settings_get");
}

/**
 * Les innstillingene fra basen.
 *
 * Går gjennom `window.api` som alt annet, så fikstursømmen (`e2e/harness.ts`
 * seeder en falsk sqlite-rad) virker her uten at noe i appen vet om den.
 */
export async function hydrateSettings(): Promise<void> {
  try {
    const failureBefore = newestReadFailure();
    const loaded = await window.api.getSettings();
    settings.value = loaded;
    baseline = { ...loaded };
    // Shimmen svarte kanskje med defaults ETTER en feilet lesning — den
    // kaster ikke, den logger og faller tilbake. Feilringen er det eneste
    // stedet forskjellen finnes.
    hydrateError.value =
      newestReadFailure() !== failureBefore ? "settingsLoadFailed" : null;
  } catch (err) {
    console.warn("[settings] hydrate failed", err);
    settings.value = { ...SETTINGS_DEFAULTS };
    baseline = { ...SETTINGS_DEFAULTS };
    hydrateError.value = "settingsLoadFailed";
  } finally {
    hydrated.value = true;
  }
}

/**
 * La OS-et få rett om innloggingselementet.
 *
 * `launchAtLogin` er den ene innstillingen der basen kan ta feil: elementet
 * kan fjernes for hånd i Systeminnstillinger, og en ominstallasjon eller en
 * migrering kan miste det. Da lover en avkrysning at det planlagte opptaket
 * overlever en omstart, og det gjør det ikke — en løgn som oppdages en søndag.
 *
 * `get_launch_at_login` spør OS-et. Er svaret et annet enn det lagrede, vinner
 * OS-et og verdien rettes i minnet; ingen skrivning her, den neste ekte
 * lagringen bærer den med seg (samme regel som `syncAutostartFromOs` i
 * legacy-skallet). En probe vi ikke fikk kjørt er ikke bevis i noen retning,
 * så en feil lar det lagrede stå.
 */
export async function syncLaunchAtLoginFromOs(): Promise<void> {
  try {
    const real = await window.api.getLaunchAtLogin?.();
    if (typeof real !== "boolean") return;
    if (real !== settings.peek().launchAtLogin) {
      console.info(
        "[settings] launch-at-login var ikke som lagret — OS-et vinner:",
        real,
      );
      patchSettings({ launchAtLogin: real });
    }
  } catch {
    /* OS-et kunne ikke spørres — la det lagrede stå */
  }
}

/**
 * Skriv inn en delmengde. Erstatter objektet i stedet for å mutere det —
 * signalet varsler på identitet, og en mutasjon ville vært usynlig.
 */
export function patchSettings(patch: Partial<Settings>): void {
  settings.value = { ...settings.value, ...patch };
}

// ── Lagring ─────────────────────────────────────────────────────────────────
//
// Beslutningene bor i `settings-save-core.ts` og er tabelltestet; dette er
// timeren og IPC-en rundt dem. Én delt promise per byge: den som ba om
// lagringen får vite om skrivningen faktisk landet, og «Lagret ✓» kan aldri
// vises for noe som ikke ble lagret.
//
// Bygene står i KØ. Når en byges skriving er sendt, tas promisen ut av
// «ventende» — en endring som kommer mens IPC-en er i lufta starter en NY
// byge med sitt eget løfte, i stedet for å låne kvitteringen til skrivningen
// som alt er på vei (da fikk den andre endringen «Lagret ✓» for den første).
// Skrivningene kjører én og én, så den andre ser basen slik den første lot den.

let timer: SaveTimerState = IDLE_SAVE_TIMER;
let handle: ReturnType<typeof setTimeout> | null = null;
let pending: Promise<boolean> | null = null;
let settle: ((ok: boolean) => void) | null = null;
/** Halen av skrivekøa: løst når siste sendte skriving er ferdig. */
let tail: Promise<unknown> = Promise.resolve();
/** Koden bakenden avviste SIST skrivning med — `""` etter en som landet. */
let lastFailureCode = "";

async function write(): Promise<boolean> {
  // Aldri skriv mens lesingen står som feilet: det vi har i minnet er
  // standardverdier, ikke det som ligger i basen, og en skriving ville lagt
  // standardverdiene over ukeplanen, mappa og kirkenavnet. (Tilsvarende vakt
  // i `saveSettingsDebounced`; denne tar det som alt venter i byga.)
  if (hydrateError.peek()) {
    lastFailureCode = "";
    return false;
  }
  // Bare det som er endret siden basen sist svarte. Ingenting endret = ingenting
  // å skrive, og da er «lagret» sant.
  const sent = patchFor(settings.value, baseline);
  if (Object.keys(sent).length === 0) {
    lastFailureCode = "";
    return true;
  }
  try {
    const ok = !!(await window.api.saveSettings(sent));
    lastFailureCode = "";
    if (ok) baseline = { ...baseline, ...sent };
    return ok;
  } catch (err) {
    // Et avvist `settings_save` reiser hele veien (R3-B). `false` her er det
    // `useSetting` reverterer på — verdien i UI skal ikke bli stående som om
    // den ble lagret.
    console.warn("[settings] save failed", err);
    lastFailureCode = errorCode(err);
    return false;
  }
}

/**
 * Hvorfor den siste lagringen ble avvist, som bakendens stabile kode
 * (`save_folder_too_broad` …) — `""` når den landet, eller når feilen ikke
 * bar noen kode.
 *
 * `saveSettingsDebounced` svarer bare `true`/`false`, og det er riktig for
 * nesten alle: «Kunne ikke lagre innstillingen» er hele sannheten når basen er
 * låst. Men opptaksmappa avvises av en REGEL (`vet_new_save_folder` i
 * `src-tauri/src/commands/recordings_open.rs`), og da må den frivillige få vite
 * hvilken — ellers velger hen den samme mappa igjen. Lest synkront rett etter
 * at promisen er løst; ingen ny skrivning kan lande imellom, for den trenger
 * en hel IPC-runde.
 */
export function lastSaveFailureCode(): string {
  return lastFailureCode;
}

function resolvePending(ok: boolean): void {
  const done = settle;
  settle = null;
  pending = null;
  done?.(ok);
}

/**
 * Send byga som venter: ta promisen ut av «ventende» NÅ, og la den løses av
 * akkurat denne skrivningen, bak de som alt er i køen.
 */
function dispatchWave(): void {
  const done = settle;
  settle = null;
  pending = null;
  const run = tail.then(write);
  tail = run;
  void run.then((ok) => done?.(ok));
}

/**
 * Lagre, etterslepende. Returnerer en promise som løses når skrivningen
 * FAKTISK landet — flere kall i samme byge deler den ene promisen og det ene
 * svaret.
 */
export function saveSettingsDebounced(
  delayMs: number = SAVE_COALESCE_MS,
): Promise<boolean> {
  // Se `write()`: en feilet hydrering er skrivebeskyttet modus. `false` er det
  // `useSetting` reverterer på, så verdien i UI blir ikke stående som lagret.
  if (hydrateError.peek()) return Promise.resolve(false);
  if (!pending) {
    pending = new Promise<boolean>((resolve) => {
      settle = resolve;
    });
  }
  const plan = planSave(timer, Date.now(), delayMs);
  timer = plan.next;
  if (handle) clearTimeout(handle);
  handle = setTimeout(() => {
    handle = null;
    timer = IDLE_SAVE_TIMER;
    dispatchWave();
  }, delayMs);
  return pending;
}

/**
 * Skriv nå hvis noe venter, og vent til alt som er sendt har landet. Før
 * navigasjon, før avslutning.
 */
export async function flushSavePending(): Promise<void> {
  const plan = planFlush(timer);
  timer = plan.next;
  if (plan.action === "send") {
    if (handle) clearTimeout(handle);
    handle = null;
    dispatchWave();
  }
  await tail;
}

/**
 * Glem all ventende lagring uten å skrive. Finnes for tester og for
 * teardown — ALDRI for en vanlig navigasjon, der `flushSavePending` er svaret.
 */
export function cancelSavePending(): void {
  if (handle) clearTimeout(handle);
  handle = null;
  timer = IDLE_SAVE_TIMER;
  resolvePending(false);
}
