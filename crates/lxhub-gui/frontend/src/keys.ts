import type { KeyModifiers, Layer } from "./types";

/** Maps a UI layer name onto the numeric layer the worker expects. */
export function layerIndex(layer: Layer): number {
  return layer === "gshift" ? 1 : 0;
}

/**
 * Non-modifier DOM `KeyboardEvent.code` values that map to a named `Key`
 * variant. Modifier codes are intentionally absent so a bare Ctrl/Shift press
 * never commits a binding on its own.
 */
const NAMED_CODES: Record<string, string> = {
  Space: "space",
  Enter: "enter",
  NumpadEnter: "enter",
  Backspace: "backspace",
  Escape: "escape",
  Tab: "tab",
  CapsLock: "caps_lock",
  ArrowUp: "arrow_up",
  ArrowDown: "arrow_down",
  ArrowLeft: "arrow_left",
  ArrowRight: "arrow_right",
  Home: "home",
  End: "end",
  PageUp: "page_up",
  PageDown: "page_down",
  Insert: "insert",
  Delete: "delete",
  PrintScreen: "print_screen",
  ScrollLock: "scroll_lock",
  Pause: "pause",
};

/**
 * Translates a DOM key `code` into the serde name of a `lxhub_core::Key`
 * variant (e.g. `"KeyA"` -> `"a"`, `"ArrowUp"` -> `"arrow_up"`). Returns `null`
 * for modifier-only or unmapped keys.
 */
export function keyTokenForCode(code: string): string | null {
  if (/^Key[A-Z]$/.test(code)) {
    return code[3].toLowerCase();
  }
  if (/^Digit[0-9]$/.test(code)) {
    return `num${code[5]}`;
  }
  if (/^Numpad[0-9]$/.test(code)) {
    return `num${code[6]}`;
  }
  const fn = /^F([1-9]|1[0-9]|2[0-4])$/.exec(code);
  if (fn) {
    return `f${fn[1]}`;
  }
  return NAMED_CODES[code] ?? null;
}

/** Reads the modifier state from a DOM keyboard event. */
export function modifiersFromEvent(event: KeyboardEvent): KeyModifiers {
  return {
    ctrl: event.ctrlKey,
    shift: event.shiftKey,
    alt: event.altKey,
    gui: event.metaKey,
  };
}
