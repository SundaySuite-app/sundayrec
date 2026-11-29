import { describe, expect, it } from "vitest";

import {
  canDecodeToBitmap,
  createFramePainter,
  type PaintBitmap,
} from "./frame-painter";

interface FakeBitmap extends PaintBitmap {
  id: number;
  closed: number;
}

/** Dekoder som venter til testen sier at et bilde er ferdig. */
function rig(opts: { hidden?: () => boolean } = {}) {
  let saved = 0;
  const bitmaps: FakeBitmap[] = [];
  const waiting: Array<{
    id: number;
    resolve: (b: FakeBitmap) => void;
    reject: (e: unknown) => void;
  }> = [];
  const drawn: Array<{ id: number; flip: boolean }> = [];
  const painted: Array<{ width: number; height: number }> = [];
  let rafCb: (() => void) | null = null;
  let cancelled = 0;
  const ids = new WeakMap<ArrayBuffer, number>();
  let nextId = 1;
  const jpeg = (): ArrayBuffer => {
    const b = new ArrayBuffer(4);
    ids.set(b, nextId++);
    return b;
  };
  const painter = createFramePainter<FakeBitmap>({
    decode: (j) =>
      new Promise((resolve, reject) => {
        waiting.push({ id: ids.get(j)!, resolve, reject });
      }),
    surface: {
      draw: (b, flip) => {
        // Tegnet FØR den lukkes.
        expect(b.closed).toBe(0);
        drawn.push({ id: b.id, flip });
      },
      save: () => {
        saved += 1;
      },
    },
    hidden: opts.hidden,
    raf: (cb) => {
      rafCb = cb;
      return 7;
    },
    caf: () => {
      cancelled += 1;
      rafCb = null;
    },
    onPainted: (b) => painted.push(b),
  });
  const finish = async (index = 0): Promise<FakeBitmap> => {
    const w = waiting.splice(index, 1)[0];
    const b: FakeBitmap = {
      id: w.id,
      width: 640,
      height: 360,
      closed: 0,
      close() {
        b.closed += 1;
      },
    };
    bitmaps.push(b);
    w.resolve(b);
    await Promise.resolve();
    await Promise.resolve();
    return b;
  };
  const tick = (): void => {
    const cb = rafCb;
    rafCb = null;
    cb?.();
  };
  return {
    painter,
    jpeg,
    finish,
    tick,
    waiting,
    drawn,
    painted,
    bitmaps,
    saved: () => saved,
    hasRaf: () => rafCb !== null,
    cancelled: () => cancelled,
  };
}

describe("frame-painter", () => {
  it("maler et bilde i animasjonsrammen og lukker bitmapen etterpå", async () => {
    const r = rig();
    r.painter.push(r.jpeg());
    const b = await r.finish();
    expect(r.drawn).toEqual([]); // ikke før rammen
    expect(r.hasRaf()).toBe(true);
    r.tick();
    expect(r.drawn).toEqual([{ id: b.id, flip: false }]);
    expect(r.painted).toEqual([{ width: 640, height: 360 }]);
    expect(b.closed).toBe(1);
  });

  it("kaster det gamle bildet når et nyere kommer under dekodingen", async () => {
    const r = rig();
    r.painter.push(r.jpeg()); // 1 dekoder
    r.painter.push(r.jpeg()); // 2 venter
    r.painter.push(r.jpeg()); // 3 erstatter 2 (aldri dekodet)
    expect(r.waiting).toHaveLength(1);
    const stale = await r.finish(); // 1 ferdig, men gammel
    expect(stale.closed).toBe(1);
    expect(r.waiting.map((w) => w.id)).toEqual([3]); // 2 ble hoppet over
    const fresh = await r.finish();
    r.tick();
    expect(r.drawn).toEqual([{ id: fresh.id, flip: false }]);
    expect(fresh.closed).toBe(1);
    expect(stale.closed).toBe(1);
  });

  it("lukker et ferdig bilde som ikke rakk å bli tegnet før et nyere ble ferdig", async () => {
    const r = rig();
    r.painter.push(r.jpeg());
    const first = await r.finish();
    r.painter.push(r.jpeg());
    const second = await r.finish();
    expect(first.closed).toBe(1); // aldri tegnet
    r.tick();
    expect(r.drawn).toEqual([{ id: second.id, flip: false }]);
    expect(second.closed).toBe(1);
  });

  it("speilvending følger setFlip ved neste tegning", async () => {
    const r = rig();
    r.painter.setFlip(true);
    r.painter.push(r.jpeg());
    const b = await r.finish();
    r.tick();
    expect(r.drawn).toEqual([{ id: b.id, flip: true }]);
  });

  it("et ødelagt bilde stopper ikke strømmen", async () => {
    const r = rig();
    r.painter.push(r.jpeg());
    r.waiting.splice(0, 1)[0].reject(new Error("bad jpeg"));
    await Promise.resolve();
    await Promise.resolve();
    r.painter.push(r.jpeg());
    const b = await r.finish();
    r.tick();
    expect(r.drawn).toEqual([{ id: b.id, flip: false }]);
  });

  it("dispose lukker ventende bitmaps, avbryter rammen og ignorerer det som kommer", async () => {
    const r = rig();
    r.painter.push(r.jpeg());
    const ready = await r.finish();
    r.painter.dispose();
    expect(ready.closed).toBe(1);
    expect(r.cancelled()).toBe(1);

    // Et bilde som var under dekoding når vi ble disposet, lukkes når det lander.
    const r2 = rig();
    r2.painter.push(r2.jpeg());
    r2.painter.dispose();
    const late = await r2.finish();
    expect(late.closed).toBe(1);
    expect(r2.drawn).toEqual([]);
    r2.painter.push(r2.jpeg());
    expect(r2.waiting).toHaveLength(0);
  });

  it("det siste bildet lagres ÉN gang, når maleren slippes (ikke per bilde)", async () => {
    const r = rig();
    for (let i = 0; i < 3; i++) {
      r.painter.push(r.jpeg());
      await r.finish();
      r.tick();
    }
    expect(r.drawn).toHaveLength(3);
    expect(r.saved()).toBe(0);
    r.painter.dispose();
    r.painter.dispose();
    expect(r.saved()).toBe(1);
  });

  it("skjult side: ingenting dekodes", async () => {
    let hidden = true;
    const r = rig({ hidden: () => hidden });
    r.painter.push(r.jpeg());
    expect(r.waiting).toHaveLength(0);
    hidden = false;
    r.painter.push(r.jpeg());
    expect(r.waiting).toHaveLength(1);
  });

  it("reserven: uten createImageBitmap velges <img>", () => {
    expect(canDecodeToBitmap({})).toBe(false);
    expect(canDecodeToBitmap({ createImageBitmap: () => null })).toBe(true);
  });
});
