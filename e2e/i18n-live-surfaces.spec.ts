import { test, expect } from "@playwright/test";
import {
  boot,
  BOOT_FIXTURES,
  SETTLED_SETTINGS,
  storedSettings,
} from "./harness";

// `e2e/i18n-live-surfaces.spec.ts`, re-pekt på det nye skallet.
//
// ## Feilen den gamle utgaven vokter finnes ikke her — påstanden gjør det
//
// Legacy oversetter ved å SKRIVE I DOM-EN: `applyTranslations()` går gjennom
// dokumentet og setter `textContent` fra katalogen, og nullstilte dermed ~18
// LIVE-malte flater til markup-standardene sine ved hvert språkbytte (sidefeltet
// glemte den frakoblede mikseren, oppdateringskortet glemte beta-kanalen …).
// Fiksen der er `onLocaleApplied`: modulene maler på nytt ETTER passet.
//
// I `app/` er språket et SIGNAL, så mekanismen som ødela flatene ikke finnes å
// gjøre feil — men PÅSTANDEN er den samme og fortsatt verdt å pinne: en
// live-malt flate skal stå med sin egen tilstand, i det nye språket, etter et
// bytte midt i en økt. Så tittelen er byte-identisk, og flatene er de tre
// tilsvarende i det nye skallet:
//
//   • sidefeltets statuslinje  (samme flate, samme påstand)
//   • en live-malt feiltilstand med et ENHETSNAVN i seg — «Finner ikke
//     Behringer X32», kilde-kortets utgave av hero-warn-detaljen
//   • en innstillings-malt linje — kvalitetskortets svar (oppdateringskanalen,
//     legacy-versjonens tredje flate, er Avansert)
//
// D2: alle tre står i kontrollrommet på OPPTAK. Språket byttes der det bor —
// under Innstillinger — og det er nettopp derfor byttet krysser en skjerm.

test.describe("language switch keeps live-painted state", () => {
  test("sidebar status, hero warn detail and update-channel line survive no → en", async ({
    page,
  }) => {
    await boot(page, {
      fixtures: BOOT_FIXTURES, // list_audio_devices: [] → the saved device is gone
      settings: {
        ...SETTLED_SETTINGS,
        language: "no",
        deviceId: "dev-that-left",
        deviceName: "Behringer X32",
      },
      goto: "record",
    });

    // Den LEVENDE tilstanden står på skjermen på norsk: kortet navngir enheten
    // som er borte, og sidefeltet sier at lyden ikke er koblet til.
    await expect(page.getByTestId("record-source-missing-title")).toHaveText(
      "Finner ikke Behringer X32",
    );
    await expect(page.getByTestId("status-text")).toHaveText(
      "Lyden er ikke koblet til",
    );
    await expect(page.getByTestId("nav-recordings")).toHaveAttribute(
      "aria-label",
      "Opptak",
    );

    // Bytt språk i tannhjulet — det eneste stedet som eier språkvalget.
    await page.getByTestId("nav-settings").click();
    await page.getByTestId("gear-language-en").click();
    await page.getByTestId("gear-close").click();

    // 1. En innstillings-malt flate er malt om PÅ ENGELSK — ikke stående på
    //    norsk, og ikke nullstilt til noe generisk.
    await expect(page.getByTestId("nav-recordings")).toHaveAttribute(
      "aria-label",
      "Recordings",
    );

    // 2. Sidefeltet beholdt sin live-tilstand, i det nye språket.
    await expect(page.getByTestId("status-text")).toHaveText(
      "Sound isn't connected",
    );

    // 3. Feiltilstanden beholdt ENHETSNAVNET sitt gjennom byttet. Det er den
    //    delen legacy mistet: teksten oversettes, navnet er data.
    await expect(page.getByTestId("record-source-missing-title")).toHaveText(
      "Can’t find Behringer X32",
    );

    // Og valget er lagret, ikke bare vist.
    await expect
      .poll(async () => (await storedSettings(page)).language)
      .toBe("en");
  });
});

// ── Varsel-bryterne (notifyStart/notifyStop) ─────────────────────────────────
//
// Owner decision 2026-08: the pair is WIRED — the backend now reads the two
// keys in the scheduler's notify path. Renderer-halvdelen assertes her: valget
// persisterer og overlever at man forlater skjermen, så det bakenden leser er
// det operatøren valgte.
//
// P1a folder de to nøklene til ÉN bryter. Ingen frivillig har et forhold til
// forskjellen på «varsle når det starter» og «varsle når det stopper» — enten
// sier maskinen fra om opptaket, eller så gjør den ikke det. Påstanden er den
// samme: begge nøklene skrives, og begge kommer tilbake.

