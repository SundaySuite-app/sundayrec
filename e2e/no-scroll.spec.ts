import { test, expect } from "@playwright/test";

import { boot, BOOT_FIXTURES, recordingRow, SETTLED_SETTINGS } from "./harness";
import { expectNoPageScroll, LOCKED_VIEWPORTS } from "./no-scroll";

// «Låst skjerm»: ingen side ruller. Vakten kjøres ved to vindustørrelser for
// hver flate — også med LANG innhold (40 opptak, planlagte tider, valgt rad).

const MANY = Array.from({ length: 40 }, (_, i) =>
  recordingRow({
    id: `rec-${i}`,
    file_path: `/Users/test/Opptak/2026-08-${String((i % 28) + 1).padStart(2, "0")} Gudstjeneste ${i}.mp3`,
    started_at: 1_754_700_000_000 - i * 86_400_000,
    created_at: 1_754_700_000_000 - i * 86_400_000,
    duration_ms: 3_600_000,
  }),
);

const BASE_SETTINGS = {
  ...SETTLED_SETTINGS,
  deviceId: "x32",
  deviceName: "Behringer X32",
  slots: [
    {
      id: "s1",
      days: [0],
      start: "11:00",
      stop: "12:30",
      max: null,
      date: null,
      skipDates: [],
      options: {},
    },
  ],
};

// Norsk og engelsk: engelske tekster er lengre, og vakten skal holde i begge.
for (const [lang, size] of LOCKED_VIEWPORTS.flatMap((v) =>
  (["no", "en"] as const).map((l) => [l, v] as const),
)) {
  const at = `${size.width}×${size.height} ${lang}`;
  const SETTINGS = { ...BASE_SETTINGS, language: lang };
  test.describe(`ingen rulling ved ${at}`, () => {
    test.use({ viewport: size });

    test("TA OPP", async ({ page }) => {
      await boot(page, {
        fixtures: BOOT_FIXTURES,
        settings: SETTINGS,
        goto: "record",
      });
      await expect(page.getByTestId("record-start")).toBeVisible();
      await expectNoPageScroll(page, `TA OPP ${at}`);
    });

    // Kolonnen på TA OPP: knappen er det ene som krymper, så ingenting
    // havner oppå ukelista — heller ikke med det høye kortet over knappen
    // («finner ikke miksebordet» / «ingen lydkilde»). Og prikken er rund.
    for (const [state, extra] of [
      ["kilden er borte", {}],
      ["ingen kilde", { deviceId: null, deviceName: null }],
    ] as const) {
      test(`TA OPP-kolonnen holder seg over ukelista — ${state}`, async ({
        page,
      }) => {
        await boot(page, {
          fixtures: BOOT_FIXTURES,
          settings: { ...SETTINGS, ...extra },
          goto: "record",
        });
        await expect(page.getByTestId("record-start")).toBeVisible();
        const m = await page.evaluate(() => {
          const start = document.querySelector("[data-testid=record-start]")!;
          // Kolonnen = forelderen til knappens innpakning.
          const col = start.parentElement!.parentElement!;
          const kids = Array.from(col.children).map((c) =>
            c.getBoundingClientRect(),
          );
          const dot = start.querySelector("span")!.getBoundingClientRect();
          const strip = document
            .querySelector("[data-testid=record-next-plan]")!
            .getBoundingClientRect();
          const stage = document
            .querySelector("[data-camera]")!
            .getBoundingClientRect();
          return {
            top: Math.min(...kids.map((r) => r.top)),
            bottom: Math.max(...kids.map((r) => r.bottom)),
            stageTop: stage.top,
            stripTop: strip.top,
            dotW: dot.width,
            dotH: dot.height,
          };
        });
        expect(m.bottom, at).toBeLessThanOrEqual(m.stripTop);
        expect(m.top, at).toBeGreaterThanOrEqual(m.stageTop - 1);
        expect(Math.abs(m.dotW - m.dotH), at).toBeLessThan(1);
      });
    }

    test("TA OPP med kamera og ukeplan åpen", async ({ page }) => {
      await boot(page, {
        fixtures: BOOT_FIXTURES,
        settings: { ...SETTINGS, videoEnabled: true },
        goto: "plan",
      });
      await expect(page.getByTestId("strip-curtain")).toHaveAttribute(
        "data-open",
        "true",
      );
      await expectNoPageScroll(page, `Ukeplan ${at}`);
    });

    test("BIBLIOTEK med 40 opptak og en valgt rad", async ({ page }) => {
      await boot(page, {
        fixtures: { ...BOOT_FIXTURES, recordings_list: MANY },
        settings: SETTINGS,
        goto: "recordings",
      });
      await expect(page.getByTestId("library-row").first()).toBeVisible();
      await expectNoPageScroll(page, `BIBLIOTEK ${at}`);
      await page.getByTestId("library-row-select").first().click();
      await expect(page.getByTestId("library-details")).toBeVisible();
      await expectNoPageScroll(page, `BIBLIOTEK med detaljer ${at}`);
      // Lista ruller i sin egen boks.
      const list = await page
        .getByTestId("library-row")
        .first()
        .evaluate((el) => {
          const box = el.parentElement!;
          return [box.scrollHeight, box.clientHeight];
        });
      expect(list[0]).toBeGreaterThan(list[1]!);
    });

    test("INNSTILLINGER åpen", async ({ page }) => {
      await boot(page, {
        fixtures: BOOT_FIXTURES,
        settings: SETTINGS,
        goto: "settings",
      });
      await expect(page.getByTestId("gear-dialog")).toBeVisible();
      await expectNoPageScroll(page, `INNSTILLINGER ${at}`);
    });
  });
}
