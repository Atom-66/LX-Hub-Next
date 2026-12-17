import { useLanguage } from "../i18n";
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

export function EqualizerPage() {
  const { t } = useLanguage();
  const PRESETS: Array<{ value: EqPreset; label: string }> = [
    { value: "flat", label: t("Flat") },
    { value: "fps", label: "FPS" },
    { value: "bass", label: t("Bass") },
    { value: "voice", label: t("Voice") },
  ];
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
            title={t("No equalizer available")}
            hint={t("Select a headset with an equalizer in the device switcher to shape its curve.")}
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
          title={t("Equalizer")}
          subtitle={t("Shape the output curve with presets or per-band trims.")}
          right={
            <Button
              variant="ghost"
              className="px-2.5 py-1 text-xs"
              aria-label={t("Refresh audio")}
              icon={<RefreshCw size={13} />}
              onClick={() => void call(api.refreshAudio())}
            />
          }
        />

        <Card>
          <SectionTitle title={t("Presets")} subtitle={t("One-click curves applied to every band.")} />
          <Segmented<string>
            value={peak === 0 ? "flat" : ""}
            options={PRESETS}
            onChange={(preset) => void call(api.applyEqPreset(preset))}
          />
          <p className="mt-3 text-[11px] leading-relaxed text-inkFaint">
            {t("Band gains range from {min} dB to +{max} dB. The curve is written to the PipeWire filter-chain configuration for this device.", { min: MIN_DB, max: MAX_DB })}
          </p>
        </Card>

        <Card>
          <SectionTitle title={t("Curve")} />
          <div className="grid grid-cols-3 gap-3">
            <Metric label={t("Bands")} value={`${audio.eqBands}`} />
            <Metric label={t("Peak")} value={`${peak} dB`} />
            <Metric label={t("Status")} value={peak === 0 ? t("Flat") : t("Custom")} />
          </div>
        </Card>
      </LeftPanel>

      <Stage>
        <div className="flex flex-1 flex-col justify-center gap-6 px-10 py-8">
          <SectionTitle
            icon={<SlidersHorizontal size={18} />}
            title={t("Band control")}
            subtitle={t("Drag a band to adjust its gain. Values are committed on release.")}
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
                  aria-label={t("{band} gain", { band: audio.eqLabels[index] ?? t("Band {number}", { number: index + 1 }) })}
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
                  {audio.eqLabels[index] ?? t("Band {number}", { number: index + 1 })}
                </span>
              </div>
            ))}
          </div>
        </div>
      </Stage>
    </Page>
  );
}
