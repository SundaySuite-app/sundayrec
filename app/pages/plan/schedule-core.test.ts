import { describe, expect, it } from "vitest";

import { SETTINGS_DEFAULTS } from "@lib/settings-defaults";

import type { ScheduleSlot } from "@legacy/bindings/ScheduleSlot";

import type { Settings } from "../../state/settings";
import { newSlot } from "./slot-options-core";
import {
  anythingScheduled,
  autoRecordOn,
  DEFAULT_PLAN,
  durationBetween,
  isValidTime,
  minutesOfDay,
  stopFor,
  timeOfDay,
} from "./schedule-core";

/** Et slot med alle feltene (nye felt «som vanlig»). */
const S = (
  days: number[],
  start: string,
  stop: string,
  max: number | null = null,
): ScheduleSlot => ({ ...newSlot(days, start, stop), max });

describe("klokkeslett", () => {
  it.each(["00:00", "9:30", "09:30", "23:59"])("«%s» er et tidspunkt", (v) =>
    expect(isValidTime(v)).toBe(true),
  );

  it.each(["", "9.30", "24:00", "11:60", "elleve"])("«%s» er det ikke", (v) =>
    expect(isValidTime(v)).toBe(false),
  );

  it("minutesOfDay svarer null for noe som ikke er et tidspunkt", () => {
    expect(minutesOfDay("11:00")).toBe(660);
    expect(minutesOfDay("9.30")).toBeNull();
  });

  it("timeOfDay går rundt døgnet i begge retninger", () => {
    expect(timeOfDay(660)).toBe("11:00");
    expect(timeOfDay(1440)).toBe("00:00");
    expect(timeOfDay(1500)).toBe("01:00");
    expect(timeOfDay(-60)).toBe("23:00");
  });
});

describe("varighet ↔ stopptidspunkt", () => {
  it("90 minutter fra 11:00 er 12:30", () => {
    expect(stopFor("11:00", 90)).toBe("12:30");
  });

  it("krysser midnatt uten å bli negativ", () => {
    expect(stopFor("23:30", 90)).toBe("01:00");
    expect(durationBetween("23:30", "01:00")).toBe(90);
  });

  it("regner den andre veien også", () => {
    expect(durationBetween("11:00", "12:30")).toBe(90);
  });

  it("faller tilbake på standarden når tiden er søppel", () => {
    expect(durationBetween("9.30", "12:30")).toBe(DEFAULT_PLAN.minutes);
  });
});

describe("kommer det til å skje noe av seg selv?", () => {
  const SLOT = S([6], "11:00", "12:30", null);
  const s = (over: Partial<Settings>): Settings => ({
    ...SETTINGS_DEFAULTS,
    ...over,
  });

  it.each([
    ["ingenting satt opp", {}, false, false],
    ["en fast tid, bryteren på", { slots: [SLOT] }, true, true],
    [
      "en fast tid, bryteren AV — tidene står, men ingenting skjer",
      { slots: [SLOT], autoRecordEnabled: false },
      false,
      false,
    ],
    [
      "bryteren på, men ingen tid — et armert flagg uten en slot er ikke «på»",
      { autoRecordEnabled: true },
      false,
      false,
    ],
  ] as Array<[string, Partial<Settings>, boolean, boolean]>)(
    "%s",
    (_name, over, auto, anything) => {
      expect(autoRecordOn(s(over))).toBe(auto);
      // Funnet: helten leste «(slots ?? []).length > 0» og sa derfor «Alt er
      // klart» med bryteren av. Bakenden gater slots på flagget
      // (`Settings::active_slots`) — dette er det samme uttrykket, på riktig
      // side av skjøten.
      expect(anythingScheduled(s(over))).toBe(anything);
    },
  );
});
