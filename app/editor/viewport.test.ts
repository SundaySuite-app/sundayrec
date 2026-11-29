/**
 * Utsnittet: panorering klemmes, og følgingen av spillehodet pauser når brukeren
 * panorerer under avspilling. MUTASJONSPRØVEN: fjern `followSuspended`-sjekken i
 * `followPlayhead` og «følgingen pauser»-testen blir rød.
 */
import { beforeEach, describe, expect, it, vi } from "vitest";

import { E, resetFileState } from "./model";
import {
  centerOn,
  followPlayhead,
  isFollowSuspended,
  panBy,
  resumeFollow,
  zoomAt,
} from "./viewport";

beforeEach(() => {
  vi.stubGlobal("requestAnimationFrame", () => 1);
  resetFileState();
  resumeFollow();
  E.duration = 600;
  E.vpStart = 0;
  E.vpEnd = 60;
  E.isPlaying = true;
});

describe("viewport", () => {
  it("panBy klemmes i begge ender og beholder bredden", () => {
    panBy(-10);
    expect([E.vpStart, E.vpEnd]).toEqual([0, 60]);
    panBy(1000);
    expect([E.vpStart, E.vpEnd]).toEqual([540, 600]);
  });

  it("følger spillehodet når det forsvinner ut til høyre", () => {
    followPlayhead(59);
    expect(E.vpStart).toBeGreaterThan(50);
    expect(E.vpEnd - E.vpStart).toBeCloseTo(60);
  });

  it("følgingen pauser når brukeren panorerer under avspilling", () => {
    panBy(100); // utsnitt 100–160
    expect(isFollowSuspended()).toBe(true);
    followPlayhead(30); // spillehodet er utenfor: la utsnittet stå
    expect([E.vpStart, E.vpEnd]).toEqual([100, 160]);
    followPlayhead(120); // inne i utsnittet: følgingen er tilbake
    expect(isFollowSuspended()).toBe(false);
    followPlayhead(159.9);
    expect(E.vpStart).toBeGreaterThan(100);
  });

  it("zoom og minimap-drag pauser også, men ikke uten avspilling", () => {
    zoomAt(30, 0.5);
    expect(isFollowSuspended()).toBe(true);
    resumeFollow();
    centerOn(200);
    expect(isFollowSuspended()).toBe(true);
    resumeFollow();
    E.isPlaying = false;
    panBy(10);
    expect(isFollowSuspended()).toBe(false);
  });

  it("en panorering som legger spillehodet i følgesonen hopper ikke tilbake", () => {
    panBy(100); // utsnitt 100–160
    followPlayhead(157); // ytterst til høyre: fortsatt brukerens utsnitt
    expect([E.vpStart, E.vpEnd]).toEqual([100, 160]);
    expect(isFollowSuspended()).toBe(true);
  });

  it("resumeFollow (spill/søk) gjenopptar følgingen", () => {
    panBy(100);
    resumeFollow();
    followPlayhead(10);
    expect(E.vpStart).toBeLessThan(10);
  });
});
