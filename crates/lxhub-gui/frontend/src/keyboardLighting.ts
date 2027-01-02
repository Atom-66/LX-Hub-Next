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
