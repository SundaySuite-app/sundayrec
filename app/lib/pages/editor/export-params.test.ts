import { describe, it, expect } from "vitest";
import type { EditorExportRequest } from "@legacy/bindings/EditorExportRequest";
import {
  buildExportRequest,
  exportLevelSummary,
  jinglesSupportedForFile,
  toEditorExportRequest,
  EXPORT_PHASES,
  EXPORT_PHASE_ENCODING,
  EXPORT_PHASE_MEASURING,
  type ExportRequestInput,
} from "./export-params";

const base: ExportRequestInput = {
  kind: "audio",
  sourceToken: "a1b2c3d4-0000-4000-8000-000000000001",
  cutRegions: [{ start: 10, end: 20 }],
  duration: 3600,
  outputFolderToken: null,
  format: "mp3",
  bitrate: 256,
  bitDepth: 16,
  metadata: { title: "Søndag" },
};

describe("buildExportRequest", () => {
  it("sends the default destination as an explicit null token", () => {
    // "Samme mappe" is the default pill and never picks a folder. `null` is a
    // real instruction to the backend ("next to the source"), not a missing
    // value — sending undefined would leave the decision to the shim's
    // fallback.
    const params = buildExportRequest(base);
    expect(params.outputFolderToken).toBeNull();
    expect("outputFolderToken" in params).toBe(true);
  });

  it("passes a picked folder's token through untouched — and no path at all", () => {
    // A2: the folder is the token Rust minted for the dialog's answer. The
    // field that used to carry the picked PATH must not come back.
    const params = buildExportRequest({
      ...base,
      outputFolderToken: "7d3c9a1e-0b4f-4f6e-9a7e-2f1c3b5d6e8f",
    });
    expect(params.outputFolderToken).toBe(
      "7d3c9a1e-0b4f-4f6e-9a7e-2f1c3b5d6e8f",
    );
    expect("outputFolder" in params).toBe(false);
  });

  it("never sends a mode field", () => {
    // 'new' | 'replace' | 'folder' was dropped by the shim and unimplemented in
    // Rust, so "Erstatt original" quietly wrote a new file instead. Pill gone,
    // field gone.
    expect(Object.keys(buildExportRequest(base))).not.toContain("mode");
    expect(
      Object.keys(buildExportRequest({ ...base, kind: "video" })),
    ).not.toContain("mode");
  });

  it("maps the audio format and bitrate onto the backend field names", () => {
    const params = buildExportRequest({
      ...base,
      format: "aac",
      bitrate: 192,
      bitDepth: 24,
    });
    expect(params.outputFormat).toBe("aac");
    expect(params.outputBitrate).toBe(192);
    expect(params.outputBitDepth).toBe(24);
  });

  it("defaults the audio format to mp3 when none is given", () => {
    const { format: _dropped, ...noFormat } = base;
    expect(buildExportRequest(noFormat).outputFormat).toBe("mp3");
  });

  it("sends the video container and codec instead of audio fields", () => {
    const params = buildExportRequest({
      ...base,
      kind: "video",
      videoFormat: "mov",
      videoCodec: "h265",
    });
    expect(params.videoFormat).toBe("mov");
    expect(params.videoCodec).toBe("h265");
    expect(params.outputFormat).toBeUndefined();
    expect(params.outputBitrate).toBeUndefined();
  });

  it("defaults the video container and codec", () => {
    const params = buildExportRequest({ ...base, kind: "video" });
    expect(params.videoFormat).toBe("mp4");
    expect(params.videoCodec).toBe("h264");
  });

  it("passes a normalize gain through and omits a zero one", () => {
    expect(buildExportRequest({ ...base, gainDb: -3.5 }).gainDb).toBe(-3.5);
    expect(buildExportRequest({ ...base, gainDb: 0 }).gainDb).toBeUndefined();
    expect(buildExportRequest(base).gainDb).toBeUndefined();
  });

  it("sends the normalize gain on the VIDEO path too", () => {
    // The shim's video branch hard-coded `gainDb: null`, so "Normaliser" was a
    // silent no-op for video exports while working for audio ones.
    expect(
      buildExportRequest({ ...base, kind: "video", gainDb: -3.5 }).gainDb,
    ).toBe(-3.5);
  });

  it('omits empty optional strings so the backend sees null, not ""', () => {
    const params = buildExportRequest({
      ...base,
      podcastAudio: false,
      useIntro: false,
      useOutro: false,
    });
    expect(params.podcastAudio).toBeUndefined();
    expect(params.useIntro).toBeUndefined();
    expect(params.useOutro).toBeUndefined();
  });

  it("carries the podcast switch and jingles when set", () => {
    const params = buildExportRequest({
      ...base,
      podcastAudio: true,
      useIntro: true,
      useOutro: true,
    });
    expect(params.podcastAudio).toBe(true);
    // The jingles are two switches: the clips themselves are in the saved
    // settings, and no path to one is on the wire.
    expect(params.useIntro).toBe(true);
    expect(params.useOutro).toBe(true);
    expect("introPath" in params || "outroPath" in params).toBe(false);
  });

  it("passes the cut plan and duration through unchanged", () => {
    const params = buildExportRequest(base);
    expect(params.sourceToken).toBe(base.sourceToken);
    // A2: the recording is a token. No path to it is on the wire.
    expect("inputPath" in params).toBe(false);
    expect(params.cutRegions).toEqual([{ start: 10, end: 20 }]);
    expect(params.duration).toBe(3600);
    expect(params.metadata).toEqual({ title: "Søndag" });
  });
});

