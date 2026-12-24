import { useLanguage } from "../i18n";
import {
  Activity,
  Gamepad2,
  Gauge,
  Info,
  Keyboard,
  KeyRound,
  Layers,
  Lightbulb,
  Mic,
  Mouse,
  Settings,
  SlidersHorizontal,
  Workflow,
  type LucideIcon,
} from "lucide-react";

import { visibleTabs } from "../navigation";
import type { SnapshotView, Tab } from "../types";
import { cn } from "./ui";

interface RailItem {
  tab: Tab;
  label: string;
  icon: LucideIcon;
}

export function Rail({
  active,
  onSelect,
  device,
}: {
  active: Tab;
  onSelect: (tab: Tab) => void;
  device: SnapshotView | null;
}) {
  const { t } = useLanguage();
  const ITEMS: RailItem[] = [
    { tab: "sensitivity", label: t("Sensitivity"), icon: Gauge },
    { tab: "assignments", label: t("Buttons"), icon: Mouse },
    { tab: "macros", label: t("Macros"), icon: Keyboard },
    { tab: "profiles", label: t("Profiles"), icon: Layers },
    { tab: "lighting", label: t("Lighting"), icon: Lightbulb },
    { tab: "gameMode", label: t("Game Mode"), icon: Gamepad2 },
    { tab: "gkeys", label: t("G-Keys"), icon: KeyRound },
    { tab: "equalizer", label: t("Equalizer"), icon: SlidersHorizontal },
    { tab: "microphone", label: t("Mic"), icon: Mic },
    { tab: "automation", label: t("Automation"), icon: Workflow },
    { tab: "diagnostics", label: t("Diagnostics"), icon: Activity },
    { tab: "settings", label: t("Settings"), icon: Settings },
    { tab: "about", label: t("About"), icon: Info },
  ];
  const visible = visibleTabs(device);
  return (
    <nav className="flex w-[72px] shrink-0 flex-col items-center gap-1.5 border-r border-line bg-panel/70 py-4">
      <div className="mb-4 grid h-10 w-10 place-items-center rounded-2xl border border-accent/30 bg-accent/10 shadow-glow">
        <img src="/logo.svg" alt="LX-Hub-Next" className="h-6 w-auto" />
      </div>
      {ITEMS.filter((item) => visible.includes(item.tab)).map((item) => {
        const Icon = item.icon;
        const selected = active === item.tab;
        return (
          <button
            key={item.tab}
            type="button"
            onClick={() => onSelect(item.tab)}
            className={cn(
              "group flex w-[56px] flex-col items-center gap-1 rounded-xl px-1 py-2 text-[10px] font-medium tracking-wide transition-colors",
              selected
                ? "bg-accent/10 text-accent"
                : "text-inkFaint hover:bg-card hover:text-inkMuted",
            )}
            title={item.label}
          >
            <Icon size={19} strokeWidth={selected ? 2.4 : 1.8} />
            <span className="leading-none">{item.label}</span>
          </button>
        );
      })}
    </nav>
  );
}
