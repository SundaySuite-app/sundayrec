import { test, expect, type Page } from "@playwright/test";

import { boot, fn, SETTLED_SETTINGS, type Fixtures } from "./harness";
import { DURATION, editorFixtures, RECORDING_ID } from "./editor-fixtures";
import { emit, spyEvents } from "./events";
import { expectNoPageScroll } from "./no-scroll";

// REDIGER — den låste skjermen («Låst skjerm», v0.36).
//
// Flaten ruller aldri og hvert verktøy har en fast plass, i begge formene: romslig (1440×900) og
// komprimert (1280×720). Det dette nivået beviser er det ingen enhetsprøve kan: at rutenettet
// faktisk holder (`main.scrollHeight <= clientHeight`), at transporten og verktøyraden står
// innenfor vinduet, at Juster/Podkastklar/Ferdig lengde flytter inn i «Lyd»-gardinet når vinduet
// er lavt, at nivåmåleren følger motorens `meter`-hendelser og at «Klipper · N» hopper mellom
// klippmerkene. Reglene bak er node-testet (`meter-core`, `clip-core`, `layout-core`).

const WIDE = { width: 1440, height: 900 };
const COMPACT = { width: 1280, height: 720 };
const MINIMUM = { width: 960, height: 640 };

const VIDEO: Fixtures = {
  editor_load_recording: {
    durationSec: DURATION,
    hasVideo: true,
    hasAudio: true,
    channels: 2,
    sampleRate: 48000,
    token: "00000000-0000-4000-8000-0000000000e2",
  },
};

async function openEditor(
  page: Page,
  over: Fixtures = {},
  language: "no" | "en" = "no",
): Promise<void> {
  await boot(page, {
    fixtures: editorFixtures(over),
    settings: { ...SETTLED_SETTINGS, language },
    goto: "recordings",
  });
  await page.evaluate(
    (f) =>
      (
        window as unknown as { openEditorWithRecording: (id: string) => void }
      ).openEditorWithRecording(f),
    RECORDING_ID,
  );
  await expect(page.getByTestId("editor")).toHaveAttribute(
    "data-state",
    "ready",
  );
  await expect(page.getByTestId("editor-canvas")).toBeVisible();
}

/** `main` ruller ikke, og alt som skal stå fast står innenfor vinduet. */
async function expectLocked(page: Page, label: string): Promise<void> {
  const m = await page.evaluate(() => {
    const main = document.querySelector('[data-testid="main"]') as HTMLElement;
    const box = (id: string) =>
      (
        document.querySelector(`[data-testid="${id}"]`) as HTMLElement
      ).getBoundingClientRect();
    const main_ = main.getBoundingClientRect();
    return {
      scrollH: main.scrollHeight,
      clientH: main.clientHeight,
      mainBottom: main_.bottom,
      tools: box("editor-toolrow"),
      transport: box("editor-transport"),
      wave: box("editor-wave"),
      meter: box("editor-meter"),
      vh: window.innerHeight,
    };
  });
  await expectNoPageScroll(page, `redigering (${label})`);
  expect(m.scrollH, `${label}: main ruller`).toBeLessThanOrEqual(m.clientH + 1);
  expect(
    m.tools.bottom,
    `${label}: verktøyraden er synlig`,
  ).toBeLessThanOrEqual(m.vh);
  expect(m.tools.bottom).toBeLessThanOrEqual(m.mainBottom + 1);
  expect(
    m.transport.bottom,
    `${label}: transporten over verktøyraden`,
  ).toBeLessThanOrEqual(m.tools.top + 1);
  expect(
    m.wave.height,
    `${label}: bølgeformen har høyde`,
  ).toBeGreaterThanOrEqual(119);
  expect(m.meter.bottom).toBeLessThanOrEqual(m.wave.top + 1);
}

