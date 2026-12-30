import { describe, expect, it } from "vitest";
import { SETTINGS_DEFAULTS } from "@lib/settings-defaults";

import { channelPairFor, channelPairs, qualityIdFor } from "./decisions-core";
import type { Settings } from "../../state/settings";

function withSettings(patch: Partial<Settings>): Settings {
  return { ...SETTINGS_DEFAULTS, ...patch };
}

describe("qualityIdFor", () => {
  it.each([
    ["flac", "flac"],
    ["wav", "wav"],
  ] as const)("%s er ett av kortene", (format, id) => {
    expect(qualityIdFor({ ...SETTINGS_DEFAULTS, format })).toBe(id);
  });

  it("mp3 er kortet bare med 256 — ellers er profilen egendefinert", () => {
    expect(qualityIdFor(withSettings({ format: "mp3", bitrate: "256" }))).toBe(
      "mp3",
    );
    expect(
      qualityIdFor(withSettings({ format: "mp3", bitrate: "192" })),
    ).toBeNull();
    expect(qualityIdFor(withSettings({ format: "aac" }))).toBeNull();
  });

  it("bitraten teller IKKE for flac og wav", () => {
    // De er tapsfrie; `bitrate` er en rest fra mp3-veien og skal ikke gjøre
    // en FLAC-profil «egendefinert».
    expect(
      qualityIdFor({ ...SETTINGS_DEFAULTS, format: "flac", bitrate: "128" }),
    ).toBe("flac");
  });
});

describe("channelPairs", () => {
  it("gir venstre kanal i hvert par, 0-indeksert", () => {
    expect(channelPairs(8)).toEqual([0, 2, 4, 6]);
  });

  it("lar en odde siste kanal falle ut — den har ingen partner", () => {
    expect(channelPairs(5)).toEqual([0, 2]);
  });

  it("en stereo- eller monoenhet har ingen par å velge mellom", () => {
    expect(channelPairs(2)).toEqual([0]);
    expect(channelPairs(1)).toEqual([]);
    expect(channelPairs(0)).toEqual([]);
  });
});

describe("channelPairFor", () => {
  it("gir null uten lagret kartlegging", () => {
    expect(channelPairFor(SETTINGS_DEFAULTS, "x32")).toBeNull();
  });

  it("legger til 1 på begge — brukeren teller fra 1", () => {
    expect(
      channelPairFor(
        {
          ...SETTINGS_DEFAULTS,
          deviceChannels: { x32: { channelL: 0, channelR: 1 } },
        },
        "x32",
      ),
    ).toEqual({ l: 1, r: 2 });
  });
});
