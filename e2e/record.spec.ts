import { test, expect, type Page } from "@playwright/test";

import {
  boot,
  BOOT_FIXTURES,
  fn,
  recordingRow,
  SETTLED_SETTINGS,
  storedSettings,
  type Fixtures,
} from "./harness";
import { emit, emitEvent, spyEvents } from "./events";
import {
  cameraCalls,
  cameraFormat,
  cameraFormatUpdate,
  cameraFixtures,
  pushColorFrame,
  tileColor,
  tileStates,
  trackTiles,
} from "./camera-feed";

// OPPTAK — jobb nr. 1, sett utenfra.
//
// Det som bare kan bevises i en ekte nettleser: at Start FAKTISK ikke kaller
// noe når ingen kilde er valgt, at nødutgangen skriver en ekte enhets-id, at
// overlegget kommer opp av et event fra motoren og ikke av en lokal gjetning,
// og at bekreftelsen har «Fortsett å ta opp» som primærvalg.
//
// Tabellen bak tilstandene er node-testet (`app/pages/record/record-core.ts`).
// Det denne legger til er SKJØTEN: at regelen faktisk står mellom fingeren og
// `start_recording`.

function device(over: Record<string, unknown> = {}): Record<string, unknown> {
  return {
    id: "x32",
    name: "Behringer X32",
    backend: "coreaudio",
    inputChannels: 2,
    sampleRates: [48000],
    isDefault: false,
    ...over,
  };
}

const BUILT_IN = device({
  id: "builtin",
  name: "MacBook Pro Microphone",
  isDefault: true,
});

/**
 * The start/stop spies. `start_recording` also keeps what it was SENT: the
 * page must hand Rust a name, a cap and the video toggle — never a path
 * (security finding E1; Rust plans where the file goes).
 *
 * `plan_recording_opts` is spied only so a regression that calls it shows up
 * in the counts — the command is deleted. The start used to ask it for the
 * full opts and send them straight back, which is how a renderer string
 * became the recording's output path.
 */
const CALL_SPIES: Fixtures = {
  plan_recording_opts: fn(`() => {
    (window.__E2E_CALLS__ ||= {}).plan_recording_opts =
      ((window.__E2E_CALLS__.plan_recording_opts || 0) + 1);
    return { planned: true };
  }`),
  start_recording: fn(`(args) => {
    (window.__E2E_CALLS__ ||= {}).start_recording =
      ((window.__E2E_CALLS__.start_recording || 0) + 1);
    (window.__E2E_START_ARGS__ ||= []).push(args);
    return null;
  }`),
  stop_recording: fn(`() => {
    (window.__E2E_CALLS__ ||= {}).stop_recording =
      ((window.__E2E_CALLS__.stop_recording || 0) + 1);
    return true;
  }`),
};

// ⚠️ INGEN kamera-fixtur her, og det er målt: `list_video_devices: []` sto på
// denne linja og styrte ingenting. Skallet kaller aldri den kommandoen —
// kameralista går via shimmens `listVideoDevices` → `invoke("list_devices")` —
// så nøkkelen var en stubb som lot som den sa «ingen kameraer».
//
// Den ble heller ikke byttet mot `list_devices`, for på disse testene ville
// DEN også vært inert: `loadVideoDevices()` har én kaller (`CameraCard`), og
// den er gated på `videoEnabled === true`. Ingen test her setter det flagget,
// så ingenting enumererer kameraer i det hele tatt. Målt med en engangs-probe:
// med `videoEnabled` usatt ble `list_devices` ALDRI kalt; med den satt ble den
// kalt én gang. Kamera-blokken lenger nede setter flagget, og DEN har sin
// `list_devices` i `CAMERA_FIXTURES`.
const FIXTURES: Fixtures = {
  ...BOOT_FIXTURES,
  ...CALL_SPIES,
  list_audio_devices: [device(), BUILT_IN],
};

const CHOSEN = {
  ...SETTLED_SETTINGS,
  deviceId: "x32",
  deviceName: "Behringer X32",
};

async function calls(page: Page): Promise<Record<string, number>> {
  return page.evaluate(
    () => ((window as any).__E2E_CALLS__ ?? {}) as Record<string, number>,
  );
}

/** Fristen stopplinja viser, som epoch-ms (`data-stop-ms`). */
async function stopMs(page: Page): Promise<number> {
  const raw = await page
    .getByTestId("overlay-autostop")
    .getAttribute("data-stop-ms");
  return Number(raw);
}

/** What each `start_recording` call was sent, in order. */
async function startArgs(page: Page): Promise<unknown[]> {
  return page.evaluate(
    () => ((window as any).__E2E_START_ARGS__ ?? []) as unknown[],
  );
}

/** One start, and only the one command: the plan is Rust's now. */
const STARTED_ONCE = { start_recording: 1 };

test.describe("opptak — de tre kilde-tilstandene", () => {
  test("ingen kilde valgt: Start er sperret MED en grunn, og kaller ingenting", async ({
    page,
  }) => {
    await boot(page, {
      fixtures: FIXTURES,
      settings: { ...SETTLED_SETTINGS, deviceId: null, deviceName: null },
      goto: "record",
    });

    await expect(page.getByTestId("record-no-source")).toBeVisible();

    const start = page.getByTestId("record-start");
    // `aria-disabled`, ALDRI `disabled`-attributtet: det ekte attributtet tar
    // knappen ut av tabrekkefølgen, og da kan en tastaturbruker ikke engang
    // komme fram til den for å HØRE hvorfor den er av.
    await expect(start).toHaveAttribute("aria-disabled", "true");
    await expect(start).not.toHaveAttribute("disabled", /.*/);
    await start.focus();
    await expect(start).toBeFocused();
    await expect(start).toHaveAttribute(
      "title",
      /Start er sperret til dere har valgt lydkilde/,
    );
    // Grunnen står på knappen (over), ikke som egen linje — og uten kilde
    // finnes ingen måler som ikke kan vise noe.
    await expect(page.getByTestId("record-why-blocked")).toHaveCount(0);
    await expect(page.getByTestId("record-vu")).toHaveCount(0);

    // MUTASJONSPRØVEN: fjern sperren i `sourceState` (`canStart: true` for
    // `no-source`) og denne linja blir rød. Klikket skal ikke nå motoren.
    // `force`, fordi Playwright REGNER `aria-disabled` som av og ellers ville
    // ventet på at knappen «blir klikkbar». En ekte mus har ingen slik regel —
    // den treffer knappen, og det er handleren som må stoppe klikket. Det er
    // nettopp det denne linja finnes for å bevise.
    await start.click({ force: true });
    await expect(page.getByTestId("recording-overlay")).toHaveCount(0);
    expect(await calls(page)).toEqual({});
  });

  test("mikseren er borte: Start er tillatt, og nødutgangen skriver en EKTE enhets-id", async ({
    page,
  }) => {
    await boot(page, {
      // Enheten er valgt, men bare den innebygde finnes nå.
      fixtures: { ...FIXTURES, list_audio_devices: [BUILT_IN] },
      settings: CHOSEN,
      goto: "record",
    });

    await expect(page.getByTestId("record-source-missing")).toBeVisible();
    await expect(page.getByTestId("record-source-missing-title")).toHaveText(
      "Finner ikke Behringer X32",
    );
    // Ærlig, ikke sperret: valget ER tatt, enheten er bare ikke der nå.
    await expect(page.getByTestId("record-start")).not.toHaveAttribute(
      "aria-disabled",
      "true",
    );
    await expect(page.getByTestId("record-can-start")).toContainText(
      "Du kan starte likevel",
    );

    // Nødutgangen: et EKSPLISITT sekundærvalg, som skriver en ekte id — aldri
    // `deviceId: null`, som ville gjort valget utatt igjen.
    await page.getByTestId("record-use-builtin").click();
    await expect
      .poll(async () => (await storedSettings(page)).deviceId)
      .toBe("builtin");
    expect((await storedSettings(page)).deviceName).toBe(
      "MacBook Pro Microphone",
    );
    await expect(page.getByTestId("record-change-source")).toBeVisible();
  });

  test("kilden er valgt og til stede: Start kaller start_recording én gang — uten sti", async ({
    page,
  }) => {
    await boot(page, { fixtures: FIXTURES, settings: CHOSEN, goto: "record" });

    await expect(page.getByTestId("record-source-value")).toHaveText(
      "Behringer X32",
    );
    await page.getByTestId("record-start").click();

    await expect.poll(() => calls(page)).toEqual(STARTED_ONCE);
    await expect(page.getByTestId("recording-overlay")).toBeVisible();
    // Sikkerhetsfunn E1: sida sender navn, maks lengde og video — aldri en
    // sti. Hvor fila havner, planlegger Rust selv fra den lagrede profilen.
    // Mutasjonsprøven: send `plan_recording_opts`-svaret videre igjen, og
    // både tellerne over og denne linja blir røde.
    expect(await startArgs(page)).toEqual([
      { request: { customName: null, maxMinutes: null, video: false } },
    ]);
  });
});

test.describe("«Lytter»-brikka", () => {
  test("står bare når BAKENDEN sier at forhåndsbufferen faktisk går", async ({
    page,
  }) => {
    // `preroll_start` svarer `false` når bakendens egen kopi av innstillingene
    // sier av, eller ingen enhet traff. En brikke som påsto noe annet ville
    // vært den samme løgnen atlaset fant i §2.6: «15 sekunder» på en skjerm der
    // ingenting blir bufret.
    await boot(page, {
      fixtures: { ...FIXTURES, preroll_start: false },
      settings: { ...CHOSEN, preRollSeconds: 15 },
      goto: "record",
    });
    await expect(page.getByTestId("record-vu")).toBeVisible();
    await expect(page.getByTestId("record-listening")).toHaveCount(0);

    await boot(page, {
      fixtures: { ...FIXTURES, preroll_start: true },
      settings: { ...CHOSEN, preRollSeconds: 15 },
      goto: "record",
    });
    await expect(page.getByTestId("record-listening")).toHaveText("Lytter");
  });
});

