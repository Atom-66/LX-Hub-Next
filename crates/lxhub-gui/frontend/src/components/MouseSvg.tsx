import { useLanguage } from "../i18n";
import { lazy, Suspense, useEffect, useId, useState, type ReactNode } from "react";

import type { ButtonView, DeviceVisual, SpotView } from "../types";
import { VisualPlaceholder } from "./DeviceVisual";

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
  /** Accent color for hotspots and buttons. */
  tint?: string;
  /** Hide the clickable hotspots (used for the lighting preview). */
  showHotspots?: boolean;
  /** Bundled real product photo URL declared by the model. */
  photoUrl?: string | null;
  /** Visual asset metadata; when it needs an asset an honest placeholder is shown. */
  visual?: DeviceVisual | null;
  /** Physical button slots currently reported pressed by Button Spy. */
  spyButtons?: number[];
  className?: string;
}

const MOUSE_W = 100;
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
 * Real-photo mouse stage with compact on-button circular badges (and clean left
 * leader lines for side thumb buttons), plus a crisp floating hover tooltip.
 * Devices without a licensed photo render an explicit placeholder instead of
 * invented artwork.
 */
export function MouseSvg(props: MouseSvgProps) {
  const { t } = useLanguage();
  const calibration = useCalibration(props.showHotspots ?? true);
  if (CalibrationOverlay && calibration?.enabled && props.showHotspots !== false) {
    return <Suspense fallback={null}><CalibrationOverlay stage={props} onClose={calibration.close} /></Suspense>;
  }
  if (props.offlinePlaceholder) return props.offlinePlaceholder;
  const missing = props.visual?.status === "needs_asset" || !props.photoUrl;
  if (missing) {
    return (
      <VisualPlaceholder
        title={t("Visual asset pending")}
        hint={props.visual?.reason ?? t("No licensed photo and RGB zone masks are bundled for this model yet.")}
        className={props.className}
      />
    );
  }
  return <MouseStage {...props} />;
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
  photoUrl,
  visual,
  spyButtons = [],
  className,
}: MouseSvgProps & { renderCalibration?: (geometry: CalibrationGeometry) => ReactNode }) {
  const { deviceText, t } = useLanguage();
  const uid = useId().replace(/[^a-zA-Z0-9]/g, "");
  const glowId = `hotspot-glow-${uid}`;
  const shadowId = `photo-shadow-${uid}`;

  const declaredAspect =
    visual && visual.photoWidth > 0 && visual.photoHeight > 0
      ? visual.photoWidth / visual.photoHeight
      : null;
  const [aspect, setAspect] = useState<number | null>(declaredAspect);
  const [failed, setFailed] = useState(false);
  const [hovered, setHovered] = useState<number | null>(null);

  const editing = import.meta.env.DEV && !!renderCalibration;

  useEffect(() => {
    setAspect(declaredAspect);
    setFailed(false);
  }, [photoUrl, declaredAspect]);

  const photoSrc = photoUrl ?? "";

  if (!photoSrc || failed) {
    return (
      <VisualPlaceholder
        title={t("Visual asset pending")}
        hint={visual?.reason ?? t("No licensed photo and RGB zone masks are bundled for this model yet.")}
        className={className}
      />
    );
  }

  const aspectRatio = aspect && aspect > 0 ? aspect : 3 / 4;
  const mouseH = MOUSE_W / aspectRatio;

  const hasSideThumb = showHotspots && spots.some(isSideThumb);
  const leftPad = editing || hasSideThumb ? LEFT_GUTTER : 4;
  const rightPad = RIGHT_GUTTER;
  const viewW = MOUSE_W + leftPad + rightPad;
  const viewH = mouseH + 8;
  const viewBox = `${-leftPad} -4 ${viewW} ${viewH}`;

  const actionFor = (button: number) =>
    buttons.find((entry) => entry.button === button)?.action ?? t("Unassigned");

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

  return (
    <>
      {!aspect ? (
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
      ) : null}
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

        {/*
         * The photo fills exactly the MOUSE_W × mouseH box; every hotspot
         * coordinate is a percentage of that same box, so
         * preserveAspectRatio="none" keeps the photo 1:1 with the overlay.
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

        {showHotspots && !editing
          ? spots.map((spot) => {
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
            })
          : null}

        {showHotspots && !editing && hoveredSpot ? (() => {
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
        {import.meta.env.DEV && renderCalibration?.({ mouseH, leftPad, rightPad, sideBadgeY })}
      </svg>
    </>
  );
}
