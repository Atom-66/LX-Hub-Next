import { useLanguage } from "../i18n";
import { lazy, Suspense, useEffect, useId, useState, type ReactNode } from "react";

import type { ButtonView, SpotView } from "../types";

const CalibrationOverlay = import.meta.env.DEV ? lazy(() => import("./CalibrationOverlay")) : null;

const useCalibration = import.meta.env.DEV ? useDevCalibration : () => null;

function useDevCalibration(showHotspots: boolean) {
  const [calibration, setCalibration] = useState(() => new URLSearchParams(location.search).get("calibrate") === "1");

  useEffect(() => {
    if (!showHotspots) return;
    function toggle(event: KeyboardEvent) {
      if (event.ctrlKey && event.shiftKey && event.key.toLowerCase() === "e") {
        event.preventDefault();
        event.stopImmediatePropagation();
        if (!event.repeat) {
          setCalibration(value => !value);
        }
      }
    }
    window.addEventListener("keydown", toggle, true);
    return () => window.removeEventListener("keydown", toggle, true);
  }, [showHotspots]);

  return { enabled: calibration, close: () => setCalibration(false) };
}

export interface MouseSvgProps {
  offlinePlaceholder?: ReactNode;
  modelId?: string;
  spots: SpotView[];
  buttons: ButtonView[];
  selected: number;
  onSelect: (button: number) => void;
  /** Accent color for body outline, hotspots and glow. */
  tint?: string;
  /** Hide the clickable hotspots (used for the lighting preview). */
  showHotspots?: boolean;
  /** Product photo URL declared by the model; falls back to the vector mouse. */
  photoUrl?: string | null;
  /** Physical button slots currently reported pressed by Button Spy. */
  spyButtons?: number[];
  className?: string;
}

const MOUSE_W = 100;
const VECTOR_ASPECT = 300 / 420;
const LEFT_GUTTER = 24;
const RIGHT_GUTTER = 6;
const BADGE_R = 2.7;

function isSideThumb(spot: SpotView): boolean {
  if (spot.badge) return spot.badge[0] < 0;
  return spot.side === "left" && spot.x <= 25 && spot.y >= 45;
}

function truncate(text: string, max: number): string {
  return text.length > max ? `${text.slice(0, max - 1)}…` : text;
}

/**
 * Compact badge codes for the full readable button labels declared in
 * device descriptors, so the mouse stage never falls back to generic B1..Bn
 * markings while keeping the circular badges legible.
 */
const BADGE_CODES: Record<string, string> = {
  "Left Click": "L",
  "Right Click": "R",
  "Wheel Click": "W",
  "Wheel": "W",
  "Middle Click": "W",
  "Back": "B",
  "Forward": "F",
  "DPI Shift": "DS",
  "DPI Up": "D+",
  "DPI Down": "D-",
  "DPI Button": "DPI",
  "DPI Cycle": "DC",
  "Profile Cycle": "P",
  "Tilt Left": "TL",
  "Tilt Right": "TR",
  "G-Shift": "GS",
  "Mode Shift": "MS",
  "Gesture": "G",
  "Speed Switch": "SS",
  "Scroll Up": "SU",
  "Scroll Down": "SD",
  "Scroll Left": "SL",
  "Scroll Right": "SR",
  "Side Button 1": "S1",
  "Side Button 4": "S4",
  "Side Button 5": "S5",
  "Side Button 6": "S6",
  "Right Back": "RB",
  "Right Front": "RF",
  "Left": "L",
  "Right": "R",
};

export function badgeCode(label: string, fallback: string): string {
  return BADGE_CODES[label] ?? truncate(fallback, 4);
}

/**
 * Top-down mouse stage. Renders the model's real product photo with compact
 * on-button circular badges (and clean left leader lines for side thumb
 * buttons), plus a crisp floating hover tooltip. Falls back to a generic vector
 * mouse when offline or when no photo is configured.
 */
export function MouseSvg(props: MouseSvgProps) {
  const calibration = useCalibration(props.showHotspots ?? true);
  if (CalibrationOverlay && calibration?.enabled && props.showHotspots !== false) {
    return <Suspense fallback={null}><CalibrationOverlay stage={props} onClose={calibration.close} /></Suspense>;
  }
  return props.offlinePlaceholder ?? <MouseStage {...props} />;
}

export interface CalibrationGeometry {
  mouseH: number;
  leftPad: number;
  rightPad: number;
  sideBadgeY: Map<number, number>;
}