test.describe("opptaksoverlegget", () => {
  test("F1-M1: en stall som gjenkobler river IKKE overlegget ned", async ({
    page,
  }) => {
    // `stuck_recording` gikk på `recording://error` — den TERMINALE kanalen —
    // mens motoren i samme åndedrag drepte enkoderen og lot
    // gjenkoblingspolicyen respawne den. Skjermen trodde økta var over midt i
    // gudstjenesten, og `notify::wire_failure_sources` (som lytter KUN på det
    // eventet) sendte native-varsel og e-post om at opptaket hadde feilet —
    // mens det gikk videre. Nå er den en advarsel, og dette er flatebeviset:
    // overlegget står, og stripa sier hva som skjer.
    await spyEvents(page);
    await boot(page, { fixtures: FIXTURES, settings: CHOSEN, goto: "record" });
    await page.getByTestId("record-start").click();
    await expect(page.getByTestId("recording-overlay")).toBeVisible();

    await emit(page, "recording-warning", {
      code: "stuck_recording",
      message: "Ingen framgang på 60 s — kobler til på nytt",
    });

    // ÉN, ikke null: `toHaveCount(1)` og ikke `toBeVisible()`, fordi det som
    // gikk galt var at overlegget FORSVANT.
    await expect(page.getByTestId("recording-overlay")).toHaveCount(1);
    await expect(page.getByTestId("overlay-reconnect")).toBeVisible();
    // …og ingen feilstripe på opptakssiden bak overlegget.
    await expect(page.getByTestId("banner-recording-error")).toHaveCount(0);
  });

  test("måleren faller til bunn når nivåene slutter å komme under opptak", async ({
    page,
  }) => {
    // Lydkortet falt ut og motoren kobler til igjen: da sendes det ingen
    // nivåer, og en stolpe som ble stående så ut som lyd som ennå kom inn.
    await spyEvents(page);
    await boot(page, { fixtures: FIXTURES, settings: CHOSEN, goto: "record" });
    await page.getByTestId("record-start").click();
    await expect(page.getByTestId("recording-overlay")).toBeVisible();
    await emit(page, "recording-levels", {
      peak_db_left: -6,
      peak_db_right: -6,
    });
    const meter = page
      .getByTestId("recording-overlay")
      .locator("[data-feed]")
      .first();
    await expect(meter).toHaveAttribute("data-feed", "live");
    await expect(meter).toHaveAttribute("data-feed", "idle", { timeout: 4000 });
    const covers = await meter
      .locator("span > span > span")
      .evaluateAll((els) =>
        els
          .map((el) => (el as HTMLElement).style)
          .map((c) => c.width || c.height),
      );
    expect(covers.length).toBeGreaterThan(0);
    for (const c of covers) expect(c).toBe("100%");
  });

  test("gjenkobling og stillhet er TO varsler, ikke ett som sletter det andre", async ({
    page,
  }) => {
    // Legacy skrev begge inn i det samme `#rec-reconnect`-elementet, så den som
    // fyrte sist visket ut den andre: en enhet som falt ut og kom tilbake stille
    // viste bare én av de to tingene som var galt med opptaket.
    await spyEvents(page);
    await boot(page, { fixtures: FIXTURES, settings: CHOSEN, goto: "record" });
    await page.getByTestId("record-start").click();
    await expect(page.getByTestId("recording-overlay")).toBeVisible();

    await emit(page, "recording-reconnecting", null);
    await emit(page, "recording-silence", {
      code: "silence_detected",
      message: "Stillhet oppdaget i lydsignalet",
    });
    await expect(page.getByTestId("overlay-reconnect")).toContainText(
      "Lyden fra Behringer X32 forsvant",
    );
    await expect(page.getByTestId("overlay-silence")).toContainText(
      "Stillhet oppdaget",
    );

    // Lyden er tilbake: stillhetsvarselet går av seg selv (motoren fyrer ingen
    // «stillheten er over»), gjenkoblingen venter på sitt eget event.
    await emit(page, "recording-levels", {
      peak_db_left: -12,
      peak_db_right: -12,
    });
    await expect(page.getByTestId("overlay-silence")).toHaveCount(0);
    await expect(page.getByTestId("overlay-reconnect")).toBeVisible();

    await emit(page, "recording-reconnected", null);
    await expect(page.getByTestId("overlay-reconnect")).toHaveCount(0);
  });

  test("motorens egen tilstand løfter overlegget, uten at noen trykket Start", async ({
    page,
  }) => {
    await spyEvents(page);
    await boot(page, { fixtures: FIXTURES, settings: CHOSEN, goto: "record" });
    await expect(page.getByTestId("recording-overlay")).toHaveCount(0);

    // Planleggeren startet opptaket. Skjermen skal følge motoren — ellers står
    // brukeren med et opptak uten stoppknapp (rigg-hendelsen 2026-07-31).
    expect(
      await emit(page, "recording-overlay-stop", {
        state: "recording",
        reconnect_count: 0,
        scheduled_stop_ms: null,
      }),
    ).toBeGreaterThan(0);

    await expect(page.getByTestId("recording-overlay")).toBeVisible();
    await expect(page.getByTestId("overlay-timer")).toBeVisible();
    // Kildenavnet står ikke i overlegget lenger (detaljrunde 12-07): bare tid og stopp.
    await expect(page.getByTestId("overlay-device")).toHaveCount(0);
  });

  // «Hold» (E6) erstatter bekreftelsesdialogen: den røde knappen må holdes inne
  // i ett sekund. Vaktene (dobbelttrykk, øktas identitet) er node-testet i
  // `stop.test.ts`; det bare denne kan bevise er at ET EKTE trykk og en ekte
  // tast faktisk når `stop_recording` — og at et kort trykk ikke gjør det.

  /** Hold musa nede på «Hold»-knappen i `ms`, og slipp. */
  async function holdMouse(page: Page, ms: number): Promise<void> {
    const box = (await page.getByTestId("overlay-stop").boundingBox())!;
    await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
    await page.mouse.down();
    await page.waitForTimeout(ms);
    await page.mouse.up();
  }

  test("et kort trykk på «Hold» stopper ikke — ringen går tilbake", async ({
    page,
  }) => {
    await boot(page, { fixtures: FIXTURES, settings: CHOSEN, goto: "record" });
    await page.getByTestId("record-start").click();
    await expect(page.getByTestId("recording-overlay")).toBeVisible();
    // Ingen dialog finnes lenger: knappen er stoppen.
    await expect(page.getByTestId("overlay-stop")).toHaveAttribute(
      "aria-label",
      "Hold inne for å stoppe",
    );

    await holdMouse(page, 300);
    // Vent ut resten av sekundet: et kort trykk skal ikke bli til et stopp
    // etter at fingeren er løftet.
    await page.waitForTimeout(1200);
    expect((await calls(page)).stop_recording ?? 0).toBe(0);
    await expect(page.getByTestId("recording-overlay")).not.toHaveAttribute(
      "data-finalizing",
      "true",
    );
    await expect(page.getByTestId("overlay-stop")).not.toHaveAttribute(
      "data-holding",
      "true",
    );
  });

  test("å holde «Hold» i ett sekund stopper — én gang", async ({ page }) => {
    await boot(page, { fixtures: FIXTURES, settings: CHOSEN, goto: "record" });
    await page.getByTestId("record-start").click();
    await expect(page.getByTestId("recording-overlay")).toBeVisible();

    const box = (await page.getByTestId("overlay-stop").boundingBox())!;
    await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
    await page.mouse.down();
    await expect(page.getByTestId("overlay-stop")).toHaveAttribute(
      "data-holding",
      "true",
    );
    // Midt i holdet er ingenting stoppet ennå.
    await page.waitForTimeout(400);
    expect((await calls(page)).stop_recording ?? 0).toBe(0);
    await expect.poll(async () => (await calls(page)).stop_recording).toBe(1);
    await page.mouse.up();

    await expect(page.getByTestId("recording-overlay")).toHaveAttribute(
      "data-finalizing",
      "true",
    );
    await page.waitForTimeout(300);
    expect((await calls(page)).stop_recording).toBe(1);
  });

  test("å føre musa av knappen før sekundet er omme avbryter holdet", async ({
    page,
  }) => {
    await boot(page, { fixtures: FIXTURES, settings: CHOSEN, goto: "record" });
    await page.getByTestId("record-start").click();
    await expect(page.getByTestId("recording-overlay")).toBeVisible();

    const box = (await page.getByTestId("overlay-stop").boundingBox())!;
    await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
    await page.mouse.down();
    await page.waitForTimeout(300);
    await page.mouse.move(box.x - 200, box.y - 100);
    await page.waitForTimeout(1200);
    await page.mouse.up();
    expect((await calls(page)).stop_recording ?? 0).toBe(0);
  });

  test("tastatur: Mellomrom holdt i ett sekund stopper; sluppet tidlig avbryter", async ({
    page,
  }) => {
    await boot(page, { fixtures: FIXTURES, settings: CHOSEN, goto: "record" });
    await page.getByTestId("record-start").click();
    await expect(page.getByTestId("recording-overlay")).toBeVisible();
    // Knappen tar imot fokus: et opptak startet fra tastaturet stoppes derfra.
    await expect(page.getByTestId("overlay-stop")).toBeFocused();

    await page.keyboard.down("Enter");
    await page.waitForTimeout(300);
    await page.keyboard.up("Enter");
    await page.waitForTimeout(1200);
    expect((await calls(page)).stop_recording ?? 0).toBe(0);

    await page.keyboard.down("Space");
    await expect(page.getByTestId("overlay-stop")).toHaveAttribute(
      "data-holding",
      "true",
    );
    await expect.poll(async () => (await calls(page)).stop_recording).toBe(1);
    await page.keyboard.up("Space");
    await expect(page.getByTestId("recording-overlay")).toHaveAttribute(
      "data-finalizing",
      "true",
    );
  });

  test("skjermleser: et klikk uten pekertrykk spør først; Escape lar opptaket gå, «Stopp» stopper", async ({
    page,
  }) => {
    await boot(page, { fixtures: FIXTURES, settings: CHOSEN, goto: "record" });
    await page.getByTestId("record-start").click();
    await expect(page.getByTestId("recording-overlay")).toBeVisible();

    // VoiceOver/Narrator «klikker»: click-event med detail 0, uten pekertrykk.
    const assistiveClick = (): Promise<void> =>
      page.getByTestId("overlay-stop").evaluate((el) => {
        el.dispatchEvent(
          new MouseEvent("click", {
            bubbles: true,
            cancelable: true,
            detail: 0,
          }),
        );
      });
    await assistiveClick();
    await expect(page.locator("[data-dialog-button]").first()).toBeVisible();
    expect((await calls(page)).stop_recording ?? 0).toBe(0);
    // Fokus flyttes inn i dialogen etter maling; Escape = «Fortsett å ta opp».
    await expect(page.getByTestId("dialog").locator(":focus")).toHaveCount(1);
    await page.keyboard.press("Escape");
    await expect(page.locator("[data-dialog-button]")).toHaveCount(0);
    expect((await calls(page)).stop_recording ?? 0).toBe(0);
    await expect(page.getByTestId("recording-overlay")).not.toHaveAttribute(
      "data-finalizing",
      "true",
    );

    await assistiveClick();
    await page.locator('[data-dialog-button="cancel"]').click();
    await expect.poll(async () => (await calls(page)).stop_recording).toBe(1);
    // Dialogen er lukket, og skallet bak overlegget er fortsatt av.
    await expect(page.locator("#app")).toHaveAttribute("inert", "");
  });

  test("et vanlig museklikk (detail > 0) gjør ingenting: holdet er sikringen", async ({
    page,
  }) => {
    await boot(page, { fixtures: FIXTURES, settings: CHOSEN, goto: "record" });
    await page.getByTestId("record-start").click();
    await expect(page.getByTestId("recording-overlay")).toBeVisible();
    await page.getByTestId("overlay-stop").click();
    await page.waitForTimeout(300);
    await expect(page.locator("[data-dialog-button]")).toHaveCount(0);
    expect((await calls(page)).stop_recording ?? 0).toBe(0);
  });

  test("Tab går bare mellom knappene i overlegget; skallet bak er inert", async ({
    page,
  }) => {
    await spyEvents(page);
    await boot(page, { fixtures: FIXTURES, settings: CHOSEN, goto: "record" });
    await page.getByTestId("record-start").click();
    await expect(page.getByTestId("recording-overlay")).toBeVisible();
    await expect(page.locator("#app")).toHaveAttribute("inert", "");
    await expect(page.getByTestId("overlay-stop")).toBeFocused();

    for (let i = 0; i < 8; i++) {
      await page.keyboard.press("Tab");
      const inside = await page.evaluate(
        () =>
          !!document.activeElement?.closest(
            '[data-testid="recording-overlay"]',
          ),
      );
      expect(inside, `Tab ${i + 1} forlot overlegget`).toBe(true);
    }
    for (let i = 0; i < 4; i++) {
      await page.keyboard.press("Shift+Tab");
      const inside = await page.evaluate(
        () =>
          !!document.activeElement?.closest(
            '[data-testid="recording-overlay"]',
          ),
      );
      expect(inside, `Shift+Tab ${i + 1} forlot overlegget`).toBe(true);
    }

    // Opptaket er over: skallet er åpent igjen.
    await emit(page, "recording-finished", FINISHED);
    await expect(page.getByTestId("recording-overlay")).toHaveCount(0);
    await expect(page.locator("#app")).not.toHaveAttribute("inert", /.*/);
  });

  test("kvitteringen står som et kort når motoren melder at fila er ferdig", async ({
    page,
  }) => {
    await spyEvents(page);
    await boot(page, {
      fixtures: {
        ...FIXTURES,
        recordings_list: [
          recordingRow({
            file_path: "/Users/test/Opptak/2026-08-23.mp3",
            duration_ms: 3_734_000,
            byte_size: 112_000_000,
          }),
        ],
      },
      settings: { ...CHOSEN, saveFolder: "/Users/test/Opptak" },
      goto: "record",
    });
    await page.getByTestId("record-start").click();
    await expect(page.getByTestId("recording-overlay")).toBeVisible();

    await emit(page, "recording-finished", {
      path: "/Users/test/Opptak/2026-08-23.mp3",
      file_path: "/Users/test/Opptak/2026-08-23.mp3",
      has_video: false,
    });

    // Overlegget er nede, og kvitteringen er et KORT — ikke en toast som
    // forsvinner mens den som skulle lese den henter kaffe.
    await expect(page.getByTestId("recording-overlay")).toHaveCount(0);
    const done = page.getByTestId("record-done");
    await expect(done).toBeVisible();
    // F1-R4: kortet render nederst i `.page`, under hele kontrollrommet —
    // `toBeVisible()` alene sier ingenting om det faktisk ER i ruta (Playwright
    // kaller et element «visible» selv langt under bunnen av vinduet). Kortet
    // skal rulle til seg selv OG ta fokus, slik at både øyet og en
    // skjermleser/tastaturbruker finner kvitteringen uten å lete.
    await expect(done).toBeInViewport();
    await expect(done).toBeFocused();
    await expect(page.getByTestId("record-done-file")).toHaveText(
      "2026-08-23.mp3",
    );
    // Varighet, størrelse og mappe — lest fra historikkraden bakenden skrev,
    // ikke fra overleggets egen klokke.
    await expect(page.getByTestId("record-done-description")).toContainText(
      "1 t 02 min",
    );
    await expect(page.getByTestId("record-done-description")).toContainText(
      "112 MB",
    );
    await expect(page.getByTestId("record-done-description")).toContainText(
      "/Users/test/Opptak",
    );

    await page.getByTestId("record-done-ok").click();
    await expect(done).toHaveCount(0);
  });

  test("kvitteringens «Vis i Finder» handler på radens id fra hendelsen, ikke på en rad funnet via stien", async ({
    page,
  }) => {
    // MUTASJONSPRØVEN: la `finishedRowId` i `RecordPage.tsx` lete etter raden
    // på stien igjen (som `rowIdFor` gjorde), og denne blir rød — listen har en
    // ANNEN rad på samme sti, og Rust sa hvilken som er opptakets.
    await spyEvents(page);
    await boot(page, {
      fixtures: {
        ...FIXTURES,
        recordings_list: [
          recordingRow({
            id: "rec-liste",
            file_path: "/Users/test/Opptak/2026-08-23.mp3",
          }),
        ],
        recordings_reveal: fn(`(args) => {
          (window.__E2E_REVEALS__ ||= []).push(args);
          return true;
        }`),
      },
      settings: { ...CHOSEN, saveFolder: "/Users/test/Opptak" },
      goto: "record",
    });
    await emit(page, "recording-finished", {
      file_path: "/Users/test/Opptak/2026-08-23.mp3",
      has_video: false,
      recording_id: "rec-hendelse",
    });
    const reveal = page.getByTestId("record-done-reveal");
    await expect(reveal).not.toHaveAttribute("aria-disabled", "true");
    await reveal.click();
    await expect
      .poll(() => page.evaluate(() => (window as any).__E2E_REVEALS__))
      .toEqual([{ recordingId: "rec-hendelse" }]);
  });

  test("uten en rad er kvitteringens «Rediger» og «Vis i Finder» av, og sier hvorfor", async ({
    page,
  }) => {
    // Raden ble ikke skrevet: hendelsen har ingen id, og historikken har ingen
    // rad på stien. Knappene lukker seg ikke i stillhet — de er av, med grunn.
    await spyEvents(page);
    await boot(page, {
      fixtures: { ...FIXTURES, recordings_list: [] },
      settings: { ...CHOSEN, saveFolder: "/Users/test/Opptak" },
      goto: "record",
    });
    await emit(page, "recording-finished", {
      file_path: "/Users/test/Opptak/2026-08-23.mp3",
      has_video: false,
    });
    await expect(page.getByTestId("record-done")).toBeVisible();
    for (const id of ["record-done-edit", "record-done-reveal"]) {
      const button = page.getByTestId(id);
      await expect(button).toHaveAttribute("aria-disabled", "true");
      await expect(button).toHaveAttribute(
        "title",
        "Fant ikke fila på disken.",
      );
    }
    // «Ferdig» virker som før.
    await page.getByTestId("record-done-ok").click();
    await expect(page.getByTestId("record-done")).toHaveCount(0);
  });
});