for (const [name, size, compact] of [
  ["romslig 1440×900", WIDE, false],
  ["komprimert 1280×720", COMPACT, true],
  ["minstestørrelse 960×640", MINIMUM, true],
] as const) {
  test.describe(`låst skjerm — ${name}`, () => {
    test.use({ viewport: size });

    test("lydopptak: ingen rulling, verktøyraden og transporten står nederst", async ({
      page,
    }) => {
      await openEditor(page);
      await expect(page.getByTestId("editor-workspace")).toHaveAttribute(
        "data-compact",
        compact ? "true" : "false",
      );
      await expectLocked(page, "lyd");
      // Sidetittelen er i treet (skjermleser) men tar ikke plass.
      const h1 = page.getByTestId("main").locator("> h1");
      await expect(h1).toHaveCount(1);
      expect((await h1.boundingBox())!.height).toBeLessThanOrEqual(1);
    });

    test("videoopptak: bildet gir etter for høyden, ingen rulling", async ({
      page,
    }) => {
      await openEditor(page, VIDEO);
      await expect(page.getByTestId("editor-video-box")).toBeVisible();
      await expectLocked(page, "video");
      const box = await page.getByTestId("editor-video-box").boundingBox();
      expect(box!.height).toBeGreaterThan(80);
    });

    test("verktøyraden: Juster, Podkastklar og Ferdig lengde står i raden bare når det er plass", async ({
      page,
    }) => {
      await openEditor(page);
      const row = page.getByTestId("editor-toolrow");
      for (const id of [
        "editor-undo",
        "editor-redo",
        "editor-cut",
        "editor-silence",
        "editor-autolevel",
        "editor-sound-open",
      ]) {
        await expect(row.getByTestId(id), id).toBeVisible();
      }
      const inRow = compact ? 0 : 1;
      await expect(row.getByTestId("editor-level-slider")).toHaveCount(inRow);
      await expect(row.getByTestId("editor-podcast-toggle")).toHaveCount(inRow);
      await expect(page.getByTestId("editor-result")).toHaveCount(inRow);
      await expect(page.getByTestId("editor-sound-open")).toContainText(
        compact ? "Lyd …" : "Lyd",
      );

      // «Lyd»-gardinet har alt, også det raden mangler.
      await page.getByTestId("editor-sound-open").click();
      const curtain = page.getByTestId("editor-sound-curtain");
      await expect(curtain).toHaveAttribute("data-open", "true");
      await expect(
        page.getByTestId("editor-curtain-level-slider"),
      ).toBeVisible();
      await expect(
        page.getByTestId("editor-curtain-podcast-toggle"),
      ).toBeVisible();
      await expect(page.getByTestId("editor-result")).toHaveCount(1);
      await expect(page.getByTestId("editor-measured-after")).toContainText(
        "−16,0 LUFS",
      );
      // Gardinet står over verktøyraden, som blir stående og klikkbar. Det
      // glir på plass, så vent til det har landet (målt midt i glidningen
      // var ustabilt på CI).
      await expect
        .poll(async () => {
          const c = (await curtain.boundingBox())!;
          const r = (await row.boundingBox())!;
          return c.y + c.height - (r.y + 1);
        })
        .toBeLessThanOrEqual(0);
      await expectLocked(page, "med gardinet åpent");

      // «Lyd»-knappen lukker det igjen.
      await page.getByTestId("editor-sound-open").click();
      await expect(curtain).toHaveAttribute("data-open", "false");
    });
  });
}

// Engelsk: lengre tekster, samme vakt — i alle tre størrelsene, med lyd og video.
for (const [name, size] of [
  ["1440×900", WIDE],
  ["1280×720", COMPACT],
  ["960×640", MINIMUM],
] as const) {
  test.describe(`låst skjerm på engelsk — ${name}`, () => {
    test.use({ viewport: size });

    test("audio: no scrolling, tools and transport inside the window", async ({
      page,
    }) => {
      await openEditor(page, {}, "en");
      await expectLocked(page, `audio en ${name}`);
    });

    test("video: no scrolling", async ({ page }) => {
      await openEditor(page, VIDEO, "en");
      await expect(page.getByTestId("editor-video-box")).toBeVisible();
      await expectLocked(page, `video en ${name}`);
    });
  });
}

