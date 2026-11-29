/**
 * Formatet kameraet FAKTISK leverer og opptaket FAKTISK skriver — og teksten
 * på chipen som sier det.
 *
 * ## Kontrakten med bakenden
 *
 * Tauri-hendelsen `camera://format` og kommandoen `camera_current_format`
 * bærer samme form: `CameraFormatUpdate` = `{ seq, format }`. `format: null`
 * betyr «ingen kameraøkt» (siden rydder chipen og sideforholdet). `seq` stiger
 * med hver endring i bakenden; hendelser og kommandosvar kan lande i hvilken
 * som helst rekkefølge, så siden beholder bare det som har høyere `seq` enn
 * det den allerede har sett ([`nextFormatState`]).
 *
 * Typene er generert av ts-rs (`legacy/bindings/CameraFormat.ts`).
 *
 * ## Hvorfor chipen bare vises når formatet er kjent
 *
 * Preview-JPEG-en er ≤ 1280 px og kan være nedskalert; dens størrelse er IKKE
 * opptakets. En chip som leste bredden av bildet ville påstått noe vi ikke vet.
 * Uten `CameraFormat` står bildet uten chip.
 */

import type {
  CameraFormat,
  CameraFormatUpdate,
} from "@legacy/bindings/CameraFormat";

export type { CameraFormat, CameraFormatUpdate };

/** Det siden har sett: høyeste `seq` og formatet som hørte til. */
export interface FormatState {
  seq: number;
  format: CameraFormat | null;
}

export const NO_FORMAT: FormatState = { seq: 0, format: null };

/** Ren, tåler søppel: ugyldig form ⇒ `null` (ignoreres, rører ikke tilstanden). */
export function parseCameraFormatUpdate(
  raw: unknown,
): { seq: number; format: CameraFormat | null } | null {
  if (!raw || typeof raw !== "object") return null;
  const o = raw as Record<string, unknown>;
  if (typeof o.seq !== "number" || !Number.isFinite(o.seq)) return null;
  // `format: null` er signalet «ryddet»; en ugyldig form er søppel.
  if (o.format === null) return { seq: o.seq, format: null };
  const format = parseCameraFormat(o.format);
  return format ? { seq: o.seq, format } : null;
}

/**
 * Neste tilstand etter en hendelse/et svar: bare et høyere `seq` vinner. Et
 * forsinket, eldre svar (idle-format etter at opptaket tok over, eller etter en
 * rydding) kan aldri overskrive noe nyere.
 */
export function nextFormatState(cur: FormatState, raw: unknown): FormatState {
  const u = parseCameraFormatUpdate(raw);
  return u && u.seq > cur.seq ? u : cur;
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

/** 29,97 ⇒ «30», 59,94 ⇒ «60»; faller til `fallback` når `fps` mangler. */
export function fpsLabel(fps: number, fallback: number): string | null {
  const v = fps > 0 ? fps : fallback;
  return v > 0 ? String(Math.round(v)) : null;
}

/**
 * Bildefrekvensen chipen sier: den FILEN skrives med (`fpsTarget`, konstant
 * utrate), både under opptak og i hvile — chipen hopper da ikke når opptaket
 * starter, og den er alltid det brukeren faktisk får. Hva kameraet selv gir
 * (`fpsActual`) står i tooltipen når det avviker ([`fpsNote`]); bare når
 * målet er ukjent (0) står kameraets egen rate på chipen.
 */
export function chipFps(f: CameraFormat): string | null {
  return fpsLabel(f.fpsTarget, f.fpsActual);
}

/** Kameraets rate avviker fra filens: de to tallene til tooltipen, ellers `null`. */
export function fpsNote(
  f: CameraFormat,
): { camera: string; target: string } | null {
  if (!(f.fpsActual > 0 && f.fpsTarget > 0)) return null;
  // 29,97 mot 30 er samme rate; 24 mot 30 er det ikke.
  if (Math.abs(f.fpsActual - f.fpsTarget) < 0.5) return null;
  return {
    camera: String(Math.round(f.fpsActual * 10) / 10),
    target: String(Math.round(f.fpsTarget * 10) / 10),
  };
}

/** «1920×1080 · 16:9 · 30 fps». */
export function formatChipText(f: CameraFormat): string {
  const parts = [`${f.width}×${f.height}`, aspectLabel(f.width, f.height)];
  const fps = chipFps(f);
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
  /** Kameraets rate ≠ filens rate (tooltip), ellers `null`. */
  fps: { camera: string; target: string } | null;
}

export function formatChipView(f: CameraFormat): FormatChipView {
  return {
    text: formatChipText(f),
    mismatch: f.mismatch,
    got: `${f.width}×${f.height}`,
    want: requestedResolution(f.requestedQuality),
    reduced: f.previewReduced,
    fps: fpsNote(f),
  };
}

/** Sideforholdet til kamerabildet som CSS (`w / h`) — formatets, ellers `null`. */
export function formatAspect(f: CameraFormat | null): string | null {
  return f ? `${f.width} / ${f.height}` : null;
}