test.describe("bannerne på opptakssiden", () => {
  test("et avbrutt opptak sier NÅR, med grunnen i klartekst", async ({
    page,
  }) => {
    await spyEvents(page);
    await boot(page, { fixtures: FIXTURES, settings: CHOSEN, goto: "record" });

    await emit(page, "recording-error", {
      code: "device_disconnected",
      error: "device_disconnected",
      message: "cpal: device went away",
    });

    const banner = page.getByTestId("banner-recording-error");
    await expect(banner).toBeVisible();
    await expect(banner).toHaveAttribute("data-tone", "bad");
    await expect(banner).toContainText("Opptaket ble avbrutt kl.");
    // Den LOKALISERTE grunnen, aldri motorens rå-kode.
    await expect(banner).toContainText("Lydkilden ble koblet fra under opptak");
    await expect(banner).not.toContainText("device_disconnected");

    await page.getByTestId("banner-recording-error-dismiss").click();
    await expect(banner).toHaveCount(0);
  });

  test("F1-M1: en UKJENT kode viser motorens egen setning i stedet for ingenting", async ({
    page,
  }) => {
    // Katalogen kan ikke kjenne en kode som ble skrevet i går. `errorUnknown`
    // er sann og sier ingenting — så motorens egen linje føyes til, samme
    // regel som `state/backend-warning.ts` bruker for `msg`. En sann setning
    // på feil språk er bedre enn en generisk på riktig.
    await spyEvents(page);
    await boot(page, { fixtures: FIXTURES, settings: CHOSEN, goto: "record" });

    await emit(page, "recording-error", {
      code: "codec_from_the_future",
      error: "codec_from_the_future",
      message: "avfoundation: kunne ikke åpne kameraet (-11800)",
    });

    const banner = page.getByTestId("banner-recording-error");
    await expect(banner).toBeVisible();
    await expect(banner).toContainText("Noe gikk galt under opptak");
    await expect(banner).toContainText(
      "avfoundation: kunne ikke åpne kameraet (-11800)",
    );
    // Koden selv er fortsatt ikke UI-tekst — det er MELDINGEN som vises.
    await expect(banner).not.toContainText("codec_from_the_future");
  });

  test("et opptak som aldri ble tatt sier hvilken dag — og hva man kan gjøre", async ({
    page,
  }) => {
    await spyEvents(page);
    await boot(page, { fixtures: FIXTURES, settings: CHOSEN, goto: "record" });

    expect(
      await emitEvent(page, "scheduler://missed", [
        { at: "2026-08-16T11:00:00", label: "Gudstjeneste" },
      ]),
    ).toBeGreaterThan(0);

    const banner = page.getByTestId("banner-missed");
    await expect(banner).toBeVisible();
    await expect(banner).toContainText("ble ikke tatt opp");
    await expect(banner).toContainText("august");

    await page.getByTestId("banner-missed-why").click();
    await expect(page.getByTestId("dialog")).toBeVisible();
    await expect(page.getByTestId("dialog-message")).toContainText(
      "vekker den selv ti minutter før",
    );
  });

  test("forhåndssjekken setter en avslått mikrofon FØRST, med bakendens egne ord", async ({
    page,
  }) => {
    await boot(page, {
      fixtures: {
        ...FIXTURES,
        // De to kommandoene legacy aldri kalte. En avslått mikrofon får
        // enhetsåpningen til å feile med en generisk feil — svaret fantes,
        // det nådde bare aldri en skjerm.
        media_permissions: { microphone: "denied", camera: "authorized" },
        ffmpeg_health: { available: true, version: "7.1", path: "/x/ffmpeg" },
        // ⚠️ `run_preflight` svarer med `Vec<PreflightFinding>` DIREKTE;
        // shimmen er den som pakker det i `{ findings }`.
        run_preflight: [
          {
            severity: "warn",
            category: "disk",
            message: "Det er lite plass igjen på disken.",
          },
        ],
      },
      settings: CHOSEN,
      goto: "record",
    });

    const banner = page.getByTestId("banner-preflight");
    await expect(banner).toBeVisible();
    // Tillatelsen OS-et nekter slår en nesten full disk, så den står først.
    await expect(banner).toContainText("Mikrofontilgang er avslått");
    await expect(banner).toContainText("Det er lite plass igjen på disken");
  });

  test("lite plass igjen sier hvor mye, og hvor man frigjør den", async ({
    page,
  }) => {
    await boot(page, {
      fixtures: {
        ...FIXTURES,
        // Opptakeren holder av 500 MB. Resten rekker til 35 minutter WAV pluss MP3-fila.
        get_disk_space: { freeBytes: 1_000_000_000, totalBytes: 500e9 },
      },
      settings: CHOSEN,
      goto: "record",
    });

    const banner = page.getByTestId("banner-low-disk");
    await expect(banner).toBeVisible();
    await expect(banner).toHaveAttribute("data-tone", "warn");
    await expect(banner).toContainText("Plass til 35 min");

    // F5: «Frigjør plass» fører til Lagringsmappe i Innstillinger.
    await page.getByTestId("banner-low-disk-free").click();
    await expect(page.getByTestId("main")).toHaveAttribute(
      "data-panel",
      "source-more",
    );
    await expect(page.getByTestId("setup-folder")).toBeVisible();
  });

  test("kvitteringen går foran lavt-disk-varselet, og «+N» åpner resten i gardinet", async ({
    page,
  }) => {
    await spyEvents(page);
    await boot(page, {
      fixtures: {
        ...FIXTURES,
        get_disk_space: { freeBytes: 200_000_000, totalBytes: 500e9 },
        recordings_list: [
          recordingRow({
            file_path: "/Users/test/Opptak/2026-08-23.mp3",
            duration_ms: 3_734_000,
            byte_size: 112_000_000,
          }),
        ],
      },
      settings: { ...CHOSEN, saveFolder: "/Users/test/Opptak" },
      goto: "record",
    });
    await expect(page.getByTestId("banner-low-disk")).toBeVisible();
    await page.getByTestId("record-start").click();
    await expect(page.getByTestId("recording-overlay")).toBeVisible();
    await emit(page, "recording-finished", {
      path: "/Users/test/Opptak/2026-08-23.mp3",
      file_path: "/Users/test/Opptak/2026-08-23.mp3",
      has_video: false,
    });

    // Kvitteringen er først: synlig, fokusert og klikkbar — ikke bak en usynlig
    // «+1».
    const done = page.getByTestId("record-done");
    await expect(done).toBeVisible();
    await expect(done).toBeFocused();
    await expect(page.getByTestId("record-done-edit")).toBeEnabled();
    await expect(page.getByTestId("banner-low-disk")).toHaveCount(0);

    // «+1» er en ekte knapp med navn, og åpner begge i gardinet.
    const more = page.getByTestId("record-notices-more");
    await expect(more).toHaveText("+1");
    await expect(more).toHaveAccessibleName("Vis 1 varsel til");
    await more.click();
    const curtain = page.getByTestId("notices-curtain");
    await expect(curtain).toHaveAttribute("data-open", "true");
    await expect(curtain.getByTestId("banner-low-disk")).toBeVisible();
    await expect(curtain.getByTestId("banner-low-disk-free")).toBeVisible();
    await expect(curtain.getByTestId("record-done")).toBeVisible();

    // Handlingene virker fra gardinet.
    await curtain.getByTestId("banner-low-disk-free").click();
    await expect(page.getByTestId("main")).toHaveAttribute(
      "data-panel",
      "source-more",
    );
  });
});