test.describe("«Lyd»-gardinet", () => {
  test.use({ viewport: WIDE });

  test("Escape og trykk på sløret lukker det", async ({ page }) => {
    await openEditor(page);
    const curtain = page.getByTestId("editor-sound-curtain");
    await page.getByTestId("editor-sound-open").click();
    await expect(curtain).toHaveAttribute("data-open", "true");
    await page.keyboard.press("Escape");
    await expect(curtain).toHaveAttribute("data-open", "false");

    await page.getByTestId("editor-sound-open").click();
    await expect(curtain).toHaveAttribute("data-open", "true");
    // Sløret dekker flaten over verktøyraden, også «Eksporter»: et trykk der lukker bare gardinet.
    await page
      .getByTestId("editor-sound-curtain-scrim")
      .click({ position: { x: 20, y: 20 } });
    await expect(curtain).toHaveAttribute("data-open", "false");
    await expect(page.getByTestId("export-page")).toHaveAttribute(
      "data-open",
      "false",
    );
  });

  test("et Escape i samme øyeblikk som gardinet åpnes, går ikke tapt", async ({
    page,
  }) => {
    await openEditor(page);
    // Alt i én oppgave i nettleseren: ingen tegning rekker å komme mellom
    // åpningen og tasten. Lytteren må stå idet gardinet er åpent.
    const opened = await page.evaluate(async () => {
      const by = (id: string): HTMLElement =>
        document.querySelector(`[data-testid="${id}"]`) as HTMLElement;
      by("editor-sound-open").click();
      for (let i = 0; i < 50; i++) {
        if (by("editor-sound-curtain").dataset.open === "true") break;
        await Promise.resolve();
      }
      const open = by("editor-sound-curtain").dataset.open;
      document.body.dispatchEvent(
        new KeyboardEvent("keydown", {
          key: "Escape",
          bubbles: true,
          cancelable: true,
        }),
      );
      return open;
    });
    expect(opened).toBe("true");
    await expect(page.getByTestId("editor-sound-curtain")).toHaveAttribute(
      "data-open",
      "false",
    );
  });

  test("Auto-nivå og Juster i gardinet er de samme valgene som i raden", async ({
    page,
  }) => {
    await openEditor(page);
    await page.getByTestId("editor-sound-open").click();
    await expect(page.getByTestId("editor-curtain-gain")).toHaveText("+9,5 dB");
    await page.getByTestId("editor-curtain-level-slider").focus();
    await page.keyboard.press("ArrowRight");
    await expect(page.getByTestId("editor-curtain-level-value")).toHaveText(
      "+0,5 dB",
    );
    await expect(page.getByTestId("editor-level-value")).toHaveText("+0,5 dB");
  });
});

test.describe("nivåmåleren", () => {
  test.use({ viewport: WIDE });

  test("følger motorens meter-hendelser: stolper, toppmarkør og tall", async ({
    page,
  }) => {
    await spyEvents(page);
    await openEditor(page);
    const meter = page.getByTestId("editor-meter");
    await expect(page.getByTestId("editor-meter-readout")).toHaveText("–");

    // Spill åpner økta, og økta lytter på `editor-listen`.
    await page.keyboard.press(" ");
    await expect(page.getByTestId("editor-play")).toHaveAttribute(
      "aria-label",
      "Pause",
    );
    await emit(page, "editor-listen", {
      kind: "meter",
      peakL: 0.9772,
      peakR: 0.1,
      clips: 0,
    });
    // −0,2 dB på venstre kanal er rødt; høyre er −20 dB.
    await expect(page.getByTestId("editor-meter-readout")).toHaveText(
      "−0,2 dB",
    );
    await expect(meter).toHaveAttribute("data-zone", "over");
    await expect(meter).toHaveAttribute("data-peak-l", /^-0\.2$/);
    await expect(meter).toHaveAttribute("data-peak-r", /^-20\.0$/);

    // Utgangen klippet: motoren teller, måleren sier det.
    await emit(page, "editor-listen", {
      kind: "meter",
      peakL: 1,
      peakR: 1,
      clips: 2,
    });
    await expect(meter).toHaveAttribute("data-output-clips", "2");

    // Stille igjen: stolpene faller, tallet står i 1,5 s og slippes så.
    await emit(page, "editor-listen", {
      kind: "meter",
      peakL: 0,
      peakR: 0,
      clips: 2,
    });
    await expect(meter).toHaveAttribute("data-peak-l", "", { timeout: 5000 });
    await expect(page.getByTestId("editor-meter-readout")).toHaveText("–", {
      timeout: 5000,
    });
  });
});

