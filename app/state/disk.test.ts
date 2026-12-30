/** «Plass til hvor lenge?» — regnestykket, uten IPC. */

import { describe, expect, it } from "vitest";

import { SETTINGS_DEFAULTS } from "@lib/settings-defaults";

import {
  estimatedSampleRateHz,
  kbpsFor,
  RECORDER_HEADROOM_BYTES,
  roomMinutes,
} from "./disk";

const base = SETTINGS_DEFAULTS;

describe("estimatedSampleRateHz", () => {
  it("kjenner de tre modusene, og gjetter 48 kHz for auto", () => {
    expect(estimatedSampleRateHz("r44100")).toBe(44100);
    expect(estimatedSampleRateHz("r96000")).toBe(96000);
    expect(estimatedSampleRateHz("auto")).toBe(48000);
    expect(estimatedSampleRateHz(null)).toBe(48000);
  });
});

describe("kbpsFor", () => {
  // Lyden skrives som WAV mens det tas opp: 48 000 · 2 · 16 / 1000.
  const WAV = 1536;

  it("regner med WAV-en som skrives, ikke bare MP3-fila den blir", () => {
    expect(kbpsFor({ ...base, format: "mp3", bitrate: "192" })).toBe(WAV + 192);
  });

  it("en ubrukelig bitrate faller tilbake på 256", () => {
    expect(kbpsFor({ ...base, format: "mp3", bitrate: "" })).toBe(WAV + 256);
  });

  it("wav og flac trenger plass til hele opptaket en gang til", () => {
    expect(kbpsFor({ ...base, format: "wav" })).toBe(WAV * 2);
    expect(kbpsFor({ ...base, format: "flac" })).toBe(WAV * 2);
    expect(kbpsFor({ ...base, format: "wav", sampleRateMode: "r96000" })).toBe(
      WAV * 4,
    );
  });

  it("tar med bildet når et kamera er på", () => {
    const camera = {
      ...base,
      format: "mp3" as const,
      bitrate: "256",
      videoEnabled: true,
      videoDeviceName: "FaceTime HD",
    };
    const audio = WAV + 256;
    expect(kbpsFor(camera)).toBe(audio + 24_000);
    expect(kbpsFor({ ...camera, videoQuality: "720p30" })).toBe(audio + 12_000);
    expect(kbpsFor({ ...camera, videoQuality: "1080p60" })).toBe(
      audio + 36_000,
    );
    // Uten et valgt kamera tar opptakeren bare lyd (`recorder/opts.rs`).
    expect(kbpsFor({ ...camera, videoDeviceName: null })).toBe(audio);
  });
});

describe("roomMinutes", () => {
  it("regner byte om til minutter opptak, utenom det opptakeren holder av", () => {
    // 256 kbps = 32 000 byte/s. En time = 115 200 000 byte.
    const hour = RECORDER_HEADROOM_BYTES + 115_200_000;
    expect(roomMinutes(hour, 256)).toBe(60);
    // Runder NED: å love ett minutt for mye er verre enn ett for lite.
    expect(roomMinutes(hour - 1, 256)).toBe(59);
  });

  it("er 0 der opptakeren stopper", () => {
    expect(roomMinutes(RECORDER_HEADROOM_BYTES, 256)).toBe(0);
    expect(roomMinutes(1000, 256)).toBe(0);
  });

  it("er `null` når vi ikke vet — aldri 0, som ville betydd «full disk»", () => {
    expect(roomMinutes(null, 256)).toBeNull();
    expect(roomMinutes(NaN, 256)).toBeNull();
    expect(roomMinutes(1000, 0)).toBeNull();
  });

  it("advarselen kommer før opptakeren stopper", () => {
    // 1,5 GB med MP3: under to timer igjen. Før sa appen tretten timer.
    const kbps = kbpsFor({ ...base, format: "mp3", bitrate: "256" });
    expect(roomMinutes(1_500_000_000, kbps)).toBeLessThan(120);
  });
});