test.describe("bakendens egne advarsler (backend://warning)", () => {
  // ⚠️ Kanalen var kartlagt i shimmen og emittert fra fire steder i Rust, og
  // hadde INGEN lytter i skallet. «Mikseren er ikke tilkoblet», en halvtime før
  // et planlagt opptak, gikk rett i gulvet. Reglene er node-testet
  // (`app/state/backend-warning.test.ts`); det denne legger til er SKJØTEN —
  // at et event fra motoren faktisk blir en stripe på skjermen, og at den
  // står på brukerens språk og ikke på motorens.

  test("hver av de fire kodene blir sin egen stripe, på katalogens språk", async ({
    page,
  }) => {
    await spyEvents(page);
    await boot(page, { fixtures: FIXTURES, settings: CHOSEN, goto: "record" });

    expect(
      await emit(page, "backend-warning", {
        code: "preroll_dead",
        msg: "irrelevant — koden er kjent",
        severity: "warn",
        params: {},
      }),
    ).toBeGreaterThan(0);
    // Ett varsel: det står i linja.
    await expect(page.getByTestId("banner-backend-preroll-dead")).toContainText(
      "«Ta med lyd fra før Start» virker ikke akkurat nå",
    );

    await emit(page, "backend-warning", {
      code: "recovery_skipped",
      msg: null,
      severity: "warn",
      params: { file: "2026-08-16.flac" },
    });
    await emit(page, "backend-warning", {
      code: "disk_low",
      msg: null,
      severity: "warn",
      params: { freeBytes: "3221225472" },
    });
    // …og enheten, som er `error` i Rust og derfor `role="alert"`.
    await emit(page, "backend-warning", {
      code: "device_missing",
      msg: null,
      severity: "error",
      params: { device: "Behringer X32" },
    });

    // Varsellinja er ÉN linje («Låst skjerm»): alarmen (`role="alert"`) tar den, og de tre
    // andre venter bak en ekte «+3»-knapp som åpner alle i et gardin.
    const device = page.getByTestId("banner-backend-device-missing");
    await expect(device).toContainText("Behringer X32");
    await expect(device).toHaveAttribute("data-tone", "bad");
    await expect(page.getByTestId("banner-backend-preroll-dead")).toHaveCount(
      0,
    );
    const more = page.getByTestId("record-notices-more");
    await expect(more).toHaveText("+3");
    await more.click();

    // Fire koder, fire varsler — ingen som erstattet en annen, alle i full form.
    const curtain = page.getByTestId("notices-curtain");
    await expect(curtain).toHaveAttribute("data-open", "true");
    await expect(
      curtain.getByTestId("banner-backend-preroll-dead"),
    ).toBeVisible();
    // Innsettingen skjer i SIDEN, av `params` — køen bærer fakta, ikke setninger.
    await expect(
      curtain.getByTestId("banner-backend-recovery-skipped"),
    ).toContainText("2026-08-16.flac");
    // 3 221 225 472 B = 3,0 GiB — regnet ut her, ikke gjettet av bakenden.
    await expect(curtain.getByTestId("banner-backend-disk-low")).toContainText(
      "3.0 GB",
    );
    await expect(
      curtain.getByTestId("banner-backend-device-missing"),
    ).toBeVisible();

    // Avvis dem ett etter ett fra gardinet; når ett er igjen, lukkes det og varselet står i linja.
    await curtain.getByTestId("banner-backend-preroll-dead-dismiss").click();
    await curtain
      .getByTestId("banner-backend-recovery-skipped-dismiss")
      .click();
    await curtain.getByTestId("banner-backend-disk-low-dismiss").click();
    await expect(curtain).toHaveAttribute("data-open", "false");
    await expect(device).toBeVisible();
    await page.getByTestId("banner-backend-device-missing-dismiss").click();
    await expect(device).toHaveCount(0);
  });

  test("PREROLL_DEAD slukker «Lytter»-brikka — den sto over en død buffer", async ({
    page,
  }) => {
    await spyEvents(page);
    await boot(page, {
      fixtures: { ...FIXTURES, preroll_start: true },
      settings: { ...CHOSEN, preRollSeconds: 15 },
      goto: "record",
    });
    await expect(page.getByTestId("record-listening")).toHaveText("Lytter");

    await emit(page, "backend-warning", {
      code: "preroll_dead",
      msg: null,
      severity: "warn",
      params: {},
    });

    await expect(page.getByTestId("record-listening")).toHaveCount(0);
    await expect(page.getByTestId("banner-backend-preroll-dead")).toBeVisible();
  });

  test("DEVICE_MISSING sier det ikke to ganger når «Finner ikke …» alt står", async ({
    page,
  }) => {
    await spyEvents(page);
    await boot(page, {
      // Enheten er valgt, men bare den innebygde finnes — opptakssiden viser
      // sitt eget «Finner ikke Behringer X32».
      fixtures: { ...FIXTURES, list_audio_devices: [BUILT_IN] },
      settings: CHOSEN,
      goto: "record",
    });
    await expect(page.getByTestId("record-source-missing")).toBeVisible();

    await emit(page, "backend-warning", {
      code: "device_missing",
      msg: null,
      severity: "error",
      params: { device: "Behringer X32" },
    });

    // Ett faktum, én flate. MUTASJONSPRØVEN: ta `deduped`-grenen ut av
    // `planWarning`, og denne linja blir rød.
    await expect(page.getByTestId("banner-backend-device-missing")).toHaveCount(
      0,
    );
    await expect(page.getByTestId("record-source-missing")).toBeVisible();
  });
});

