import {
  useEffect,
  useRef,
  useState,
  type PointerEvent as ReactPointerEvent,
} from "react";

import type { Rgb } from "../types";
import { clamp, hsvToRgb, rgbToCss, rgbToHex, rgbToHsv, type Hsv } from "./color";

const SIZE = 216;
const RING = 22;
const INNER_R = SIZE / 2 - RING;
const OUTER_R = SIZE / 2;
const SQUARE = SIZE - RING * 2 - 16;
const OFFSET = (SIZE - SQUARE) / 2;
const HUE_RADIUS = SIZE / 2 - RING / 2;

type DragMode = "hue" | "sv";

interface ColorWheelProps {
  color: Rgb;
  onChange: (color: Rgb) => void;
}

/** Hue ring around a saturation/value square, driven entirely by pointer math. */
export function ColorWheel({ color, onChange }: ColorWheelProps) {
  const rootRef = useRef<HTMLDivElement>(null);
  const dragRef = useRef<DragMode | null>(null);
  const lastEmitted = useRef(rgbToHex(color));
  const [hsv, setHsv] = useState<Hsv>(() => rgbToHsv(color));

  useEffect(() => {
    const hex = rgbToHex(color);
    if (hex !== lastEmitted.current) {
      setHsv(rgbToHsv(color));
      lastEmitted.current = hex;
    }
  }, [color]);

  const localPoint = (clientX: number, clientY: number) => {
    const rect = rootRef.current?.getBoundingClientRect();
    if (!rect) return { x: 0, y: 0 };
    return {
      x: ((clientX - rect.left) / Math.max(1, rect.width)) * SIZE,
      y: ((clientY - rect.top) / Math.max(1, rect.height)) * SIZE,
    };
  };

  const apply = (mode: DragMode, clientX: number, clientY: number) => {
    const { x, y } = localPoint(clientX, clientY);
    let next: Hsv;
    if (mode === "hue") {
      const angle = (Math.atan2(x - SIZE / 2, -(y - SIZE / 2)) * 180) / Math.PI;
      next = { ...hsv, h: (angle + 360) % 360 };
    } else {
      next = {
        ...hsv,
        s: clamp((x - OFFSET) / SQUARE, 0, 1),
        v: clamp(1 - (y - OFFSET) / SQUARE, 0, 1),
      };
    }
    setHsv(next);
    const rgb = hsvToRgb(next);
    lastEmitted.current = rgbToHex(rgb);
    onChange(rgb);
  };

  const handleDown = (event: ReactPointerEvent<HTMLDivElement>) => {
    const { x, y } = localPoint(event.clientX, event.clientY);
    const dist = Math.hypot(x - SIZE / 2, y - SIZE / 2);
    let mode: DragMode | null = null;
    if (dist >= INNER_R && dist <= OUTER_R) {
      mode = "hue";
    } else if (
      x >= OFFSET &&
      x <= OFFSET + SQUARE &&
      y >= OFFSET &&
      y <= OFFSET + SQUARE
    ) {
      mode = "sv";
    }
    if (!mode) return;
    event.currentTarget.setPointerCapture(event.pointerId);
    dragRef.current = mode;
    apply(mode, event.clientX, event.clientY);
  };

  const handleMove = (event: ReactPointerEvent<HTMLDivElement>) => {
    const mode = dragRef.current;
    if (mode) apply(mode, event.clientX, event.clientY);
  };

  const handleUp = (event: ReactPointerEvent<HTMLDivElement>) => {
    dragRef.current = null;
    if (event.currentTarget.hasPointerCapture(event.pointerId)) {
      event.currentTarget.releasePointerCapture(event.pointerId);
    }
  };

  const hueX = SIZE / 2 + HUE_RADIUS * Math.sin((hsv.h * Math.PI) / 180);
  const hueY = SIZE / 2 - HUE_RADIUS * Math.cos((hsv.h * Math.PI) / 180);
  const svX = OFFSET + hsv.s * SQUARE;
  const svY = OFFSET + (1 - hsv.v) * SQUARE;

  return (
    <div
      ref={rootRef}
      className="relative mx-auto touch-none select-none"
      style={{ width: SIZE, height: SIZE }}
      onPointerDown={handleDown}
      onPointerMove={handleMove}
      onPointerUp={handleUp}
      onPointerCancel={handleUp}
    >
      <div
        className="absolute inset-0 rounded-full"
        style={{
          background:
            "conic-gradient(from 0deg, #ff0000 0deg, #ffff00 60deg, #00ff00 120deg, #00ffff 180deg, #0000ff 240deg, #ff00ff 300deg, #ff0000 360deg)",
        }}
      />
      <div
        className="absolute rounded-full bg-panel"
        style={{ inset: RING }}
      />
      <div
        className="absolute rounded-lg"
        style={{
          left: OFFSET,
          top: OFFSET,
          width: SQUARE,
          height: SQUARE,
          background: `linear-gradient(to top, #000, transparent), linear-gradient(to right, #fff, transparent), hsl(${hsv.h} 100% 50%)`,
        }}
      />
      <div
        className="absolute h-[18px] w-[18px] -translate-x-1/2 -translate-y-1/2 rounded-full border-2 border-white shadow"
        style={{
          left: hueX,
          top: hueY,
          background: `hsl(${hsv.h} 100% 50%)`,
        }}
      />
      <div
        className="absolute h-4 w-4 -translate-x-1/2 -translate-y-1/2 rounded-full border-2 border-white shadow"
        style={{ left: svX, top: svY, background: rgbToCss(color) }}
      />
    </div>
  );
}
