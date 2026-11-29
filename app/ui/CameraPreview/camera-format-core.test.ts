import { describe, expect, it } from "vitest";

import en from "@legacy/locales/en.json";
import no from "@legacy/locales/no.json";

import {
  aspectLabel,
  chipFps,
  formatAspect,
  formatChipText,
  formatChipView,
  fpsLabel,
  fpsNote,
  nextFormatState,
  NO_FORMAT,
  parseCameraFormat,
  parseCameraFormatUpdate,
  requestedResolution,
  type CameraFormat,
} from "./camera-format-core";
import { fitContain, outsideRoom, parseAspect } from "./monitor-fit";

const base: CameraFormat = {
  width: 1920,
  height: 1080,
  fpsActual: 29.97,
  fpsTarget: 30,
  pixelFormat: "nv12",
  codec: null,
  flip: false,
  requestedQuality: "1080p30",
  mismatch: false,
  previewFps: 4,
  previewReduced: false,
};

describe("aspectLabel", () => {
  it.each([
    [1920, 1080, "16:9"],
    [1280, 720, "16:9"],
    [1366, 768, "16:9"],
    [640, 480, "4:3"],
    [2560, 1080, "21:9"],
    [1080, 1080, "1:1"],
    [1080, 1920, "9:16"],
    [1280, 800, "16:10"],
    [1000, 300, "10:3"],
    [1013, 521, "1013:521"],
  ])("%i×%i ⇒ %s", (w, h, label) => {
    expect(aspectLabel(w, h)).toBe(label);
  });
});

describe("fpsLabel", () => {
  it("runder målt bildefrekvens", () => {
    expect(fpsLabel(29.97, 30)).toBe("30");
    expect(fpsLabel(59.94, 60)).toBe("60");
    expect(fpsLabel(23.976, 24)).toBe("24");
  });
  it("faller til målet, og utelates uten begge", () => {
    expect(fpsLabel(0, 25)).toBe("25");
    expect(fpsLabel(0, 0)).toBeNull();
  });
});

describe("chip-fps: filens rate, kameraets i tooltipen", () => {
  it("opptak og hvile: filens rate (målet) står på chipen", () => {
    const camera24 = { ...base, fpsActual: 24, fpsTarget: 30 };
    expect(chipFps(camera24)).toBe("30");
    expect(chipFps({ ...camera24, codec: "libx264" })).toBe("30");
    expect(formatChipText({ ...camera24, codec: "libx264" })).toContain(
      "30 fps",
    );
  });
  it("faller til kameraets rate bare når målet er ukjent", () => {
    expect(chipFps({ ...base, fpsTarget: 0, fpsActual: 25 })).toBe("25");
  });
  it("tooltip-notat bare når raten avviker", () => {
    expect(fpsNote(base)).toBeNull(); // 29,97 mot 30
    expect(fpsNote({ ...base, fpsActual: 24, fpsTarget: 30 })).toEqual({
      camera: "24",
      target: "30",
    });
    expect(fpsNote({ ...base, fpsActual: 0 })).toBeNull();
    expect(
      formatChipView({ ...base, fpsActual: 24, fpsTarget: 30 }).fps,
    ).toEqual({ camera: "24", target: "30" });
  });
});

describe("formatChipText", () => {
  it("W×H · forhold · fps", () => {
    expect(formatChipText(base)).toBe("1920×1080 · 16:9 · 30 fps");
  });
  it("uten fps når ukjent", () => {
    expect(formatChipText({ ...base, fpsActual: 0, fpsTarget: 0 })).toBe(
      "1920×1080 · 16:9",
    );
  });
});

describe("formatChipView / tooltip", () => {
  it("ingen avvik ⇒ ingen varsel", () => {
    const v = formatChipView(base);
    expect(v.mismatch).toBe(false);
    expect(v.reduced).toBe(false);
  });
  it("avvik bærer levert og valgt oppløsning", () => {
    const v = formatChipView({
      ...base,
      width: 1280,
      height: 720,
      mismatch: true,
    });
    expect(v.mismatch).toBe(true);
    expect(v.got).toBe("1280×720");
    expect(v.want).toBe("1080p");
    expect(requestedResolution("720p60")).toBe("720p");
    expect(requestedResolution(null)).toBeNull();
  });
  it("redusert forhåndsvisning er et eget flagg (bare tooltip)", () => {
    expect(formatChipView({ ...base, previewReduced: true }).reduced).toBe(
      true,
    );
  });
  it("katalogen har teksten i begge språk, med riktige plassholdere", () => {
    for (const cat of [no, en]) {
      const f = cat.app.record.format;
      expect(f.mismatch).toContain("{got}");
      expect(f.mismatch).toContain("{want}");
      expect(f.mismatchNoWant).toContain("{got}");
      expect(f.mismatchNoWant).not.toContain("{want}");
      expect(f.reduced.length).toBeGreaterThan(10);
      expect(f.fpsDiffers).toContain("{camera}");
      expect(f.fpsDiffers).toContain("{target}");
    }
    expect(no.app.record.format.mismatch).toBe(
      "Kameraet gir {got} (valgt {want})",
    );
  });
});

