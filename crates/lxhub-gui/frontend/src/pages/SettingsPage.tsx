import { AudioRoutingCard } from "../components/AudioRoutingCard";
import { BatteryBadge } from "../components/BatteryBadge";
import { useLanguage } from "../i18n";
import { useEffect, useState } from "react";
import { Bell, Cpu, Globe, Power, RefreshCw, Usb } from "lucide-react";

import { api } from "../api";
import {
  Button,
  Card,
  cn,
  EmptyState,
  LeftPanel,
  Metric,
  Page,
  Pill,
  SectionTitle,
  Segmented,
  Stage,
  Switch,
} from "../components/ui";
import { useApp } from "../store";
import { categoryLabel, isAudioCategory, isMouseCategory } from "../navigation";
import { saveDesktopNotifications } from "../preferences";
import { UpdateChecker } from "../components/UpdateChecker";
import type { AutostartView } from "../types";

export function SettingsPage() {
  const { deviceName, profileName, deviceText, t, language, setLanguage } = useLanguage();
  const SMARTSHIFT_LABELS: Record<number, string> = {
    0: "SmartShift",
    1: t("Free-spin"),
    2: t("Ratchet"),
  };
  const { state, call, dispatch } = useApp();
  const { device, devices } = state;

  const [autostart, setAutostart] = useState<AutostartView | null>(null);
  const [savingAutostart, setSavingAutostart] = useState(false);

  useEffect(() => {
    let active = true;
    api
      .getAutostart()
      .then((view) => {
        if (active) setAutostart(view);
      })
      .catch(() => {
        if (active) {
          setAutostart({ enabled: false, supported: false, trayAvailable: false });
        }
      });
    return () => {
      active = false;
    };
  }, []);

  const toggleAutostart = async (enabled: boolean) => {
    if (!autostart || savingAutostart) return;
    setSavingAutostart(true);
    try {
      const view = await api.setAutostart(enabled);
      setAutostart(view);
    } catch (err) {
      const message =
        typeof err === "string" ? err : err instanceof Error ? err.message : String(err);
      dispatch({ type: "event", payload: { type: "toast", message, error: true } });
    } finally {
      setSavingAutostart(false);
    }
  };

  return (
    <Page>
      <LeftPanel>
        <SectionTitle
          icon={<Usb size={18} />}
          title={t("Devices")}
          subtitle={t("Discovered Logitech HID++ nodes on this machine.")}
        />
        <Button
          variant="ghost"
          icon={<RefreshCw size={15} />}
          onClick={() => void call(api.refreshDevices())}
        >
          {t("Rescan devices")}
        </Button>

        <Card>
          <SectionTitle icon={<Usb size={16} />} title={t("Found {count}", { count: devices.length })} />
          {devices.length === 0 ? (
            <p className="text-xs leading-relaxed text-inkFaint">
              {t("No Logitech HID++ devices found. Check read/write permissions on")}
              {" "}
              <span className="font-mono">/dev/hidraw*</span>.
            </p>
          ) : (
            <div className="flex flex-col gap-2">
              {devices.map((entry) => {
                const selected = device?.path === entry.path;
                return (
                  <div
                    key={entry.path}
                    className={cn(
                      "rounded-xl border px-3 py-2.5",
                      selected
                        ? "border-accent/60 bg-accent/10"
                        : "border-line bg-panel/50",
                    )}
                  >
                    <div className="flex items-center justify-between gap-2">
                      <span className="truncate text-sm font-medium text-ink">
                        {entry.short || entry.path}
                      </span>
                      {selected ? <Pill tone="accent">{t("In use")}</Pill> : null}
                    </div>
                    <div className="mt-1 truncate font-mono text-[10px] text-inkFaint">
                      {entry.label}
                    </div>
                    <div className="mt-2 flex flex-wrap items-center gap-1.5">
                      {!entry.supported ? <Pill tone="danger">{t("No descriptor")}</Pill> : null}
                      {!entry.accessible ? <Pill tone="danger">{t("No access")}</Pill> : null}
                      <Button
                        variant="ghost"
                        className="ml-auto px-2.5 py-1 text-xs"
                        disabled={selected || !entry.accessible}
                        onClick={() => void call(api.selectDevice(entry.path))}
                      >
                        {selected ? t("Connected") : t("Connect")}
                      </Button>
                    </div>
                  </div>
                );
              })}
            </div>
          )}
        </Card>

        <AudioRoutingCard />

        <Card>
          <SectionTitle
            icon={<Globe size={16} />}
            title={t("Language")}
            subtitle={language === "pl" ? "Wybierz język interfejsu LX-Hub." : "Choose the LX-Hub interface language."}
          />
          <Segmented<typeof language>
            className="grid grid-cols-2"
            value={language}
            options={[
              { value: "en", label: "English" },
              { value: "pl", label: "Polski" },
            ]}
            onChange={setLanguage}
          />
        </Card>

        <Card>
          <SectionTitle
            icon={<Power size={16} />}
            title={t("Startup")}
            subtitle={t("Launch LX-Hub minimized to the system tray when you log in.")}
          />
          <div className="flex items-center justify-between gap-3">
            <div className="min-w-0">
              <div className="text-sm font-medium text-ink">{t("Start LX-Hub at login")}</div>
              <p className="mt-0.5 text-xs leading-relaxed text-inkFaint">
                {!autostart
                  ? t("Checking availability...")
                  : !autostart.trayAvailable
                    ? t("The system tray is unavailable — start at login needs it.")
                    : !autostart.supported
                      ? t("Start at login is only available on Linux.")
                      : t("Closing the window keeps LX-Hub running in the tray.")}
              </p>
            </div>
            <Switch
              checked={autostart?.enabled ?? false}
              onChange={(next) => void toggleAutostart(next)}
              disabled={!autostart || !autostart.supported || savingAutostart}
              label={t("Start LX-Hub at login")}
            />
          </div>
        </Card>

        <Card>
          <SectionTitle
            icon={<Bell size={16} />}
            title={t("Desktop notifications")}
            subtitle={t("Show a lightweight desktop notification when the active profile or DPI stage changes.")}
          />
          <div className="flex items-center justify-between gap-3">
            <div className="min-w-0">
              <div className="text-sm font-medium text-ink">{t("Profile and DPI notifications")}</div>
              <p className="mt-0.5 text-xs leading-relaxed text-inkFaint">
                {t("Uses the freedesktop notification service when available.")}
              </p>
            </div>
            <Switch
              checked={state.desktopNotifications}
              onChange={(next) => {
                saveDesktopNotifications(window.localStorage, next);
                dispatch({ type: "desktopNotifications", payload: next });
              }}
              label={t("Profile and DPI notifications")}
            />
          </div>
        </Card>

        <UpdateChecker />
      </LeftPanel>

      <Stage>
        <div className="flex flex-1 flex-col overflow-auto px-8 py-6">
          <SectionTitle
            icon={<Cpu size={18} />}
            title={t("Raw device report")}
            subtitle={t("Everything the session has read from the active device.")}
          />
          {device?.connected ? (
            <div className="grid grid-cols-2 gap-3 pb-2 lg:grid-cols-3">
              <Metric label={t("Device")} value={deviceName(device.deviceName)} />
              <Metric label={t("Model")} value={device.modelName || device.modelId || "—"} />
              <Metric label={t("Category")} value={t(categoryLabel(device))} />
              <Metric label={t("Connection")} value={deviceText(device.connection) || "—"} />
              <Metric label={t("Firmware")} value={device.firmware || "—"} />
              <Metric label={t("Path")} value={device.path} />
              {isMouseCategory(device) ? (
                <>
                  {device.hasOnboardProfiles ? (
                    <Metric label={t("Active profile")} value={profileName(device.activeProfileName)} />
                  ) : null}
                  {device.hasDpi ? (
                    <>
                      <Metric label={t("Current DPI")} value={`${device.currentDpi} DPI`} />
                      <Metric
                        label={t("DPI range")}
                        value={t("{min}–{max} (step {step})", { min: device.dpiMin, max: device.dpiMax, step: device.dpiStep })}
                      />
                    </>
                  ) : null}
                  {device.hasReportRate ? (
                    <Metric label={t("Report rate")} value={`${device.currentRate} Hz`} />
                  ) : null}
                  <Metric label={t("Buttons")} value={`${device.buttonCount}`} />
                  {device.hasRgb ? (
                    <Metric label={t("RGB zones")} value={`${device.rgbZones}`} />
                  ) : null}
                  {device.hasGshift ? (
                    <Metric label="G-Shift" value={t("Supported")} />
                  ) : null}
                  {device.hasSmartshift ? (
                    <Metric
                      label="SmartShift"
                      value={t("{mode} · torque {threshold}", { mode: SMARTSHIFT_LABELS[device.smartshiftMode] ?? "—", threshold: device.smartshiftThreshold })}
                    />
                  ) : null}
                  {device.hasHiResWheel ? (
                    <Metric
                      label={t("HiRes wheel")}
                      value={`${device.wheelHiRes ? t("High-res") : t("Standard")} · ${
                        device.wheelInverted ? t("inverted") : t("normal")
                      }`}
                    />
                  ) : null}
                </>
              ) : isAudioCategory(device) ? (
                <>
                  {device.audio.hasEq ? (
                    <Metric
                      label={t("Equalizer")}
                      value={t("Bands: {count}", { count: device.audio.eqBands })}
                    />
                  ) : null}
                  {device.audio.hasSidetone ? (
                    <Metric label={t("Sidetone")} value={`${device.audio.sidetone}%`} />
                  ) : null}
                  {device.audio.hasMicGain ? (
                    <Metric label={t("Microphone gain")} value={`${device.audio.micGain}%`} />
                  ) : null}
                  {device.audio.hasMicMute ? (
                    <Metric
                      label={t("Microphone")}
                      value={device.audio.micMuted ? t("Muted") : t("Live")}
                    />
                  ) : null}
                  {device.audio.hasAutoSleep ? (
                    <Metric
                      label={t("Auto-sleep")}
                      value={
                        device.audio.autoSleepMinutes === 0
                          ? t("Never")
                          : `${device.audio.autoSleepMinutes} min`
                      }
                    />
                  ) : null}
                </>
              ) : null}
              {device.hasBattery && (device.battery || device.batteryText) ? (
                <Metric label={t("Battery")} value={<BatteryBadge battery={device.battery} fallback={device.batteryText} />} />
              ) : null}
            </div>
          ) : (
            <div className="flex flex-1 flex-col">
              <EmptyState
                icon={<Cpu size={22} />}
                title={t("No active device")}
                hint={t("Connect a device from the list on the left.")}
              />
            </div>
          )}
        </div>
      </Stage>
    </Page>
  );
}
