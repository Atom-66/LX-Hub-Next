/** Equalizer response math shared by the live curve chart and tests. */

export const EQ_MIN_DB = -12;
export const EQ_MAX_DB = 12;
export const EQ_MIN_FREQ = 20;
export const EQ_MAX_FREQ = 20000;

export interface EqCurvePoint {
  freq: number;
  db: number;
}

/** Parses a band label such as `80`, `2200` or `16k` into Hz. */
export function parseBandFrequency(label: string): number {
  const trimmed = label.trim().toLowerCase();
  if (trimmed.endsWith("k")) {
    const value = Number.parseFloat(trimmed.slice(0, -1));
    return Number.isFinite(value) && value > 0 ? Math.round(value * 1000) : 1000;
  }
  const value = Number.parseFloat(trimmed);
  return Number.isFinite(value) && value > 0 ? value : 1000;
}

type Biquad = {
  b0: number;
  b1: number;
  b2: number;
  a0: number;
  a1: number;
  a2: number;
};

function peaking(gainDb: number, freq: number, q: number, sampleRate: number): Biquad {
  const a = 10 ** (gainDb / 40);
  const w0 = (2 * Math.PI * freq) / sampleRate;
  const alpha = Math.sin(w0) / (2 * q);
  const cos = Math.cos(w0);
  return {
    b0: 1 + alpha * a,
    b1: -2 * cos,
    b2: 1 - alpha * a,
    a0: 1 + alpha / a,
    a1: -2 * cos,
    a2: 1 - alpha / a,
  };
}

function lowShelf(gainDb: number, freq: number, sampleRate: number): Biquad {
  const a = 10 ** (gainDb / 40);
  const w0 = (2 * Math.PI * freq) / sampleRate;
  const cos = Math.cos(w0);
  const alpha = (Math.sin(w0) / 2) * Math.SQRT2;
  const sqrtA = Math.sqrt(a);
  return {
    b0: a * (a + 1 - (a - 1) * cos + 2 * sqrtA * alpha),
    b1: 2 * a * (a - 1 - (a + 1) * cos),
    b2: a * (a + 1 - (a - 1) * cos - 2 * sqrtA * alpha),
    a0: a + 1 + (a - 1) * cos + 2 * sqrtA * alpha,
    a1: -2 * (a - 1 + (a + 1) * cos),
    a2: a + 1 + (a - 1) * cos - 2 * sqrtA * alpha,
  };
}

function highShelf(gainDb: number, freq: number, sampleRate: number): Biquad {
  const a = 10 ** (gainDb / 40);
  const w0 = (2 * Math.PI * freq) / sampleRate;
  const cos = Math.cos(w0);
  const alpha = (Math.sin(w0) / 2) * Math.SQRT2;
  const sqrtA = Math.sqrt(a);
  return {
    b0: a * (a + 1 + (a - 1) * cos + 2 * sqrtA * alpha),
    b1: -2 * a * (a - 1 + (a + 1) * cos),
    b2: a * (a + 1 + (a - 1) * cos - 2 * sqrtA * alpha),
    a0: a + 1 - (a - 1) * cos + 2 * sqrtA * alpha,
    a1: 2 * (a - 1 - (a + 1) * cos),
    a2: a + 1 - (a - 1) * cos - 2 * sqrtA * alpha,
  };
}

function magnitudeDb(filter: Biquad, freq: number, sampleRate: number): number {
  if (filter.a0 === 0) return 0;
  const w = (2 * Math.PI * freq) / sampleRate;
  const cos1 = Math.cos(w);
  const sin1 = Math.sin(w);
  const cos2 = Math.cos(2 * w);
  const sin2 = Math.sin(2 * w);
  const numRe = filter.b0 + filter.b1 * cos1 + filter.b2 * cos2;
  const numIm = -(filter.b1 * sin1 + filter.b2 * sin2);
  const denRe = filter.a0 + filter.a1 * cos1 + filter.a2 * cos2;
  const denIm = -(filter.a1 * sin1 + filter.a2 * sin2);
  const num = Math.hypot(numRe, numIm);
  const den = Math.hypot(denRe, denIm);
  if (den === 0 || num === 0) return 0;
  return 20 * Math.log10(num / den);
}

/**
 * Combined magnitude response (dB) of the serial Padé-style graphic equalizer
 * graph generated for PipeWire: low shelf first band, peaking middles, high
 * shelf last band.
 */
export function eqResponseDb(
  labels: string[],
  gains: number[],
  freq: number,
  sampleRate = 48000,
): number {
  const total = Math.min(labels.length, gains.length);
  if (total === 0) return 0;
  let totalDb = 0;
  for (let index = 0; index < total; index += 1) {
    const gain = gains[index] ?? 0;
    if (gain === 0) continue;
    const center = parseBandFrequency(labels[index]);
    const filter =
      total > 1 && index === 0
        ? lowShelf(gain, center, sampleRate)
        : total > 1 && index === total - 1
          ? highShelf(gain, center, sampleRate)
          : peaking(gain, center, 1.41, sampleRate);
    totalDb += magnitudeDb(filter, freq, sampleRate);
  }
  return Math.max(EQ_MIN_DB, Math.min(EQ_MAX_DB, totalDb));
}

/** Samples the response curve on a logarithmic 20 Hz–20 kHz grid. */
export function eqCurvePoints(
  labels: string[],
  gains: number[],
  count = 160,
  sampleRate = 48000,
): EqCurvePoint[] {
  const points: EqCurvePoint[] = [];
  const logMin = Math.log10(EQ_MIN_FREQ);
  const logMax = Math.log10(EQ_MAX_FREQ);
  for (let i = 0; i < count; i += 1) {
    const freq = 10 ** (logMin + ((logMax - logMin) * i) / (count - 1));
    points.push({ freq, db: eqResponseDb(labels, gains, freq, sampleRate) });
  }
  return points;
}

/** Formats a band frequency for a compact axis/control label. */
export function formatFrequency(hz: number): string {
  if (hz >= 1000) {
    const value = hz / 1000;
    return `${Number.isInteger(value) ? value : value.toFixed(1)}k`;
  }
  return `${Math.round(hz)}`;
}