describe("parseCameraFormat", () => {
  it("godtar kontraktens form", () => {
    expect(parseCameraFormat(base)).toEqual(base);
  });
  it("søppel ⇒ null (ingen chip)", () => {
    expect(parseCameraFormat(null)).toBeNull();
    expect(parseCameraFormat("x")).toBeNull();
    expect(parseCameraFormat({ width: 0, height: 10 })).toBeNull();
  });
  it("formatets sideforhold går til CSS", () => {
    expect(formatAspect(base)).toBe("1920 / 1080");
    expect(formatAspect(null)).toBeNull();
  });
});

describe("seq: bare det nyeste vinner", () => {
  const upd = (seq: number, format: CameraFormat | null) => ({ seq, format });
  it("parseCameraFormatUpdate: format null er «ryddet», søppel ignoreres", () => {
    expect(parseCameraFormatUpdate(upd(3, null))).toEqual(upd(3, null));
    expect(parseCameraFormatUpdate(upd(4, base))).toEqual(upd(4, base));
    expect(parseCameraFormatUpdate(null)).toBeNull();
    expect(parseCameraFormatUpdate(base)).toBeNull(); // uten seq
    expect(parseCameraFormatUpdate({ seq: 1, format: "x" })).toBeNull();
  });
  it("et eldre svar overskriver aldri noe nyere", () => {
    let st = nextFormatState(NO_FORMAT, upd(5, { ...base, codec: "libx264" }));
    expect(st.format?.codec).toBe("libx264");
    // Det forsinkede idle-formatet (seq 4) lander etter opptaksformatet.
    st = nextFormatState(st, upd(4, base));
    expect(st.seq).toBe(5);
    expect(st.format?.codec).toBe("libx264");
    // En rydding med høyere seq vinner; et eldre format etter den gjør ikke.
    st = nextFormatState(st, upd(6, null));
    expect(st.format).toBeNull();
    st = nextFormatState(st, upd(5, base));
    expect(st.format).toBeNull();
    // Samme seq = samme melding: uendret.
    expect(nextFormatState(st, upd(6, base))).toBe(st);
  });
});

describe("monitor-fit", () => {
  it("parseAspect", () => {
    expect(parseAspect("1920 / 1080")).toBeCloseTo(16 / 9);
    expect(parseAspect(null)).toBeNull();
    expect(parseAspect("x")).toBeNull();
  });

  it("16:9 i en bred flate: marginer på sidene, HELE bildet", () => {
    const f = fitContain(1000, 400, 16 / 9);
    expect(f.h).toBe(400);
    expect(f.w).toBe(711);
    expect(f.mx).toBeCloseTo(144.5);
    expect(f.my).toBe(0);
    expect(outsideRoom(f)).toEqual({ top: false, bottom: false, right: true });
  });

  it("4:3 i samme flate gir mer sidemargin enn 16:9", () => {
    expect(fitContain(1000, 400, 4 / 3).mx).toBeGreaterThan(
      fitContain(1000, 400, 16 / 9).mx,
    );
  });

  it("16:9 i en høy flate: marginer over og under", () => {
    const f = fitContain(600, 600, 16 / 9);
    expect(f.w).toBe(600);
    expect(f.h).toBe(337);
    expect(outsideRoom(f)).toEqual({ top: true, bottom: true, right: false });
  });

  it("liten flate: ingen rom ⇒ alt innenfor", () => {
    const f = fitContain(300, 170, 16 / 9);
    expect(outsideRoom(f)).toEqual({ top: false, bottom: false, right: false });
  });

  it("aldri større enn flaten", () => {
    for (const r of [16 / 9, 4 / 3, 21 / 9, 1, 9 / 16]) {
      const f = fitContain(777, 333, r);
      expect(f.w).toBeLessThanOrEqual(777);
      expect(f.h).toBeLessThanOrEqual(333);
    }
  });

  it("ugyldig flate ⇒ tom", () => {
    expect(fitContain(0, 100, 1.7).w).toBe(0);
  });
});
