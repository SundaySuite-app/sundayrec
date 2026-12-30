import type { OpenedRecording } from "../../legacy/bindings/OpenedRecording";

// ── Native drag-drop bridge ───────────────────────────────────────────────
// Tauri intercepts OS file drags (dragDropEnabled defaults to true), so the
// pages' HTML5 dragover/drop handlers never fire — and a browser `File` has no
// path anyway. Bridge the native stream back into the DOM: re-dispatch
// synthetic DragEvents at the drop position.
//
// A2: the PATH of a dropped file never reaches the page. `onDragDropEvent`
// still carries it in its payload, and this bridge ignores it: enter/over/leave
// are only positions, and the `drop` is dispatched from Rust's own
// `editor://file-dropped` — the process caught the drop, opened the file like a
// picked one and sent the token (`commands::editor::note_drop`). The synthetic
// `File` carries that as `opened`, where it used to carry `path`.
export async function installDragDropBridge(): Promise<void> {
  try {
    const { getCurrentWebview } = await import("@tauri-apps/api/webview");
    let lastTarget: Element | null = null;

    const dispatch = (
      type: string,
      el: Element | null,
      x: number,
      y: number,
      opened?: OpenedRecording,
    ): void => {
      if (!el) return;
      const ev = new DragEvent(type, {
        bubbles: true,
        cancelable: true,
        clientX: x,
        clientY: y,
      });
      try {
        const dt = new DataTransfer();
        if (opened) {
          const f = new File([], opened.name);
          Object.defineProperty(f, "opened", { value: opened });
          dt.items.add(f);
        }
        // DragEvent's init dict ignores dataTransfer in some WebKit builds —
        // defineProperty works everywhere.
        Object.defineProperty(ev, "dataTransfer", { value: dt });
      } catch (e) {
        console.warn("[api-shim] drag-drop dataTransfer synth failed", e);
      }
      el.dispatchEvent(ev);
    };

    // The drop itself: Rust opened the file. A file that could not be opened is
    // dropped with no `opened` (an empty `files` list) — the zone ignores it.
    window.api.onFileDropped((dropped) => {
      // Native positions are physical pixels; the DOM wants logical.
      const scale = window.devicePixelRatio || 1;
      const x = dropped.x / scale;
      const y = dropped.y / scale;
      const el = document.elementFromPoint(x, y);
      if (lastTarget && lastTarget !== el) {
        dispatch("dragleave", lastTarget, x, y);
      }
      dispatch("drop", el, x, y, dropped.opened ?? undefined);
      lastTarget = null;
    });

    await getCurrentWebview().onDragDropEvent((event) => {
      const payload = event.payload as {
        type: string;
        position?: { x: number; y: number };
      };
      const scale = window.devicePixelRatio || 1;
      const x = (payload.position?.x ?? 0) / scale;
      const y = (payload.position?.y ?? 0) / scale;
      if (payload.type === "enter" || payload.type === "over") {
        const el = document.elementFromPoint(x, y);
        if (lastTarget && lastTarget !== el) {
          dispatch("dragleave", lastTarget, x, y);
        }
        lastTarget = el;
        dispatch("dragover", el, x, y);
      } else if (payload.type === "drop") {
        // The drop is Rust's (above); only the hover state ends here.
        dispatch("dragleave", lastTarget, 0, 0);
      } else {
        // "leave" / cancelled.
        dispatch("dragleave", lastTarget, 0, 0);
        lastTarget = null;
      }
    });
  } catch (e) {
    console.warn("[api-shim] native drag-drop bridge unavailable", e);
  }
}
