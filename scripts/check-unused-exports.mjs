// Død kode på skjermsiden: et eksportert navn som ingen andre steder i appen
// nevner. Verken tsc eller eslint sier fra om det, for et eksportert navn kan i
// prinsippet brukes utenfra. Her finnes det ikke noe utenfor `app/`.
//
//   node scripts/check-unused-exports.mjs
//
// METODE: alle `export`-navn i `app/` (uten tester) samles, kommentarer og
// strenger tas bort, og så telles hvor ofte navnet står i kildekoden til appen.
// Én gang betyr bare selve erklæringen. Bruk i en test teller ikke: kode som
// bare testen kjører, er død kode med test.
//
// Regelen er bevisst snill. To ulike ting med samme navn skjuler hverandre, så
// den kan overse død kode, men den feiler ikke på kode som er i bruk.
//
// Skal noe stå selv om bare testene bruker det (nullstilling av tilstand mellom
// tester, for eksempel), legges navnet i TEST_ONLY med en grunn.

import { readFileSync, readdirSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");

/** Navn bare testene bruker, og hvorfor de likevel skal stå. */
const TEST_ONLY = new Map([
  ["__resetListenWarnings", "nullstiller tilstand mellom tester"],
  ["cancelAllDialogs", "nullstiller tilstand mellom tester"],
  ["cancelSavePending", "nullstiller tilstand mellom tester"],
  ["clearBanners", "nullstiller tilstand mellom tester"],
  ["clearToasts", "nullstiller tilstand mellom tester"],
  ["fakeListen", "hjelper for testene i app/editor"],
  ["handleTrayAction", "ruter en menylinjehandling uten Tauri"],
  ["isFollowSuspended", "leser en privat tilstand i utsnittet"],
  ["runHydration", "kjører rekkefølgetabellen for oppstart"],
  ["TRAY_ACTION_IDS", "holder ruten og Rust-lista i takt"],
  ["vuFeedSubscriberCount", "teller abonnenter på nivåmåleren"],
  ["EXPORT_PHASES", "holder fasekodene i takt med Rust"],
  ["ZONE_POS", "holder sonene i takt med stilarket"],
]);

function sources(dir) {
  return readdirSync(dir, { withFileTypes: true }).flatMap((e) => {
    const path = join(dir, e.name);
    if (e.isDirectory()) return sources(path);
    return /\.tsx?$/.test(e.name) && !/\.(test|d)\.tsx?$/.test(e.name)
      ? [path]
      : [];
  });
}

/**
 * Kommentarer og vanlige strenger ut, i ett pass: `"audio/*"` er ikke starten
 * på en kommentar, og et hermetegn i en kommentar er ikke starten på en streng.
 * Malstrenger blir stående, fordi `${…}` er kode.
 */
function code(text) {
  return text.replace(
    /"(?:\\.|[^"\\\n])*"|\/\*[\s\S]*?\*\/|(?<![:\\])\/\/[^\n]*/g,
    " ",
  );
}

const files = sources(join(root, "app")).map((path) => ({
  path: relative(root, path),
  text: code(readFileSync(path, "utf8")),
}));

const count = new Map();
for (const { text } of files)
  for (const [word] of text.matchAll(/[A-Za-z_$][\w$]*/g))
    count.set(word, (count.get(word) ?? 0) + 1);

const DECLARED =
  /^export (?:default )?(?:declare )?(?:async )?(?:function\*?|const|let|class|interface|type|enum) ([A-Za-z_$][\w$]*)/gm;

const unused = [];
const exported = new Set();
for (const { path, text } of files)
  for (const [, name] of text.matchAll(DECLARED)) {
    exported.add(name);
    if (count.get(name) === 1 && !TEST_ONLY.has(name))
      unused.push(`${path}: ${name}`);
  }

const stale = [...TEST_ONLY.keys()].filter(
  (name) => !exported.has(name) || count.get(name) > 1,
);

if (exported.size < 100) {
  console.error(`✗ Fant bare ${exported.size} eksporter. Sjekken måler ikke.`);
  process.exit(1);
}
if (unused.length || stale.length) {
  for (const line of unused.sort()) console.error(`✗ ubrukt eksport: ${line}`);
  for (const name of stale)
    console.error(`✗ ${name} trenger ikke lenger å stå i TEST_ONLY`);
  console.error(
    "\nSlett koden og testen av den, eller koble den til der den mangler.",
  );
  process.exit(1);
}
console.log(`✓ ${exported.size} eksporterte navn, alle i bruk.`);
