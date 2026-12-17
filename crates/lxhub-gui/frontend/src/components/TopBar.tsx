import { BatteryBadge } from "./BatteryBadge";
import { useLanguage } from "../i18n";
import {
  Bluetooth,
  Gauge,
  Layers,
  RefreshCw,
  Timer,
  Usb,
} from "lucide-react";

import { api } from "../api";
import { categoryLabel, isMouseCategory } from "../navigation";
import { useApp } from "../store";
import { cn, Pill } from "./ui";

export function TopBar() {
  const { deviceName, profileName, deviceText, t } = useLanguage();
  const { state, dispatch, call } = useApp();
  const { device, devices, busy } = state;

  const displayModel = device
    ? device.modelName.trim() || device.modelId.trim() || deviceName(device.deviceName)
    : t("No device");
  const mouse = isMouseCategory(device);

  return (
    <header className="flex h-[68px] shrink-0 items-center gap-4 border-b border-line bg-panel/60 px-5">
      <div className="min-w-0 flex-1">
        <div className="flex items-center gap-2">
          <h1 className="truncate text-sm font-semibold text-ink">
            {device?.connected ? deviceName(device.deviceName) : t("Waiting for a device")}
          </h1>
          {device?.connected ? (
            <span className="inline-flex items-center gap-1 text-[11px] font-medium text-inkFaint">
              {t(categoryLabel(device))}
            </span>
          ) : null}
          {device?.connection ? (
            <span className="inline-flex items-center gap-1 text-[11px] font-medium text-inkFaint">
              {device.connection.toLowerCase().includes("wireless") ? (
                <Bluetooth size={12} />
              ) : (
                <Usb size={12} />
              )}
              {deviceText(device.connection)}
            </span>
          ) : null}
        </div>
        <p className="truncate font-mono text-[11px] text-inkFaint">
          {device?.connected ? displayModel : t("Connect a supported Logitech device to begin")}
        </p>
      </div>

      {devices.length > 0 ? (
        <div className="flex max-w-[40%] items-center gap-1.5 overflow-x-auto">
          {devices.map((entry) => {
            const selected = device?.path === entry.path;
            return (
              <button
                key={entry.path}
                type="button"
                onClick={() => void call(api.selectDevice(entry.path))}
                className={cn(
                  "shrink-0 rounded-lg border px-2.5 py-1 text-[11px] font-medium transition-colors",
                  selected
                    ? "border-accent/60 bg-accent/10 text-accent"
                    : "border-line bg-card/70 text-inkMuted hover:border-lineStrong hover:text-ink",
                  !entry.accessible && "opacity-50",
                )}
                title={entry.label}
              >
                {entry.short || entry.path}
              </button>
            );
          })}
        </div>
      ) : null}

      <div className="flex items-center gap-2">
        {device?.connected ? (
          <>
            {mouse && device.hasOnboardProfiles ? (
              <Pill icon={<Layers size={12} />}>{profileName(device.activeProfileName)}</Pill>
            ) : null}
            {mouse && device.hasDpi ? (
              <Pill icon={<Gauge size={12} />} tone="accent">
                {device.currentDpi} DPI
              </Pill>
            ) : null}
            {mouse && device.hasReportRate ? (
              <Pill icon={<Timer size={12} />}>{device.currentRate} Hz</Pill>
            ) : null}
            {device.hasBattery ? (
              <BatteryBadge battery={device.battery} fallback={device.batteryText} />
            ) : null}
          </>
        ) : null}
        <button
          type="button"
          onClick={() => {
            dispatch({ type: "tab", payload: "settings" });
            void call(api.refreshDevices());
          }}
          className="icon-tile"
          title={t("Rescan devices")}
        >
          <RefreshCw size={16} className={cn(busy && "animate-spin")} />
        </button>
      </div>
    </header>
  );
}
