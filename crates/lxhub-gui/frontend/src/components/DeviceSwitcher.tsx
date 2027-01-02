import { useEffect, useState } from "react";
import { Box, Headphones, Keyboard, Mic, Mouse } from "lucide-react";

import { useLanguage } from "../i18n";
import type { DeviceView } from "../types";
import { deviceSwitchName, deviceThumbKind, deviceThumbnailUrl } from "./deviceSwitch";
import { cn } from "./ui";

const THUMB_ICONS = {
  mouse: Mouse,
  headset: Headphones,
  microphone: Mic,
  keyboard: Keyboard,
  device: Box,
} as const;

function DeviceThumb({ entry, selected }: { entry: DeviceView; selected: boolean }) {
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    setFailed(false);
  }, [entry.path, entry.photoUrl]);

  const src = failed ? null : deviceThumbnailUrl(entry);
  const Icon = THUMB_ICONS[deviceThumbKind(entry.category)];

  return (
    <span
      className={cn(
        "grid h-8 w-8 shrink-0 place-items-center overflow-hidden rounded-lg border",
        selected
          ? "border-accent/40 bg-accent/15 text-accent"
          : "border-line/80 bg-line/45 text-inkMuted group-hover:border-lineStrong group-hover:text-ink",
      )}
    >
      {src ? (
        <img
          src={src}
          alt=""
          aria-hidden="true"
          draggable={false}
          className="h-full w-full object-contain p-0.5"
          onError={() => setFailed(true)}
        />
      ) : (
        <Icon size={18} strokeWidth={1.8} aria-hidden="true" />
      )}
    </span>
  );
}

interface DeviceSwitcherProps {
  devices: DeviceView[];
  selectedPath: string | null;
  onSelect: (path: string, deviceIndex: number) => void;
}

export function DeviceSwitcher({ devices, selectedPath, onSelect }: DeviceSwitcherProps) {
  const { t } = useLanguage();

  return (
    <div
      className="flex min-w-0 max-w-[48%] items-center gap-2 overflow-x-auto py-1"
      role="group"
      aria-label={t("Devices")}
    >
      {devices.map((entry) => {
        const selected = selectedPath === entry.path;
        return (
          <button
            key={entry.path}
            type="button"
            onClick={() => onSelect(entry.path, entry.deviceIndex)}
            aria-pressed={selected}
            title={entry.label}
            className={cn(
              "group flex min-h-[46px] shrink-0 items-center gap-2 rounded-xl border px-2.5 py-1.5 text-left transition-colors",
              "focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent/50",
              selected
                ? "border-accent/60 bg-accent/10 text-accent"
                : "border-line bg-card/70 text-inkMuted hover:border-lineStrong hover:bg-card hover:text-ink",
              !entry.accessible && "opacity-50",
            )}
          >
            <DeviceThumb entry={entry} selected={selected} />
            <span className="whitespace-nowrap text-xs font-semibold leading-tight">
              {deviceSwitchName(entry)}
            </span>
          </button>
        );
      })}
    </div>
  );
}
