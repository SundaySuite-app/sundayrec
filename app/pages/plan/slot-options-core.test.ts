import { describe, expect, it } from "vitest";

import type { ScheduleSlot } from "@legacy/bindings/ScheduleSlot";

import { slotsFromPlan } from "./schedule-core";
import {
  addDaysIso,
  anchorDate,
  applyRecurrence,
  emptyOptions,
  extrasOf,
  hasOverrides,
  newSlot,
  nextDateFor,
  optionsOf,
  parseIso,
  recurrenceOf,
  sameOptions,
  skipDatesOnDays,
  skippedInWeek,
  toIso,
  visibleInWeek,
  weekdayOfIso,
  weekDates,
} from "./slot-options-core";
import { withSlot } from "./slots-core";

describe("valg «som vanlig»", () => {
  it("en ny slot har ingen egne valg, ingen dato og ingen hoppede datoer", () => {
    const s = newSlot([6], "11:00", "12:00");
    expect(hasOverrides(s.options)).toBe(false);
    expect(s.date).toBeNull();
    expect(s.skipDates).toEqual([]);
    expect(s.max).toBeNull();
  });

  it("en eldre slot uten feltene leses som «som vanlig»", () => {
    const old = { days: [6], start: "11:00", stop: "12:00", max: null };
    expect(optionsOf(old as unknown as ScheduleSlot)).toEqual(emptyOptions());
    expect(extrasOf(old as unknown as ScheduleSlot)).toEqual({
      name: null,
      video: false,
      custom: false,
    });
    expect(
      visibleInWeek(old as unknown as ScheduleSlot, 6, weekDates(new Date())),
    ).toBe(true);
    expect(
      skippedInWeek(old as unknown as ScheduleSlot, 6, weekDates(new Date())),
    ).toBe(false);
  });

  it("ett satt valg er et avvik, og navn og video vises på blokken", () => {
    const o = { ...emptyOptions(), name: "  Gudstjeneste ", video: true };
    expect(hasOverrides(o)).toBe(true);
    expect(extrasOf({ options: o })).toEqual({
      name: "Gudstjeneste",
      video: true,
      custom: true,
    });
    // Video «Av» er et avvik, men ikke et kamera på blokken.
    expect(extrasOf({ options: { ...emptyOptions(), video: false } })).toEqual({
      name: null,
      video: false,
      custom: true,
    });
    expect(
      extrasOf({ options: { ...emptyOptions(), name: "   " } }).name,
    ).toBeNull();
  });

  it("sameOptions ignorerer rekkefølge og undefined", () => {
    const a = { ...emptyOptions(), name: "x", videoQuality: "720p30" as const };
    const b = { videoQuality: "720p30", name: "x" } as unknown as typeof a;
    expect(sameOptions(a, b)).toBe(true);
    expect(sameOptions(a, emptyOptions())).toBe(false);
  });
});

describe("datoer i lokal tid", () => {
  it("parseIso avviser det som ikke finnes", () => {
    expect(parseIso("2026-02-31")).toBeNull();
    expect(parseIso("2026-2-1")).toBeNull();
    expect(parseIso(null)).toBeNull();
    expect(toIso(parseIso("2028-02-29") as Date)).toBe("2028-02-29");
  });

  it("addDaysIso går over måned og år, og sommertid flytter ikke datoen", () => {
    expect(addDaysIso("2026-12-31", 1)).toBe("2027-01-01");
    expect(addDaysIso("2026-03-01", -1)).toBe("2026-02-28");
    // 2026-03-29 er sommertidsdagen (Europa): +7 er likevel samme ukedag.
    expect(addDaysIso("2026-03-25", 7)).toBe("2026-04-01");
    expect(weekdayOfIso(addDaysIso("2026-03-25", 7))).toBe(
      weekdayOfIso("2026-03-25"),
    );
    expect(weekdayOfIso("2026-06-07")).toBe(6); // søndag
    expect(weekdayOfIso("2026-06-08")).toBe(0); // mandag
  });

  it("nextDateFor: samme ukedag og tiden har gått gir neste uke", () => {
    // Søndag 2026-06-07 klokka 10:00.
    const now = new Date(2026, 5, 7, 10, 0);
    expect(nextDateFor(6, "11:00", now)).toBe("2026-06-07");
    expect(nextDateFor(6, "10:00", now)).toBe("2026-06-14");
    expect(nextDateFor(6, "09:00", now)).toBe("2026-06-14");
    expect(nextDateFor(0, "11:00", now)).toBe("2026-06-08");
    // Torsdag etter en søndag over årsskiftet.
    expect(nextDateFor(3, "19:00", new Date(2026, 11, 27, 12, 0))).toBe(
      "2026-12-31",
    );
  });

  it("weekDates gir mandag–søndag i uka, også over årsskiftet", () => {
    expect(weekDates(new Date(2026, 5, 7, 12, 0))).toEqual([
      "2026-06-01",
      "2026-06-02",
      "2026-06-03",
      "2026-06-04",
      "2026-06-05",
      "2026-06-06",
      "2026-06-07",
    ]);
    expect(weekDates(new Date(2026, 11, 31, 23, 59))[0]).toBe("2026-12-28");
    expect(weekDates(new Date(2026, 11, 31, 23, 59))[6]).toBe("2027-01-03");
  });
});