test.describe("kvalitetsalarmens årsaker", () => {
  // ⚠️ Årsakslinja var motorens HARDKODEDE NORSKE prosa fra
  // `sundayrec_core::selftest` («3.42s manglende/stille lyd — hakking/dropp»),
  // satt sammen med `format!` og sendt rett i et banner. En engelsk bruker fikk
  // norsk teknisk sjargong i det ene varselet som betyr «ikke stol på dette
  // opptaket». Motoren sender nå kodene ved siden av prosaen.
  //
  // Fixturene under beholder den NORSKE prosaen med vilje: siden F2-I18N-R2
  // skriver motoren engelsk, så en norsk `reasons`-linje er nøyaktig det en
  // ELDRE bakende sender — og det er den fallbacken den andre testen beviser.
  // Å modernisere fixturen ville gjort den til en test av dagens motor mot
  // dagens skall, som er den ene kombinasjonen som ikke trenger bevis.

  test("koder fra motoren blir katalogens setninger, ikke motorens", async ({
    page,
  }) => {
    await spyEvents(page);
    await boot(page, { fixtures: FIXTURES, settings: CHOSEN, goto: "record" });

    await emit(page, "recording-quality", {
      measuredSec: 3120,
      expectedSec: 5400,
      reasons: [
        "3.42s manglende/stille lyd — hakking/dropp",
        "Svakt signal — vurder å øke gain",
      ],
      reasonCodes: ["large-gap", "low-signal"],
    });

    const banner = page.getByTestId("banner-recording-quality");
    await expect(banner).toBeVisible();
    await expect(banner).toContainText("3120 av 5400 sekunder");
    await expect(banner).toContainText(
      "Deler av lyden mangler eller er stille",
    );
    await expect(banner).toContainText("Svakt signal");
    // …og INGEN av motorens egne setninger. MUTASJONSPRØVEN: fjern
    // `reasonCodes`-grenen i `qualityReasonText`, og denne linja blir rød.
    await expect(banner).not.toContainText("hakking/dropp");
  });

  test("en ELDRE motor uten feltet får prosaen sin vist — sant slår tomt", async ({
    page,
  }) => {
    await spyEvents(page);
    await boot(page, { fixtures: FIXTURES, settings: CHOSEN, goto: "record" });

    await emit(page, "recording-quality", {
      measuredSec: 3120,
      expectedSec: 5400,
      reasons: ["3.42s manglende/stille lyd — hakking/dropp"],
    });

    const banner = page.getByTestId("banner-recording-quality");
    await expect(banner).toContainText("hakking/dropp");
  });

  test("en kode katalogen ikke kjenner faller på motorens egen linje", async ({
    page,
  }) => {
    await spyEvents(page);
    await boot(page, { fixtures: FIXTURES, settings: CHOSEN, goto: "record" });

    await emit(page, "recording-quality", {
      measuredSec: 10,
      expectedSec: 20,
      reasons: ["Kosmisk stråling traff disken"],
      reasonCodes: ["cosmic-rays"],
    });

    await expect(page.getByTestId("banner-recording-quality")).toContainText(
      "Kosmisk stråling",
    );
  });
});

test.describe("auto-stoppen kan skyves", () => {
  // ⚠️ Nedtellingen var en KUNNGJØRING og ikke en kontroll. Overlegget har vist
  // «Stopper av seg selv om …» hele tiden, mens `recording_extend_autostop` og
  // `recording_cancel_autostop` sto registrert i Rust uten en eneste dør —
  // klassifisert som unåbare i reachability-baselinen siden byttet.
  // `manualMaxMinutes` er 0 som standard, så det rammet bare en rigg som hadde
  // slått PÅ sikkerhetsnettet, og da rammet det midt i gudstjenesten.

  const AUTOSTOP_SPIES: Fixtures = {
    recording_extend_autostop: fn(`(a) => {
      (window.__E2E_CALLS__ ||= {}).recording_extend_autostop =
        ((window.__E2E_CALLS__.recording_extend_autostop || 0) + 1);
      window.__E2E_EXTEND_MINUTES__ = a && a.minutes;
      return null;
    }`),
    recording_cancel_autostop: fn(`() => {
      (window.__E2E_CALLS__ ||= {}).recording_cancel_autostop =
        ((window.__E2E_CALLS__.recording_cancel_autostop || 0) + 1);
      return null;
    }`),
  };

  /** Løft overlegget med en frist motoren har satt. */
  async function liveWithDeadline(page: Page): Promise<void> {
    await spyEvents(page);
    await boot(page, {
      fixtures: { ...FIXTURES, ...AUTOSTOP_SPIES },
      settings: CHOSEN,
      goto: "record",
    });
    await emit(page, "recording-overlay-stop", {
      state: "recording",
      scheduled_stop_ms: Date.now() + 20 * 60_000,
    });
    await expect(page.getByTestId("recording-overlay")).toBeVisible();
  }

  test("knappene står bare når det FINNES en frist", async ({ page }) => {
    await spyEvents(page);
    await boot(page, {
      fixtures: { ...FIXTURES, ...AUTOSTOP_SPIES },
      settings: CHOSEN,
      goto: "record",
    });
    // Et opptak uten auto-stopp: «Til du stopper», og derfor heller ingen
    // knapper å lure på midt i en gudstjeneste.
    await emit(page, "recording-overlay-stop", {
      state: "recording",
      scheduled_stop_ms: null,
    });
    await expect(page.getByTestId("recording-overlay")).toBeVisible();
    await expect(page.getByTestId("overlay-until-stop")).toHaveText(
      "Til du stopper",
    );
    await expect(page.getByTestId("overlay-autostop")).toHaveCount(0);
    await expect(page.getByTestId("overlay-autostop-actions")).toHaveCount(0);
  });

  test("«+30» når motoren, med minuttene som argument — og tiden flytter seg først når motoren sier det", async ({
    page,
  }) => {
    await liveWithDeadline(page);
    await expect(page.getByTestId("overlay-autostop")).toContainText(
      "Stopper ",
    );
    const before = await stopMs(page);

    await page.getByTestId("overlay-autostop-extend").click();

    // MUTASJONSPRØVEN: fjern knappen (eller `recordingExtendAutostop` fra
    // shimmen), og denne blir rød.
    await expect
      .poll(async () => (await calls(page)).recording_extend_autostop)
      .toBe(1);
    expect(
      await page.evaluate(() => (window as any).__E2E_EXTEND_MINUTES__),
    ).toBe(30);

    // Tiden er MOTORENS, ikke en lokal gjetning: den står der den sto til
    // motoren har sagt noe annet …
    expect(await stopMs(page)).toBe(before);
    // … og den nye fristen rir på neste tilstandsemit.
    const moved = before + 30 * 60_000;
    await emit(page, "recording-overlay-stop", {
      state: "recording",
      scheduled_stop_ms: moved,
    });
    await expect.poll(() => stopMs(page)).toBe(moved);
  });

  test("«∞» tar fristen bort, og linja sier «Til du stopper»", async ({
    page,
  }) => {
    await liveWithDeadline(page);
    await page.getByTestId("overlay-autostop-cancel").click();
    await expect
      .poll(async () => (await calls(page)).recording_cancel_autostop)
      .toBe(1);

    await emit(page, "recording-overlay-stop", {
      state: "recording",
      scheduled_stop_ms: null,
    });
    await expect(page.getByTestId("overlay-autostop")).toHaveCount(0);
    await expect(page.getByTestId("overlay-autostop-actions")).toHaveCount(0);
    await expect(page.getByTestId("overlay-until-stop")).toHaveText(
      "Til du stopper",
    );
    // Opptaket går fortsatt — det var fristen som ble avlyst, ikke økta.
    await expect(page.getByTestId("recording-overlay")).toBeVisible();
  });

  test("en avvist kommando SIER det, i stedet for å late som", async ({
    page,
  }) => {
    await spyEvents(page);
    await boot(page, {
      fixtures: {
        ...FIXTURES,
        recording_extend_autostop: fn(
          "() => { throw new Error('recorder is not running') }",
        ),
      },
      settings: CHOSEN,
      goto: "record",
    });
    await emit(page, "recording-overlay-stop", {
      state: "recording",
      scheduled_stop_ms: Date.now() + 20 * 60_000,
    });
    await page.getByTestId("overlay-autostop-extend").click();

    // En teller som fortsetter mot en stopp brukeren tror hun flyttet er
    // nøyaktig løgnen shimmens «en write som feiler må AVVISE» finnes for.
    await expect(page.getByTestId("toast-host")).toContainText(
      "Kunne ikke endre auto-stopp",
    );
  });
});

test.describe("nedtellingen rehydreres når overlegget monteres uten den", () => {
  // F2-T1 / F1-D7: `recording_scheduled_stop_ms` sto registrert i Rust og
  // klassifisert unåbar i reachability-baselinen — `RecordingOverlay.tsx`
  // hadde ingen dør til den. Gapet: `isRecording` kan bli sann UTEN at
  // hendelsen som gjorde det bar `scheduled_stop_ms` med seg —
  // `recording-overlay-start` (planleggeren, eller en gjenoppretting) har
  // ingen nyttelast i det hele tatt. Uten en rehydrering ved montering viser
  // overlegget ingen nedtelling før NESTE `recording://state`-overgang, som
  // kan være auto-stoppen selv, en time unna.

  const REHYDRATE_SPY: Fixtures = {
    recording_scheduled_stop_ms: fn(`() => {
      (window.__E2E_CALLS__ ||= {}).recording_scheduled_stop_ms =
        ((window.__E2E_CALLS__.recording_scheduled_stop_ms || 0) + 1);
      return Date.now() + 33 * 60_000;
    }`),
  };

  test("et event uten nyttelast henter fristen fra motoren i stedet for å vise ingenting", async ({
    page,
  }) => {
    await spyEvents(page);
    await boot(page, {
      fixtures: { ...FIXTURES, ...REHYDRATE_SPY },
      settings: CHOSEN,
      goto: "record",
    });
    // Kartlagt fra `recording://started` — INGEN nyttelast, se
    // `state/recording.ts`s `recording-overlay-start`-håndterer.
    await emit(page, "recording-overlay-start");

    await expect(page.getByTestId("recording-overlay")).toBeVisible();
    await expect
      .poll(async () => (await calls(page)).recording_scheduled_stop_ms)
      .toBe(1);
    // Fristen motoren svarte med (om ~33 minutter) står i stopplinja.
    await expect
      .poll(async () =>
        Math.round(((await stopMs(page)) - Date.now()) / 60_000),
      )
      .toBe(33);
  });

  test("en tilstandsovergang som ALLEREDE bærer fristen ber ikke motoren om den på nytt", async ({
    page,
  }) => {
    await spyEvents(page);
    await boot(page, {
      fixtures: { ...FIXTURES, ...REHYDRATE_SPY },
      settings: CHOSEN,
      goto: "record",
    });
    // `recording://state` bærer alltid `scheduled_stop_ms` i SAMME nyttelast
    // — rehydreringen er for de payload-løse veien, ikke for denne.
    await emit(page, "recording-overlay-stop", {
      state: "recording",
      scheduled_stop_ms: Date.now() + 20 * 60_000,
    });

    await expect
      .poll(async () =>
        Math.round(((await stopMs(page)) - Date.now()) / 60_000),
      )
      .toBe(20);
    // Vent til lenger enn en useEffect-runde kan ta, og bekreft at kallet
    // ALDRI kom — en overflødig IPC-tur på den vanlige veien ville vært
    // nøyaktig den slags stille regresjon denne testen skal fange.
    await page.waitForTimeout(200);
    expect((await calls(page)).recording_scheduled_stop_ms).toBeUndefined();
  });
});

