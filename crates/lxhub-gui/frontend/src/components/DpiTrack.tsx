import { useLanguage } from "../i18n";
import { useRef, useState, type PointerEvent as ReactPointerEvent } from "react";

import type { DpiStageView } from "../types";
import { clamp } from "./color";
import { cn } from "./ui";

type Drag =
  | { kind: "live"; dpi: number }
  | { kind: "stage"; index: number; dpi: number };

const TICK_VALUES = [100, 200, 400, 800, 1600, 3200, 6400, 12800, 25600];

interface DpiTrackProps {
  min: number;
  max: number;
  step: number;
  stages: DpiStageView[];
  currentDpi: number;
  activeStage: number;
  disabled?: boolean;
  onPick: (dpi: number) => void;
  onSelectStage: (index: number) => void;
  onEditStage: (stage: number, dpi: number) => void;
}

/**
 * A logarithmic DPI ruler (100..25,600). Stage nodes are draggable to edit
 * their saved value; clicking anywhere on the rail drags the live DPI handle.
 * Both only commit on pointer release so HID++ is never spammed while dragging.
 */
export function DpiTrack({
  min,
  max,
  step,
  stages,
  currentDpi,
  activeStage,
  disabled,
  onPick,
  onSelectStage,
  onEditStage,
}: DpiTrackProps) {
  const { t } = useLanguage();
  const trackRef = useRef<HTMLDivElement>(null);
  const [drag, setDrag] = useState<Drag | null>(null);
  const safeStep = Math.max(1, step);

  const logMin = Math.log(Math.max(1, min));
  const logMax = Math.log(Math.max(2, max));

  const pos = (dpi: number) => {
    if (max <= min) return 0;
    const clamped = clamp(dpi, min, max);
    return (Math.log(clamped) - logMin) / (logMax - logMin);
  };

  const dpiAt = (clientX: number) => {
    const el = trackRef.current;
    if (!el) return min;
    const rect = el.getBoundingClientRect();
    const frac = clamp((clientX - rect.left) / Math.max(1, rect.width), 0, 1);
    const raw = Math.exp(logMin + frac * (logMax - logMin));
    const aligned = Math.round((raw - min) / safeStep) * safeStep + min;
    return Math.round(clamp(aligned, min, max));
  };

  const liveDpi = drag?.kind === "live" ? drag.dpi : currentDpi;
  const ticks = TICK_VALUES.filter((value) => value >= min && value <= max);

  const startTrackDrag = (event: ReactPointerEvent<HTMLDivElement>) => {
    if (disabled) return;
    event.currentTarget.setPointerCapture(event.pointerId);
    setDrag({ kind: "live", dpi: dpiAt(event.clientX) });
  };

  const handleMove = (event: ReactPointerEvent<HTMLDivElement>) => {
    if (!drag) return;
    const dpi = dpiAt(event.clientX);
    if (dpi === drag.dpi) return;
    setDrag({ ...drag, dpi });
  };

  const handleEnd = (event: ReactPointerEvent<HTMLDivElement>) => {
    if (!drag) return;
    const el = event.currentTarget;
    if (el.hasPointerCapture(event.pointerId)) {
      el.releasePointerCapture(event.pointerId);
    }
    if (drag.kind === "live") {
      if (drag.dpi !== currentDpi) onPick(drag.dpi);
    } else {
      const stage = stages.find((entry) => entry.index === drag.index);
      if (!stage || drag.dpi !== stage.dpi) onEditStage(drag.index, drag.dpi);
    }
    setDrag(null);
  };

  return (
    <div
      className={cn(
        "relative h-36 rounded-2xl border border-line bg-panel/70",
        disabled && "opacity-50",
      )}
    >
      <div
        ref={trackRef}
        className={cn(
          "absolute inset-x-6 bottom-3 top-3 select-none touch-none",
          !disabled && "cursor-pointer",
        )}
        onPointerDown={startTrackDrag}
        onPointerMove={handleMove}
        onPointerUp={handleEnd}
        onPointerCancel={handleEnd}
      >
        <div className="absolute left-0 right-0 top-[46px] h-1 rounded-full bg-line" />

        {ticks.map((value) => (
          <div
            key={value}
            className="pointer-events-none absolute top-[40px] flex -translate-x-1/2 flex-col items-center"
            style={{ left: `${pos(value) * 100}%` }}
          >
            <span className="h-3 w-px bg-lineStrong" />
            <span className="mt-1.5 font-mono text-[10px] text-inkFaint">{value}</span>
          </div>
        ))}

        {stages.map((stage) => {
          const isDragging = drag?.kind === "stage" && drag.index === stage.index;
          const dpi = isDragging ? drag.dpi : stage.dpi;
          const active = stage.index === activeStage;
          return (
            <button
              key={stage.index}
              type="button"
              disabled={disabled}
              onPointerDown={(event) => {
                event.stopPropagation();
                if (disabled) return;
                trackRef.current?.setPointerCapture(event.pointerId);
                onSelectStage(stage.index);
                setDrag({ kind: "stage", index: stage.index, dpi: stage.dpi });
              }}
              className="absolute top-[46px] z-10 -translate-x-1/2 -translate-y-1/2 disabled:cursor-not-allowed"
              style={{ left: `${pos(dpi) * 100}%` }}
              title={t("Stage {number}: {dpi} DPI", { number: stage.index + 1, dpi })}
            >
              <span
                className={cn(
                  "block h-3.5 w-3.5 rounded-full border-2 transition-colors",
                  active
                    ? "border-accent bg-accent shadow-glow"
                    : "border-lineStrong bg-panel hover:border-accent/70",
                )}
              />
              <span
                className={cn(
                  "absolute left-1/2 top-[18px] -translate-x-1/2 whitespace-nowrap font-mono text-[10px]",
                  active ? "text-accent" : "text-inkFaint",
                )}
              >
                {dpi}
              </span>
            </button>
          );
        })}

        <div
          className="pointer-events-none absolute bottom-0 top-0 z-20 -translate-x-1/2"
          style={{ left: `${pos(liveDpi) * 100}%` }}
        >
          <div className="mx-auto h-full w-[2px] rounded-full bg-accent/70" />
          <div className="absolute left-1/2 top-0 -translate-x-1/2 rounded-md bg-accent px-1.5 py-0.5 font-mono text-[10px] font-bold text-void">
            {liveDpi}
          </div>
        </div>
      </div>
    </div>
  );
}
