import { describe, expect, it } from "vitest";

import { sortNotices, type NoticeMeta } from "./notices-core";

const n = (key: string, kind: NoticeMeta["kind"]): NoticeMeta => ({
  key,
  kind,
});

describe("sortNotices", () => {
  it("puts the receipt first, then alerts, then the rest — stable", () => {
    const sorted = sortNotices([
      n("low-disk", "other"),
      n("consent", "other"),
      n("error", "alert"),
      n("done", "done"),
      n("backend-x", "alert"),
    ]);
    expect(sorted.map((x) => x.key)).toEqual([
      "done",
      "error",
      "backend-x",
      "low-disk",
      "consent",
    ]);
  });

  it("does not mutate its input", () => {
    const input = [n("a", "other"), n("b", "done")];
    sortNotices(input);
    expect(input.map((x) => x.key)).toEqual(["a", "b"]);
  });
});
