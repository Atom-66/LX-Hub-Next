import { useEffect, useState } from "react";
import { RefreshCw, SlidersHorizontal } from "lucide-react";

import { api } from "../api";
import {
  Button,
  Card,
  EmptyState,
  LeftPanel,
  Metric,
  Page,
  SectionTitle,
  Segmented,
  Stage,
} from "../components/ui";
import { useApp } from "../store";
import type { EqPreset } from "../types";

const MIN_DB = -12;
const MAX_DB = 12;

const PRESETS: Array<{ value: EqPreset; label: string }> = [
  { value: "flat", label: "Flat" },
  { value: "fps", label: "FPS" },
  { value: "bass", label: "Bass" },
  { value: "voice", label: "Voice" },
];

export function EqualizerPage() {
  const { state, call } = useApp();
  const { device } = state;
  const [draft, setDraft] = useState<number[]>([]);

  const devicePath = device?.path;
  const deviceGains = device?.audio.eqGains;
  useEffect(() => {
    setDraft(deviceGains ?? []);
  }, [devicePath, deviceGains]);

  if (!device || !device.connected || !device.audio.hasEq) {
    return (
      <Page>
        <Stage>
          <EmptyState
            icon={<SlidersHorizontal size={22} />}
            title="No equalizer available"
            hint="Select a headset with an equalizer in the device switcher to shape its curve."
          />
        </Stage>
      </Page>
    );
  }

  const audio = device.audio;
  const commit = (index: number) => {
    const value = draft[index] ?? 0;
    const current = audio.eqGains[index] ?? 0;
    if (value !== current) {
      void call(api.setEqBand(index, value));
    }
  };
  const peak = draft.reduce((max, value) => Math.max(max, Math.abs(value)), 0);

  return (
    <Page>
      <LeftPanel>
        <SectionTitle
          icon={<SlidersHorizontal size={18} />}
          title="Equalizer"
          subtitle="Shape the output curve with presets or per-band trims."
          right={
            <Button
              variant="ghost"
              className="px-2.5 py-1 text-xs"
              icon={<RefreshCw size={13} />}
              onClick={() => void call(api.refreshAudio())}
            />
          }
        />

        <Card>
          <SectionTitle title="Presets" subtitle="One-click curves applied to every band." />
          <Segmented<string>
            value={peak === 0 ? "flat" : ""}
            options={PRESETS}
            onChange={(preset) => void call(api.applyEqPreset(preset))}
          />
          <p className="mt-3 text-[11px] leading-relaxed text-inkFaint">
            Band gains range from {MIN_DB} dB to +{MAX_DB} dB. The curve is written to the
            PipeWire filter-chain configuration for this device.
          </p>
        </Card>

        <Card>
          <SectionTitle title="Curve" />
          <div className="grid grid-cols-3 gap-3">
            <Metric label="Bands" value={`${audio.eqBands}`} />
            <Metric label="Peak" value={`${peak} dB`} />
            <Metric label="Status" value={peak === 0 ? "Flat" : "Custom"} />
          </div>
        </Card>
      </LeftPanel>

      <Stage>
        <div className="flex flex-1 flex-col justify-center gap-6 px-10 py-8">
          <SectionTitle
            icon={<SlidersHorizontal size={18} />}
            title="Band control"
            subtitle="Drag a band to adjust its gain. Values are committed on release."
          />
          <div className="flex items-end justify-center gap-4 overflow-x-auto rounded-2xl border border-line bg-card/40 px-6 py-8 lg:gap-8">
            {draft.map((value, index) => (
              <div key={index} className="flex flex-col items-center gap-2">
                <span className="font-mono text-[10px] text-inkFaint">
                  {value > 0 ? `+${value}` : value} dB
                </span>
                <input
                  type="range"
                  min={MIN_DB}
                  max={MAX_DB}
                  step={1}
                  value={value}
                  aria-label={`${audio.eqLabels[index] ?? `Band ${index + 1}`} gain`}
                  onChange={(event) => {
                    const next = Number(event.target.value);
                    setDraft((prev) => prev.map((item, i) => (i === index ? next : item)));
                  }}
                  onPointerUp={() => commit(index)}
                  onKeyUp={() => commit(index)}
                  className="h-44 w-2 cursor-pointer accent-accent"
                  style={{ writingMode: "vertical-lr", direction: "rtl" }}
                />
                <span className="font-mono text-[10px] text-inkMuted">
                  {audio.eqLabels[index] ?? `Band ${index + 1}`}
                </span>
              </div>
            ))}
          </div>
        </div>
      </Stage>
    </Page>
  );
}
