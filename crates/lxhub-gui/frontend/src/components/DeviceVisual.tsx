import { ImageOff } from "lucide-react";
import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type MouseEvent as ReactMouseEvent,
  type ReactNode,
} from "react";

import type { DeviceVisual, VisualZoneView } from "../types";
import { cn } from "./ui";
import { isAnimatedEffect, rgbCss, zoneLight, type ZoneSetting } from "./lighting";

const SAMPLE_W = 96;
const ALPHA_THRESHOLD = 28;

interface MaskInfo {
  /** Normalized bounding box of the lit area (0..1 of photo size). */
  bbox: { x0: number; y0: number; x1: number; y1: number } | null;
  /** Downsampled alpha grid used for click/hover hit-testing. */
  alpha: Uint8Array;
  width: number;
  height: number;
}

const maskCache = new Map<string, Promise<MaskInfo>>();

function loadMask(url: string): Promise<MaskInfo> {
  const cached = maskCache.get(url);
  if (cached) return cached;
  const promise = new Promise<MaskInfo>((resolve, reject) => {
    const img = new Image();
    img.decoding = "async";
    img.onload = () => {
      try {
        const naturalW = img.naturalWidth || SAMPLE_W;
        const naturalH = img.naturalHeight || SAMPLE_W;
        const width = SAMPLE_W;
        const height = Math.max(1, Math.round((naturalH / naturalW) * SAMPLE_W));
        const canvas = document.createElement("canvas");
        canvas.width = width;
        canvas.height = height;
        const ctx = canvas.getContext("2d", { willReadFrequently: true });
        if (!ctx) {
          resolve({ bbox: null, alpha: new Uint8Array(0), width, height });
          return;
        }
        ctx.drawImage(img, 0, 0, width, height);
        const data = ctx.getImageData(0, 0, width, height).data;
        const alpha = new Uint8Array(width * height);
        let x0 = width;
        let y0 = height;
        let x1 = -1;
        let y1 = -1;
        for (let i = 0, p = 3; i < alpha.length; i += 1, p += 4) {
          const a = data[p];
          alpha[i] = a;
          if (a > 18) {
            const x = i % width;
            const y = (i / width) | 0;
            if (x < x0) x0 = x;
            if (x > x1) x1 = x;
            if (y < y0) y0 = y;
            if (y > y1) y1 = y;
          }
        }
        const bbox = x1 >= x0
          ? {
              x0: x0 / width,
              y0: y0 / height,
              x1: (x1 + 1) / width,
              y1: (y1 + 1) / height,
            }
          : null;
        resolve({ bbox, alpha, width, height });
      } catch (error) {
        reject(error);
      }
    };
    img.onerror = () => reject(new Error(`mask ${url} failed to load`));
    img.src = url;
  });
  maskCache.set(url, promise);
  promise.catch(() => maskCache.delete(url));
  return promise;
}

/** Honest placeholder used when a device has no verified, licensed photo. */
export function VisualPlaceholder({
  title,
  hint,
  className,
}: {
  title: string;
  hint?: string;
  className?: string;
}) {
  return (
    <div
      role="img"
      aria-label={title}
      className={cn(
        "flex h-[clamp(260px,46vh,420px)] w-[clamp(220px,34vw,320px)] flex-col items-center justify-center gap-3 rounded-3xl border border-dashed border-lineStrong bg-panel/40 px-6 text-center",
        className,
      )}
    >
      <span className="flex h-12 w-12 items-center justify-center rounded-2xl border border-line bg-card/70 text-inkFaint">
        <ImageOff size={22} />
      </span>
      <p className="text-sm font-semibold text-ink">{title}</p>
      {hint ? <p className="max-w-[260px] text-[11px] leading-relaxed text-inkFaint">{hint}</p> : null}
    </div>
  );
}

export interface DeviceVisualProps {
  visual: DeviceVisual;
  /** Per-zone lighting settings (parallel to the descriptor's RGB zones). */
  zones?: ZoneSetting[];
  selectedZone?: number;
  onSelectZone?: (zone: number) => void;
  /** Draw a dashed outline around the selected zone. */
  highlightSelected?: boolean;
  alt: string;
  missingTitle: string;
  missingHint?: string;
  className?: string;
  /** Fallback rendered when the photo is missing/fails to load. */
  placeholder?: ReactNode;
  /** Called once with the effective light sources for the current photo. */
  onZones?: (zones: VisualZoneView[]) => void;
}

/**
 * Real-photo device stage with CSS-masked RGB zone overlays.
 *
 * Rendering is fully data-driven: the descriptor supplies one alpha mask per
 * controllable RGB zone, the masks are layered over the licensed device photo
 * and tinted in `requestAnimationFrame` from the per-zone settings. Mask
 * bitmaps are downsampled once for click/hover hit-testing, so resizing the
 * window never changes geometry (everything is normalized to the photo box).
 */
