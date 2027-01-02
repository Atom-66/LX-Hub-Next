import { keyTokenForCode, keyTokenLabel } from "./keyCatalog";
import type { KeyModifiers, KeyToken, Layer } from "./types";

/** Maps a UI layer name onto the numeric layer the worker expects. */
export function layerIndex(layer: Layer): number {
  return layer === "gshift" ? 1 : 0;
}

/** Optional modifiers for a shortcut, in display/backend order. */
export const MODIFIER_TOGGLES: Array<{ key: keyof KeyModifiers; label: string }> = [
  { key: "ctrl", label: "Ctrl" },
  { key: "shift", label: "Shift" },
  { key: "alt", label: "Alt" },
  { key: "gui", label: "Super" },
];

/** Returns an all-false modifier state. */
export function noModifiers(): KeyModifiers {
  return { ctrl: false, shift: false, alt: false, gui: false };
}

export { keyTokenForCode };

/** Reads the modifier state from a DOM keyboard event. */
export function modifiersFromEvent(event: KeyboardEvent): KeyModifiers {
  return {
    ctrl: event.ctrlKey,
    shift: event.shiftKey,
    alt: event.altKey,
    gui: event.metaKey,
  };
}

/** Formats modifiers + key with spaces around `+`, e.g. `Ctrl + Numpad Enter`. */
export function formatShortcutLabel(modifiers: KeyModifiers, key: KeyToken): string {
  const parts: string[] = [];
  if (modifiers.ctrl) parts.push("Ctrl");
  if (modifiers.shift) parts.push("Shift");
  if (modifiers.alt) parts.push("Alt");
  if (modifiers.gui) parts.push("Super");
  parts.push(keyTokenLabel(key));
  return parts.join(" + ");
}
