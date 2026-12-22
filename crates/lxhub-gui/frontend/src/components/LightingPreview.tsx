import type { ReactNode } from "react";

import type { DeviceVisual as DeviceVisualModel, VisualZoneView } from "../types";
import { DeviceVisual } from "./DeviceVisual";
import type { ZoneSetting } from "./lighting";

export interface LightingPreviewProps {
  /** Visual asset pack declared by the device descriptor. */
  visual: DeviceVisualModel;
  /** One setting per controllable RGB zone, in device zone order. */
  zones: ZoneSetting[];
  selectedZone: number;
  onSelectZone: (zone: number) => void;
  /** Receives the RGB zones actually baked into the photo's mask layers. */
  onZones?: (zones: VisualZoneView[]) => void;
  /** Accessible name for the preview stage. */
  label?: string;
  missingTitle: string;
  missingHint?: string;
  fallback?: ReactNode;
  className?: string;
}

/**
 * Real-time preview of a device's RGB lighting.
 *
 * The device's licensed photo is overlaid with one alpha mask per physical RGB
 * zone; colour, brightness and animated effects are painted from the per-zone
 * settings. When no verified asset pack exists the stage shows an explicit
 * placeholder instead of invented artwork.
 */
export function LightingPreview({
  visual,
  zones,
  selectedZone,
  onSelectZone,
  onZones,
  label,
  missingTitle,
  missingHint,
  fallback,
  className,
}: LightingPreviewProps) {
  return (
    <DeviceVisual
      visual={visual}
      zones={zones}
      selectedZone={selectedZone}
      onSelectZone={onSelectZone}
      highlightSelected
      alt={label ?? missingTitle}
      missingTitle={missingTitle}
      missingHint={missingHint}
      placeholder={fallback}
      onZones={onZones}
      className={className}
    />
  );
}