// ── Kamerabildet (D2/PR2) ───────────────────────────────────────────────────
//
// Det som bare kan bevises i en ekte nettleser: at rammen SIER hvilken av de
// sju tilstandene den står i, at bildet fra bakendens kameraøkt faktisk når
// <img> — og at det IKKE blinker ved Start og Stopp (C4b).
//
// Kameraet er bakendens: `camera_preview_start` åpner én økt og sender JPEG-er
// ned en kanal. Her svarer `cameraFixtures()` på de to kommandoene, og
// `pushColorFrame` spiller kameraøkta ved å levere ekte JPEG-bytes ned
// akkurat den kanalen appen ga (se `e2e/camera-feed.ts`).
//
// ⚠️ Fasen (`data-phase`) er appens egen påstand, og tabellen bak den er
// node-testet (`app/ui/CameraPreview/camera-preview-core.ts`). Piksler leses
// bare der de ER beviset: at det nye bildet er det som står på skjermen.

/** Ett kamera, slik bakendens `list_devices` svarer. */
const CAMERA_FIXTURES: Fixtures = {
  ...FIXTURES,
  list_devices: { video_inputs: [{ name: "Logitech BRIO", index: 0 }] },
};

const WITH_CAMERA = {
  ...CHOSEN,
  videoEnabled: true,
  videoDeviceName: "Logitech BRIO",
  videoDeviceIndex: 0,
};

/** Start-trykket slik motoren svarer, og `recording://finished` som avslutter. */
const FINISHED = {
  path: "/Users/test/Opptak/2026-08-23.mp4",
  file_path: "/Users/test/Opptak/2026-08-23.mp4",
  has_video: true,
};

/** En farge i midten av bildet er «nær» den som ble sendt (JPEG er tapsfull). */
function near(
  got: [number, number, number],
  want: [number, number, number],
): void {
  for (let i = 0; i < 3; i++) {
    expect(Math.abs(got[i] - want[i]), `${got} vs ${want}`).toBeLessThan(40);
  }
}
const RED: [number, number, number] = [255, 0, 0];
const BLUE: [number, number, number] = [0, 0, 255];

