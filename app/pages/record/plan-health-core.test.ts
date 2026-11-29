import { describe, expect, it } from "vitest";

import type { PlanHealthReport } from "@legacy/bindings/PlanHealthReport";
import type { TestReceipt } from "@legacy/bindings/TestReceipt";

import {
  detailOf,
  dotTone,
  notificationsOff,
  outcomeIsBad,
  receiptWords,
  refusalKey,
} from "./plan-health-core";

function report(codes: string[]): PlanHealthReport {
  return {
    items: codes.map((code) => ({
      code: code as never,
      severity: "warn",
      fix: null,
    })),
    lastTake: null,
    wakeArmed: null,
    wakeValidUntil: null,
    autostart: "registered",
    notifications: "granted",
    freeBytes: null,
    neededBytes: null,
    devicePresent: null,
    cameraPresent: null,
    wakeTimersAllowed: null,
    testAt: null,
  };
}

describe("dotTone", () => {
  it("is green with no items, amber with any", () => {
    expect(dotTone(report([]), true)).toBe("ok");
    expect(dotTone(report(["wake_not_armed"]), true)).toBe("problem");
  });

  it("says nothing without a report or without a plan", () => {
    expect(dotTone(null, true)).toBe("none");
    expect(dotTone(report([]), false)).toBe("none");
    expect(dotTone(report(["wake_not_armed"]), false)).toBe("none");
  });
});

describe("notificationsOff", () => {
  it("is true only for the notifications item", () => {
    expect(notificationsOff(report(["notifications_off"]))).toBe(true);
    expect(notificationsOff(report(["wake_not_armed"]))).toBe(false);
    expect(notificationsOff(null)).toBe(false);
  });
});

describe("outcomeIsBad", () => {
  it("flags the outcomes that cost a recording", () => {
    for (const bad of ["silent", "failed", "missed", "test_fail"] as const) {
      expect(outcomeIsBad(bad)).toBe(true);
    }
    for (const fine of [
      "started",
      "retried",
      "fallback_mic",
      "test_ok",
    ] as const) {
      expect(outcomeIsBad(fine)).toBe(false);
    }
  });
});

describe("detailOf", () => {
  it("separates a known reason, raw text and nothing", () => {
    expect(detailOf("app_closed")).toEqual({ kind: "why", code: "app_closed" });
    expect(detailOf("asleep")).toEqual({ kind: "why", code: "asleep" });
    expect(detailOf("device_not_found: x")).toEqual({
      kind: "text",
      text: "device_not_found: x",
    });
    expect(detailOf("late_start")).toBeNull();
    expect(detailOf(null)).toBeNull();
  });
});

describe("receiptWords", () => {
  const base: TestReceipt = {
    ok: true,
    startedAt: "11:02:00",
    seconds: 60,
    sound: "ok",
    detail: null,
  };

  it("is green only when the backend said ok", () => {
    expect(receiptWords(base)).toMatchObject({ key: "receiptOk", ok: true });
    expect(receiptWords({ ...base, ok: false, sound: "silent" })).toMatchObject(
      {
        key: "receiptSilent",
        ok: false,
      },
    );
    expect(receiptWords({ ...base, ok: false, sound: "not_growing" }).key).toBe(
      "receiptNotGrowing",
    );
    expect(receiptWords({ ...base, ok: false, sound: "unknown" }).key).toBe(
      "receiptUnconfirmed",
    );
  });

  it("is red with no clock when the take never started", () => {
    const w = receiptWords({
      ok: false,
      startedAt: null,
      seconds: 0,
      sound: "unknown",
      detail: "device_not_found",
    });
    expect(w).toMatchObject({ key: "receiptNoStart", ok: false });
    expect(w.vars.detail).toBe("device_not_found");
  });
});

describe("refusalKey", () => {
  it("maps each backend reason, and falls back to the generic one", () => {
    expect(refusalKey("recording")).toBe("refusedRecording");
    expect(refusalKey("take_near")).toBe("refusedNear");
    expect(refusalKey("already_planned")).toBe("refusedPlanned");
    expect(refusalKey("error")).toBe("refusedError");
    expect(refusalKey(null)).toBe("refusedError");
  });
});
