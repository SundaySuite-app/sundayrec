/**
 * Malerens kjerne: JPEG-er inn, nyeste bilde på lerretet, ingenting annet.
 *
 * ## Hvorfor ikke `<img>` + `blob:`-URL lenger
 *
 * Et `<img>` som får ny `src` fire ganger i sekundet dekoder når nettleseren
 * synes, og en dekoding som ikke er ferdig før neste bilde kommer, gir hakking
 * eller et bilde som henger etter. Her tar vi kontrollen selv:
 *
 *   1. `createImageBitmap(blob)` dekoder utenfor hovedtråden.
 *   2. Mens en dekoding pågår og et nyere bilde kommer, ER det pågående bildet
 *      gammelt: det kastes (og lukkes) når det blir ferdig, og det nyeste
 *      dekodes i stedet. Aldri en kø — en monitor viser NÅ, ikke for et
 *      sekund siden.
 *   3. Tegningen skjer i `requestAnimationFrame`, én gang per skjermtegning,
 *      med det nyeste ferdig dekodede bildet. Kommer to ferdige bilder før en
 *      tegning, lukkes det første uten å ha vært tegnet.
 *   4. Hver `ImageBitmap` lukkes (`close()`) når den er tegnet eller kastet —
 *      ellers holder hver av dem på GPU-minne til GC, fire i sekundet.
 *
 * Kjernen kjenner verken DOM eller `window`: dekoder, tegneflate og
 * animasjonsramme kommer inn som avhengigheter, så testen kan telle `close()`.
 */

/** Det malerens trenger av en dekodet bitmap (`ImageBitmap` oppfyller den). */
export interface PaintBitmap {
  readonly width: number;
  readonly height: number;
  close(): void;
}

/** Der bildet havner. Den ekte er et `<canvas>` (se `canvasSurface`). */
export interface PaintSurface<B extends PaintBitmap = PaintBitmap> {
  draw(bitmap: B, flip: boolean): void;
  /**
   * Husk det som står på flaten til neste lerret (kalles ÉN gang, når malerens
   * liv slutter — ikke for hvert bilde, som ville kopiert 30 bilder i sekundet).
   */
  save?(): void;
}

export interface FramePainterDeps<B extends PaintBitmap = PaintBitmap> {
  decode: (jpeg: ArrayBuffer) => Promise<B>;
  surface: PaintSurface<B>;
  raf: (cb: () => void) => number;
  caf: (handle: number) => void;
  /**
   * Er siden skjult (fanen i bakgrunnen, vinduet minimert)? Da dekodes ingenting:
   * ingen ser bildet, og dekoding er CPU som opptaket kan trenge.
   */
  hidden?: () => boolean;
  /** Kalles etter hver tegning (første gang: bildet er synlig). */
  onPainted?: (bitmap: { width: number; height: number }) => void;
}

export interface FramePainter {
  /** Et nytt bilde fra kameraet. */
  push(jpeg: ArrayBuffer): void;
  /** Speilvending for neste tegning (`videoFlip`). */
  setFlip(flip: boolean): void;
  /** Slipp alt: lukk ventende bitmaps, avbryt tegning, ignorer det som kommer. */
  dispose(): void;
}

export function createFramePainter<B extends PaintBitmap>(
  deps: FramePainterDeps<B>,
): FramePainter {
  let flip = false;
  let disposed = false;
  /** Det nyeste bildet som ennå ikke er sendt til dekoding. */
  let pending: ArrayBuffer | null = null;
  let decoding = false;
  /** Ferdig dekodet, venter på neste animasjonsramme. */
  let ready: B | null = null;
  let frameHandle: number | null = null;

  const paint = (): void => {
    frameHandle = null;
    const bitmap = ready;
    ready = null;
    if (!bitmap) return;
    if (disposed) {
      bitmap.close();
      return;
    }
    try {
      deps.surface.draw(bitmap, flip);
      deps.onPainted?.({ width: bitmap.width, height: bitmap.height });
    } finally {
      bitmap.close();
    }
  };

  const decodeNext = (): void => {
    if (decoding || disposed || pending === null) return;
    const jpeg = pending;
    pending = null;
    decoding = true;
    deps.decode(jpeg).then(
      (bitmap) => {
        decoding = false;
        if (disposed || pending !== null) {
          // Et nyere bilde kom mens dette dekodet: dette er gammelt.
          bitmap.close();
        } else {
          ready?.close();
          ready = bitmap;
          if (frameHandle === null) frameHandle = deps.raf(paint);
        }
        decodeNext();
      },
      () => {
        // Et ødelagt bilde er bare et bilde mindre; neste kommer om 250 ms.
        decoding = false;
        decodeNext();
      },
    );
  };

  return {
    push(jpeg) {
      if (disposed) return;
      if (deps.hidden?.()) {
        pending = null;
        return;
      }
      pending = jpeg;
      decodeNext();
    },
    setFlip(next) {
      flip = next;
    },
    dispose() {
      if (!disposed) deps.surface.save?.();
      disposed = true;
      pending = null;
      ready?.close();
      ready = null;
      if (frameHandle !== null) deps.caf(frameHandle);
      frameHandle = null;
    },
  };
}

