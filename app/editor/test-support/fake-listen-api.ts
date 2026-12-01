/**
 * Avspillingsmotoren, sett fra lyd-steget (B5b): `window.api.editorListen*` som en logg.
 *
 * Steget snakker med Rust i fire kommandoer og én hendelseskanal. Her er de en liste over
 * hva som ble bedt om, med porter testen kan åpne i den rekkefølgen den vil (kjeden er det
 * som kan ta et minutt i virkeligheten), og en `emit` som sier det motoren ville sagt.
 *
 * Bare for tester.
 */

import type { EditorListenEvent } from "@legacy/bindings/EditorListenEvent";

export type ListenCall =
  | { cmd: "open"; token: string; listen: Record<string, unknown> }
  | { cmd: "chain"; token: string; listen: Record<string, unknown> }
  | { cmd: "transport"; action: Record<string, unknown> }
  | { cmd: "gain"; db: number }
  | { cmd: "close" };

export interface FakeListen {
  api: Record<string, unknown>;
  log: ListenCall[];
  /** `transport`-handlingene, i rekkefølge. */
  actions(): Array<Record<string, unknown>>;
  /** Kjede-forespørslene, i rekkefølge. */
  chains(): Array<Record<string, unknown>>;
  /** Live-gevinstene (`editor_playback_set_gain`), i rekkefølge. */
  gains(): number[];
  /** Svaret `editorLevelPlan` gir (standard: `null`, som en eldre bakende). */
  setPlan(plan: Record<string, unknown> | null): void;
  /** Sagt av motoren (`editor-listen`). */
  emit(event: EditorListenEvent): void;
  /** Antall som lytter på `editor-listen`. */
  listeners(): number;
  /** Hold neste kjede-svar tilbake til testen åpner det. */
  holdChain(): (ok: boolean) => void;
  /** La åpningen mislykkes. */
  failOpen(): void;
  /** Hold neste åpnings-svar tilbake til testen slipper det (åpningen er logget når den sendes). */
  holdOpen(): () => void;
}

export function fakeListen(): FakeListen {
  const log: ListenCall[] = [];
  let handlers: Array<(p: unknown) => void> = [];
  const held: Array<Promise<boolean>> = [];
  let openFails = false;
  let plan: Record<string, unknown> | null = null;
  const heldOpens: Array<Promise<void>> = [];
  const api = {
    editorListenOpen: (token: string, listen: Record<string, unknown>) => {
      log.push({ cmd: "open", token, listen });
      const gate = heldOpens.shift() ?? Promise.resolve();
      return gate.then(() =>
        openFails
          ? { ok: false as const, error: "no output device" }
          : { ok: true as const, programSecs: 3500 },
      );
    },
    editorListenChain: (token: string, listen: Record<string, unknown>) => {
      log.push({ cmd: "chain", token, listen });
      return held.shift() ?? Promise.resolve(true);
    },
    editorListenTransport: (action: Record<string, unknown>) => {
      log.push({ cmd: "transport", action });
      return Promise.resolve();
    },
    editorListenClose: () => {
      log.push({ cmd: "close" });
      return Promise.resolve();
    },
    editorPlaybackSetGain: (db: number) => {
      log.push({ cmd: "gain", db });
      return Promise.resolve();
    },
    editorLevelPlan: () => Promise.resolve(plan),
    editorClipScan: () => Promise.resolve(null),
    on: (channel: string, fn: (p: unknown) => void) => {
      if (channel !== "editor-listen") return () => {};
      handlers.push(fn);
      return () => {
        handlers = handlers.filter((h) => h !== fn);
      };
    },
  };
  return {
    api,
    log,
    actions: () =>
      log.flatMap((c) => (c.cmd === "transport" ? [c.action] : [])),
    chains: () => log.flatMap((c) => (c.cmd === "chain" ? [c.listen] : [])),
    gains: () => log.flatMap((c) => (c.cmd === "gain" ? [c.db] : [])),
    setPlan: (p) => {
      plan = p;
    },
    emit: (e) => handlers.slice().forEach((h) => h(e)),
    listeners: () => handlers.length,
    holdChain: () => {
      let release!: (ok: boolean) => void;
      held.push(new Promise<boolean>((r) => (release = r)));
      return release;
    },
    failOpen: () => {
      openFails = true;
    },
    holdOpen: () => {
      let release!: () => void;
      heldOpens.push(new Promise<void>((r) => (release = r)));
      return release;
    },
  };
}
