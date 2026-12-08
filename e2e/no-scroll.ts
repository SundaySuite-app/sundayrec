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

/**
 * Ingen knapp stikker ut av boksen sin. Kortet «Slått av for SundayRec» hadde
 * en «Åpne systeminnstillinger» som gikk 18 px ut over kanten (v0.37.0) — det
 * så ingen test, fordi ingenting rullet. Sammenlignet med nærmeste forelder som
 * har en egen boks; foreldre som selv ruller sidelengs (faner) er unntatt.
 */
export async function expectNoButtonOverflow(
  page: Page,
  where: string,
): Promise<void> {
  const out = await page.evaluate(() => {
    const bad: string[] = [];
    for (const b of Array.from(document.querySelectorAll("button"))) {
      const r = b.getBoundingClientRect();
      if (r.width < 2 || r.height < 2) continue; // sr-only, skjult
      // Plassert med vilje utenfor flyten (dra-håndtak, hjørneknapper):
      // forelderen er ikke boksen deres.
      const pos = getComputedStyle(b).position;
      if (pos === "absolute" || pos === "fixed") continue;
      let p = b.parentElement;
      while (p && getComputedStyle(p).display === "contents") {
        p = p.parentElement;
      }
      if (!p) continue;
      const ox = getComputedStyle(p).overflowX;
      if (ox === "auto" || ox === "scroll") continue;
      const q = p.getBoundingClientRect();
      if (r.left < q.left - 1 || r.right > q.right + 1) {
        const id = b.dataset.testid ?? b.textContent?.trim().slice(0, 30);
        bad.push(`${id} (${Math.round(r.right - q.right)} px)`);
      }
    }
    return bad;
  });
  expect(out, `${where}: knapper utenfor forelderen`).toEqual([]);
}