// ── The seam to the GENERATED EditorExportRequest binding ───────────────────
//
// `buildExportRequest` alone only proves the OLD Electron-shaped params (this
// file's own house style: `outputFormat`/`outputBitrate`/`videoFormat`/…) are
// assembled correctly. It says nothing about the wire the backend actually
// reads, because nothing here used to be typed against `EditorExportRequest`
// at all — `api-shim.ts` rebuilt that mapping inline, twice, untyped. These
// tests chain `buildExportRequest` into `toEditorExportRequest` (the shared
// mapping `editorExportFile`/`editorExportVideo` both call) and check the
// result against the REAL binding, so a Rust rename of any
// `EditorExportRequest` field fails `npm run typecheck` on this file — not
// just at `toEditorExportRequest`'s own definition.
describe("toEditorExportRequest — the seam to EditorExportRequest", () => {
  it("maps a full audio buildExportRequest() onto every EditorExportRequest field", () => {
    const request = toEditorExportRequest("audio", buildExportRequest(base));
    expect(request).toEqual({
      sourceToken: base.sourceToken,
      cutRegions: [{ start: 10, end: 20 }],
      duration: 3600,
      format: "mp3",
      outputFolderToken: null,
      bitrate: 256,
      bitDepth: 16,
      podcastAudio: false,
      useIntro: false,
      useOutro: false,
      autoLevel: true,
      trimDb: 0,
      gainDb: 0,
      title: "Søndag",
      speaker: null,
      description: null,
      album: null,
      date: null,
      videoCodec: null,
    } satisfies EditorExportRequest);
  });

  it("maps a full video buildExportRequest() — bitrate/bitDepth null, format+videoCodec from the video fields", () => {
    const request = toEditorExportRequest(
      "video",
      buildExportRequest({
        ...base,
        kind: "video",
        videoFormat: "mov",
        videoCodec: "h265",
      }),
    );
    expect(request).toEqual({
      sourceToken: base.sourceToken,
      cutRegions: [{ start: 10, end: 20 }],
      duration: 3600,
      format: "mov",
      outputFolderToken: null,
      bitrate: null,
      bitDepth: null,
      podcastAudio: false,
      useIntro: false,
      useOutro: false,
      autoLevel: true,
      trimDb: 0,
      gainDb: 0,
      title: "Søndag",
      speaker: null,
      description: null,
      album: null,
      date: null,
      videoCodec: "h265",
    } satisfies EditorExportRequest);
  });

  it("carries the folder token to the wire, and never a path someone slipped in", () => {
    const picked = toEditorExportRequest(
      "audio",
      buildExportRequest({ ...base, outputFolderToken: "tok-skrivebord" }),
    );
    expect(picked.outputFolderToken).toBe("tok-skrivebord");
    // An old-shaped param object with the PATH field the backend used to read
    // (A2): the mapping does not carry it, so it cannot reach `editor_export`
    // — and Rust would ignore the key if it did.
    const legacy = toEditorExportRequest("audio", {
      ...buildExportRequest(base),
      outputFolder: "/Users/x/Library/LaunchAgents",
    });
    expect(legacy.outputFolderToken).toBeNull();
    expect("outputFolder" in legacy).toBe(false);
  });

  it("carries album and date from the metadata — «Innhold»'s album tag and service date", () => {
    const request = toEditorExportRequest(
      "audio",
      buildExportRequest({
        ...base,
        metadata: {
          title: "Den gode hyrde",
          speaker: "Kari",
          description: "",
          album: "Sentrumskirken",
          date: "2026-09-27",
        },
      }),
    );
    expect(request.title).toBe("Den gode hyrde");
    expect(request.speaker).toBe("Kari");
    // An empty string is no description, not an empty tag.
    expect(request.description).toBeNull();
    expect(request.album).toBe("Sentrumskirken");
    expect(request.date).toBe("2026-09-27");
  });

  it("sends videoCodec: null on the audio path — it used to be OMITTED entirely", () => {
    // `EditorExportRequest.videoCodec` is a REQUIRED key on the binding (just
    // a nullable one — `#[serde(default)]` on the Rust side is what actually
    // tolerates a missing key, and the ts-rs binding does not reflect that).
    // `editorExportFile`'s inline request literal never had this key at all
    // before this seam existed; `"videoCodec" in request` is what that
    // regression looked like from the outside.
    const request = toEditorExportRequest("audio", buildExportRequest(base));
    expect("videoCodec" in request).toBe(true);
    expect(request.videoCodec).toBeNull();
  });

  it("sends the podcast switch as a plain boolean, and old preset fields are not carried", () => {
    const on = toEditorExportRequest(
      "audio",
      buildExportRequest({ ...base, podcastAudio: true }),
    );
    expect(on.podcastAudio).toBe(true);
    const off = toEditorExportRequest("audio", buildExportRequest(base));
    expect(off.podcastAudio).toBe(false);
    // An old-shaped param object with preset/mixer fields: they do not reach the wire.
    const old = toEditorExportRequest("audio", {
      ...buildExportRequest(base),
      masterPreset: "music-speech",
      processing: { gateEnabled: true },
      channelRepair: { mode: "swapLr" },
    });
    expect(old.podcastAudio).toBe(false);
    expect("masterPreset" in old).toBe(false);
    expect("processing" in old).toBe(false);
    expect("channelRepair" in old).toBe(false);
  });
});

