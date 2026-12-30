import { describe, expect, it } from "vitest";
import {
  baseNoExt,
  isVideoRow,
  pairRecordings,
  type RecordingEntry,
} from "./history-core";

/** A row with only the fields the function under test looks at. */
function row(p: Partial<RecordingEntry> & { path?: string }): RecordingEntry {
  return { status: "ok", ...p };
}

// The recorder writes the separate-audio sidecar next to the video with the
// SAME stem in the SAME directory, so these are one session.
const VIDEO = "/rec/gudstjeneste-2026-05-31.mp4";
const AUDIO = "/rec/gudstjeneste-2026-05-31.flac";

describe("isVideoRow", () => {
  it("decides by container extension", () => {
    expect(isVideoRow(row({ path: VIDEO }))).toBe(true);
    expect(isVideoRow(row({ path: AUDIO }))).toBe(false);
    expect(isVideoRow(row({ path: "/rec/a.MOV" }))).toBe(true);
  });

  it("falls back to the legacy Electron note when there is no path", () => {
    expect(isVideoRow(row({ note: "Video" }))).toBe(true);
    expect(isVideoRow(row({ note: "Preken om nåde" }))).toBe(false);
  });
});

describe("baseNoExt", () => {
  it("strips only the final extension and tolerates a missing path", () => {
    expect(baseNoExt(VIDEO)).toBe("/rec/gudstjeneste-2026-05-31");
    expect(baseNoExt(AUDIO)).toBe("/rec/gudstjeneste-2026-05-31");
    expect(baseNoExt(undefined)).toBe("");
  });

  it("does not eat a dot that belongs to a directory name", () => {
    expect(baseNoExt("/rec/v1.2/opptak")).toBe("/rec/v1.2/opptak");
  });
});

describe("pairRecordings", () => {
  it("collapses the audio + video of one session into a single row", () => {
    // Video first, as the newest-first history lists it.
    const rows = [row({ path: VIDEO }), row({ path: AUDIO })];
    const out = pairRecordings(rows);
    expect(out).toHaveLength(1);
    expect(out[0].r.path).toBe(AUDIO);
    expect(out[0].videoEntry?.path).toBe(VIDEO);
  });

  it("pairs regardless of which half comes first", () => {
    const out = pairRecordings([row({ path: AUDIO }), row({ path: VIDEO })]);
    expect(out).toHaveLength(1);
    expect(out[0].r.path).toBe(AUDIO);
    expect(out[0].videoEntry?.path).toBe(VIDEO);
  });

  it("leaves a video-only session as its own row", () => {
    const out = pairRecordings([row({ path: VIDEO })]);
    expect(out).toHaveLength(1);
    expect(out[0].r.path).toBe(VIDEO);
    expect(out[0].videoEntry).toBeNull();
  });

  it("does NOT pair two recordings that merely share a start time", () => {
    // This is the case the old adjacency heuristic got wrong: same minute,
    // different recordings (two rooms, or a re-take).
    const rows = [
      row({
        path: "/rec/sal-a.mp4",
        date: "2026-05-31",
        startTime: "11:00",
        note: "Video",
      }),
      row({ path: "/rec/sal-b.flac", date: "2026-05-31", startTime: "11:00" }),
    ];
    const out = pairRecordings(rows);
    expect(out).toHaveLength(2);
    expect(out.every((p) => p.videoEntry === null)).toBe(true);
  });

  it("pairs one audio with one video and keeps the extras when three rows collide", () => {
    const rows = [
      row({ path: VIDEO }),
      row({ path: AUDIO }),
      row({ path: "/rec/gudstjeneste-2026-05-31.wav" }),
    ];
    const out = pairRecordings(rows);
    expect(out).toHaveLength(2);
    // The pair anchors where the first of its two halves sat.
    expect(out[0].r.path).toBe(AUDIO);
    expect(out[0].videoEntry?.path).toBe(VIDEO);
    // The third file is never swallowed.
    expect(out[1].r.path).toBe("/rec/gudstjeneste-2026-05-31.wav");
    expect(out[1].videoEntry).toBeNull();
  });

  it("keeps the incoming (sorted) order and anchors a pair at its first half", () => {
    const rows = [
      row({ path: "/rec/nyest.flac" }),
      row({ path: VIDEO }),
      row({ path: AUDIO }),
      row({ path: "/rec/eldst.flac" }),
    ];
    expect(pairRecordings(rows).map((p) => p.r.path)).toEqual([
      "/rec/nyest.flac",
      AUDIO,
      "/rec/eldst.flac",
    ]);
  });

  it("never pairs rows that have no path to match on", () => {
    const rows = [row({ note: "Video", date: "x" }), row({ date: "x" })];
    expect(pairRecordings(rows)).toHaveLength(2);
  });

  it("returns an empty list for no rows", () => {
    expect(pairRecordings([])).toEqual([]);
  });
});