test.describe("kamera-preview på Opptak", () => {
  test("ingen ramme når tillegget er av", async ({ page }) => {
    await boot(page, {
      fixtures: { ...CAMERA_FIXTURES, ...cameraFixtures() },
      settings: CHOSEN,
      goto: "record",
    });
    await expect(page.getByTestId("record-start")).toBeVisible();
    await expect(page.getByTestId("record-camera-preview")).toHaveCount(0);
    expect((await cameraCalls(page)).starts).toBe(0);
  });

  test("kamera på og valgt: bakenden bes om kameraet ved NAVN, og bildet fra økta står i rammen", async ({
    page,
  }) => {
    await boot(page, {
      fixtures: { ...CAMERA_FIXTURES, ...cameraFixtures() },
      settings: WITH_CAMERA,
      goto: "record",
    });
    const frame = page.getByTestId("record-camera-preview");
    // Ingen bilder ennå: rammen sier det, i stedet for å stå tom.
    await expect(frame).toHaveAttribute("data-phase", "starting");
    await expect(page.getByTestId("record-camera-preview-message")).toHaveText(
      "Starter kamera…",
    );

    await pushColorFrame(page, "#ff0000");
    await expect(frame).toHaveAttribute("data-phase", "live");
    near(await tileColor(page, "record-camera-preview"), RED);
    // Det neste bildet erstatter det forrige.
    await pushColorFrame(page, "#0000ff");
    await expect
      .poll(async () => (await tileColor(page, "record-camera-preview"))[2])
      .toBeGreaterThan(200);

    // Navnet er det samme som opptaket bruker; webviewet åpner ikke kameraet.
    expect((await cameraCalls(page)).log).toEqual([
      "camera_preview_start Logitech BRIO",
    ]);
  });

  test("sideforholdet kommer fra bildets header, også for et stort MJPEG-bilde som skaleres ned", async ({
    page,
  }) => {
    await boot(page, {
      fixtures: { ...CAMERA_FIXTURES, ...cameraFixtures() },
      settings: WITH_CAMERA,
      goto: "record",
    });
    // Et MJPEG-kamera sender sin egen uskalerte JPEG (C4a).
    await pushColorFrame(page, "#00aa00", [1920, 1080]);
    const frame = page.getByTestId("record-camera-preview");
    await expect(frame).toHaveAttribute("data-phase", "live");
    await expect(frame).toHaveAttribute(
      "style",
      /--rec-video-ar:\s*1920 \/ 1080/,
    );
    // …og UI-et skalerer: bildet er aldri bredere enn rammen.
    const { frameW, imgW } = await page.evaluate(() => {
      const f = document.querySelector(
        '[data-testid="record-camera-preview"]',
      ) as HTMLElement;
      const i = f.querySelector("canvas, img") as HTMLElement;
      return {
        frameW: f.getBoundingClientRect().width,
        imgW: i.getBoundingClientRect().width,
      };
    });
    expect(imgW).toBeLessThanOrEqual(frameW);
  });

  test("speilvendt opptak ⇒ speilvendt bilde: det som vises er det som tas opp", async ({
    page,
  }) => {
    await boot(page, {
      fixtures: { ...CAMERA_FIXTURES, ...cameraFixtures() },
      settings: { ...WITH_CAMERA, videoFlip: true },
      goto: "record",
    });
    await pushColorFrame(page, "#ff0000");
    const frame = page.getByTestId("record-camera-preview");
    await expect(frame).toHaveAttribute("data-phase", "live");
    await expect(frame).toHaveAttribute("data-flip", "true");
    // Lerretet speilvendes av malerens egen kontekst (ingen CSS-transform):
    // det tegnede bildet bærer hvordan det ble vendt.
    await expect(
      page.locator('[data-testid="record-camera-preview"] canvas'),
    ).toHaveAttribute("data-flip", "true");

    // Uten speiling står bildet som det kom.
    await boot(page, {
      fixtures: { ...CAMERA_FIXTURES, ...cameraFixtures() },
      settings: WITH_CAMERA,
      goto: "record",
    });
    await pushColorFrame(page, "#ff0000");
    await expect(page.getByTestId("record-camera-preview")).toHaveAttribute(
      "data-phase",
      "live",
    );
    await expect(page.getByTestId("record-camera-preview")).not.toHaveAttribute(
      "data-flip",
      /.*/,
    );
  });

  test("formatchipen: levert format, avvik i tooltip, og HELE bildet i boksen", async ({
    page,
  }) => {
    await boot(page, {
      fixtures: {
        ...CAMERA_FIXTURES,
        ...cameraFixtures(
          undefined,
          cameraFormat({
            width: 1280,
            height: 720,
            mismatch: true,
            previewReduced: true,
          }),
        ),
      },
      settings: WITH_CAMERA,
      goto: "record",
    });
    await pushColorFrame(page, "#00aa00", [640, 360]);
    const frame = page.getByTestId("record-camera-preview");
    await expect(frame).toHaveAttribute("data-phase", "live");
    const chip = page.getByTestId("camera-format-chip");
    await expect(chip).toHaveText("1280×720 · 16:9 · 30 fps");
    await expect(chip).toHaveAttribute("data-mismatch", "true");
    await expect(chip).toHaveAttribute(
      "title",
      /Kameraet gir 1280×720 \(valgt 1080p\).*redusert/,
    );
    // Bildeboksen hugger bildet (16:9) og ligger helt inni flaten.
    const g = await page.evaluate(() => {
      const f = document.querySelector(
        '[data-testid="record-camera-preview"]',
      ) as HTMLElement;
      const b = f.firstElementChild as HTMLElement;
      const fr = f.getBoundingClientRect();
      const br = b.getBoundingClientRect();
      return {
        ar: br.width / br.height,
        inside:
          br.left >= fr.left - 1 &&
          br.right <= fr.right + 1 &&
          br.top >= fr.top - 1 &&
          br.bottom <= fr.bottom + 1,
      };
    });
    expect(g.ar).toBeCloseTo(16 / 9, 1);
    expect(g.inside).toBe(true);
  });

  test("formatchipen følger camera://format: nyeste seq vinner, avvik gir gull", async ({
    page,
  }) => {
    // Playing the backend: `camera-format` is the channel api-shim maps to the
    // Tauri event `camera://format` (see events.ts).
    await spyEvents(page);
    await boot(page, {
      fixtures: {
        ...CAMERA_FIXTURES,
        ...cameraFixtures(undefined, cameraFormat()),
      },
      settings: WITH_CAMERA,
      goto: "record",
    });
    await pushColorFrame(page, "#00aa00", [640, 360]);
    await expect(page.getByTestId("record-camera-preview")).toHaveAttribute(
      "data-phase",
      "live",
    );
    const chip = page.getByTestId("camera-format-chip");
    await expect(chip).toHaveText("1920×1080 · 16:9 · 30 fps");
    await expect(chip).not.toHaveAttribute("data-mismatch", "true");

    // The camera only gives 720p at 24 fps: gold chip, the file stays at 30.
    await emit(
      page,
      "camera-format",
      cameraFormatUpdate(
        cameraFormat({
          width: 1280,
          height: 720,
          fpsActual: 24,
          mismatch: true,
        }),
        5,
      ),
    );
    await expect(chip).toHaveText("1280×720 · 16:9 · 30 fps");
    await expect(chip).toHaveAttribute("data-mismatch", "true");
    await expect(chip).toHaveAttribute(
      "title",
      /Kameraet gir 24 bilder\/s, filen skrives med 30/,
    );

    // A late, older event (seq 3) must not bring the old format back.
    await emit(page, "camera-format", cameraFormatUpdate(cameraFormat(), 3));
    await expect(chip).toHaveText("1280×720 · 16:9 · 30 fps");

    // The session ends: a newer clear removes the chip.
    await emit(page, "camera-format", cameraFormatUpdate(null, 6));
    await expect(chip).toHaveCount(0);
  });

  test("nektet tilgang og «svarte ikke» er TO svar, ikke ett", async ({
    page,
  }) => {
    await boot(page, {
      fixtures: { ...CAMERA_FIXTURES, ...cameraFixtures("denied") },
      settings: WITH_CAMERA,
      goto: "record",
    });
    const frame = page.getByTestId("record-camera-preview");
    await expect(frame).toHaveAttribute("data-phase", "denied");
    // `Desktop Chrome` identifies as Windows, so this is the Windows wording.
    await expect(page.getByTestId("record-camera-preview-message")).toHaveText(
      "Kameratilgang nektet — sjekk Innstillinger → Personvern og sikkerhet → Kamera i Windows",
    );

    await boot(page, {
      fixtures: { ...CAMERA_FIXTURES, ...cameraFixtures("failed") },
      settings: WITH_CAMERA,
      goto: "record",
    });
    await expect(page.getByTestId("record-camera-preview")).toHaveAttribute(
      "data-phase",
      "noResponse",
    );
  });

  test("et lagret kamera som ikke er i listen får sitt eget svar — og bakenden bes ikke om det", async ({
    page,
  }) => {
    await boot(page, {
      fixtures: { ...CAMERA_FIXTURES, ...cameraFixtures() },
      settings: { ...WITH_CAMERA, videoDeviceName: "Blackmagic ATEM" },
      goto: "record",
    });
    await expect(page.getByTestId("record-camera-preview")).toHaveAttribute(
      "data-phase",
      "savedMissing",
    );
    await expect(page.getByTestId("record-camera-preview-message")).toHaveText(
      "Kamera «Blackmagic ATEM» ikke funnet — velg et annet",
    );
    expect((await cameraCalls(page)).starts).toBe(0);
  });

  test("en FEILET kameralesning sier ikke «ingen kameraer funnet»", async ({
    page,
  }) => {
    // De to har hvert sitt neste steg: en kabel å sjekke, eller en tillatelse å
    // gi. Shimmen svarte før med tom liste på begge (se `listVideoDevices`).
    await boot(page, {
      fixtures: {
        ...CAMERA_FIXTURES,
        ...cameraFixtures(),
        list_devices: fn("() => { throw new Error('ffmpeg svarte ikke') }"),
      },
      settings: WITH_CAMERA,
      goto: "record",
    });
    await expect(page.getByTestId("record-camera-preview-message")).toHaveText(
      "Kunne ikke hente kameraliste — sjekk tillatelser",
    );

    // Og den ekte tomme listen sier fortsatt det den skal.
    await boot(page, {
      fixtures: {
        ...CAMERA_FIXTURES,
        ...cameraFixtures(),
        list_devices: { video_inputs: [] },
      },
      settings: WITH_CAMERA,
      goto: "record",
    });
    await expect(page.getByTestId("record-camera-preview-message")).toHaveText(
      "Ingen kameraer funnet — sjekk tilkobling",
    );
  });

  test("⚠️ bildet blinker IKKE ved Start og Stopp: én økt, aldri lukket, aldri «Starter kamera…»", async ({
    page,
  }) => {
    // C4b: før hadde webviewet kameraet FØR opptaket (og slapp det ved Start),
    // og overlegget pollet en JPEG fra ffmpeg — bildet var borte et par
    // sekunder i begge overgangene. Nå er det bakendens ene økt hele veien.
    //
    // Tilstandene til begge rammene logges av en MutationObserver (en enkelt
    // committet «Starter kamera…»-ramme kan ikke gli mellom to målinger), og
    // økta telles: ett `camera_preview_start`, ingen `camera_preview_stop`.
    await trackTiles(page);
    await spyEvents(page);
    await boot(page, {
      fixtures: {
        ...CAMERA_FIXTURES,
        ...cameraFixtures(),
        ...CALL_SPIES,
      },
      settings: WITH_CAMERA,
      goto: "record",
    });
    const tile = page.getByTestId("record-camera-preview");
    await expect(tile).toHaveAttribute("data-phase", "starting");

    // Før opptaket.
    await pushColorFrame(page, "#ff0000");
    await expect(tile).toHaveAttribute("data-phase", "live");
    near(await tileColor(page, "record-camera-preview"), RED);

    // START. Overlegget kommer opp med bildet allerede i rammen, fra SAMME økt.
    await page.getByTestId("record-start").click();
    await expect(page.getByTestId("recording-overlay")).toBeVisible();
    const overlay = page.getByTestId("overlay-camera-preview");
    await expect(overlay).toHaveAttribute("data-phase", "live");
    near(await tileColor(page, "overlay-camera-preview"), RED);
    // Bildene går videre under opptaket, til begge rammene.
    await pushColorFrame(page, "#0000ff");
    await expect
      .poll(async () => (await tileColor(page, "overlay-camera-preview"))[2])
      .toBeGreaterThan(200);
    // Bare ÉN visning maler mens opptaket går: Opptak-rammen er avmontert
    // (CPU på en svak PC), overlegget har bildet.
    await expect(page.getByTestId("record-camera-preview")).toHaveCount(0);

    // STOPP. Motoren er ferdig; økta gis tilbake til Opptak.
    await emit(page, "recording-finished", FINISHED);
    await expect(page.getByTestId("recording-overlay")).toHaveCount(0);
    await expect(tile).toHaveAttribute("data-phase", "live");
    near(await tileColor(page, "record-camera-preview"), BLUE);
    await pushColorFrame(page, "#ff0000");
    await expect
      .poll(async () => (await tileColor(page, "record-camera-preview"))[0])
      .toBeGreaterThan(200);

    // Beviset. Hver ramme passerte bare tilstander som er «bilde står».
    const states = await tileStates(page);
    const rec = states["record-camera-preview"];
    const ov = states["overlay-camera-preview"];
    // Opptak-rammen: fra første bilde og ut skjedde det ingenting annet enn at
    // den ble avmontert under opptaket og kom tilbake med siste bilde — aldri
    // «Starter kamera…».
    expect(
      rec
        .slice(rec.indexOf("live+img"))
        .every((x) => x === "live+img" || x === "absent" || x === "live-img"),
    ).toBe(true);
    // Overlegget: ikke til stede, så bilde. Aldri «starting», aldri tom.
    expect(ov.filter((x) => x !== "absent")).toEqual(["live+img"]);
    // …og ÉN kameraøkt: aldri stoppet, aldri åpnet på nytt.
    const cam = await cameraCalls(page);
    expect(cam.starts).toBe(1);
    expect(cam.stops).toBe(0);
    expect(await calls(page)).toEqual(STARTED_ONCE);
    // Siden sender bare bryteren, og fremdeles ingen sti.
    expect(await startArgs(page)).toEqual([
      { request: { customName: null, maxMinutes: null, video: true } },
    ]);
  });

  test("motoren sa nei: bildet står hele veien, uten å ha vært borte", async ({
    page,
  }) => {
    // En svart rute etter et trykk som ikke førte fram er en app som ser
    // ødelagt ut av å ha sagt fra. Nå er det ingenting som tas bort å gi
    // tilbake: kameraet ble aldri rørt.
    await trackTiles(page);
    await boot(page, {
      fixtures: {
        ...CAMERA_FIXTURES,
        ...cameraFixtures(),
        start_recording: fn("() => { throw { code: 'no_save_folder' } }"),
      },
      settings: WITH_CAMERA,
      goto: "record",
    });
    const frame = page.getByTestId("record-camera-preview");
    await pushColorFrame(page, "#ff0000");
    await expect(frame).toHaveAttribute("data-phase", "live");

    await page.getByTestId("record-start").click();
    await expect(page.getByTestId("recording-overlay")).toHaveCount(0);
    await expect(frame).toHaveAttribute("data-phase", "live");
    const rec = (await tileStates(page))["record-camera-preview"];
    expect(rec.slice(rec.indexOf("live+img"))).toEqual(["live+img"]);
    const cam = await cameraCalls(page);
    expect([cam.starts, cam.stops]).toEqual([1, 0]);
  });

  test("forlater man Opptak og kommer tilbake, åpnes kameraet ikke på nytt innenfor fristen", async ({
    page,
  }) => {
    await boot(page, {
      fixtures: { ...CAMERA_FIXTURES, ...cameraFixtures() },
      settings: WITH_CAMERA,
      goto: "record",
    });
    await pushColorFrame(page, "#ff0000");
    await expect(page.getByTestId("record-camera-preview")).toHaveAttribute(
      "data-phase",
      "live",
    );
    // Siden skiftes (rammen avmonteres), og kommer tilbake med én gang.
    await page.evaluate(async () => {
      const w = window as unknown as { showPage: (id: string) => void };
      w.showPage("schedule");
      await new Promise((r) => setTimeout(r, 80));
      w.showPage("home");
    });
    await expect(page.getByTestId("record-start")).toBeVisible();
    await expect(page.getByTestId("record-camera-preview")).toHaveAttribute(
      "data-phase",
      "live",
    );
    const cam = await cameraCalls(page);
    expect([cam.starts, cam.stops]).toEqual([1, 0]);
  });
});