describe("jinglesSupportedForFile", () => {
  it("says no on sight for the unambiguous video extensions", () => {
    expect(jinglesSupportedForFile("/Users/x/Opptak/gudstjeneste.mp4")).toBe(
      false,
    );
    expect(jinglesSupportedForFile("/Users/x/Opptak/gudstjeneste.MOV")).toBe(
      false,
    );
    expect(jinglesSupportedForFile("/Users/x/gudstjeneste.m2ts")).toBe(false);
  });

  it("says yes for audio files", () => {
    expect(jinglesSupportedForFile("/Users/x/Opptak/gudstjeneste.mp3")).toBe(
      true,
    );
    expect(jinglesSupportedForFile("/Users/x/Opptak/gudstjeneste.flac")).toBe(
      true,
    );
  });

  it("honours the resolved probe for the ambiguous containers", () => {
    // .mkv carries video but is NOT in VIDEO_EXTS — the loader decides it by
    // probing the streams, and the seam still strips jingles from an mkv export.
    expect(jinglesSupportedForFile("C:\\Opptak\\gudstjeneste.mkv")).toBe(true);
    expect(jinglesSupportedForFile("C:\\Opptak\\gudstjeneste.mkv", true)).toBe(
      false,
    );
    // An audio-only .mka probes as audio and keeps its jingles.
    expect(jinglesSupportedForFile("/Users/x/gudstjeneste.mka", false)).toBe(
      true,
    );
  });

  it("does not read a dotted FOLDER name as the extension", () => {
    // '/Users/x/Sunday v1.0/gudstjeneste' has a dot in the directory only.
    expect(jinglesSupportedForFile("/Users/x/Sunday v1.0/gudstjeneste")).toBe(
      true,
    );
    expect(jinglesSupportedForFile("/Users/x/Sunday v1.0/opptak.mp4")).toBe(
      false,
    );
  });
});