export function DeviceVisual({
  visual,
  zones,
  selectedZone = 0,
  onSelectZone,
  highlightSelected = true,
  alt,
  missingTitle,
  missingHint,
  className,
  placeholder,
  onZones,
}: DeviceVisualProps) {
  const photoUrl = visual.status === "needs_asset" ? null : visual.photoUrl;
  const rgbZones = useMemo(
    () => visual.zones.filter((zone) => zone.kind === "rgb"),
    [visual.zones],
  );
  const [masks, setMasks] = useState<Record<number, MaskInfo | null>>({});
  const [photoFailed, setPhotoFailed] = useState(false);
  const [hovered, setHovered] = useState<number | null>(null);

  const coreRefs = useRef<Record<number, HTMLDivElement | null>>({});
  const glowRefs = useRef<Record<number, HTMLDivElement | null>>({});
  const hoveredRef = useRef<number | null>(null);
  const masksRef = useRef<Record<number, MaskInfo | null>>({});
  const lastPaint = useRef(0);

  hoveredRef.current = hovered;

  useEffect(() => {
    setPhotoFailed(false);
  }, [photoUrl]);

  useEffect(() => {
    onZones?.(rgbZones);
  }, [onZones, rgbZones]);

  useEffect(() => {
    let active = true;
    masksRef.current = {};
    setMasks({});
    if (!photoUrl) return;
    const loaded = rgbZones.map(async (zone) => [zone.zone, await loadMask(zone.mask).catch(() => null)] as const);
    Promise.all(loaded).then((pairs) => {
      if (!active) return;
      const record: Record<number, MaskInfo | null> = {};
      for (const [zoneIndex, info] of pairs) record[zoneIndex] = info;
      masksRef.current = record;
      setMasks(record);
    });
    return () => {
      active = false;
    };
  }, [photoUrl, rgbZones]);

  // Paint every zone layer from its current per-zone setting.
  const paint = useCallback(
    (time: number) => {
      const count = Math.max(1, zones?.length ?? rgbZones.length);
      for (const meta of rgbZones) {
        const i = meta.zone;
        const core = coreRefs.current[i];
        const glow = glowRefs.current[i];
        if (!core) continue;
        const setting = zones?.[i];
        if (!setting) {
          if (core.style.opacity !== "0") core.style.opacity = "0";
          if (glow && glow.style.opacity !== "0") glow.style.opacity = "0";
          continue;
        }
        const { rgb, glow: glowValue } = zoneLight(setting, i, count, time);
        const color = rgbCss(rgb);
        if (core.dataset.color !== color) {
          core.dataset.color = color;
          core.style.backgroundColor = color;
        }
        if (glow && glow.dataset.color !== color) {
          glow.dataset.color = color;
          glow.style.backgroundColor = color;
        }
        if (core.style.opacity !== "1") core.style.opacity = "1";
        const boost = (i === selectedZone ? 1.12 : 1) * (i === hoveredRef.current ? 1.3 : 1);
        if (glow) {
          const opacity = Math.min(1, glowValue * boost).toFixed(3);
          if (glow.dataset.opacity !== opacity) {
            glow.dataset.opacity = opacity;
            glow.style.opacity = opacity;
          }
        }
      }
    },
    [rgbZones, zones, selectedZone],
  );

  useEffect(() => {
    if (!photoUrl || !zones) return;
    const animated = zones.some((zone) => isAnimatedEffect(zone.effect) && zone.brightness > 0);
    const start = performance.now();
    paint(0);
    if (!animated) return;
    let raf = 0;
    let last = 0;
    const step = (now: number) => {
      // ~30 fps keeps animation cheap while remaining visually smooth.
      if (now - last >= 33) {
        last = now;
        lastPaint.current = now;
        paint(now - start);
      }
      raf = requestAnimationFrame(step);
    };
    const stop = () => {
      if (raf) {
        cancelAnimationFrame(raf);
        raf = 0;
      }
    };
    const startLoop = () => {
      if (!raf) raf = requestAnimationFrame(step);
    };
    // Do not burn frames while the window is hidden or minimised.
    const onVisibility = () => {
      if (document.hidden) {
        stop();
      } else {
        last = 0;
        startLoop();
      }
    };
    if (!document.hidden) startLoop();
    document.addEventListener("visibilitychange", onVisibility);
    return () => {
      document.removeEventListener("visibilitychange", onVisibility);
      stop();
    };
  }, [photoUrl, zones, paint]);

  const zoneAt = useCallback((nx: number, ny: number): number | null => {
    for (const meta of rgbZones) {
      const info = masksRef.current[meta.zone];
      if (!info || info.alpha.length === 0) continue;
      const x = Math.min(info.width - 1, Math.max(0, Math.floor(nx * info.width)));
      const y = Math.min(info.height - 1, Math.max(0, Math.floor(ny * info.height)));
      if (info.alpha[y * info.width + x] >= ALPHA_THRESHOLD) return meta.zone;
    }
    return null;
  }, [rgbZones]);

  const relative = (event: ReactMouseEvent<HTMLDivElement>) => {
    const rect = event.currentTarget.getBoundingClientRect();
    return {
      nx: rect.width > 0 ? (event.clientX - rect.left) / rect.width : 0,
      ny: rect.height > 0 ? (event.clientY - rect.top) / rect.height : 0,
    };
  };

  const handleMove = (event: ReactMouseEvent<HTMLDivElement>) => {
    if (!onSelectZone) return;
    const { nx, ny } = relative(event);
    const next = zoneAt(nx, ny);
    // Only re-render when the hovered zone actually changes; mouse moves
    // within one zone are ignored so the overlay tree stays untouched.
    if (next !== hoveredRef.current) setHovered(next);
  };

  const handleClick = (event: ReactMouseEvent<HTMLDivElement>) => {
    if (!onSelectZone) return;
    const { nx, ny } = relative(event);
    const hit = zoneAt(nx, ny);
    if (hit !== null) onSelectZone(hit);
  };

  if (!photoUrl || photoFailed) {
    return (
      <div className={className} role="img" aria-label={alt}>
        {placeholder ?? <VisualPlaceholder title={missingTitle} hint={missingHint} />}
      </div>
    );
  }

  const width = visual.photoWidth || 1000;
  const height = visual.photoHeight || 1000;
  const selectedBox = highlightSelected ? masks[selectedZone]?.bbox ?? null : null;
  const padX = 0.012;
  const padY = (padX * width) / height;

  return (
    <div
      className={cn("relative inline-block h-full max-w-full select-none overflow-hidden", className)}
      style={{ aspectRatio: `${width} / ${height}` }}
      role="img"
      aria-label={alt}
      onMouseMove={onSelectZone ? handleMove : undefined}
      onMouseLeave={() => {
        if (hoveredRef.current !== null) setHovered(null);
      }}
      onClick={onSelectZone ? handleClick : undefined}
    >
      <img
        src={photoUrl}
        alt=""
        width={width}
        height={height}
        draggable={false}
        className="absolute inset-0 h-full w-full object-contain"
        onError={() => setPhotoFailed(true)}
      />

      {rgbZones.map((zone) => (
        <div key={`zone-${zone.zone}`} aria-hidden="true">
          <div
            ref={(node) => {
              glowRefs.current[zone.zone] = node;
            }}
            className="pointer-events-none absolute inset-0 opacity-0"
            style={{
              WebkitMaskImage: `url(${zone.mask})`,
              maskImage: `url(${zone.mask})`,
              WebkitMaskSize: "100% 100%",
              maskSize: "100% 100%",
              WebkitMaskRepeat: "no-repeat",
              maskRepeat: "no-repeat",
              WebkitMaskPosition: "center",
              maskPosition: "center",
              filter: "blur(10px) saturate(1.25)",
              mixBlendMode: "screen",
            }}
          />
          <div
            ref={(node) => {
              coreRefs.current[zone.zone] = node;
            }}
            className="pointer-events-none absolute inset-0 opacity-0"
            style={{
              WebkitMaskImage: `url(${zone.mask})`,
              maskImage: `url(${zone.mask})`,
              WebkitMaskSize: "100% 100%",
              maskSize: "100% 100%",
              WebkitMaskRepeat: "no-repeat",
              maskRepeat: "no-repeat",
              WebkitMaskPosition: "center",
              maskPosition: "center",
              mixBlendMode: "screen",
            }}
          />
        </div>
      ))}

      {selectedBox ? (
        <div
          aria-hidden="true"
          className="pointer-events-none absolute rounded-md border border-dashed border-white/90"
          style={{
            left: `${Math.max(0, selectedBox.x0 - padX) * 100}%`,
            top: `${Math.max(0, selectedBox.y0 - padY) * 100}%`,
            width: `${Math.min(1, selectedBox.x1 + padX) * 100 - Math.max(0, selectedBox.x0 - padX) * 100}%`,
            height: `${Math.min(1, selectedBox.y1 + padY) * 100 - Math.max(0, selectedBox.y0 - padY) * 100}%`,
          }}
        />
      ) : null}
    </div>
  );
}
