import { expect, type Page } from "@playwright/test";

/**
 * «Låst skjerm»: siden ruller aldri. `<main>` skal ikke ha mer innhold enn
 * høyde — det som er langt ruller i sin egen boks (listen, et gardin).
 * Gjenbrukes av alle flatene (Opptak, Bibliotek, Innstillinger, Redigering).
 */
export const LOCKED_VIEWPORTS = [
  { width: 1440, height: 900 },
  { width: 1280, height: 720 },
  // Minstestørrelsen (`minWidth`/`minHeight` i tauri.conf.json).
  { width: 960, height: 640 },
] as const;

export async function expectNoPageScroll(
  page: Page,
  where: string,
): Promise<void> {
  const m = await page.evaluate(() => {
    const main = document.querySelector("main")!;
    return {
      main: [main.scrollHeight, main.clientHeight],
      doc: [
        document.documentElement.scrollHeight,
        document.documentElement.clientHeight,
      ],
    };
  });
  expect(
    m.main[0],
    `${where}: <main> ruller (scrollHeight ${m.main[0]} > clientHeight ${m.main[1]})`,
  ).toBeLessThanOrEqual(m.main[1]! + 1);
  expect(
    m.doc[0],
    `${where}: dokumentet ruller (${m.doc[0]} > ${m.doc[1]})`,
  ).toBeLessThanOrEqual(m.doc[1]! + 1);
}
