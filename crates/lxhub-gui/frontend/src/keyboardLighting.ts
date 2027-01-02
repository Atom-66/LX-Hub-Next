import type { PerKeyColorView, Rgb } from "./types";

/** Default per-key colour (same cyan as the rest of the lighting UI). */
export const DEFAULT_PER_KEY_COLOR: Rgb = { r: 34, g: 211, b: 238 };

/** Copies the saved colours into a map keyed by zone ID. */
export function perKeyColorByZone(entries: PerKeyColorView[]): Record<number, Rgb> {
  const map: Record<number, Rgb> = {};
  for (const entry of entries) {
    map[entry.zone] = { ...entry.color };
  }
  return map;
}

/** Saved colour for `zone`, or the default cyan when none is stored. */
export function perKeyColorFor(entries: PerKeyColorView[], zone: number): Rgb {
  const found = entries.find((entry) => entry.zone === zone);
  return found ? { ...found.color } : { ...DEFAULT_PER_KEY_COLOR };
}

/** Picks `preferred` when it is present, otherwise the first reported zone. */
export function resolvePerKeyZone(zones: number[], preferred?: number): number | null {
  if (zones.length === 0) return null;
  if (preferred !== undefined && zones.includes(preferred)) return preferred;
  return zones[0];
}

/** Default fade-out timer choices offered for HID++ 0x1982 backlights (seconds). */
export const BACKLIGHT_DURATION_OPTIONS = [5, 10, 15, 30, 60, 120, 300];

/** Whether a 0x1982 mode byte means the ambient-light sensor is in control. */
export function backlightModeIsAutomatic(mode: number): boolean {
  return mode === 1 || mode === 2;
}

/** Fade-out choices, including a stored value the presets do not list. */
export function backlightDurationOptions(current: number): number[] {
  const options = [...BACKLIGHT_DURATION_OPTIONS];
  if (current > 0 && !options.includes(current)) {
    options.push(current);
    options.sort((a, b) => a - b);
  }
  return options;
}

/** Human-readable fade-out duration (`15 s`, `2 min`). */
export function formatBacklightDuration(seconds: number): string {
  if (seconds >= 60 && seconds % 60 === 0) return `${seconds / 60} min`;
  return `${seconds} s`;
}