describe("gjentakelse", () => {
  const next = "2026-06-14";

  it("leser hva sloten er", () => {
    expect(recurrenceOf({ date: null, skipDates: [] }, next)).toBe("weekly");
    expect(recurrenceOf({ date: next, skipDates: [] }, next)).toBe("once");
    expect(recurrenceOf({ date: null, skipDates: [next] }, next)).toBe(
      "skipNext",
    );
    // En annen hoppet dato er ikke «hopp over neste».
    expect(recurrenceOf({ date: null, skipDates: ["2026-12-24"] }, next)).toBe(
      "weekly",
    );
  });

  it("skriver hver av de tre, og lar andre hoppede datoer stå", () => {
    const slot = { skipDates: ["2026-12-24", next] };
    expect(applyRecurrence(slot, "weekly", next)).toEqual({
      date: null,
      skipDates: ["2026-12-24"],
    });
    expect(applyRecurrence(slot, "once", next)).toEqual({
      date: next,
      skipDates: ["2026-12-24"],
    });
    expect(
      applyRecurrence({ skipDates: ["2026-12-24"] }, "skipNext", next),
    ).toEqual({
      date: null,
      skipDates: ["2026-06-14", "2026-12-24"],
    });
    // Idempotent: å hoppe over to ganger er én gang.
    const once = applyRecurrence(slot, "skipNext", next);
    expect(applyRecurrence(once, "skipNext", next)).toEqual(once);
  });

  it("anchorDate holder på engangsdatoen når dagen er den samme", () => {
    const now = new Date(2026, 5, 8, 12, 0);
    expect(anchorDate({ date: "2026-06-14" }, 6, "11:00", now)).toBe(
      "2026-06-14",
    );
    // Byttes dagen, regnes det ut på nytt.
    expect(anchorDate({ date: "2026-06-14" }, 0, "11:00", now)).toBe(
      "2026-06-15",
    );
    expect(anchorDate(null, 6, "11:00", now)).toBe("2026-06-14");
  });

  it("skipDatesOnDays beholder bare datoer på slottens ukedager", () => {
    expect(
      skipDatesOnDays(["2026-06-07", "2026-06-08", "ugyldig"], [6]),
    ).toEqual(["2026-06-07"]);
    expect(skipDatesOnDays(undefined, [6])).toEqual([]);
  });
});

describe("uka på skjermen", () => {
  const dates = weekDates(new Date(2026, 5, 3, 12, 0));

  it("en engangs-slot vises bare i uka datoen ligger i", () => {
    const once = { date: "2026-06-07" };
    expect(visibleInWeek(once, 6, dates)).toBe(true);
    expect(visibleInWeek({ date: "2026-06-14" }, 6, dates)).toBe(false);
    expect(visibleInWeek({ date: null }, 6, dates)).toBe(true);
  });

  it("en hoppet dato dempes akkurat den dagen", () => {
    expect(skippedInWeek({ skipDates: ["2026-06-07"] }, 6, dates)).toBe(true);
    expect(skippedInWeek({ skipDates: ["2026-06-07"] }, 5, dates)).toBe(false);
    expect(skippedInWeek({ skipDates: ["2026-06-14"] }, 6, dates)).toBe(false);
  });
});

describe("skriving bevarer det sloten bærer", () => {
  it("slotsFromPlan (nivå 1) beholder egne valg og flytter engangsdatoen med dagen", () => {
    const first: ScheduleSlot = {
      ...newSlot([3], "19:00", "20:00"),
      date: "2026-12-24", // torsdag
      options: { ...emptyOptions(), name: "Julaften", video: true },
    };
    const [out] = slotsFromPlan({ day: 4, start: "18:00", minutes: 60 }, [
      first,
    ]);
    expect(out).toMatchObject({
      days: [], // engangs-slot: ukedagen er datoens
      start: "18:00",
      stop: "19:00",
      date: "2026-12-25",
      max: null,
    });
    expect(out.options.name).toBe("Julaften");
    expect(out.options.video).toBe(true);
  });

  it("slotsFromPlan: hoppede datoer står bare igjen på den nye ukedagen", () => {
    const first: ScheduleSlot = {
      ...newSlot([6], "11:00", "12:00"),
      skipDates: ["2026-12-27"],
    };
    expect(
      slotsFromPlan({ day: 6, start: "10:00", minutes: 60 }, [first])[0]
        .skipDates,
    ).toEqual(["2026-12-27"]);
    expect(
      slotsFromPlan({ day: 0, start: "10:00", minutes: 60 }, [first])[0]
        .skipDates,
    ).toEqual([]);
  });

  it("slotsFromPlan uten eksisterende slot gir en ren ukentlig slot", () => {
    const [out] = slotsFromPlan({ day: 6, start: "11:00", minutes: 90 }, []);
    expect(out).toEqual(newSlot([6], "11:00", "12:30"));
  });

  it("withSlot bærer valgene fra første lagring", () => {
    const patch = {
      options: { ...emptyOptions(), name: "Kveld", splitMinutes: 60 },
      date: "2026-12-27",
      skipDates: ["2027-01-03"],
    };
    const [out] = withSlot([], 6, "19:00", 60, patch);
    expect(out).toMatchObject({
      days: [], // engangs-slot: ukedagen er datoens
      start: "19:00",
      stop: "20:00",
      date: "2026-12-27",
      skipDates: ["2027-01-03"],
    });
    expect(out.options.name).toBe("Kveld");
    expect(out.options.splitMinutes).toBe(60);
    expect(out.options.video).toBeNull();
  });
});
