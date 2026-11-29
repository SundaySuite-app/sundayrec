import { test, expect, type Page } from "@playwright/test";

import { boot, fn, SETTLED_SETTINGS, type Fixtures } from "./harness";
import { DURATION, editorFixtures, RECORDING_ID } from "./editor-fixtures";

// REDIGER — Auto-nivå og bredden.
//
// Auto-nivå er en bryter med et tall («+6 dB → −16 LUFS») og en glider. Det dette nivået
// beviser er SKJØTEN mot bakenden (`editor_level_plan` svarer, og etiketten sier det
// bakenden sa), at bølgeformen tegnes på nytt med gevinsten på, at glideren er en live melding
// og ikke en ny kjede, og at nivåvalget følger eksporten. Regnestykkene er node-testet
// (`level-core.test.ts`).

/** Jevne topper på 0,3: ved +12 dB (6 + glideren på +6) går de over begrensertaket (−1 dBTP). */
const FLAT_PEAKS = fn(`() => ({
  peaks: Array.from({ length: ${DURATION} * 100 }, () => 0.3),
  sampleRate: 8000,
})`);

const PLAN_6 = {
  integratedLufs: -22,
  plannedGainDb: 6,
  truePeakDb: -12,
  limiterNeeded: false,
};

async function openEditor(page: Page, over: Fixtures = {}): Promise<void> {
  await boot(page, {
    fixtures: editorFixtures(over),
    settings: SETTLED_SETTINGS,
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

const canvasAttr = (page: Page, name: string) =>
  page.getByTestId("editor-canvas").getAttribute(name);

/** Sett glideren (en `<input type=range>`) til en verdi, som en bruker som drar den. */
async function setSlider(page: Page, value: number): Promise<void> {
  await page.getByTestId("editor-level-slider").evaluate((el, v) => {
    const input = el as HTMLInputElement;
    input.value = String(v);
    input.dispatchEvent(new Event("input", { bubbles: true }));
  }, value);
}

test.describe("Auto-nivå", () => {
  test("på som standard, og etiketten sier det bakenden målte", async ({
    page,
  }) => {
    await openEditor(page, {
      editor_level_plan: PLAN_6,
      editor_peaks: FLAT_PEAKS,
    });
    const button = page.getByTestId("editor-autolevel");
    await expect(button).toHaveAttribute("aria-pressed", "true");
    await expect(button).toContainText("Auto-nivå");
    await expect(page.getByTestId("editor-autolevel-state")).toHaveText(
      "+6 dB → −16 LUFS",
    );
    // Glideren er finjustering rundt målet: ±6 dB.
    const slider = page.getByTestId("editor-level-slider");
    await expect(slider).toHaveAttribute("min", "-6");
    await expect(slider).toHaveAttribute("max", "6");
    await expect(slider).toHaveAttribute("step", "0.5");
  });

  test("«Måler lydnivå …» står mens bakenden måler", async ({ page }) => {
    await openEditor(page, {
      editor_level_plan: fn(`() => new Promise((resolve) => {
        window.__E2E_FINISH_PLAN__ = () => resolve(${JSON.stringify(PLAN_6)});
      })`),
    });
    await expect(page.getByTestId("editor-autolevel-state")).toHaveText(
      "Måler lydnivå …",
    );
    await page.evaluate(() =>
      (
        window as unknown as { __E2E_FINISH_PLAN__: () => void }
      ).__E2E_FINISH_PLAN__(),
    );
    await expect(page.getByTestId("editor-autolevel-state")).toHaveText(
      "+6 dB → −16 LUFS",
    );
  });

  test("glideren flytter tallet og tegner bølgeformen på nytt — advarselskant over taket", async ({
    page,
  }) => {
    await openEditor(page, {
      editor_level_plan: PLAN_6,
      editor_peaks: FLAT_PEAKS,
    });
    await expect(page.getByTestId("editor-autolevel-state")).toHaveText(
      "+6 dB → −16 LUFS",
    );
    // +6 dB × 0,3 = 0,6: under taket, ingen kant. Tegningen vet om gevinsten.
    await expect.poll(() => canvasAttr(page, "data-gain")).toBe("1.995");
    await expect.poll(() => canvasAttr(page, "data-over")).toBe("0");

    // Glideren på +6: 12 dB × 0,3 = 1,19 → over taket, og bølgeformen er tegnet på nytt.
    await setSlider(page, 6);
    await expect(page.getByTestId("editor-level-value")).toHaveText("+6 dB");
    await expect(page.getByTestId("editor-autolevel-state")).toHaveText(
      "+12 dB → −16 LUFS",
    );
    await expect.poll(() => canvasAttr(page, "data-gain")).toBe("3.981");
    await expect
      .poll(async () => Number(await canvasAttr(page, "data-over")))
      .toBeGreaterThan(0);

    // Dobbeltklikk nullstiller.
    await page.getByTestId("editor-level-slider").dblclick();
    await expect(page.getByTestId("editor-level-value")).toHaveText("0 dB");
    await expect.poll(() => canvasAttr(page, "data-over")).toBe("0");
  });

  test("tastaturet flytter en halv dB", async ({ page }) => {
    await openEditor(page, { editor_level_plan: PLAN_6 });
    const slider = page.getByTestId("editor-level-slider");
    await slider.focus();
    await page.keyboard.press("ArrowRight");
    await expect(page.getByTestId("editor-level-value")).toHaveText("+0,5 dB");
    await page.keyboard.press("ArrowLeft");
    await page.keyboard.press("ArrowLeft");
    await expect(page.getByTestId("editor-level-value")).toHaveText("−0,5 dB");
  });

  test("Auto av: glideren er rå gevinst (−12…+24 dB), og tallet på knappen er borte", async ({
    page,
  }) => {
    await openEditor(page, { editor_level_plan: PLAN_6 });
    await page.getByTestId("editor-autolevel").click();
    await expect(page.getByTestId("editor-autolevel")).toHaveAttribute(
      "aria-pressed",
      "false",
    );
    await expect(page.getByTestId("editor-autolevel-state")).toHaveCount(0);
    const slider = page.getByTestId("editor-level-slider");
    await expect(slider).toHaveAttribute("min", "-12");
    await expect(slider).toHaveAttribute("max", "24");
    await setSlider(page, 3);
    await expect(page.getByTestId("editor-level-value")).toHaveText("+3 dB");
    await expect.poll(() => canvasAttr(page, "data-gain")).toBe("1.413");
  });

  test("en bakende uten kommandoen: Auto-nivå står der, uten tall og uten feil", async ({
    page,
  }) => {
    await openEditor(page, { editor_level_plan: null });
    await expect(page.getByTestId("editor-autolevel")).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    await expect(page.getByTestId("editor-autolevel-state")).toHaveCount(0);
    await expect(page.getByTestId("editor-level-slider")).toBeVisible();
  });

  test("glideren er en live melding mens det spiller — ingen ny kjede", async ({
    page,
  }) => {
    await openEditor(page, { editor_level_plan: PLAN_6 });
    await page.getByTestId("editor-play").click();
    await expect(page.getByTestId("editor-play")).toHaveAttribute(
      "aria-label",
      "Pause",
    );
    const chains = () =>
      page.evaluate(
        () =>
          (
            window as unknown as {
              __E2E_LISTEN__: Array<{ cmd: string }>;
            }
          ).__E2E_LISTEN__.filter((c) => c.cmd === "chain").length,
      );
    const before = await chains();
    await setSlider(page, 2);
    await expect
      .poll(() =>
        page.evaluate(
          () =>
            (window as unknown as { __E2E_GAINS__?: number[] }).__E2E_GAINS__,
        ),
      )
      .toEqual([8]);
    expect(await chains()).toBe(before);
  });

  test("nivåvalget følger eksporten, og eksportarket sier det samme", async ({
    page,
  }) => {
    await openEditor(page, { editor_level_plan: PLAN_6 });
    await setSlider(page, -1.5);
    await page.getByTestId("editor-export-open").click();
    await expect(page.getByTestId("export-sub")).toContainText(
      "Auto-nivå +4,5 dB",
    );
    await page.getByTestId("editor-export-go").click();
    await expect(page.getByTestId("editor-exported")).toBeVisible();
    const sent = await page.evaluate(
      () =>
        (
          window as unknown as {
            __E2E_EXPORTS__: Array<Record<string, unknown>>;
          }
        ).__E2E_EXPORTS__[0],
    );
    expect(sent).toMatchObject({ autoLevel: true, trimDb: -1.5 });
  });
});

test.describe("bredden", () => {
  test("ved 1600 px tar bølgeformen vinduets bredde, ikke lesebredden", async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1600, height: 1000 });
    await openEditor(page);
    const main = await page.getByTestId("main").boundingBox();
    const wave = await page.getByTestId("editor-wave").boundingBox();
    if (!main || !wave) throw new Error("ingen boks");
    // Lesebredden var 1040 px; nå er det vinduet minus sidegatene (≤ 48 px hver).
    expect(wave.width).toBeGreaterThan(1400);
    expect(wave.width).toBeGreaterThan(1040);
    expect(main.width - wave.width).toBeLessThanOrEqual(2 * 48 + 8);
    await expect(page.getByTestId("main")).toHaveAttribute(
      "data-editor",
      "true",
    );
  });

  test("biblioteket beholder lesebredden", async ({ page }) => {
    await page.setViewportSize({ width: 1600, height: 1000 });
    await boot(page, {
      fixtures: editorFixtures(),
      settings: SETTLED_SETTINGS,
      goto: "recordings",
    });
    await expect(page.getByTestId("main")).not.toHaveAttribute(
      "data-editor",
      "true",
    );
  });

  test("verktøyraden brytes under ~900 px: kutt over lyd", async ({ page }) => {
    await page.setViewportSize({ width: 800, height: 1000 });
    await openEditor(page);
    const cut = await page.getByTestId("editor-tools").boundingBox();
    const sound = await page.getByTestId("editor-sound").boundingBox();
    if (!cut || !sound) throw new Error("ingen boks");
    expect(sound.y).toBeGreaterThan(cut.y + cut.height - 1);
  });

  test("bred og med høyde: raden står side om side, kutt til venstre", async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1600, height: 1000 });
    await openEditor(page);
    const cut = await page.getByTestId("editor-tools").boundingBox();
    const sound = await page.getByTestId("editor-sound").boundingBox();
    if (!cut || !sound) throw new Error("ingen boks");
    expect(sound.x).toBeGreaterThan(cut.x + cut.width - 1);
  });
});
