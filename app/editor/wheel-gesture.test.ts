/**
 * Hjulgesten. MUTASJONSPRØVEN: fjern `lock`-grenen og «akselås»-testen blir rød; la `pass`
 * hoppe over `lastPageScroll`-sjekken og «latching»-testen blir rød.
 */
import { describe, expect, it } from "vitest";

import { createWheelGesture, type WheelInput } from "./wheel-gesture";

const ev = (o: Partial<WheelInput>): WheelInput => ({
  deltaX: 0,
  deltaY: 0,
  deltaMode: 0,
  shiftKey: false,
  ctrlKey: false,
  metaKey: false,
  timeStamp: 1000,
  ...o,
});

describe("wheel-gesture", () => {
  it("normaliserer linjer og sider", () => {
    const g = createWheelGesture();
    expect(g.handle(ev({ deltaY: 3, deltaMode: 1 }), 800)).toEqual({
      kind: "pan",
      px: 48,
    });
    g.reset();
    expect(g.handle(ev({ deltaX: 1, deltaMode: 2 }), 800)).toEqual({
      kind: "pan",
      px: 800,
    });
  });

  it("vannrett og loddrett panorerer framover med positivt delta", () => {
    const g = createWheelGesture();
    expect(g.handle(ev({ deltaX: 10 }), 800)).toEqual({ kind: "pan", px: 10 });
    g.reset();
    expect(g.handle(ev({ deltaY: -10 }), 800)).toEqual({
      kind: "pan",
      px: -10,
    });
  });

  it("shift gjør loddrett hjul vannrett", () => {
    const g = createWheelGesture();
    expect(g.handle(ev({ deltaY: 30, shiftKey: true }), 800)).toEqual({
      kind: "pan",
      px: 30,
    });
    g.reset();
    expect(
      g.handle(ev({ deltaX: 20, deltaY: 5, shiftKey: true }), 800),
    ).toEqual({ kind: "pan", px: 20 });
  });

  it("akselås: den andre aksen ignoreres resten av gesten", () => {
    const g = createWheelGesture();
    g.handle(ev({ deltaX: 10, deltaY: 1, timeStamp: 1000 }), 800);
    expect(
      g.handle(ev({ deltaX: 2, deltaY: 40, timeStamp: 1016 }), 800),
    ).toEqual({ kind: "pan", px: 2 });
    expect(g.handle(ev({ deltaY: 50, timeStamp: 1032 }), 800)).toEqual({
      kind: "none",
    });
  });

  it("ny gest etter pause låser på nytt", () => {
    const g = createWheelGesture();
    g.handle(ev({ deltaX: 10, timeStamp: 1000 }), 800);
    expect(g.handle(ev({ deltaY: 10, timeStamp: 1200 }), 800)).toEqual({
      kind: "pan",
      px: 10,
    });
    expect(g.active(1250)).toBe(true);
    expect(g.active(1400)).toBe(false);
  });

  it("zoom: ctrl og meta, klemt, kontinuerlig", () => {
    const g = createWheelGesture();
    const a = g.handle(ev({ deltaY: 100, ctrlKey: true }), 800);
    expect(a.kind === "zoom" && a.factor).toBeCloseTo(1.25, 1);
    const b = g.handle(ev({ deltaY: -100, metaKey: true }), 800);
    expect(b.kind === "zoom" && b.factor).toBeCloseTo(0.8, 1);
    const c = g.handle(ev({ deltaY: 2, ctrlKey: true }), 800);
    expect(c.kind === "zoom" && c.factor).toBeCloseTo(1.018, 2);
    expect(g.handle(ev({ ctrlKey: true }), 800)).toEqual({ kind: "none" });
  });

  it("latching: en pågående side-rulling slippes forbi, men ikke midt i vår gest", () => {
    let page = 990;
    const g = createWheelGesture(() => page);
    expect(g.handle(ev({ deltaY: 10, timeStamp: 1000 }), 800)).toEqual({
      kind: "pass",
    });
    page = -Infinity;
    expect(g.handle(ev({ deltaY: 10, timeStamp: 1016 }), 800).kind).toBe("pan");
    page = 1020; // siden rullet mens vår gest pågår: vi beholder den
    expect(g.handle(ev({ deltaY: 10, timeStamp: 1032 }), 800).kind).toBe("pan");
    // zoom latcher aldri
    page = 2000;
    expect(
      g.handle(ev({ deltaY: 10, ctrlKey: true, timeStamp: 2010 }), 800).kind,
    ).toBe("zoom");
  });
});
