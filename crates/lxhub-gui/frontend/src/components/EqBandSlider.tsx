import { useRef, type KeyboardEvent, type PointerEvent } from "react";

import { cn } from "./ui";

/** Lowest gain an equalizer band supports (dB), matching `lxhub-core`. */
export const EQ_MIN_DB = -12;
/** Highest gain an equalizer band supports (dB), matching `lxhub-core`. */
export const EQ_MAX_DB = 12;

/** Height of the slider handle in pixels; the handle travels inside the track. */
const THUMB_PX = 14;
/** Step used by PageUp/PageDown and Shift+Arrow keyboard nudges. */
const PAGE_STEP_DB = 4;

function clampGain(db: number): number {
  return Math.min(EQ_MAX_DB, Math.max(EQ_MIN_DB, Math.round(db)));
}

/**
 * Bipolar vertical equalizer slider.
 *
 * The active bar grows from the 0 dB centre line — upward for boost, downward
 * for cut — so the track reads like a hardware EQ instead of a native range
 * input whose fill starts at one end of the axis.
 */
export function EqBandSlider({
  value,
  label,
  active = false,
  onChange,
  onCommit,
}: {
  value: number;
  label: string;
  active?: boolean;
  onChange: (value: number) => void;
  onCommit: (value: number) => void;
}) {
  const trackRef = useRef<HTMLDivElement>(null);
  // 0 = -12 dB (bottom of the track), 1 = +12 dB (top of the track).
  const ratio = (clampGain(value) - EQ_MIN_DB) / (EQ_MAX_DB - EQ_MIN_DB);
  // Positive above the 0 dB centre line (boost), negative below it (cut).
  const offset = ratio - 0.5;
  const travel = `(100% - ${THUMB_PX}px)`;

  const updateFromPointer = (clientY: number) => {
    const rect = trackRef.current?.getBoundingClientRect();
    if (!rect) return;
    const usable = rect.height - THUMB_PX;
    if (usable <= 0) return;
    const fromBottom = rect.bottom - THUMB_PX / 2 - clientY;
    const pointerRatio = Math.min(1, Math.max(0, fromBottom / usable));
    onChange(clampGain(EQ_MIN_DB + pointerRatio * (EQ_MAX_DB - EQ_MIN_DB)));
  };

  const handlePointerDown = (event: PointerEvent<HTMLDivElement>) => {
    event.currentTarget.setPointerCapture(event.pointerId);
    updateFromPointer(event.clientY);
  };

  const handlePointerMove = (event: PointerEvent<HTMLDivElement>) => {
    if (!event.currentTarget.hasPointerCapture(event.pointerId)) return;
    updateFromPointer(event.clientY);
  };

  const handlePointerUp = (event: PointerEvent<HTMLDivElement>) => {
    if (event.currentTarget.hasPointerCapture(event.pointerId)) {
      event.currentTarget.releasePointerCapture(event.pointerId);
    }
    onCommit(value);
  };

  const handleKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    const step = event.shiftKey ? PAGE_STEP_DB : 1;
    let next = value;
    switch (event.key) {
      case "ArrowUp":
      case "ArrowRight":
        next = value + step;
        break;
      case "ArrowDown":
      case "ArrowLeft":
        next = value - step;
        break;
      case "PageUp":
        next = value + PAGE_STEP_DB;
        break;
      case "PageDown":
        next = value - PAGE_STEP_DB;
        break;
      case "Home":
        next = EQ_MIN_DB;
        break;
      case "End":
        next = EQ_MAX_DB;
        break;
      default:
        return;
    }
    event.preventDefault();
    onChange(clampGain(next));
  };

  return (
    <div
      ref={trackRef}
      role="slider"
      tabIndex={0}
      aria-label={label}
      aria-orientation="vertical"
      aria-valuemin={EQ_MIN_DB}
      aria-valuemax={EQ_MAX_DB}
      aria-valuenow={value}
      aria-valuetext={`${value > 0 ? `+${value}` : value} dB`}
      onPointerDown={handlePointerDown}
      onPointerMove={handlePointerMove}
      onPointerUp={handlePointerUp}
      onPointerCancel={handlePointerUp}
      onKeyDown={handleKeyDown}
      onKeyUp={(event) => {
        if (event.key.startsWith("Arrow") || event.key.startsWith("Page") || event.key === "Home" || event.key === "End") {
          onCommit(value);
        }
      }}
      className="relative h-44 w-9 shrink-0 cursor-pointer touch-none select-none rounded-full outline-none focus-visible:ring-2 focus-visible:ring-accent/60 sm:h-52 xl:h-56"
    >
      <span className={active ? "pointer-events-none absolute left-1/2 top-0 h-full w-1.5 -translate-x-1/2 rounded-full bg-lineStrong" : "pointer-events-none absolute left-1/2 top-0 h-full w-1.5 -translate-x-1/2 rounded-full bg-line"} />
      <span className="pointer-events-none absolute left-1/2 top-1/2 h-px w-6 -translate-x-1/2 -translate-y-1/2 bg-inkFaint/70" />
      {value !== 0 ? (
        <span
          className="pointer-events-none absolute left-1/2 w-1.5 -translate-x-1/2 rounded-full bg-accent/80"
          style={{
            bottom: offset > 0 ? "50%" : `calc(50% - ${travel} * ${-offset})`,
            height: `calc(${travel} * ${Math.abs(offset)})`,
          }}
        />
      ) : null}
      <span
        className={cn(
          "pointer-events-none absolute left-1/2 h-3.5 w-10 -translate-x-1/2 translate-y-1/2 rounded-full border bg-panel",
          active ? "border-accent ring-2 ring-accent/25" : "border-accent/70",
        )}
        style={{ bottom: `calc(${THUMB_PX / 2}px + ${travel} * ${ratio})` }}
      />
    </div>
  );
}
