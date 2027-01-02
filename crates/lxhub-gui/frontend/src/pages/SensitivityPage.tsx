import { useLanguage } from "../i18n";
import { useEffect, useRef, useState } from "react";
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
import { useManualSave } from "../manualSave";
import type { DpiStageView, SnapshotView } from "../types";

type StageOp =
  | { kind: "add" }
  | { kind: "remove"; index: number }
  | { kind: "reset" }
  | { kind: "edit"; index: number; dpi: number }
  | { kind: "active"; index: number };

interface SensitivityDraft {
  dpi: number;
  rate: number;
  smartshiftMode: number;
  threshold: number;
  wheelHiRes: boolean;
  wheelInverted: boolean;
  activeStage: number;
  stages: DpiStageView[];
  ops: StageOp[];
}

function draftFromDevice(device: SnapshotView): SensitivityDraft {
  return {
    dpi: device.currentDpi,
    rate: device.currentRate,
    smartshiftMode: device.smartshiftMode,
    threshold: device.smartshiftThreshold,
    wheelHiRes: device.wheelHiRes,
    wheelInverted: device.wheelInverted,
    activeStage: device.activeStage,
    stages: device.dpiStages.map((stage) => ({ ...stage })),
    ops: [],
  };
}

export function SensitivityPage() {
  const { t } = useLanguage();
  const SMARTSHIFT_MODES = [
    { value: 0, label: "SmartShift" },
    { value: 1, label: t("Free-spin") },
    { value: 2, label: t("Ratchet") },
  ];
  const { state, callOk } = useApp();
  const { device } = state;

  const [draft, setDraft] = useState<SensitivityDraft | null>(null);
  const [baseline, setBaseline] = useState<SensitivityDraft | null>(null);
  const deviceSignature = device?.connected
    ? JSON.stringify({
        path: device.path,
        slot: device.activeProfileSlot,
        dpi: device.currentDpi,
        rate: device.currentRate,
        smartshiftMode: device.smartshiftMode,
        threshold: device.smartshiftThreshold,
        wheelHiRes: device.wheelHiRes,
        wheelInverted: device.wheelInverted,
        activeStage: device.activeStage,
        stages: device.dpiStages,
      })
    : "";
  const appliedSignature = useRef("");

  useEffect(() => {
    if (!device?.connected) {
      appliedSignature.current = "";
      setDraft(null);
      setBaseline(null);
      return;
    }
    if (appliedSignature.current !== deviceSignature) {
      const next = draftFromDevice(device);
      appliedSignature.current = deviceSignature;
      setDraft(next);
      setBaseline(draftFromDevice(device));
    }
  }, [deviceSignature, device]);

  const dirty =
    draft !== null &&
    baseline !== null &&
    JSON.stringify(draft) !== JSON.stringify(baseline);

  const discard = () => {
    if (baseline) setDraft(baseline);
  };

  const save = async (): Promise<boolean> => {
    if (!draft || !baseline) return false;
    const target = draft;
    for (const op of target.ops) {
      const ok =
        op.kind === "add"
          ? await callOk(api.addDpiLevel())
          : op.kind === "remove"
            ? await callOk(api.removeDpiLevel(op.index))
            : op.kind === "reset"
              ? await callOk(api.resetDpiLevels())
              : op.kind === "edit"
                ? await callOk(api.editStageDpi(op.index, op.dpi))
                : await callOk(api.setActiveStage(op.index));
      if (!ok) return false;
    }
    if (target.dpi !== baseline.dpi) {
      if (!(await callOk(api.setDpi(target.dpi)))) return false;
    }
    if (target.rate !== baseline.rate) {
      if (!(await callOk(api.setRate(target.rate)))) return false;
    }
    if (
      target.smartshiftMode !== baseline.smartshiftMode ||
      target.threshold !== baseline.threshold
    ) {
      if (
        !(await callOk(
          api.setSmartShift(target.smartshiftMode, target.threshold),
        ))
      ) {
        return false;
      }
    }
    if (
      target.wheelHiRes !== baseline.wheelHiRes ||
      target.wheelInverted !== baseline.wheelInverted
    ) {
      if (
        !(await callOk(api.setWheelMode(target.wheelHiRes, target.wheelInverted)))
      ) {
        return false;
      }
    }
    setDraft(target);
    setBaseline(target);
    return true;
  };

  useManualSave("sensitivity", { dirty, save, discard, canSave: dirty });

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

  const view = draft ?? draftFromDevice(device);
  const update = (patch: Partial<SensitivityDraft>) =>
    setDraft((current) => (current ? { ...current, ...patch } : current));

  const step = Math.max(1, device.dpiStep);
  const clampDpi = (value: number) => {
    const aligned = Math.round((value - device.dpiMin) / step) * step + device.dpiMin;
    return Math.min(device.dpiMax, Math.max(device.dpiMin, aligned));
  };
  const nudge = (delta: number) => {
    const next = clampDpi(view.dpi + delta);
    if (next !== view.dpi) update({ dpi: next });
  };
  const rateOptions = device.rates.map((rate) => ({
    value: rate.hz,
    label: `${rate.hz} Hz`,
  }));
  const hasDpi = device.hasDpi;
  const showRate = device.hasReportRate && rateOptions.length > 0;
  const showDpiStages = hasDpi && view.stages.length > 0;
  const showWheel = device.hasSmartshift || device.hasHiResWheel;
  const smartshiftLabel =
    SMARTSHIFT_MODES.find((entry) => entry.value === view.smartshiftMode)?.label ?? "—";
  const addStage = () => {
    setDraft((current) => {
      if (!current || current.stages.length >= device.maxDpiStages) return current;
      const lastDpi = current.stages[current.stages.length - 1]?.dpi ?? current.dpi;
      const dpi = clampDpi(Math.min(device.dpiMax, Math.max(device.dpiMin, lastDpi * 2)));
      const nextStage: DpiStageView = {
        index: current.stages.length,
        dpi,
        active: false,
        isDefault: false,
        isSniper: false,
      };
      return {
        ...current,
        stages: [...current.stages, nextStage],
        ops: [...current.ops, { kind: "add" }],
      };
    });
  };
  const removeStage = (index: number) => {
    setDraft((current) => {
      if (!current || current.stages.length <= 1) return current;
      const removed = current.stages.filter((stage) => stage.index !== index);
      const stages = removed.map((stage, nextIndex) => ({
        ...stage,
        index: nextIndex,
      }));
      const activeStage = Math.min(
        current.activeStage,
        Math.max(0, stages.length - 1),
      );
      const withActive = stages.map((stage) => ({
        ...stage,
        active: stage.index === activeStage,
      }));
      return {
        ...current,
        stages: withActive,
        activeStage,
        ops: [...current.ops, { kind: "remove", index }],
      };
    });
  };
  const resetStages = () => {
    setDraft((current) =>
      current
        ? { ...current, ops: [{ kind: "reset" }] }
        : current,
    );
  };
  const selectStage = (index: number) => {
    setDraft((current) => {
      if (!current) return current;
      return {
        ...current,
        activeStage: index,
        stages: current.stages.map((stage) => ({
          ...stage,
          active: stage.index === index,
        })),
        ops: [...current.ops, { kind: "active", index }],
      };
    });
  };
  const editStage = (index: number, dpi: number) => {
    setDraft((current) => {
      if (!current) return current;
      return {
        ...current,
        stages: current.stages.map((stage) =>
          stage.index === index ? { ...stage, dpi } : stage,
        ),
        ops: [...current.ops, { kind: "edit", index, dpi }],
      };
    });
  };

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
                disabled={view.dpi <= device.dpiMin}
                onClick={() => nudge(-step)}
                icon={<Minus size={16} />}
              />
              <div className="text-center">
                <div className="font-mono text-3xl font-bold leading-none text-ink">
                  {view.dpi}
                </div>
                <div className="mt-1 text-[10px] uppercase tracking-[0.2em] text-inkFaint">
                  DPI
                </div>
              </div>
              <Button
                variant="subtle"
                aria-label={t("Increase DPI")}
                disabled={view.dpi >= device.dpiMax}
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
              value={view.rate}
              options={rateOptions}
              onChange={(hz) => update({ rate: hz })}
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
                  value={view.smartshiftMode}
                  options={SMARTSHIFT_MODES}
                  onChange={(mode) => update({ smartshiftMode: mode })}
                />
                <div className="mt-4">
                  <div className="flex items-center justify-between text-[11px] text-inkMuted">
                    <span>{t("Torque threshold")}</span>
                    <span className="font-mono text-inkFaint">{view.threshold}</span>
                  </div>
                  <input
                    type="range"
                    min={0}
                    max={50}
                    value={view.threshold}
                    aria-label={t("Torque threshold")}
                    onChange={(event) =>
                      update({ threshold: Number(event.target.value) })
                    }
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
                    checked={view.wheelHiRes}
                    onChange={(next) => update({ wheelHiRes: next })}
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
                    checked={view.wheelInverted}
                    onChange={(next) => update({ wheelInverted: next })}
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
              {view.stages.map((stage) => (
                <div key={stage.index} className="flex items-center gap-2">
                  <button
                    type="button"
                    onClick={() => selectStage(stage.index)}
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
                    disabled={view.stages.length <= 1}
                    onClick={() => removeStage(stage.index)}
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
                disabled={view.stages.length >= device.maxDpiStages}
                onClick={addStage}
              >
                {t("Add DPI level")}
              </Button>
              <Button
                variant="ghost"
                icon={<RotateCcw size={15} />}
                onClick={resetStages}
              >
                {t("Restore default levels")}
              </Button>
            </div>
            <p className="mt-2 text-[11px] text-inkFaint">
              {t("Stages: {count} of {max}", {
                count: view.stages.length,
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
                stages={view.stages}
                currentDpi={view.dpi}
                activeStage={view.activeStage}
                onPick={(dpi) => update({ dpi })}
                onSelectStage={(index) => selectStage(index)}
                onEditStage={(stage, dpi) => editStage(stage, dpi)}
              />
            </>
          ) : null}
          {hasDpi || showRate || device.hasSmartshift || device.hasHiResWheel ? (
            <div className="grid grid-cols-3 gap-3">
              {hasDpi ? (
                <>
                  <Metric label={t("Active stage")} value={t("Stage {number}", { number: view.activeStage + 1 })} />
                  <Metric label={t("Stages")} value={`${view.stages.length}`} />
                </>
              ) : null}
              {showRate ? (
                <Metric label={t("Report rate")} value={`${view.rate} Hz`} />
              ) : null}
              {device.hasSmartshift ? (
                <Metric label="SmartShift" value={smartshiftLabel} />
              ) : null}
              {device.hasHiResWheel ? (
                <Metric
                  label={t("HiRes wheel")}
                  value={`${view.wheelHiRes ? t("High-res") : t("Standard")} · ${
                    view.wheelInverted ? t("inverted") : t("normal")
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
