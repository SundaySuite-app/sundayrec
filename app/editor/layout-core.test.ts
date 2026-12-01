import { describe, expect, it } from "vitest";

import { isCompact } from "./layout-core";

describe("komprimert flate", () => {
  it("1440×900 er romslig, 1280×720 er komprimert", () => {
    expect(isCompact(1440, 900)).toBe(false);
    expect(isCompact(1280, 720)).toBe(true);
  });

  it("lavt eller smalt vindu gir komprimert hver for seg", () => {
    expect(isCompact(1600, 759)).toBe(true);
    expect(isCompact(1600, 760)).toBe(false);
    expect(isCompact(1299, 1000)).toBe(true);
    expect(isCompact(1300, 1000)).toBe(false);
  });
});