export function MouseStage({
  renderCalibration,
  spots,
  buttons,
  selected,
  onSelect,
  tint = "#22d3ee",
  showHotspots = true,
  photoUrl = null,
  spyButtons = [],
  className,
}: MouseSvgProps & { renderCalibration?: (geometry: CalibrationGeometry) => ReactNode }) {
  const { deviceText, t } = useLanguage();
  const uid = useId().replace(/[^a-zA-Z0-9]/g, "");
  const bodyId = `mouse-body-${uid}`;
  const glowId = `hotspot-glow-${uid}`;
  const shadowId = `photo-shadow-${uid}`;

  const [aspect, setAspect] = useState<number | null>(null);
  const [failed, setFailed] = useState(false);
  const [hovered, setHovered] = useState<number | null>(null);

  const editing = import.meta.env.DEV && !!renderCalibration;

  useEffect(() => {
    setAspect(null);
    setFailed(false);
  }, [photoUrl]);

  const photoSrc = photoUrl ?? "";
  // Bundled schematics share one fixed 300×420 canvas; use its real ratio rather
  // than trusting the engine's naturalWidth/naturalHeight for an SVG image.
  const bundledSchematic = /^\/mice\/[a-z0-9-]+\.svg$/.test(photoSrc);
  const usePhoto = bundledSchematic || (photoSrc.length > 0 && !failed && aspect !== null && aspect > 0);
  const aspectRatio = bundledSchematic ? 300 / 420 : usePhoto && aspect ? aspect : VECTOR_ASPECT;
  const mouseH = MOUSE_W / aspectRatio;

  const hasSideThumb = showHotspots && spots.some(isSideThumb);
  const leftPad = editing || (usePhoto && hasSideThumb) ? LEFT_GUTTER : 4;
  const rightPad = usePhoto ? RIGHT_GUTTER : 0;
  const photoLayout = editing || usePhoto;
  const viewW = photoLayout ? MOUSE_W + leftPad + rightPad : 300;
  const viewH = photoLayout ? mouseH + 8 : 420;
  const viewBox = photoLayout ? `${-leftPad} -4 ${viewW} ${viewH}` : "0 0 300 420";

  const actionFor = (button: number) =>
    buttons.find((entry) => entry.button === button)?.action ?? t("Unassigned");

  // Precompute neatly spaced Y positions for side thumb callout badges (G6, G5, G4).
  const sideSpots = [...spots.filter(isSideThumb)].sort((a, b) => a.y - b.y);
  const sideBadgeY = new Map<number, number>();
  sideSpots.forEach((spot, idx) => {
    const rawY = (spot.y / 100) * mouseH;
    if (idx === 0) {
      sideBadgeY.set(spot.button, rawY - 7);
    } else {
      const prevY = sideBadgeY.get(sideSpots[idx - 1].button) ?? rawY;
      sideBadgeY.set(spot.button, Math.max(rawY, prevY + BADGE_R * 3.4));
    }
  });

  const hoveredSpot = hovered !== null ? spots.find((s) => s.button === hovered) ?? null : null;

  const preloader =
    photoSrc.length > 0 && !bundledSchematic && !failed ? (
      <img
        key={photoSrc}
        src={photoSrc}
        alt=""
        aria-hidden="true"
        style={{ position: "absolute", width: 1, height: 1, opacity: 0, pointerEvents: "none" }}
        onLoad={(event) => {
          const el = event.currentTarget;
          if (el.naturalWidth > 0 && el.naturalHeight > 0) {
            setAspect(el.naturalWidth / el.naturalHeight);
          }
        }}
        onError={() => setFailed(true)}
      />
    ) : null;

  return (
    <>
      {preloader}
      <svg
        viewBox={viewBox}
        width={viewW}
        height={viewH}
        preserveAspectRatio="xMidYMid meet"
        className={className}
        role="img"
        aria-label={t("Mouse layout")}
      >
        <defs>
          <linearGradient id={bodyId} x1="0" y1="0" x2="0" y2="1">
            <stop offset="0%" stopColor="#1b2434" />
            <stop offset="100%" stopColor="#0b0f16" />
          </linearGradient>
          <filter id={glowId} x="-150%" y="-150%" width="400%" height="400%">
            <feGaussianBlur stdDeviation="2.4" result="blur" />
            <feMerge>
              <feMergeNode in="blur" />
              <feMergeNode in="SourceGraphic" />
            </feMerge>
          </filter>
          <filter id={shadowId} x="-20%" y="-20%" width="140%" height="140%">
            <feDropShadow dx="0" dy="6" stdDeviation="7" floodColor="#000000" floodOpacity="0.6" />
          </filter>
        </defs>

        {usePhoto ? (
          <>
            {/*
             * The photo fills exactly the MOUSE_W × mouseH box (mouseH is derived
             * from the image's natural aspect ratio). Every hotspot coordinate is a
             * percentage of that same box, so `preserveAspectRatio="none"` keeps the
             * photo 1:1 with the overlay with no letterboxing or offset.
             */}
            <image
              href={photoSrc}
              x={0}
              y={0}
              width={MOUSE_W}
              height={mouseH}
              preserveAspectRatio="none"
              filter={`url(#${shadowId})`}
            />

            {showHotspots && !editing ? (
              <>
                {spots.map((spot) => {
                  const ax = spot.x;
                  const ay = (spot.y / 100) * mouseH;
                  const side = isSideThumb(spot);
                  const bx = spot.badge ? (spot.badge[0] / 100) * MOUSE_W : side ? -14.5 : ax;
                  const by = spot.badge
                    ? (spot.badge[1] / 100) * mouseH
                    : side
                      ? (sideBadgeY.get(spot.button) ?? ay)
                      : ay;
                  const active = spot.button === selected;
                  const isHov = spot.button === hovered;
                  const spied = spyButtons.includes(spot.button);
                  const lit = active || isHov || spied;
                  const calloutDx = ax - bx;
                  const calloutDy = ay - by;
                  const calloutLength = Math.hypot(calloutDx, calloutDy);
                  const hasCallout = side || calloutLength > BADGE_R * 1.15;
                  const calloutUnitX = calloutLength > 0 ? calloutDx / calloutLength : 0;
                  const calloutUnitY = calloutLength > 0 ? calloutDy / calloutLength : 0;
                  return (
                    <g
                      key={`spot-${spot.button}`}
                      onClick={() => onSelect(spot.button)}
                      onMouseEnter={() => setHovered(spot.button)}
                      onMouseLeave={() => setHovered((cur) => (cur === spot.button ? null : cur))}
                      className="cursor-pointer"
                      role="button"
                      aria-label={deviceText(spot.label)}
                      filter={spied ? `url(#${glowId})` : undefined}
                    >
                      <title>{deviceText(spot.label)}</title>
                      {hasCallout ? (
                        <>
                          <line
                            x1={bx + calloutUnitX * BADGE_R}
                            y1={by + calloutUnitY * BADGE_R}
                            x2={ax - calloutUnitX * 1.5}
                            y2={ay - calloutUnitY * 1.5}
                            stroke={lit ? tint : "#64748b"}
                            strokeOpacity={lit ? 0.95 : 0.65}
                            strokeWidth={lit ? 1.1 : 0.7}
                          />
                          <circle
                            cx={ax}
                            cy={ay}
                            r={lit ? 1.8 : 1.3}
                            fill={lit ? tint : "#cbd5e1"}
                          />
                        </>
                      ) : null}

                      {/* Larger transparent hit target */}
                      <circle cx={bx} cy={by} r={BADGE_R * 1.6} fill="transparent" />

                      {spied ? (
                        <circle
                          cx={bx}
                          cy={by}
                          r={BADGE_R * 1.32}
                          fill="none"
                          stroke="#f8fafc"
                          strokeWidth={0.85}
                          strokeOpacity={0.95}
                        />
                      ) : null}
                      {/* Crisp circular badge */}
                      <circle
                        cx={bx}
                        cy={by}
                        r={BADGE_R}
                        fill={spied ? "#f8fafc" : active ? tint : isHov ? "#162638" : "#0b0f17"}
                        fillOpacity={active || spied ? 0.96 : 0.88}
                        stroke={lit ? tint : "#475569"}
                        strokeWidth={lit ? 1.15 : 0.75}
                      />
                      <text
                        x={bx}
                        y={by + 0.2}
                        textAnchor="middle"
                        dominantBaseline="central"
                        fontSize={spot.label.length > 2 ? 3.3 : 3.7}
                        fontFamily="Inter, ui-sans-serif, system-ui, sans-serif"
                        fontWeight={700}
                        fill={active || spied ? "#061018" : "#e2e8f0"}
                      >
                        {badgeCode(spot.label, deviceText(spot.label))}
                      </text>
                    </g>
                  );
                })}

                {/* Sleek floating tooltip on hover */}
                {hoveredSpot ? (() => {
                  const side = isSideThumb(hoveredSpot);
                  const tx = hoveredSpot.badge
                    ? (hoveredSpot.badge[0] / 100) * MOUSE_W
                    : side
                      ? -14.5
                      : hoveredSpot.x;
                  const ty = hoveredSpot.badge
                    ? (hoveredSpot.badge[1] / 100) * mouseH
                    : side
                      ? (sideBadgeY.get(hoveredSpot.button) ?? (hoveredSpot.y / 100) * mouseH)
                      : (hoveredSpot.y / 100) * mouseH;
                  const boxW = 54;
                  const boxH = 16;
                  const rx = Math.max(-leftPad + 2, Math.min(MOUSE_W + rightPad - boxW - 2, tx - boxW / 2));
                  const ry = ty > 24 ? ty - BADGE_R - boxH - 3 : ty + BADGE_R + 3;
                  return (
                    <g pointerEvents="none">
                      <rect
                        x={rx}
                        y={ry}
                        width={boxW}
                        height={boxH}
                        rx={3.5}
                        fill="#0b101b"
                        fillOpacity={0.96}
                        stroke={tint}
                        strokeOpacity={0.65}
                        strokeWidth={0.75}
                      />
                      <text
                        x={rx + 4}
                        y={ry + 6.2}
                        fontSize={4.2}
                        fontFamily="Inter, ui-sans-serif, system-ui, sans-serif"
                        fontWeight={700}
                        fill="#f8fafc"
                      >
                        {`${deviceText(hoveredSpot.label)} · ${truncate(deviceText(actionFor(hoveredSpot.button)), 14)}`}
                      </text>
                      <text
                        x={rx + 4}
                        y={ry + 12.2}
                        fontSize={3.5}
                        fontFamily="JetBrains Mono, ui-monospace, monospace"
                        fill="#94a3b8"
                      >
                        {t("Button {number} · Click to edit", { number: hoveredSpot.button })}
                      </text>
                    </g>
                  );
                })() : null}
              </>
            ) : null}
          </>
        ) : (
          <>
            <g transform={editing ? "scale(0.3333333333)" : undefined}>
              <ellipse cx="150" cy="402" rx="92" ry="12" fill="#000" opacity="0.45" />
              <path
                d="M150 16 C206 16 248 62 252 132 C256 204 254 302 234 356 C220 398 190 408 150 408 C110 408 80 398 66 356 C46 302 44 204 48 132 C52 62 94 16 150 16 Z"
                fill={`url(#${bodyId})`}
                stroke={tint}
                strokeOpacity="0.35"
                strokeWidth="2"
              />
              <line x1="150" y1="22" x2="150" y2="154" stroke="#070a10" strokeWidth="3" strokeLinecap="round" />
              <path d="M64 150 Q150 174 236 150" fill="none" stroke="#070a10" strokeWidth="3" />
              <rect x="138" y="92" width="24" height="56" rx="10" fill="#070a10" stroke={tint} strokeOpacity="0.45" strokeWidth="1.5" />
            </g>

            {showHotspots && !editing
              ? spots.map((spot) => {
                  const active = spot.button === selected;
                  const spied = spyButtons.includes(spot.button);
                  const cx = (spot.x / 100) * 300;
                  const cy = (spot.y / 100) * 420;
                  return (
                    <g
                      key={spot.button}
                      onClick={() => onSelect(spot.button)}
                      className="cursor-pointer"
                      role="button"
                      aria-label={deviceText(spot.label)}
                      filter={active || spied ? `url(#${glowId})` : undefined}
                    >
                      <title>{deviceText(spot.label)}</title>
                      {spied ? (
                        <circle
                          cx={cx}
                          cy={cy}
                          r={21}
                          fill="none"
                          stroke="#f8fafc"
                          strokeWidth={2.4}
                        />
                      ) : null}
                      <circle
                        cx={cx}
                        cy={cy}
                        r={16}
                        fill={spied ? "#f8fafc" : active ? tint : "#141925"}
                        fillOpacity={active || spied ? 0.92 : 0.85}
                        stroke={active || spied ? "#ffffff" : tint}
                        strokeOpacity={active || spied ? 0.95 : 0.4}
                        strokeWidth={active || spied ? 2 : 1.2}
                      />
                      <text
                        x={cx}
                        y={cy}
                        textAnchor="middle"
                        dominantBaseline="central"
                        fontSize={10}
                        fontFamily="JetBrains Mono, ui-monospace, monospace"
                        fontWeight={700}
                        fill={active || spied ? "#07090e" : "#cbd5e1"}
                      >
                        {badgeCode(spot.label, deviceText(spot.label))}
                      </text>
                    </g>
                  );
                })
              : null}
          </>
        )}
        {import.meta.env.DEV && renderCalibration?.({ mouseH, leftPad, rightPad, sideBadgeY })}
      </svg>
    </>
  );
}
