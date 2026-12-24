import { useLanguage } from "../i18n";
import { Activity, Check, Copy, Cpu, RefreshCw } from "lucide-react";
import { useEffect, useRef, useState } from "react";

import { api } from "../api";
import { BatteryBadge } from "../components/BatteryBadge";
import {
  Button,
  Card,
  EmptyState,
  LeftPanel,
  Metric,
  Page,
  SectionTitle,
  Stage,
} from "../components/ui";
import { categoryLabel, isAudioCategory, isMouseCategory } from "../navigation";
import { useApp } from "../store";

export function DiagnosticsPage() {
  const { t, deviceName, profileName, deviceText } = useLanguage();
  const { state, call } = useApp();
  const { diagnostics, device } = state;
  const report = diagnostics.text.split("\n").map(deviceText).join("\n");
  const [copied, setCopied] = useState(false);
  const timerRef = useRef<number | null>(null);
  const SMARTSHIFT_LABELS: Record<number, string> = {
    0: "SmartShift",
    1: t("Free-spin"),
    2: t("Ratchet"),
  };

  useEffect(
    () => () => {
      if (timerRef.current) window.clearTimeout(timerRef.current);
    },
    [],
  );

  const copy = async () => {
    if (!diagnostics.text) return;
    try {
      await navigator.clipboard.writeText(report);
      setCopied(true);
      if (timerRef.current) window.clearTimeout(timerRef.current);
      timerRef.current = window.setTimeout(() => setCopied(false), 1800);
    } catch {
      // Clipboard access can be denied in some WebViews; fail quietly.
    }
  };

  return (
    <Page>
      <LeftPanel>
        <SectionTitle
          icon={<Activity size={18} />}
          title={t("Diagnostics")}
          subtitle={t("A privacy-safe report of HID++ feature support and node discovery.")}
        />
        <Card>
          <div className="grid grid-cols-2 gap-3">
            <Metric label={t("Lines")} value={`${diagnostics.lines}`} />
            <Metric label={t("Characters")} value={`${report.length}`} />
          </div>
          <div className="mt-3 flex flex-col gap-2">
            <Button
              variant="ghost"
              icon={<RefreshCw size={15} />}
              onClick={() => void call(api.refreshDiagnostics())}
            >
              {t("Generate report")}
            </Button>
            <Button
              variant="ghost"
              icon={copied ? <Check size={15} /> : <Copy size={15} />}
              disabled={!diagnostics.text}
              onClick={() => void copy()}
            >
              {copied ? t("Copied") : t("Copy report")}
            </Button>
          </div>
          <p className="mt-3 text-[11px] leading-relaxed text-inkFaint">
            {t("The report contains only device descriptors, feature IDs and counts. It never includes serial numbers or user data.")}
          </p>
        </Card>
      </LeftPanel>

      <Stage>
        <div className="flex flex-1 flex-col gap-6 overflow-y-auto px-8 py-6 [scrollbar-gutter:stable]">
          <section>
            <SectionTitle
              icon={<Cpu size={18} />}
              title={t("Raw device report")}
              subtitle={t("Everything the session has read from the active device.")}
            />
            {device?.connected ? (
              <Card>
                <div className="grid grid-cols-2 gap-3 lg:grid-cols-3">
                  <Metric label={t("Device")} value={deviceName(device.deviceName)} />
                  <Metric label={t("Model")} value={device.modelName || device.modelId || "—"} />
                  <Metric label={t("Category")} value={t(categoryLabel(device))} />
                  <Metric label={t("Connection")} value={deviceText(device.connection) || "—"} />
                  <Metric label={t("Firmware")} value={device.firmware || "—"} />
                  <Metric label={t("Path")} value={<span className="break-all font-mono">{device.path}</span>} />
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
              </Card>
            ) : (
              <Card>
                <EmptyState
                  icon={<Cpu size={22} />}
                  title={t("No active device")}
                  hint={t("Connect a supported Logitech device to begin")}
                />
              </Card>
            )}
          </section>

          <section className="flex min-h-0 flex-1 flex-col">
            <SectionTitle
              icon={<Activity size={18} />}
              title={t("Report")}
              subtitle={t("Raw output of the current session.")}
            />
            {diagnostics.text ? (
              <pre className="min-h-0 flex-1 overflow-auto rounded-2xl border border-line bg-[#080b12]/90 p-4 font-mono text-[11px] leading-relaxed text-inkMuted">
                {report}
              </pre>
            ) : (
              <div className="flex flex-1 flex-col">
                <EmptyState
                  icon={<Activity size={22} />}
                  title={t("No report yet")}
                  hint={t("Press Generate report to inspect the active session's HID++ features.")}
                />
              </div>
            )}
          </section>
        </div>
      </Stage>
    </Page>
  );
}
