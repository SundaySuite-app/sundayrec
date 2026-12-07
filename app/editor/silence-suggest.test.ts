/**
 * Stillhetsforslagene: «Godta alle» er ETT angre-steg, «Avvis alle» klipper
 * ingenting og lar historikken stå. Node-miljø som `cuts.test.ts`.
 */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { undoCut } from "./cuts";
import { cuts, E, resetFileState } from "./model";
import {
  acceptAllSuggestions,
  rejectAllSuggestions,
  suggestions,
} from "./silence-suggest";

const TWO = [
  { start: 100, end: 160 },
  { start: 900, end: 990 },
];

beforeEach(() => {
  (
    globalThis as unknown as { requestAnimationFrame: unknown }
  ).requestAnimationFrame = () => 0;
  (
    globalThis as unknown as { cancelAnimationFrame: unknown }
  ).cancelAnimationFrame = () => {};
  (globalThis as unknown as { window: unknown }).window = {
    api: {
      editorSaveCutsDraft: () => Promise.resolve(),
      editorDeleteCutsDraft: () => Promise.resolve(),
    },
  };
  vi.useFakeTimers();
  resetFileState();
  E.filePath = "/Opptak/2026-08-23.flac";
  E.sourceToken = "11111111-1111-4111-8111-111111111111";
  E.duration = 3600;
  E.cutHistory = [[]];
  E.cutHistoryIdx = 0;
  suggestions.value = TWO;
});

afterEach(() => {
  vi.useRealTimers();
  suggestions.value = [];
  resetFileState();
  delete (globalThis as unknown as { window?: unknown }).window;
});

describe("stillhetsforslag", () => {
  it("«Godta alle» gjør alle til kutt i ett angre-steg", () => {
    acceptAllSuggestions();
    expect(suggestions.value).toEqual([]);
    expect(cuts.value).toHaveLength(2);
    undoCut();
    expect(cuts.value).toHaveLength(0);
  });

  it("«Avvis alle» tømmer forslagene og klipper ingenting", () => {
    const before = E.cutHistory.length;
    rejectAllSuggestions();
    expect(suggestions.value).toEqual([]);
    expect(cuts.value).toHaveLength(0);
    expect(E.cutHistory).toHaveLength(before);
  });

  it("«Avvis alle» uten forslag gjør ingenting", () => {
    suggestions.value = [];
    rejectAllSuggestions();
    expect(suggestions.value).toEqual([]);
  });
});
