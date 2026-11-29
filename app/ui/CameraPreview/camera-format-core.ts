/**
 * Formatet kameraet FAKTISK leverer og opptaket FAKTISK skriver — og teksten
 * på chipen som sier det.
 *
 * ## Kontrakten med bakenden
 *
 * Tauri-hendelsen `camera://format` og kommandoen `camera_current_format`
 * (→ `CameraFormat | null`) bærer samme form.
 *
 * ⚠️ Typen er håndskrevet HER inntil bakenden eksporterer `CameraFormat` med
 * ts-rs til `legacy/bindings/CameraFormat.ts` (`npm run bindings`). Da byttes
 * `interface CameraFormat` under mot `import type { CameraFormat } from
 * "@legacy/bindings/CameraFormat"` — feltene er avtalt like.
 *
 * ## Hvorfor chipen bare vises når formatet er kjent
 *
 * Preview-JPEG-en er ≤ 640 px og kan være nedskalert; dens størrelse er IKKE
 * opptakets. En chip som leste bredden av bildet ville påstått noe vi ikke vet.
 * Uten `CameraFormat` står bildet uten chip.
 */

export interface CameraFormat {
  width: number;
  height: number;
  fpsActual: number;
  fpsTarget: number;
  pixelFormat: string;
  codec: string | null;
  flip: boolean;
  requestedQuality: string | null;
  mismatch: boolean;
  previewFps: number;
  previewReduced: boolean;
}

/** Ren, tåler søppel fra bakenden: ugyldig form ⇒ `null` (ingen chip). */
export function parseCameraFormat(raw: unknown): CameraFormat | null {
  if (!raw || typeof raw !== "object") return null;
  const o = raw as Record<string, unknown>;
  const num = (v: unknown, d = 0): number =>
    typeof v === "number" && Number.isFinite(v) ? v : d;
  const width = num(o.width);
  const height = num(o.height);
  if (width <= 0 || height <= 0) return null;
  return {
    width,
    height,
    fpsActual: num(o.fpsActual),
    fpsTarget: num(o.fpsTarget),
    pixelFormat: typeof o.pixelFormat === "string" ? o.pixelFormat : "",
    codec: typeof o.codec === "string" ? o.codec : null,
    flip: o.flip === true,
    requestedQuality:
      typeof o.requestedQuality === "string" ? o.requestedQuality : null,
    mismatch: o.mismatch === true,
    previewFps: num(o.previewFps),
    previewReduced: o.previewReduced === true,
  };
}

const KNOWN_RATIOS: ReadonlyArray<{ name: string; value: number }> = [
  { name: "16:9", value: 16 / 9 },
  { name: "4:3", value: 4 / 3 },
  { name: "21:9", value: 21 / 9 },
  { name: "1:1", value: 1 },
  { name: "9:16", value: 9 / 16 },
  { name: "3:2", value: 3 / 2 },
  { name: "16:10", value: 16 / 10 },
  { name: "3:4", value: 3 / 4 },
];

/** Hvor nær (relativt) et mål må være et kjent forhold: 1366×768 ⇒ 16:9. */
const RATIO_TOLERANCE = 0.02;

function gcd(a: number, b: number): number {
  return b === 0 ? a : gcd(b, a % b);
}

/** `1920×1080` ⇒ «16:9»; ukjent forhold ⇒ redusert «W:H». */
export function aspectLabel(width: number, height: number): string {
  const w = Math.round(width);
  const h = Math.round(height);
  if (!(w > 0 && h > 0)) return "";
  const ratio = w / h;
  for (const k of KNOWN_RATIOS) {
    if (Math.abs(ratio - k.value) / k.value <= RATIO_TOLERANCE) return k.name;
  }
  const d = gcd(w, h);
  const rw = w / d;
  const rh = h / d;
  // Et «redusert» forhold som 683:384 forteller ingen noe: da står de rå tallene.
  return rw > 100 || rh > 100 ? `${w}:${h}` : `${rw}:${rh}`;
}

/** 29,97 ⇒ «30», 59,94 ⇒ «60»; faller til målet når målingen mangler. */
export function fpsLabel(fpsActual: number, fpsTarget: number): string | null {
  const fps = fpsActual > 0 ? fpsActual : fpsTarget;
  return fps > 0 ? String(Math.round(fps)) : null;
}

/** «1920×1080 · 16:9 · 30 fps». */
export function formatChipText(f: CameraFormat): string {
  const parts = [`${f.width}×${f.height}`, aspectLabel(f.width, f.height)];
  const fps = fpsLabel(f.fpsActual, f.fpsTarget);
  if (fps) parts.push(`${fps} fps`);
  return parts.join(" · ");
}

/** «1080p30» ⇒ «1080p»: tooltipen sier oppløsningen som ble valgt, ikke bildefrekvensen. */
export function requestedResolution(q: string | null): string | null {
  if (!q) return null;
  const m = /^(\d+p)\d*$/i.exec(q.trim());
  return m ? m[1] : q.trim() || null;
}

export interface FormatChipView {
  text: string;
  mismatch: boolean;
  /** `size` til «Kameraet gir {got} (valgt {want})». */
  got: string;
  want: string | null;
  reduced: boolean;
}

export function formatChipView(f: CameraFormat): FormatChipView {
  return {
    text: formatChipText(f),
    mismatch: f.mismatch,
    got: `${f.width}×${f.height}`,
    want: requestedResolution(f.requestedQuality),
    reduced: f.previewReduced,
  };
}

/** Sideforholdet til kamerabildet som CSS (`w / h`) — formatets, ellers `null`. */
export function formatAspect(f: CameraFormat | null): string | null {
  return f ? `${f.width} / ${f.height}` : null;
}