/**
 * Siste viste bilde, delt av alle lerreter. Et lerret som monteres midt i
 * økta (overlegget i Start, Opptak-rammen i Stopp) får det malt SYNKRONT, før
 * første skjermtegning — ellers ville det stått tomt til neste bilde var
 * dekodet, og det er blinket `<img>`-versjonen aldri hadde.
 */
let lastShown: HTMLCanvasElement | null = null;
/** Var det delte bildet speilvendt da det ble tegnet? */
let lastFlip = false;
/**
 * Lerretet som tegnet sist (en peker, ikke en kopi: ingenting kopieres per
 * bilde). Et lerret som monteres mens det forrige ennå lever (overlegget over
 * Opptak-rammen) maler fra det; `lastShown` tar over når det er slept.
 */
let lastDrawn: WeakRef<HTMLCanvasElement> | null = null;

/** Lagres bare når et lerret slippes (`save`), ikke for hvert bilde. */
function remember(from: HTMLCanvasElement): void {
  if (from.width === 0 || from.height === 0) return;
  lastShown ??= document.createElement("canvas");
  if (lastShown.width !== from.width) lastShown.width = from.width;
  if (lastShown.height !== from.height) lastShown.height = from.height;
  lastShown.getContext("2d")?.drawImage(from, 0, 0);
  lastFlip = from.dataset.flip === "true";
}

export interface CanvasSurface extends PaintSurface<ImageBitmap> {
  /** Mal siste viste bilde (fra et annet lerret) med én gang; `true` om det fantes. */
  restore(): boolean;
}

/**
 * Tegneflata på et ekte `<canvas>`: bakstørrelsen er bitmapens (skarpt; CSS
 * skalerer til visningsstørrelsen, devicePixelRatio-riktig fordi nettleseren
 * resampler fra full oppløsning), og speilvendingen er en `scale(-1, 1)` i
 * konteksten — samme setning som ffmpegs `hflip` i opptaket.
 */
export function canvasSurface(canvas: HTMLCanvasElement): CanvasSurface {
  const mark = (flip: boolean): void => {
    // e2e leser disse (aldri pikslene): bildet er tegnet, og slik er det vendt.
    canvas.dataset.painted = "true";
    canvas.dataset.flip = flip ? "true" : "false";
  };
  return {
    draw(bitmap, flip) {
      if (canvas.width !== bitmap.width) canvas.width = bitmap.width;
      if (canvas.height !== bitmap.height) canvas.height = bitmap.height;
      const ctx = canvas.getContext("2d");
      if (!ctx) return;
      ctx.setTransform(1, 0, 0, 1, 0, 0);
      if (flip) {
        ctx.translate(bitmap.width, 0);
        ctx.scale(-1, 1);
      }
      ctx.drawImage(bitmap, 0, 0);
      ctx.setTransform(1, 0, 0, 1, 0, 0);
      mark(flip);
      lastDrawn = new WeakRef(canvas);
    },
    save() {
      if (canvas.dataset.painted === "true") remember(canvas);
      if (lastDrawn?.deref() === canvas) lastDrawn = null;
    },
    restore() {
      const live = lastDrawn?.deref();
      const from =
        live && live !== canvas && live.dataset.painted === "true"
          ? live
          : lastShown;
      if (!from || from.width === 0) return false;
      // Allerede vendt som da det ble vist: merk med DEN vendingen, ikke
      // lerretets egen (et nytt lerret har ingen). Neste bilde bruker gjeldende.
      const flipped =
        from === lastShown ? lastFlip : from.dataset.flip === "true";
      canvas.width = from.width;
      canvas.height = from.height;
      canvas.getContext("2d")?.drawImage(from, 0, 0);
      mark(flipped);
      return true;
    },
  };
}

/** Kan nettleseren dekode til bitmap? Ellers faller visningen tilbake på `<img>`. */
export function canDecodeToBitmap(
  g: { createImageBitmap?: unknown } = globalThis,
): boolean {
  return typeof g.createImageBitmap === "function";
}

/** Den ekte dekoderen. */
export function decodeJpeg(jpeg: ArrayBuffer): Promise<ImageBitmap> {
  return createImageBitmap(new Blob([jpeg], { type: "image/jpeg" }));
}
