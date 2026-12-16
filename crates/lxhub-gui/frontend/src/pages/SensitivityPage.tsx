import { Crosshair, Gauge, Minus, Plus, Timer } from "lucide-react";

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
  SectionTitle,
  Segmented,
  Stage,
} from "../components/ui";
import { useApp } from "../store";

export function SensitivityPage() {
  const { state, call } = useApp();
  const { device } = state;

  if (!device || !device.connected) {
    return (
      <Page>
        <Stage>
          <EmptyState
            icon={<Gauge size={22} />}
            title="No mouse connected"
            hint="Plug in a Logitech HID++ mouse or pick one from the device list to tune its sensor."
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

  return (
    <Page>
      <LeftPanel>
        <SectionTitle
          icon={<Gauge size={18} />}
          title="Sensitivity"
          subtitle="Live sensor resolution and USB report rate."
        />

        <Card>
          <div className="flex items-center justify-between gap-3">
            <Button
              variant="subtle"
              aria-label="Decrease DPI"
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
              aria-label="Increase DPI"
              disabled={device.currentDpi >= device.dpiMax}
              onClick={() => nudge(step)}
              icon={<Plus size={16} />}
            />
          </div>
          <p className="mt-4 text-center text-[11px] text-inkFaint">
            Range {device.dpiMin}–{device.dpiMax} · step {step}
          </p>
        </Card>

        <Card>
          <SectionTitle
            icon={<Timer size={17} />}
            title="Report rate"
            subtitle="How often the sensor reports to the host."
          />
          <Segmented
            value={device.currentRate}
            options={rateOptions}
            onChange={(hz) => void call(api.setRate(hz))}
          />
        </Card>

        <Card>
          <SectionTitle
            icon={<Crosshair size={17} />}
            title="DPI stages"
            subtitle="Pick which onboard stage the DPI button cycles from."
          />
          <div className="flex flex-col gap-2">
            {device.dpiStages.map((stage) => (
              <button
                key={stage.index}
                type="button"
                onClick={() => void call(api.setActiveStage(stage.index))}
                className={cn(
                  "flex w-full items-center justify-between rounded-xl border px-3 py-2 text-sm transition-colors",
                  stage.active
                    ? "border-accent/60 bg-accent/10 text-accent"
                    : "border-line bg-panel/50 text-inkMuted hover:border-lineStrong hover:text-ink",
                )}
              >
                <span>Stage {stage.index + 1}</span>
                <span className="font-mono text-xs">{stage.dpi} DPI</span>
              </button>
            ))}
            {device.dpiStages.length === 0 ? (
              <p className="text-xs text-inkFaint">This device exposes no onboard DPI stages.</p>
            ) : null}
          </div>
        </Card>
      </LeftPanel>

      <Stage>
        <div className="flex flex-1 flex-col justify-center gap-6 px-10 py-8">
          <SectionTitle
            icon={<Crosshair size={18} />}
            title="DPI track"
            subtitle="Drag a node to edit its saved value, or drag the playhead to set live DPI. The scale is logarithmic."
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
          <div className="grid grid-cols-3 gap-3">
            <Metric label="Active stage" value={`Stage ${device.activeStage + 1}`} />
            <Metric label="Stages" value={`${device.dpiStages.length}`} />
            <Metric label="Report rate" value={`${device.currentRate} Hz`} />
          </div>
        </div>
      </Stage>
    </Page>
  );
}
