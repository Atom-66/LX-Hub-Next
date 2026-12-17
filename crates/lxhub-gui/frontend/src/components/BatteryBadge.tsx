import { Battery, BatteryCharging, BatteryFull, BatteryLow, BatteryMedium } from "lucide-react";
import { useLanguage } from "../i18n";
import type { BatteryView } from "../types";
import { Pill } from "./ui";

export function BatteryBadge({ battery, fallback }: { battery: BatteryView | null; fallback?: string }) {
  const { t, deviceText } = useLanguage();
  if (!battery) {
    return fallback ? <Pill icon={<Battery size={12} />}>{deviceText(fallback)}</Pill> : null;
  }

  const { percent, isCharging, status } = battery;
  const low = status === "critical" || (percent !== null && percent <= 20);
  let Icon = Battery;
  if (isCharging) Icon = BatteryCharging;
  else if (low) Icon = BatteryLow;
  else if (status === "full" || (percent !== null && percent >= 80)) Icon = BatteryFull;
  else if (percent !== null) Icon = BatteryMedium;

  return (
    <span title={t("Battery") + " · " + deviceText(status)}>
      <Pill icon={<Icon size={12} />} tone={isCharging ? "accent" : low ? "danger" : "default"}>
        {percent === null ? deviceText(status) : percent + "%"}
      </Pill>
    </span>
  );
}
