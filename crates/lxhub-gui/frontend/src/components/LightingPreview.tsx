import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type MouseEvent,
  type ReactNode,
} from "react";

import { isAnimatedEffect, rgbCss, zoneLight, type ZoneSetting } from "./lighting";

interface ZoneView {
  group: SVGGElement;
  glows: Element[];
  color: string;
  glow: string;
}

const svgCache = new Map<string, Promise<string>>();

/** Strips scripts and inline handlers from a bundled schematic before injection. */
function sanitize(raw: string): string {
  return raw
    .replace(/<script[\s\S]*?<\/script>/gi, "")
    .replace(/\son[a-z]+\s*=\s*("[^"]*"|'[^']*'|[^\s>]+)/gi, "");
}

function loadSvg(url: string): Promise<string> {
  let pending = svgCache.get(url);
  if (!pending) {
    pending = fetch(url).then((response) => {
      if (!response.ok) throw new Error(`HTTP ${response.status}`);
      return response.text();
    }).then(sanitize);
    svgCache.set(url, pending);
    pending.catch(() => svgCache.delete(url));
  }
  return pending;
}

export interface LightingPreviewProps {
  /** Bundled schematic URL declared by the device (`/mice/<model>.svg`). */
  photoUrl: string;
  /** One setting per controllable zone, in device zone order. */
  zones: ZoneSetting[];
  selectedZone: number;
  onSelectZone: (zone: number) => void;
  /** Receives the zone labels declared by the schematic (`data-zone-label`). */
  onLabels?: (labels: string[]) => void;
  /** Accessible name for the preview stage. */
  label?: string;
  /** Rendered while the schematic loads or when it cannot be loaded. */
  fallback?: ReactNode;
  className?: string;
}

/**
 * Real-time preview of a device's RGB lighting.
 *
 * The model schematic declares its physical light zones as `.rgb-zone` DOM
 * layers (core + halo). This component paints those layers from the per-zone
 * settings and drives animated effects with a single throttled
 * requestAnimationFrame loop that only updates a handful of style properties.
 */
export function LightingPreview({
  photoUrl,
  zones,
  selectedZone,
  onSelectZone,
  onLabels,
  label,
  fallback = null,
  className,
}: LightingPreviewProps) {
  const [markup, setMarkup] = useState<string | null>(null);
  const [failed, setFailed] = useState(false);
  const [hovered, setHovered] = useState<number | null>(null);
  const hostRef = useRef<HTMLDivElement>(null);
  const views = useRef<Map<number, ZoneView>>(new Map());
  const reportedLabels = useRef("");

  useEffect(() => {
    let active = true;
    setMarkup(null);
    setFailed(false);
    views.current = new Map();
    loadSvg(photoUrl)
      .then((svg) => {
        if (active) setMarkup(svg);
      })
      .catch(() => {
        if (active) setFailed(true);
      });
    return () => {
      active = false;
    };
  }, [photoUrl]);

  // Collect zone layers after each schematic is injected.
  useLayoutEffect(() => {
    const host = hostRef.current;
    if (!host || !markup) return;
    const map = new Map<number, ZoneView>();
    const labels: string[] = [];
    host.querySelectorAll<SVGGElement>(".rgb-zone").forEach((group) => {
      const index = Number(group.dataset.zone);
      if (!Number.isFinite(index)) return;
      group.style.cursor = "pointer";
      const text = group.dataset.zoneLabel ?? "";
      if (text && !group.querySelector("title")) {
        const title = document.createElementNS("http://www.w3.org/2000/svg", "title");
        title.textContent = text;
        group.insertBefore(title, group.firstChild);
      }
      labels[index] = text;
      map.set(index, { group, glows: Array.from(group.querySelectorAll(".rgb-glow")), color: "", glow: "" });
    });
    views.current = map;
    const joined = labels.join("|");
    if (joined !== reportedLabels.current) {
      reportedLabels.current = joined;
      onLabels?.(labels);
    }
  }, [markup, onLabels]);

  const paint = useCallback(
    (time: number) => {
      const count = Math.max(zones.length, views.current.size);
      views.current.forEach((view, index) => {
        const setting = zones[index];
        if (!setting) return;
        const { rgb, glow } = zoneLight(setting, index, count, time);
        const color = rgbCss(rgb);
        if (color !== view.color) {
          view.color = color;
          view.group.style.color = color;
        }
        const selBoost = index === selectedZone ? 1.12 : 1;
        const hoverBoost = index === hovered ? 1.25 : 1;
        const glowValue = Math.min(1, glow * selBoost * hoverBoost).toFixed(3);
        if (glowValue !== view.glow) {
          view.glow = glowValue;
          for (const el of view.glows) (el as SVGElement).style.opacity = glowValue;
        }
        view.group.classList.toggle("is-selected", index === selectedZone);
        view.group.classList.toggle("is-hover", index === hovered);
      });
    },
    [zones, selectedZone, hovered],
  );

  useEffect(() => {
    if (!markup) return;
    const animated = zones.some((zone) => isAnimatedEffect(zone.effect) && zone.brightness > 0);
    const start = performance.now();
    paint(0);
    if (!animated) return;
    let raf = 0;
    let last = 0;
    const step = (now: number) => {
      // ~30 fps is plenty for lighting and keeps CPU use negligible.
      if (now - last >= 33) {
        last = now;
        paint(now - start);
      }
      raf = requestAnimationFrame(step);
    };
    raf = requestAnimationFrame(step);
    return () => cancelAnimationFrame(raf);
  }, [markup, paint, zones]);

  // Draw a dashed outline around the selected zone's light shapes.
  useLayoutEffect(() => {
    const host = hostRef.current;
    const svg = host?.querySelector("svg");
    if (!svg) return;
    const NS = "http://www.w3.org/2000/svg";
    let indicator = svg.querySelector<SVGRectElement>(".lx-zone-indicator");
    if (!indicator) {
      indicator = document.createElementNS(NS, "rect");
      indicator.setAttribute("class", "lx-zone-indicator");
      indicator.setAttribute("fill", "none");
      indicator.setAttribute("stroke", "#f8fafc");
      indicator.setAttribute("stroke-opacity", "0.85");
      indicator.setAttribute("stroke-width", "1.4");
      indicator.setAttribute("stroke-dasharray", "5 3.5");
      indicator.setAttribute("rx", "4");
      indicator.setAttribute("pointer-events", "none");
      svg.appendChild(indicator);
    }
    const core = views.current.get(selectedZone)?.group.querySelector<SVGGraphicsElement>(".rgb-core");
    if (!core) {
      indicator.style.display = "none";
      return;
    }
    const box = core.getBBox();
    const pad = 4.5;
    indicator.style.display = "";
    indicator.setAttribute("x", String(box.x - pad));
    indicator.setAttribute("y", String(box.y - pad));
    indicator.setAttribute("width", String(box.width + pad * 2));
    indicator.setAttribute("height", String(box.height + pad * 2));
  }, [markup, selectedZone]);

  const handleClick = (event: MouseEvent<HTMLDivElement>) => {
    const target = event.target as Element | null;
    const group = target?.closest?.(".rgb-zone");
    if (!group) return;
    const index = Number((group as SVGGElement).dataset.zone);
    if (Number.isFinite(index)) onSelectZone(index);
  };

  const handleMove = (event: MouseEvent<HTMLDivElement>) => {
    const target = event.target as Element | null;
    const group = target?.closest?.(".rgb-zone");
    const index = group ? Number((group as SVGGElement).dataset.zone) : null;
    setHovered(index !== null && Number.isFinite(index) ? index : null);
  };

  if (failed || !markup) {
    return (
      <div className={className} role="img" aria-label={label}>
        {fallback}
      </div>
    );
  }

  return (
    <div
      className={`relative ${className ?? ""}`}
      role="img"
      aria-label={label}
      onClick={handleClick}
      onMouseMove={handleMove}
      onMouseLeave={() => setHovered(null)}
    >
      <div
        ref={hostRef}
        className="lx-lighting h-full w-full [&>svg]:h-full [&>svg]:w-full"
        dangerouslySetInnerHTML={{ __html: markup }}
      />
    </div>
  );
}
