/**
 * Lisensfila vises inne i den alltid mørke appen. Den fulgte OS-ets lys/mørk
 * (v0.37.0) og ble enten et hvitt blink eller mørk tekst på mørk bunn. Denne
 * vakten holder den på appens mørke tema, med lesbar kontrast.
 */
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const html = readFileSync(
  new URL("../src-tauri/resources/THIRD-PARTY-NOTICES.html", import.meta.url),
  "utf8",
);

/** WCAG relativ luminans for #rrggbb. */
function luminance(hex) {
  const [r, g, b] = [1, 3, 5].map((i) => {
    const c = parseInt(hex.slice(i, i + 2), 16) / 255;
    return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

function contrast(a, b) {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
}

describe("THIRD-PARTY-NOTICES.html", () => {
  it("følger appens mørke tema, ikke OS-et", () => {
    expect(html).toContain("color-scheme: dark");
    expect(html).not.toContain("prefers-color-scheme");
  });

  it("tekst, kodeblokker og lenker har god kontrast (≥ 4.5:1)", () => {
    const body =
      /body \{[^}]*color: (#[0-9a-f]{6}); background: (#[0-9a-f]{6})/.exec(
        html,
      );
    const pre =
      /pre \{[^}]*background: (#[0-9a-f]{6}); color: (#[0-9a-f]{6})/.exec(html);
    const link = /a \{ color: (#[0-9a-f]{6}); \}/.exec(html);
    expect(body && pre && link).toBeTruthy();
    expect(contrast(body[1], body[2])).toBeGreaterThanOrEqual(4.5);
    expect(contrast(pre[2], pre[1])).toBeGreaterThanOrEqual(4.5);
    expect(contrast(link[1], body[2])).toBeGreaterThanOrEqual(4.5);
  });
});