test.describe("klippmerker", () => {
  test.use({ viewport: WIDE });

  test("merkene står på bølgeformen, og lampa teller dem og hopper til neste", async ({
    page,
  }) => {
    await openEditor(page);
    const lamp = page.getByTestId("editor-clip-lamp");
    await expect(lamp).toContainText("Klipper · 3");
    await expect(page.getByTestId("editor-clip-mark")).toHaveCount(3);

    const time = page.getByTestId("editor-time");
    await lamp.click();
    await expect(time).toHaveText("0:02:00");
    await lamp.click();
    await expect(time).toHaveText("0:05:00");
    await lamp.click();
    await expect(time).toHaveText("0:08:00");
    // Etter det siste går det rundt til det første.
    await lamp.click();
    await expect(time).toHaveText("0:02:00");
  });

  test("merker inne i et kutt vises ikke, og angre tar dem tilbake", async ({
    page,
  }) => {
    await openEditor(page);
    await expect(page.getByTestId("editor-clip-mark")).toHaveCount(3);
    // Marker 270–330 s (rundt merket ved 300 s) og klipp med «Klipp».
    const box = await page.getByTestId("editor-canvas").boundingBox();
    const y = box!.y + box!.height / 2;
    await page.mouse.move(box!.x + box!.width * 0.45, y);
    await page.mouse.down();
    await page.mouse.move(box!.x + box!.width * 0.5, y, { steps: 4 });
    await page.mouse.move(box!.x + box!.width * 0.55, y, { steps: 4 });
    await page.mouse.up();
    await page.getByTestId("editor-cut").click();

    await expect(page.getByTestId("editor-clip-mark")).toHaveCount(2);
    await expect(page.getByTestId("editor-clip-lamp")).toContainText(
      "Klipper · 2",
    );
    await page.getByTestId("editor-undo").click();
    await expect(page.getByTestId("editor-clip-mark")).toHaveCount(3);
  });

  test("et opptak som ikke klipper har ingen merker og en rolig lampe", async ({
    page,
  }) => {
    await openEditor(page, { editor_clip_scan: { runs: [] } });
    await expect(page.getByTestId("editor-clip-mark")).toHaveCount(0);
    await expect(page.getByTestId("editor-clip-lamp")).toContainText(
      "Ingen klipping",
    );
  });

  test("en bakende uten skanningen gir ingen merker og ingen feil", async ({
    page,
  }) => {
    await openEditor(page, {
      editor_clip_scan: fn(`() => { throw new Error("unknown command"); }`),
    });
    await expect(page.getByTestId("editor-clip-mark")).toHaveCount(0);
    await expect(page.getByTestId("editor-clip-lamp")).toHaveAttribute(
      "data-marks",
      "0",
    );
  });
});

test.describe("«Klipp»-knappen", () => {
  test.use({ viewport: WIDE });

  test("er av uten markering, og klipper markeringen med ett trykk", async ({
    page,
  }) => {
    await openEditor(page);
    const cut = page.getByTestId("editor-cut");
    await expect(cut).toHaveAttribute("aria-disabled", "true");

    const box = await page.getByTestId("editor-canvas").boundingBox();
    const y = box!.y + box!.height / 2;
    await page.mouse.move(box!.x + box!.width * 0.2, y);
    await page.mouse.down();
    await page.mouse.move(box!.x + box!.width * 0.25, y, { steps: 4 });
    await page.mouse.move(box!.x + box!.width * 0.3, y, { steps: 4 });
    await page.mouse.up();
    await expect(cut).not.toHaveAttribute("aria-disabled", "true");
    await cut.click();
    await expect(page.getByTestId("editor-cut-region")).toHaveCount(1);
    await expect(cut).toHaveAttribute("aria-disabled", "true");
  });
});
