import { useEffect, useState } from "react";
import { Cpu, Power, RefreshCw, Usb } from "lucide-react";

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
  Stage,
  Switch,
} from "../components/ui";
import { useApp } from "../store";
import { categoryLabel, isMouseCategory } from "../navigation";
import type { AutostartView } from "../types";

const SMARTSHIFT_LABELS: Record<number, string> = {
  0: "SmartShift",
  1: "Free-spin",
  2: "Ratchet",
};

export function SettingsPage() {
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
          title="Devices"
          subtitle="Discovered Logitech HID++ nodes on this machine."
        />
        <Button
          variant="ghost"
          icon={<RefreshCw size={15} />}
          onClick={() => void call(api.refreshDevices())}
        >
          Rescan devices
        </Button>

        <Card>
          <SectionTitle icon={<Usb size={16} />} title={`Found ${devices.length}`} />
          {devices.length === 0 ? (
            <p className="text-xs leading-relaxed text-inkFaint">
              No Logitech HID++ devices found. Check read/write permissions on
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
                      {selected ? <Pill tone="accent">In use</Pill> : null}
                    </div>
                    <div className="mt-1 truncate font-mono text-[10px] text-inkFaint">
                      {entry.label}
                    </div>
                    <div className="mt-2 flex flex-wrap items-center gap-1.5">
                      {!entry.supported ? <Pill tone="danger">No descriptor</Pill> : null}
                      {!entry.accessible ? <Pill tone="danger">No access</Pill> : null}
                      <Button
                        variant="ghost"
                        className="ml-auto px-2.5 py-1 text-xs"
                        disabled={selected || !entry.accessible}
                        onClick={() => void call(api.selectDevice(entry.path))}
                      >
                        {selected ? "Connected" : "Connect"}
                      </Button>
                    </div>
                  </div>
                );
              })}
            </div>
          )}
        </Card>

        <Card>
          <SectionTitle
            icon={<Power size={16} />}
            title="Startup"
            subtitle="Launch LX-Hub minimized to the system tray when you log in."
          />
          <div className="flex items-center justify-between gap-3">
            <div className="min-w-0">
              <div className="text-sm font-medium text-ink">Start LX-Hub at login</div>
              <p className="mt-0.5 text-xs leading-relaxed text-inkFaint">
                {!autostart
                  ? "Checking availability..."
                  : !autostart.trayAvailable
                    ? "The system tray is unavailable — start at login needs it."
                    : !autostart.supported
                      ? "Start at login is only available on Linux."
                      : "Closing the window keeps LX-Hub running in the tray."}
              </p>
            </div>
            <Switch
              checked={autostart?.enabled ?? false}
              onChange={(next) => void toggleAutostart(next)}
              disabled={!autostart || !autostart.supported || savingAutostart}
              label="Start LX-Hub at login"
            />
          </div>
        </Card>
      </LeftPanel>

      <Stage>
        <div className="flex flex-1 flex-col overflow-auto px-8 py-6">
          <SectionTitle
            icon={<Cpu size={18} />}
            title="Raw device report"
            subtitle="Everything the session has read from the active device."
          />
          {device?.connected ? (
            <div className="grid grid-cols-2 gap-3 pb-2 lg:grid-cols-3">
              <Metric label="Device" value={device.deviceName} />
              <Metric label="Model" value={device.modelName || device.modelId || "—"} />
              <Metric label="Category" value={categoryLabel(device)} />
              <Metric label="Connection" value={device.connection || "—"} />
              <Metric label="Firmware" value={device.firmware || "—"} />
              <Metric label="Path" value={device.path} />
              {isMouseCategory(device) ? (
                <>
                  <Metric label="Active profile" value={device.activeProfileName} />
                  <Metric label="Current DPI" value={`${device.currentDpi} DPI`} />
                  <Metric label="Report rate" value={`${device.currentRate} Hz`} />
                  <Metric
                    label="DPI range"
                    value={`${device.dpiMin}–${device.dpiMax} (step ${device.dpiStep})`}
                  />
                  <Metric label="Buttons" value={`${device.buttonCount}`} />
                  <Metric label="RGB zones" value={`${device.ledZones}`} />
                  <Metric
                    label="G-Shift"
                    value={device.hasGshift ? "Supported" : "Not present"}
                  />
                  {device.hasSmartshift ? (
                    <>
                      <Metric
                        label="SmartShift"
                        value={`${SMARTSHIFT_LABELS[device.smartshiftMode] ?? "—"} · torque ${device.smartshiftThreshold}`}
                      />
                      <Metric
                        label="HiRes wheel"
                        value={
                          device.hasHiResWheel
                            ? `${device.wheelHiRes ? "High-res" : "Standard"} · ${
                                device.wheelInverted ? "inverted" : "normal"
                              }`
                            : "Not present"
                        }
                      />
                    </>
                  ) : null}
                </>
              ) : (
                <>
                  <Metric
                    label="Equalizer"
                    value={device.audio.hasEq ? `${device.audio.eqBands} bands` : "Not present"}
                  />
                  <Metric
                    label="Sidetone"
                    value={device.audio.hasSidetone ? `${device.audio.sidetone}%` : "Not present"}
                  />
                  <Metric
                    label="Microphone gain"
                    value={device.audio.hasMicGain ? `${device.audio.micGain}%` : "Not present"}
                  />
                  <Metric
                    label="Microphone"
                    value={
                      device.audio.hasMicMute
                        ? device.audio.micMuted
                          ? "Muted"
                          : "Live"
                        : "Not present"
                    }
                  />
                  <Metric
                    label="Auto-sleep"
                    value={
                      device.audio.hasAutoSleep
                        ? device.audio.autoSleepMinutes === 0
                          ? "Never"
                          : `${device.audio.autoSleepMinutes} min`
                        : "Not present"
                    }
                  />
                </>
              )}
              {device.hasBattery ? (
                <Metric label="Battery" value={device.batteryText || "—"} />
              ) : null}
            </div>
          ) : (
            <div className="flex flex-1 flex-col">
              <EmptyState
                icon={<Cpu size={22} />}
                title="No active device"
                hint="Connect a device from the list on the left."
              />
            </div>
          )}
        </div>
      </Stage>
    </Page>
  );
}
