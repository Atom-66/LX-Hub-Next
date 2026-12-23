import { useMemo } from "react";

import { useLanguage } from "../i18n";
import {
  EQ_MAX_DB,
  EQ_MAX_FREQ,
  EQ_MIN_DB,
  EQ_MIN_FREQ,
  eqCurvePoints,
  eqResponseDb,
  formatFrequency,
  parseBandFrequency,
} from "./eqCurve";

const WIDTH = 800;
const HEIGHT = 220;
const MARGIN = { top: 14, right: 14, bottom: 26, left: 38 };
const PLOT_W = WIDTH - MARGIN.left - MARGIN.right;
const PLOT_H = HEIGHT - MARGIN.top - MARGIN.bottom;

const FREQ_TICKS = [20, 50, 100, 200, 500, 1000, 2000, 5000, 20000];
const DB_TICKS = [12, 6, 0, -6, -12];

function xForFreq(freq: number): number {
  const ratio = Math.log10(freq / EQ_MIN_FREQ) / Math.log10(EQ_MAX_FREQ / EQ_MIN_FREQ);
  return MARGIN.left + ratio * PLOT_W;
}

function yForDb(db: number): number {
  const ratio = (EQ_MAX_DB - db) / (EQ_MAX_DB - EQ_MIN_DB);
  return MARGIN.top + ratio * PLOT_H;
}

/** Live frequency-response chart for the equalizer draft curve. */
export function EqCurve({
  labels,
  gains,
  preampDb = 0,
  activeIndex,
}: {
  labels: string[];
  gains: number[];
  preampDb?: number;
  activeIndex?: number;
}) {
  const { t } = useLanguage();
  const points = useMemo(
    () => eqCurvePoints(labels, gains, 160, 48000, preampDb),
    [labels, gains, preampDb],
  );
  const rawPoints = useMemo(
    () => (Math.abs(preampDb) >= 0.05 ? eqCurvePoints(labels, gains, 160, 48000, 0) : null),
    [labels, gains, preampDb],
  );
  const path = useMemo(
    () =>
      points
        .map((point, index) => {
          const x = xForFreq(point.freq).toFixed(2);
          const y = yForDb(point.db).toFixed(2);
          return `${index === 0 ? "M" : "L"}${x} ${y}`;
        })
        .join(" "),
    [points],
  );
  const rawPath = useMemo(
    () =>
      rawPoints
        ? rawPoints
            .map((point, index) => {
              const x = xForFreq(point.freq).toFixed(2);
              const y = yForDb(point.db).toFixed(2);
              return `${index === 0 ? "M" : "L"}${x} ${y}`;
            })
            .join(" ")
        : null,
    [rawPoints],
  );
  const zeroY = yForDb(0).toFixed(2);
  const area = `${path} L${(MARGIN.left + PLOT_W).toFixed(2)} ${yForDb(EQ_MIN_DB).toFixed(2)} L${MARGIN.left} ${yForDb(EQ_MIN_DB).toFixed(2)} Z`;
  const markers = labels.slice(0, gains.length).map((label, index) => {
    const freq = parseBandFrequency(label);
    const gain = Math.max(EQ_MIN_DB, Math.min(EQ_MAX_DB, gains[index] ?? 0));
    return {
      index,
      freq,
      gain,
      x: xForFreq(freq),
      y: yForDb(eqResponseDb(labels, gains, freq, 48000, preampDb)),
    };
  });

  return (
    <svg
      viewBox={`0 0 ${WIDTH} ${HEIGHT}`}
      role="img"
      aria-label={t("Frequency response curve")}
      className="block h-auto w-full select-none"
    >
      <rect
        x={MARGIN.left}
        y={MARGIN.top}
        width={PLOT_W}
        height={PLOT_H}
        rx="10"
        fill="#0a0f18"
        stroke="#1e2636"
      />
      {DB_TICKS.map((db) => {
        const y = yForDb(db);
        return (
          <g key={`db-${db}`}>
            <line
              x1={MARGIN.left}
              x2={MARGIN.left + PLOT_W}
              y1={y}
              y2={y}
              stroke={db === 0 ? "#3b4a61" : "#1b2433"}
              strokeWidth={db === 0 ? 1.4 : 1}
            />
            <text
              x={MARGIN.left - 8}
              y={y + 3.5}
              textAnchor="end"
              fontSize="11"
              fill={db === 0 ? "#cbd5e1" : "#94a3b8"}
              fontFamily="JetBrains Mono, monospace"
              style={{ fontVariantNumeric: "tabular-nums" }}
            >
              {db > 0 ? `+${db}` : db}
            </text>
          </g>
        );
      })}
      {FREQ_TICKS.map((freq, index) => {
        const x = xForFreq(freq);
        return (
          <g key={`f-${freq}`}>
            <line
              x1={x}
              x2={x}
              y1={MARGIN.top}
              y2={MARGIN.top + PLOT_H}
              stroke="#1a2332"
              strokeWidth="1"
            />
            <text
              x={x}
              y={HEIGHT - 7}
              textAnchor={index === 0 ? "start" : index === FREQ_TICKS.length - 1 ? "end" : "middle"}
              fontSize="11"
              fill="#94a3b8"
              fontFamily="JetBrains Mono, monospace"
              style={{ fontVariantNumeric: "tabular-nums" }}
            >
              {formatFrequency(freq)}
            </text>
          </g>
        );
      })}
      <line
        x1={MARGIN.left}
        x2={MARGIN.left + PLOT_W}
        y1={zeroY}
        y2={zeroY}
        stroke="#22d3ee"
        strokeOpacity="0.25"
        strokeDasharray="3 4"
      />
      <path d={area} fill="#22d3ee" fillOpacity="0.1" />
      {rawPath ? (
        <path
          d={rawPath}
          fill="none"
          stroke="#94a3b8"
          strokeOpacity="0.32"
          strokeWidth="1.4"
          strokeDasharray="4 4"
          strokeLinejoin="round"
        />
      ) : null}
      <path
        d={path}
        fill="none"
        stroke="#22d3ee"
        strokeWidth="2.4"
        strokeLinejoin="round"
        strokeLinecap="round"
      />
      {markers.map((marker) => (
        <g key={`band-${marker.index}`}>
          <line
            x1={marker.x}
            x2={marker.x}
            y1={MARGIN.top}
            y2={MARGIN.top + PLOT_H}
            stroke="#22d3ee"
            strokeOpacity={marker.index === activeIndex ? 0.35 : 0.06}
            strokeWidth="1"
          />
          <circle
            cx={marker.x}
            cy={marker.y}
            r={marker.index === activeIndex ? 5.2 : 3.6}
            fill={marker.index === activeIndex ? "#22d3ee" : "#07090e"}
            stroke={Math.abs(marker.gain) > 0 ? "#22d3ee" : "#94a3b8"}
            strokeWidth="2"
          />
        </g>
      ))}
    </svg>
  );
}
