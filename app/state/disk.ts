/**
 * Hvor mye plass er det igjen — i MINUTTER opptak, ikke i gigabyte.
 *
 * «412 GB ledig» svarer ikke på spørsmålet. «Plass til 1 time og 40 minutter»
 * gjør det, og det er den formen statuslinjens `lowdisk` trenger for i det
 * hele tatt å kunne stilles opp mot «neste opptak er 90 minutter».
 *
 * Tallet er hvor lenge ETT opptak kan gå før det ikke lenger er plass til å
 * gjøre det ferdig. Derfor regnes det på det som faktisk skrives mens det tas
 * opp, ikke på størrelsen den ferdige fila får: lyden er ukomprimert WAV
 * underveis uansett valgt format, og den ferdige fila lages ved siden av før
 * WAV-en slettes. Med MP3-størrelsen alene sa appen «plass til 4 timer» der
 * opptakeren var i ferd med å stoppe.
 */

import { signal } from "@preact/signals";

import { settings, type Settings } from "./settings";

/** Ledige byte på lagringsdisken, eller `null` før første lesning. */
export const diskFreeBytes = signal<number | null>(null);

/**
 * Samplingsraten vi ESTIMERER med. `auto` tar opp i enhetens egen rate, som
 * ingen kan vite uten å åpne enheten — 48 kHz er anslaget legacy også bruker.
 */
export function estimatedSampleRateHz(mode: string | null | undefined): number {
  if (mode === "r44100") return 44100;
  if (mode === "r96000") return 96000;
  return 48000;
}

/** Plassen opptakeren holder av og stopper ved
 *  (`MIN_DISK_AUDIO_BYTES` i `crates/sundayrec-core/src/preflight.rs`). */
export const RECORDER_HEADROOM_BYTES = 500 * 1024 * 1024;

/** Kilobit per sekund bildet får av koderen: `default_video_bitrate_kbps` i
 *  `crates/sundayrec-core/src/editor.rs`, og halvannen gang så mye ved 60 b/s. */
const VIDEO_KBPS: Record<Settings["videoQuality"], number> = {
  "720p30": 6_000,
  "1080p30": 12_000,
  "1080p60": 18_000,
};

/** Kilobit per sekund den FERDIGE lydfila bruker, gitt innstillingene. */
function deliveredKbps(s: Settings, captureKbps: number): number {
  const format = (s.format ?? "mp3").toLowerCase();
  // FLAC krymper noe, men hvor mye avhenger av lyden. Opptakeren regner også
  // med full størrelse (`delivery_fits_beside_capture`).
  if (format === "wav" || format === "flac") return captureKbps;
  const bitrate = parseInt(String(s.bitrate ?? 256), 10);
  return Number.isFinite(bitrate) && bitrate > 0 ? bitrate : 256;
}

/**
 * Kilobit per sekund et opptak legger beslag på til det er ferdig: lyden slik
 * den tas opp (16 bit, regnet som to kanaler, som `planned_capture_bytes`),
 * den ferdige lyden, og med kamera bildet to ganger, siden videofila settes
 * sammen ved siden av råopptaket.
 */
export function kbpsFor(s: Settings): number {
  const capture = Math.round(
    (estimatedSampleRateHz(s.sampleRateMode) * 2 * 16) / 1000,
  );
  const video =
    s.videoEnabled === true && (s.videoDeviceName ?? "").trim() !== ""
      ? (VIDEO_KBPS[s.videoQuality] ?? VIDEO_KBPS["1080p30"]) * 2
      : 0;
  return capture + deliveredKbps(s, capture) + video;
}

/** Minutter opptak `freeBytes` holder til, eller `null` når vi ikke vet. */
export function roomMinutes(
  freeBytes: number | null,
  kbps: number,
): number | null {
  if (freeBytes === null || !Number.isFinite(freeBytes) || freeBytes < 0)
    return null;
  if (!Number.isFinite(kbps) || kbps <= 0) return null;
  const usable = Math.max(0, freeBytes - RECORDER_HEADROOM_BYTES);
  // kbps · 125 = byte per sekund (1000 bit / 8).
  return Math.floor(usable / (kbps * 125) / 60);
}

/** Minutter det er plass til nå, gitt innstillingene som gjelder. */
export function currentRoomMinutes(): number | null {
  return roomMinutes(diskFreeBytes.value, kbpsFor(settings.value));
}

/**
 * Les ledig plass. En feilet lesning lar den forrige verdien stå: at en IPC
 * bommet er ikke bevis for at disken er full — eller for at den er tom.
 */
export async function refreshDiskSpace(): Promise<void> {
  try {
    const disk = await window.api.getDiskSpace();
    const free = disk?.freeBytes;
    diskFreeBytes.value =
      typeof free === "number" && Number.isFinite(free) ? free : null;
  } catch (err) {
    console.warn("[disk] kunne ikke lese ledig plass:", err);
  }
}

/** Hvor ofte disken leses på nytt. Et opptak spiser plass i minutter, ikke
 *  sekunder — hyppigere ville vært en IPC per frame uten ny informasjon. */
const POLL_MS = 60_000;

let dispose: (() => void) | null = null;

export function initDisk(): () => void {
  if (dispose) return dispose;
  void refreshDiskSpace();
  const poll = setInterval(() => void refreshDiskSpace(), POLL_MS);
  dispose = () => {
    clearInterval(poll);
    dispose = null;
  };
  return dispose;
}