test.describe("notify toggles persist", () => {
  test("notifyStart/notifyStop flip off, say so, persist and survive a round trip", async ({
    page,
  }) => {
    await boot(page, {
      fixtures: BOOT_FIXTURES,
      settings: SETTLED_SETTINGS, // both toggles default ON
      // Varslene bor i ukestripas «Varsel»-flis siden E5; det gamle ankeret
      // `settings:notify` åpner stripa.
      goto: "settings:notify",
    });

    // Flisa åpner Varsel-panelet; bryteren står øverst i det.
    await page.getByTestId("strip-tile-notify").click();
    const toggle = page.getByTestId("strip-notify-switch");
    await expect(toggle).toHaveAttribute("aria-checked", "true");

    await toggle.click();
    await expect(toggle).toHaveAttribute("aria-checked", "false");

    // Persistert på lagringslaget — en «bryteren er av»-assertion alene ville
    // også passert for en ren UI-vipp som aldri skrev noe.
    await expect
      .poll(async () => {
        const s = await storedSettings(page);
        return [s.notifyStart, s.notifyStop];
      })
      .toEqual([false, false]);

    // Forlat siden og kom tilbake — kontrollen rives ut av treet og kobles på
    // nytt fra innstillingene.
    await page.getByTestId("nav-recordings").click();
    await expect(page.getByTestId("strip-tiles")).toHaveCount(0);
    await page.getByTestId("nav-record").click();
    await page.getByTestId("record-next-plan").click();

    await expect(page.getByTestId("strip-tile-notify")).toHaveAttribute(
      "data-on",
      "false",
    );
    await page.getByTestId("strip-tile-notify").click();
    await expect(page.getByTestId("strip-notify-switch")).toHaveAttribute(
      "aria-checked",
      "false",
    );
  });
});

// ── Motorens KODER blir katalogens setninger (F2-I18N-R2) ────────────────────
//
// Runden tok norsk prosa ut av Rust og satte stabile koder i stedet. De to
// flatene under er de eneste NYE oppslagene som ble laget, og de er begge
// «bakenden svarer med en kode, katalogen svarer med setningen»:
//
//   • `wake_capabilities` → `app.setup.advanced.wakeIssue|wakeAdvice`
//   • `run_preflight`     → `status.preflightCode` (med `{gb}` interpolert)
//
// Begge testes med et SPRÅKBYTTE MIDT I, og det er ikke pynt: dette er filas
// egen påstand, og for forhåndssjekken er det dessuten fiksen fra sammen-
// flettingen med F2-W9 — den oversatte ved MOTTAK, som fryser språket funnet
// hadde da det kom inn.