test.describe("kamerabildet i opptaksoverlegget", () => {
  test("viser økta sitt bilde og måler seg på headeren", async ({ page }) => {
    // Overlegget hadde en BRIKKE som navnga kameraet. Den ser helt lik ut med
    // lokk på linsen (docs/SMOKE-TEST.md §«The live camera picture»).
    await spyEvents(page);
    await boot(page, {
      fixtures: { ...CAMERA_FIXTURES, ...cameraFixtures() },
      settings: WITH_CAMERA,
      goto: "record",
    });
    await pushColorFrame(page, "#00aa00", [1920, 1080]);
    await emit(page, "recording-overlay-stop", {
      state: "recording",
      reconnect_count: 0,
      scheduled_stop_ms: null,
    });

    const frame = page.getByTestId("overlay-camera-preview");
    await expect(frame).toHaveAttribute("data-phase", "live");
    // Sideforholdet kommer fra JPEG-headeren, ikke fra et lastet bilde: rammen
    // har riktig høyde FØR den første framen er dekodet.
    await expect(frame).toHaveAttribute(
      "style",
      /--rec-video-ar:\s*1920 \/ 1080/,
    );
    // …og dette er ÉN økt: overlegget åpnet ikke et kamera selv.
    expect((await cameraCalls(page)).starts).toBe(1);
  });

  test("ingen frame ennå: rammen sier det, i stedet for å stå tom", async ({
    page,
  }) => {
    await spyEvents(page);
    await boot(page, {
      fixtures: { ...CAMERA_FIXTURES, ...cameraFixtures() },
      settings: WITH_CAMERA,
      goto: "record",
    });
    await emit(page, "recording-overlay-stop", {
      state: "recording",
      reconnect_count: 0,
      scheduled_stop_ms: null,
    });

    const frame = page.getByTestId("overlay-camera-preview");
    await expect(frame).toHaveAttribute("data-phase", "starting");
    await expect(page.getByTestId("overlay-camera-preview-message")).toHaveText(
      "Starter kamera…",
    );
  });

  test("tapte kamerabilder gir en rolig merknad, aldri en alarm", async ({
    page,
  }) => {
    // C3c: videosporet slipper bilder når koderen ikke henger med. Lyden er
    // urørt, så merknaden skal ikke være en banner (`role=alert`) og ikke vise
    // et tall — og den skal ikke være der før noe faktisk er sluppet.
    await spyEvents(page);
    await boot(page, {
      fixtures: { ...CAMERA_FIXTURES, ...cameraFixtures() },
      settings: WITH_CAMERA,
      goto: "record",
    });
    await pushColorFrame(page, "#ff0000");
    await emit(page, "recording-overlay-stop", {
      state: "recording",
      reconnect_count: 0,
      scheduled_stop_ms: null,
    });
    await emit(page, "recording-progress", {
      bytes_written: 1_000_000,
      video_frames_dropped: 0,
    });
    await expect(page.getByTestId("overlay-video-skipped")).toHaveCount(0);

    await emit(page, "recording-progress", {
      bytes_written: 2_000_000,
      video_frames_dropped: 17,
    });
    const note = page.getByTestId("overlay-video-skipped");
    await expect(note).toContainText("Kameraet henger litt etter");
    await expect(note).toContainText("Lyden er ikke berørt");
    await expect(note).not.toContainText("17");
    await expect(page.locator('[role="alert"]')).toHaveCount(0);
  });

  test("kameraet faller ut: meldingen står mens det er borte og går ved gjenkobling", async ({
    page,
  }) => {
    // C5b: lyden tas opp videre, så meldingen er en rolig status, ikke en
    // alarm. Den vises med en gang (ikke først etter 60 s; det er systemvarselets
    // grense, og den bor i Rust) og forsvinner når hjerteslaget igjen er `null`.
    await spyEvents(page);
    await boot(page, {
      fixtures: { ...CAMERA_FIXTURES, ...cameraFixtures() },
      settings: WITH_CAMERA,
      goto: "record",
    });
    await pushColorFrame(page, "#ff0000");
    await emit(page, "recording-overlay-stop", {
      state: "recording",
      reconnect_count: 0,
      scheduled_stop_ms: null,
    });
    const note = page.getByTestId("overlay-camera-lost");
    await emit(page, "recording-progress", {
      bytes_written: 1_000_000,
      video_frames_dropped: 0,
      video_lost_ms: null,
    });
    await expect(note).toHaveCount(0);

    await emit(page, "recording-progress", {
      bytes_written: 2_000_000,
      video_frames_dropped: 0,
      video_lost_ms: 1_000,
    });
    await expect(note).toContainText(
      "Kameraet falt ut — lyden tas fortsatt opp",
    );
    await expect(page.locator('[role="alert"]')).toHaveCount(0);

    // Mange sekunder senere: fortsatt samme melding, ikke flere.
    await emit(page, "recording-progress", {
      bytes_written: 3_000_000,
      video_frames_dropped: 0,
      video_lost_ms: 75_000,
    });
    await expect(note).toHaveCount(1);

    await emit(page, "recording-progress", {
      bytes_written: 4_000_000,
      video_frames_dropped: 0,
      video_lost_ms: null,
    });
    await expect(note).toHaveCount(0);
  });

  test("bildet mangler: koderen stoppet eller kameraet åpnet aldri, og meldingen sier det", async ({
    page,
  }) => {
    // M3R: speilbildet av en død lydskriver. Opptaket går videre med lyd, så
    // det er en rolig status, ikke en alarm; hvert hjerteslag er fasit.
    await spyEvents(page);
    await boot(page, {
      fixtures: { ...CAMERA_FIXTURES, ...cameraFixtures() },
      settings: WITH_CAMERA,
      goto: "record",
    });
    await pushColorFrame(page, "#ff0000");
    await emit(page, "recording-overlay-stop", {
      state: "recording",
      reconnect_count: 0,
      scheduled_stop_ms: null,
    });
    const note = page.getByTestId("overlay-video-problem");
    await emit(page, "recording-progress", {
      bytes_written: 1_000_000,
      video_frames_dropped: 0,
      video_lost_ms: null,
      video_problem: null,
    });
    await expect(note).toHaveCount(0);

    await emit(page, "recording-progress", {
      bytes_written: 2_000_000,
      video_frames_dropped: 0,
      video_lost_ms: null,
      video_problem: "encoder_stopped",
    });
    await expect(note).toContainText("Bildet stoppet — lyden tas fortsatt opp");
    await expect(page.locator('[role="alert"]')).toHaveCount(0);

    await emit(page, "recording-progress", {
      bytes_written: 3_000_000,
      video_frames_dropped: 0,
      video_lost_ms: null,
      video_problem: "camera_not_opened",
    });
    await expect(note).toContainText(
      "Kameraet åpnet ikke — lyden tas opp, men uten bilde",
    );

    await emit(page, "recording-progress", {
      bytes_written: 4_000_000,
      video_frames_dropped: 0,
      video_lost_ms: null,
      video_problem: null,
    });
    await expect(note).toHaveCount(0);
  });

  test("uten kamera i dette opptaket er det ingen ramme", async ({ page }) => {
    await spyEvents(page);
    await boot(page, {
      fixtures: { ...CAMERA_FIXTURES, ...cameraFixtures() },
      settings: CHOSEN,
      goto: "record",
    });
    await emit(page, "recording-overlay-stop", {
      state: "recording",
      reconnect_count: 0,
      scheduled_stop_ms: null,
    });
    await expect(page.getByTestId("recording-overlay")).toBeVisible();
    await expect(page.getByTestId("overlay-camera-preview")).toHaveCount(0);
    expect((await cameraCalls(page)).starts).toBe(0);
  });
});

// ── F2-T3: tastatursnarveier ─────────────────────────────────────────────────
//
// `decideShortcut` er node-testet som en tabell (`app/lib/shortcuts-core.
// test.ts`). Det dette nivået beviser er SKJØTEN: at et ekte tastetrykk i en
// ekte nettleser faktisk når `pendingAction` og derfra den KANONISKE
// startveien (`handleStart` i RecordPage.tsx) — samme kjede menylinjens
// «Start opptak» går gjennom, se `router/router.ts`s `pendingAction`.
test.describe("F2-T3: tastatursnarveier på Opptak", () => {
  test("Space starter opptaket når Start er aktiv", async ({ page }) => {
    await boot(page, { fixtures: FIXTURES, settings: CHOSEN, goto: "record" });
    await expect(page.getByTestId("record-source-value")).toHaveText(
      "Behringer X32",
    );
    await expect(page.getByTestId("record-start")).not.toHaveAttribute(
      "aria-disabled",
      "true",
    );

    // Ingenting er trykket — fokus står på <body>, akkurat som når en
    // frivillig lener seg mot mellomromstasten uten å ha klikket noe først.
    await page.keyboard.press("Space");

    await expect.poll(() => calls(page)).toEqual(STARTED_ONCE);
    await expect(page.getByTestId("recording-overlay")).toBeVisible();
  });

  test("R starter opptaket akkurat som Space", async ({ page }) => {
    await boot(page, { fixtures: FIXTURES, settings: CHOSEN, goto: "record" });
    await page.keyboard.press("r");
    await expect.poll(() => calls(page)).toEqual(STARTED_ONCE);
    await expect(page.getByTestId("recording-overlay")).toBeVisible();
  });

  test("Space gjør ingenting når Start er sperret (ingen kilde valgt)", async ({
    page,
  }) => {
    await boot(page, {
      fixtures: FIXTURES,
      settings: { ...SETTLED_SETTINGS, deviceId: null, deviceName: null },
      goto: "record",
    });
    await expect(page.getByTestId("record-start")).toHaveAttribute(
      "aria-disabled",
      "true",
    );
    await page.keyboard.press("Space");
    await expect(page.getByTestId("recording-overlay")).toHaveCount(0);
    expect(await calls(page)).toEqual({});
  });

  test("Space gjør ingenting mens et opptak går — stopp er et bevisst klikk", async ({
    page,
  }) => {
    await boot(page, { fixtures: FIXTURES, settings: CHOSEN, goto: "record" });
    await page.getByTestId("record-start").click();
    await expect(page.getByTestId("recording-overlay")).toBeVisible();
    const before = await calls(page);

    await page.keyboard.press("Space");

    expect(await calls(page)).toEqual(before);
    await expect(page.getByTestId("recording-overlay")).toBeVisible();
    await expect(page.getByTestId("dialog")).toHaveCount(0);
  });
});
