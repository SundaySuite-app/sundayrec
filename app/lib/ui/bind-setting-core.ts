/**
 * bind-setting-core — the decisions behind `bindSetting`, with no DOM in them.
 *
 * Settings pages used to carry three save models at once: audio/video saved
 * silently on change, Filer/Publisering/System had a dirty-footer with
 * Lagre/Avbryt (where «Avbryt» could not actually revert anything, because half
 * the controls had already written), and Sunday-suite had three inline «Lagre»
 * buttons. A volunteer operator had no way to know which surface they were on.
 *
 * One model now: everything auto-applies, with a visible receipt. The parts
 * worth testing are the parts that decide WHEN a change commits and WHAT value
 * it commits — so they live here, pure, instead of inside an event handler.
 */

/** The control shapes the settings pages actually use. */
export type ControlKind =
  "toggle" | "radio" | "select" | "slider" | "number" | "text" | "textarea";

/** Everything a settings control can hold once coerced. */
export type SettingValue = string | number | boolean | null;

/**
 * Trailing debounce for free typing. Long enough that a name typed at speed is
 * one write rather than fifteen, short enough that the «Lagret ✓» chip still
 * feels like a response to what you just did.
 */
export const TEXT_DEBOUNCE_MS = 500;

/**
 * Window handed to `saveSettingsDebounced` once a change has been committed.
 * The commit debounce above already collapsed the typing; this only coalesces
 * several controls changed in the same breath (a toggle that reveals a select
 * the user immediately sets) into one IPC round-trip.
 */
export const SAVE_COALESCE_MS = 120;

/** How long the inline «Lagret ✓» chip stays up — matches the channel grid. */
export const SAVED_CHIP_MS = 1600;

/** When a change commits, and which DOM events can trigger it. */
export interface CommitPlan {
  /** 0 = commit on the event itself. */
  debounceMs: number;
  events: string[];
}

export interface CommitOverride {
  /** Force an immediate commit even for a text field. */
  immediate?: boolean;
  /** Explicit debounce, wins over the kind's default. */
  debounceMs?: number;
}

/**
 * Decide when a control's change becomes a write.
 *
 * Discrete controls (toggle, radio, select) commit on `change`, which is the
 * event that means "the user decided". A range input also fires `change` on
 * release only — dragging fires `input` — so a slider commits on release and
 * never writes 40 times across one gesture. Free text debounces.
 */
export function planCommit(
  kind: ControlKind,
  override: CommitOverride = {},
): CommitPlan {
  const discrete =
    kind === "toggle" ||
    kind === "radio" ||
    kind === "select" ||
    kind === "slider";
  const defaultMs = discrete ? 0 : TEXT_DEBOUNCE_MS;
  const debounceMs = override.immediate
    ? 0
    : override.debounceMs !== undefined
      ? Math.max(0, override.debounceMs)
      : defaultMs;
  // A debounced control must listen on `input` too, or a value typed and left
  // alone (no blur, no Enter) would never commit at all.
  const events = discrete ? ["change"] : ["input", "change"];
  return { debounceMs, events };
}

/**
 * Whether a change is worth committing at all. A `change` event fires on a
 * radio group when the SAME option is re-clicked in some browsers, and a text
 * field re-fires `change` on blur with no edit — writing settings and flashing
 * «Lagret ✓» for a non-change is noise that teaches the user to ignore the chip.
 */
export function isRealChange(
  previous: SettingValue,
  next: SettingValue,
): boolean {
  return previous !== next;
}

/** How urgently the app should ask before applying a change. */
export type GuardReason = "recording" | "imminent" | null;

/**
 * Decide whether a settings change needs a confirmation first, given how close
 * the next recording is. Changing the audio device 4 minutes before the service
 * starts is the change that silently costs you the recording, so it gets a
 * question — but only then, so the guard never becomes background noise.
 *
 * `leadMinutes` defaults to the backend's wake lead (10), which is also the
 * window in which the machine may already be waking up for the slot.
 */
export function guardReasonFor(
  input: { isRecording: boolean; nextAtMs: number | null },
  nowMs: number,
  leadMinutes = 10,
): GuardReason {
  if (input.isRecording) return "recording";
  if (input.nextAtMs === null) return null;
  const deltaMs = input.nextAtMs - nowMs;
  if (deltaMs < 0) return null;
  return deltaMs <= leadMinutes * 60_000 ? "imminent" : null;
}

/** Whole minutes until the next start, floored, for the guard's wording. */
export function minutesUntil(nextAtMs: number, nowMs: number): number {
  return Math.max(0, Math.floor((nextAtMs - nowMs) / 60_000));
}