test.describe("engine codes render as catalogue sentences", () => {
  test("wake_capabilities' codes become the platform's limits and advice, in both languages", async ({
    page,
  }) => {
    await boot(page, {
      fixtures: {
        ...BOOT_FIXTURES,
        wake_failure_history: [],
        // A Windows machine: two limits, four recommendations. Codes, not
        // sentences — a sentence here would pass this test while proving
        // nothing about the lookup.
        wake_capabilities: {
          platform: "win",
          canWakeFromSleep: true,
          canWakeFromOff: false,
          needsAdmin: false,
          knownIssues: ["winTimerDiesWithApp", "winS5NeedsBios"],
          recommendations: [
            "winKeepAppRunning",
            "winSleepNotShutdown",
            "winStayPluggedIn",
            "winCheckBios",
          ],
        },
      },
      settings: { ...SETTLED_SETTINGS, language: "no" },
      goto: "plan",
    });

    // Vekkenotatene bor bak «Råd (n)» i Vekk-panelet.
    await page.getByTestId("strip-tile-wake").click();
    await page.getByTestId("strip-wake-advice").locator("summary").click();
    const notes = page.getByTestId("strip-wake-notes");
    await expect(notes).toBeVisible();
    await expect(notes.locator("li")).toHaveCount(6);
    // Katalogens norske setning — ikke motorens engelske reserve, som aldri
    // krysser IPC-en i det hele tatt.
    await expect(notes).toContainText("forsvinner den");
    await expect(notes).toContainText("oppstartsinnstillinger (BIOS)");
    await expect(notes).toContainText("ligger i systemfeltet");
    // MUTASJONSPRØVEN: bytt `tDyn(…wakeIssue, code)` mot `code`, og denne blir
    // rød — rå-koder på skjermen er nøyaktig det oppslaget finnes for å unngå.
    await expect(notes).not.toContainText("winS5NeedsBios");

    // Språket byttes der det bor: Innstillinger.
    await page.getByTestId("nav-settings").click();
    await page.getByTestId("gear-language-en").click();
    await page.getByTestId("gear-close").click();
    // Plan er ikke lenger en fane: gå via dyplenken (E2: record + stripe).
    await page.evaluate(() => window.showPage("plan"));
    await page.getByTestId("strip-tile-wake").click();
    await page.getByTestId("strip-wake-advice").locator("summary").click();

    await expect(notes).toContainText("it disappears");
    await expect(notes).toContainText("startup settings (BIOS)");
    await expect(notes).toContainText("sits in the system tray");
    await expect(notes).not.toContainText("forsvinner den");
  });

  test("a coded preflight finding interpolates its number and follows a language switch", async ({
    page,
  }) => {
    await boot(page, {
      fixtures: {
        ...BOOT_FIXTURES,
        media_permissions: { microphone: "authorized", camera: "authorized" },
        ffmpeg_health: { available: true, version: "7.1", path: "/x/ffmpeg" },
        // ⚠️ `run_preflight` svarer med `Vec<PreflightFinding>` DIREKTE.
        // `message` er motorens ENGELSKE reserve, og den skal IKKE vises for en
        // kode katalogen kjenner — det er halve poenget med runden.
        run_preflight: [
          {
            severity: "error",
            category: "disk",
            code: "diskLow",
            message:
              "Only 0.4 GB free on the save disk — perhaps not enough for a whole recording.",
            params: { gb: "0.4" },
          },
        ],
      },
      settings: {
        ...SETTLED_SETTINGS,
        language: "no",
        deviceId: "dev-1",
        deviceName: "Behringer X32",
      },
      goto: "record",
    });

    const banner = page.getByTestId("banner-preflight");
    await expect(banner).toBeVisible();
    await expect(banner).toContainText("Bare 0.4 GB ledig på lagringsdisken");
    // Reserven er ikke det som vises. MUTASJONSPRØVEN: la `preflightText`
    // returnere `f.message` uansett, og denne linja blir rød.
    await expect(banner).not.toContainText("Only 0.4 GB free");

    // …og oppslaget skjer ved RENDER, så et språkbytte etterpå virker. F2-W9
    // oversatte ved mottak; da hadde denne stått igjen på norsk.
    await page.getByTestId("nav-settings").click();
    await page.getByTestId("gear-language-en").click();
    await page.getByTestId("gear-close").click();
    await page.getByTestId("nav-record").click();

    await expect(page.getByTestId("banner-preflight")).toContainText(
      "Only 0.4 GB free on the save disk",
    );
  });

  // Gapet fra review av #303: planleggeren sjekket spesialopptakets egen
  // lydenhet og navnga den i OS-varselet, men raden på OPPTAK sa «Lydenheten som
  // er valgt i innstillingene …» om en enhet ingen hadde valgt der. Funnet
  // bærer nå en egen kode med navnet i `params.device`.
  //
  // To tester og ikke én: `boot()` legger til et init-skript per kall, og en
  // andre `boot()` på samme side ville latt det første kjøre med.
  const missingDevice = (code: string, params: Record<string, string>) => ({
    severity: "error",
    category: "device",
    code,
    // Motorens engelske reserve — skal IKKE vises for en kode katalogen kjenner.
    message: "English reserve",
    params,
  });
  const bootWithFinding = (
    page: Parameters<typeof boot>[0],
    finding: ReturnType<typeof missingDevice>,
  ) =>
    boot(page, {
      fixtures: {
        ...BOOT_FIXTURES,
        media_permissions: { microphone: "authorized", camera: "authorized" },
        ffmpeg_health: { available: true, version: "7.1", path: "/x/ffmpeg" },
        // ⚠️ `run_preflight` svarer med `Vec<PreflightFinding>` DIREKTE.
        run_preflight: [finding],
      },
      settings: { ...SETTLED_SETTINGS, language: "no" },
      goto: "record",
    });

  test("the missing device finding is translated on its code", async ({
    page,
  }) => {
    await bootWithFinding(page, missingDevice("deviceMissing", {}));
    const banner = page.getByTestId("banner-preflight");
    await expect(banner).toBeVisible();
    await expect(banner).toContainText(
      "Lydkilden som er valgt i innstillingene er ikke tilkoblet.",
    );
    await expect(banner).not.toContainText("English reserve");
  });
});
