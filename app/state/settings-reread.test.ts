/**
 * «Prøv igjen» gjennom den EKTE shimmen.
 *
 * `settings.test.ts` bruker en `window.api` som kaster når lesingen feiler. Den
 * ekte shimmen gjør ikke det: den svarer med standardverdier og legger feilen i
 * feilringen, som aldri tømmes. Den forskjellen skjulte at en vellykket omlesing
 * ikke opphevet skrivevernet.
 */

import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";

const ipc = vi.hoisted(() => ({
  read: null as null | (() => Promise<unknown>),
  saves: [] as unknown[],
}));

vi.mock("@tauri-apps/api/core", () => ({
  invoke: (cmd: string, args?: { settings?: unknown }) => {
    if (cmd === "settings_get") return ipc.read!();
    if (cmd === "settings_save") {
      ipc.saves.push(args?.settings);
      return Promise.resolve(args?.settings);
    }
    return Promise.resolve(null);
  },
  convertFileSrc: (p: string) => p,
  isTauri: () => false,
}));

beforeAll(async () => {
  const store = new Map<string, string>();
  const win: Record<string, unknown> = {
    localStorage: {
      getItem: (k: string) => store.get(k) ?? null,
      setItem: (k: string, v: string) => void store.set(k, v),
      removeItem: (k: string) => void store.delete(k),
    },
    addEventListener: () => {},
    removeEventListener: () => {},
    matchMedia: () => ({ matches: false, addEventListener: () => {} }),
  };
  vi.stubGlobal("window", win);
  vi.stubGlobal("localStorage", win.localStorage);
  vi.stubGlobal("navigator", { userAgent: "node" });
  vi.stubGlobal("location", { search: "", href: "http://localhost/" });
  vi.spyOn(console, "warn").mockImplementation(() => {});
  await import("../lib/api-shim");
});

afterAll(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("omlesing gjennom den ekte shimmen", () => {
  it("feil → skrivevern; vellykket «Prøv igjen» → vernet er borte; ny feil → vernet er tilbake", async () => {
    const { SETTINGS_DEFAULTS } = await import("../lib/settings-defaults");
    const m = await import("./settings");
    const fail = () => Promise.reject(new Error("database is locked"));
    const ok = () =>
      Promise.resolve({ ...SETTINGS_DEFAULTS, deviceName: "Domkirken" });

    ipc.read = fail;
    await m.hydrateSettings();
    expect(m.hydrateError.value).toBe("settingsLoadFailed");
    m.patchSettings({ language: "en" });
    expect(await m.saveSettingsDebounced(0)).toBe(false);
    expect(ipc.saves).toEqual([]);

    ipc.read = ok;
    await m.hydrateSettings();
    expect(m.hydrateError.value).toBeNull();
    expect(m.settings.value.deviceName).toBe("Domkirken");
    m.patchSettings({ language: "en" });
    expect(await m.saveSettingsDebounced(0)).toBe(true);
    expect(ipc.saves).toEqual([{ language: "en" }]);

    ipc.read = fail;
    await m.hydrateSettings();
    expect(m.hydrateError.value).toBe("settingsLoadFailed");
  });
});