describe("Auto-nivå on the wire", () => {
  it("sends autoLevel, trimDb and gainDb from the choice", () => {
    const params = buildExportRequest({
      ...base,
      autoLevel: true,
      trimDb: -1.5,
      gainDb: 4,
    });
    expect(params.autoLevel).toBe(true);
    expect(params.trimDb).toBe(-1.5);
    expect(params.gainDb).toBe(4);
    const wire = toEditorExportRequest("audio", params);
    expect(wire).toMatchObject({ autoLevel: true, trimDb: -1.5, gainDb: 4 });
  });

  it("an explicit autoLevel: false is sent, never dropped", () => {
    const params = buildExportRequest({ ...base, autoLevel: false });
    expect("autoLevel" in params).toBe(true);
    expect(params.autoLevel).toBe(false);
    expect(toEditorExportRequest("video", params).autoLevel).toBe(false);
  });

  it("defaults to Auto-nivå on with no trim and no raw gain when the caller does not know the choice", () => {
    const wire = toEditorExportRequest("audio", buildExportRequest(base));
    expect(wire.autoLevel).toBe(true);
    expect(wire.trimDb).toBe(0);
    expect(wire.gainDb).toBe(0);
  });
});

describe("exportLevelSummary", () => {
  it("Auto-nivå on: planned gain plus trim, or no number before the measurement", () => {
    expect(exportLevelSummary(true, 0, 0, 9.5)).toEqual({
      kind: "auto",
      gainDb: 9.5,
    });
    expect(exportLevelSummary(true, -1.5, 0, 9.5)).toEqual({
      kind: "auto",
      gainDb: 8,
    });
    expect(exportLevelSummary(true, 2, 0, null)).toEqual({
      kind: "auto",
      gainDb: null,
    });
    expect(exportLevelSummary(true, 2, 0, Number.NaN)).toEqual({
      kind: "auto",
      gainDb: null,
    });
  });

  it("Auto-nivå off: the raw gain, never the trim", () => {
    expect(exportLevelSummary(false, 3, 4.5, 9.5)).toEqual({
      kind: "manual",
      gainDb: 4.5,
    });
    expect(exportLevelSummary(false, 0, -1.5, null)).toEqual({
      kind: "manual",
      gainDb: -1.5,
    });
  });

  it("hides the line when there is nothing to say", () => {
    expect(exportLevelSummary(false, 0, 0, 9.5)).toEqual({ kind: "hidden" });
    expect(exportLevelSummary(false, 0, Number.NaN, null)).toEqual({
      kind: "hidden",
    });
  });
});

describe("export progress phases", () => {
  it("are the exact wire codes the Rust seam emits", () => {
    // These strings cross the IPC boundary untyped. The Rust side pins the same
    // two values in `export_phase_codes_match_the_renderer_literals`
    // (src-tauri/src/editor/mod.rs), so renaming either side alone fails a test
    // instead of silently mislabelling the mastering measure pass as "encoding".
    expect(EXPORT_PHASE_MEASURING).toBe("measuring");
    expect(EXPORT_PHASE_ENCODING).toBe("encoding");
    expect(EXPORT_PHASES).toEqual(["measuring", "encoding"]);
  });
});
