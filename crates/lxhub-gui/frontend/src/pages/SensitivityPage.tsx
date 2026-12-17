import { useLanguage } from "../i18n";
import { useEffect, useState } from "react";
import { Crosshair, Gauge, Minus, Plus, RotateCcw, RotateCw, Timer, X } from "lucide-react";

import { api } from "../api";
import { DpiTrack } from "../components/DpiTrack";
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

export function SensitivityPage() {
  const { t } = useLanguage();
  const SMARTSHIFT_MODES = [
    { value: 0, label: "SmartShift" },
    { value: 1, label: t("Free-spin") },
    { value: 2, label: t("Ratchet") },
  ];
  const { state, call } = useApp();
  const { device } = state;

  // Draft torque threshold so dragging the slider does not spam HID++ writes;
  // the value is committed on release.
  const [threshold, setThreshold] = useState(0);
  const devicePath = device?.path;
  const deviceThreshold = device?.smartshiftThreshold ?? 0;
  useEffect(() => {
    setThreshold(deviceThreshold);
  }, [devicePath, deviceThreshold]);

  if (!device || !device.connected) {
    return (
      <Page>
        <Stage>
          <EmptyState
            icon={<Gauge size={22} />}
            title={t("No mouse connected")}
            hint={t("Plug in a Logitech HID++ mouse or pick one from the device list to tune its sensor.")}
          />
        </Stage>
      </Page>
    );
  }

  const step = Math.max(1, device.dpiStep);
  const clampDpi = (value: number) => {
    const aligned = Math.round((value - device.dpiMin) / step) * step + device.dpiMin;
    return Math.min(device.dpiMax, Math.max(device.dpiMin, aligned));
  };
  const nudge = (delta: number) => {
    const next = clampDpi(device.currentDpi + delta);
    if (next !== device.currentDpi) void call(api.setDpi(next));
  };
  const rateOptions = device.rates.map((rate) => ({
    value: rate.hz,
    label: `${rate.hz} Hz`,
  }));
  const hasDpi = device.hasDpi;
  const showRate = device.hasReportRate && rateOptions.length > 0;
  const showDpiStages = hasDpi && device.dpiStages.length > 0;
  const showWheel = device.hasSmartshift || device.hasHiResWheel;
  const commitThreshold = (value: number) => {
    if (value !== device.smartshiftThreshold) {
      void call(api.setSmartShift(device.smartshiftMode, value));
    }
  };
  const smartshiftLabel =
    SMARTSHIFT_MODES.find((entry) => entry.value === device.smartshiftMode)?.label ?? "—";

  return (
    <Page>
      <LeftPanel>
        <SectionTitle
          icon={<Gauge size={18} />}
          title={t("Sensitivity")}
          subtitle={t("Live sensor resolution and USB report rate.")}
        />

        {hasDpi ? (
          <Card>
            <div className="flex items-center justify-between gap-3">
              <Button
                variant="subtle"
                aria-label={t("Decrease DPI")}
                disabled={device.currentDpi <= device.dpiMin}
                onClick={() => nudge(-step)}
                icon={<Minus size={16} />}
              />
              <div className="text-center">
                <div className="font-mono text-3xl font-bold leading-none text-ink">
                  {device.currentDpi}
                </div>
                <div className="mt-1 text-[10px] uppercase tracking-[0.2em] text-inkFaint">
                  DPI
                </div>
              </div>
              <Button
                variant="subtle"
                aria-label={t("Increase DPI")}
                disabled={device.currentDpi >= device.dpiMax}
                onClick={() => nudge(step)}
                icon={<Plus size={16} />}
              />
            </div>
            <p className="mt-4 text-center text-[11px] text-inkFaint">
              {t("Range {min}–{max} · step {step}", { min: device.dpiMin, max: device.dpiMax, step })}
            </p>
          </Card>
        ) : null}

        {showRate ? (
          <Card>
            <SectionTitle
              icon={<Timer size={17} />}
              title={t("Report rate")}
              subtitle={t("How often the sensor reports to the host.")}
            />
            <Segmented
              value={device.currentRate}
              options={rateOptions}
              onChange={(hz) => void call(api.setRate(hz))}
            />
          </Card>
        ) : null}

        {showWheel ? (
          <Card>
            <SectionTitle
              icon={<RotateCw size={17} />}
              title={t("SmartShift wheel")}
              subtitle={t("Adaptive ratchet, free-spin, or locked ratchet for the scroll wheel.")}
            />
            {device.hasSmartshift ? (
              <>
                <Segmented<number>
                  value={device.smartshiftMode}
                  options={SMARTSHIFT_MODES}
                  onChange={(mode) =>
                    void call(api.setSmartShift(mode, device.smartshiftThreshold))
                  }
                />
                <div className="mt-4">
                  <div className="flex items-center justify-between text-[11px] text-inkMuted">
                    <span>{t("Torque threshold")}</span>
                    <span className="font-mono text-inkFaint">{threshold}</span>
                  </div>
                  <input
                    type="range"
                    min={0}
                    max={50}
                    value={threshold}
                    aria-label={t("Torque threshold")}
                    onChange={(event) => setThreshold(Number(event.target.value))}
                    onPointerUp={() => commitThreshold(threshold)}
                    onKeyUp={() => commitThreshold(threshold)}
                    className="mt-1.5 w-full accent-accent"
                  />
                  <p className="mt-2 text-[11px] leading-relaxed text-inkFaint">
                    {t("Higher values engage the ratchet sooner while SmartShift is active.")}
                  </p>
                </div>
              </>
            ) : null}
            {device.hasHiResWheel ? (
              <div className={cn("flex flex-col gap-3", device.hasSmartshift && "mt-4")}>
                <div className="flex items-center justify-between gap-3">
                  <div>
                    <div className="text-sm font-medium text-ink">
                      {t("High-resolution scroll")}
                    </div>
                    <p className="mt-0.5 text-xs text-inkFaint">
                      {t("Report finer wheel steps to the host.")}
                    </p>
                  </div>
                  <Switch
                    checked={device.wheelHiRes}
                    onChange={(next) =>
                      void call(api.setWheelMode(next, device.wheelInverted))
                    }
                    label={t("High-resolution scroll")}
                  />
                </div>
                <div className="flex items-center justify-between gap-3">
                  <div>
                    <div className="text-sm font-medium text-ink">
                      {t("Invert scroll direction")}
                    </div>
                    <p className="mt-0.5 text-xs text-inkFaint">
                      {t("Flip the wheel's vertical direction.")}
                    </p>
                  </div>
                  <Switch
                    checked={device.wheelInverted}
                    onChange={(next) =>
                      void call(api.setWheelMode(device.wheelHiRes, next))
                    }
                    label={t("Invert scroll direction")}
                  />
                </div>
              </div>
            ) : null}
          </Card>
        ) : null}

        {showDpiStages ? (
          <Card>
            <SectionTitle
              icon={<Crosshair size={17} />}
              title={t("DPI stages")}
              subtitle={t("Pick which onboard stage the DPI button cycles from.")}
            />
            <div className="flex flex-col gap-2">
              {device.dpiStages.map((stage) => (
                <div key={stage.index} className="flex items-center gap-2">
                  <button
                    type="button"
                    onClick={() => void call(api.setActiveStage(stage.index))}
                    className={cn(
                      "flex min-w-0 flex-1 items-center justify-between rounded-xl border px-3 py-2 text-sm transition-colors",
                      stage.active
                        ? "border-accent/60 bg-accent/10 text-accent"
                        : "border-line bg-panel/50 text-inkMuted hover:border-lineStrong hover:text-ink",
                    )}
                  >
                    <span>{t("Stage {number}", { number: stage.index + 1 })}</span>
                    <span className="flex flex-wrap items-center justify-end gap-1.5">
                      {stage.isDefault ? (
                        <Pill tone="success" className="px-1.5 py-0 text-[9px]">
                          {t("Default")}
                        </Pill>
                      ) : null}
                      {stage.isSniper ? (
                        <Pill tone="danger" className="px-1.5 py-0 text-[9px]">
                          {t("Sniper")}
                        </Pill>
                      ) : null}
                      <span className="font-mono text-xs">{stage.dpi} DPI</span>
                    </span>
                  </button>
                  <button
                    type="button"
                    aria-label={t("Remove DPI level {number}", { number: stage.index + 1 })}
                    title={t("Remove DPI level {number}", { number: stage.index + 1 })}
                    disabled={device.dpiStages.length <= 1}
                    onClick={() => void call(api.removeDpiLevel(stage.index))}
                    className="inline-flex h-9 w-9 shrink-0 items-center justify-center rounded-xl border border-line bg-panel/50 text-inkMuted transition-colors hover:border-danger/50 hover:text-danger disabled:cursor-not-allowed disabled:opacity-40"
                  >
                    <X size={15} />
                  </button>
                </div>
              ))}
            </div>
            <div className="mt-3 grid grid-cols-2 gap-2">
              <Button
                variant="ghost"
                icon={<Plus size={15} />}
                disabled={device.dpiStages.length >= device.maxDpiStages}
                onClick={() => void call(api.addDpiLevel())}
              >
                {t("Add DPI level")}
              </Button>
              <Button
                variant="ghost"
                icon={<RotateCcw size={15} />}
                onClick={() => void call(api.resetDpiLevels())}
              >
                {t("Restore default levels")}
              </Button>
            </div>
            <p className="mt-2 text-[11px] text-inkFaint">
              {t("Stages: {count} of {max}", {
                count: device.dpiStages.length,
                max: device.maxDpiStages,
              })}
            </p>
          </Card>
        ) : null}
      </LeftPanel>

      <Stage>
        <div className="flex flex-1 flex-col justify-center gap-6 px-10 py-8">
          {hasDpi ? (
            <>
              <SectionTitle
                icon={<Crosshair size={18} />}
                title={t("DPI track")}
                subtitle={t("Drag a node to edit its saved value, or drag the playhead to set live DPI. The scale is logarithmic.")}
              />
              <DpiTrack
                min={device.dpiMin}
                max={device.dpiMax}
                step={step}
                stages={device.dpiStages}
                currentDpi={device.currentDpi}
                activeStage={device.activeStage}
                onPick={(dpi) => void call(api.setDpi(dpi))}
                onSelectStage={(index) => void call(api.setActiveStage(index))}
                onEditStage={(stage, dpi) => void call(api.editStageDpi(stage, dpi))}
              />
            </>
          ) : null}
          {hasDpi || showRate || device.hasSmartshift || device.hasHiResWheel ? (
            <div className="grid grid-cols-3 gap-3">
              {hasDpi ? (
                <>
                  <Metric label={t("Active stage")} value={t("Stage {number}", { number: device.activeStage + 1 })} />
                  <Metric label={t("Stages")} value={`${device.dpiStages.length}`} />
                </>
              ) : null}
              {showRate ? (
                <Metric label={t("Report rate")} value={`${device.currentRate} Hz`} />
              ) : null}
              {device.hasSmartshift ? (
                <Metric label="SmartShift" value={smartshiftLabel} />
              ) : null}
              {device.hasHiResWheel ? (
                <Metric
                  label={t("HiRes wheel")}
                  value={`${device.wheelHiRes ? t("High-res") : t("Standard")} · ${
                    device.wheelInverted ? t("inverted") : t("normal")
                  }`}
                />
              ) : null}
            </div>
          ) : null}
        </div>
      </Stage>
    </Page>
  );
}
