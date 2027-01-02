import type { Rgb } from "../types";

/** Colour a lighting zone shows while it is switched off (translucent diffuser). */
export const UNLIT_COLOR: Rgb = { r: 35, g: 46, b: 64 };

export interface ZoneSetting {
  /** 0 off, 1 static, 2 breathing, 3 cycle, 4 wave. */
  effect: number;
  color: Rgb;
  /** 0..100 brightness percentage. */
  brightness: number;
  /** Animation period in milliseconds (breathing/cycle/wave). */
  period: number;
}

export const DEFAULT_ZONE_SETTING: ZoneSetting = {
  effect: 1,
  color: { r: 34, g: 211, b: 238 },
  brightness: 100,
  period: 4000,
};

export const EFFECT_OFF = 0;
export const EFFECT_STATIC = 1;
export const EFFECT_BREATHING = 2;
export const EFFECT_CYCLE = 3;
export const EFFECT_WAVE = 4;

/** Effects that animate on their own (breathing, cycle, wave). */
export function isAnimatedEffect(effect: number): boolean {
  return effect >= EFFECT_BREATHING;
}

export function defaultZoneSettings(count: number): ZoneSetting[] {
  return Array.from({ length: Math.max(0, count) }, () => ({
    ...DEFAULT_ZONE_SETTING,
    color: { ...DEFAULT_ZONE_SETTING.color },
  }));
}

/** All effect kinds the UI can offer (0 off .. 4 wave). */
export const ALL_EFFECT_KINDS = [EFFECT_OFF, EFFECT_STATIC, EFFECT_BREATHING, EFFECT_CYCLE, EFFECT_WAVE];

/**
 * Converts the backend snapshot lighting array into store zone settings when
 * it matches the connected device's zone count. Returns null when the snapshot
 * does not carry usable lighting state.
 */
export function zoneSettingsFromSnapshot(
  zones: number,
  lighting:
    | Array<{
        effect: number;
        color: Rgb;
        brightness: number;
        period: number;
      }>
    | undefined,
): ZoneSetting[] | null {
  if (!lighting || lighting.length === 0 || lighting.length !== zones) return null;
  return lighting.map((zone) => ({
    effect: Math.min(4, Math.max(0, Math.trunc(zone.effect))),
    color: { ...zone.color },
    brightness: Math.min(100, Math.max(0, Math.trunc(zone.brightness))),
    period: Math.max(100, Math.trunc(zone.period)),
  }));
}

/** Effect kinds advertised for one zone (all kinds when unknown). */
export function supportedEffectsFor(
  lighting: Array<{ supportedEffects: number[] }> | undefined,
  zone: number,
): number[] {
  const entry = lighting?.[zone];
  if (!entry || entry.supportedEffects.length === 0) return ALL_EFFECT_KINDS;
  return entry.supportedEffects;
}

function clampChannel(value: number): number {
  return Math.round(Math.min(255, Math.max(0, value)));
}

function scaleRgb(color: Rgb, brightness: number): Rgb {
  const factor = Math.min(100, Math.max(0, brightness)) / 100;
  return {
    r: clampChannel(color.r * factor),
    g: clampChannel(color.g * factor),
    b: clampChannel(color.b * factor),
  };
}

/** HSV (h in degrees, s/v in 0..1) to RGB. */
export function hsv(hue: number, saturation: number, value: number): Rgb {
  const h = ((hue % 360) + 360) % 360;
  const c = value * saturation;
  const x = c * (1 - Math.abs(((h / 60) % 2) - 1));
  const m = value - c;
  let r = 0;
  let g = 0;
  let b = 0;
  if (h < 60) [r, g, b] = [c, x, 0];
  else if (h < 120) [r, g, b] = [x, c, 0];
  else if (h < 180) [r, g, b] = [0, c, x];
  else if (h < 240) [r, g, b] = [0, x, c];
  else if (h < 300) [r, g, b] = [x, 0, c];
  else [r, g, b] = [c, 0, x];
  return { r: clampChannel((r + m) * 255), g: clampChannel((g + m) * 255), b: clampChannel((b + m) * 255) };
}

export interface ZoneLight {
  /** Effective colour of the zone at this instant (UNLIT_COLOR when off). */
  rgb: Rgb;
  /** Halo strength 0..1 around the lit element. */
  glow: number;
}

/**
 * Computes the light a single zone emits at `time` (milliseconds since the
 * animation started). `zoneCount` and `index` drive the wave phase.
 */
export function zoneLight(setting: ZoneSetting, index: number, zoneCount: number, time: number): ZoneLight {
  const { effect, color, brightness, period } = setting;
  if (effect === EFFECT_OFF || brightness <= 0) {
    return { rgb: UNLIT_COLOR, glow: 0 };
  }
  const level = brightness / 100;
  const cycleMs = Math.max(100, period);
  const phase = ((time % cycleMs) + cycleMs) % cycleMs / cycleMs;

  if (effect === EFFECT_STATIC) {
    return { rgb: scaleRgb(color, brightness), glow: 0.32 * level };
  }
  if (effect === EFFECT_BREATHING) {
    // Smooth cosine crossfade between a dim and full glow.
    const wave = 0.5 - 0.5 * Math.cos(2 * Math.PI * phase);
    const dim = 0.2 + 0.8 * wave;
    return { rgb: scaleRgb(color, brightness * dim), glow: 0.34 * level * dim };
  }
  if (effect === EFFECT_CYCLE) {
    return { rgb: scaleRgb(hsv(phase * 360, 0.9, 1), brightness), glow: 0.32 * level };
  }
  // Wave: the same rainbow cycle travels along the zones.
  const offset = zoneCount > 0 ? index / zoneCount : 0;
  const hue = (((phase - offset) % 1) + 1) % 1 * 360;
  return { rgb: scaleRgb(hsv(hue, 0.9, 1), brightness), glow: 0.32 * level };
}

/** Formats a colour as a CSS rgb() string. */
export function rgbCss({ r, g, b }: Rgb): string {
  return `rgb(${clampChannel(r)}, ${clampChannel(g)}, ${clampChannel(b)})`;
}
