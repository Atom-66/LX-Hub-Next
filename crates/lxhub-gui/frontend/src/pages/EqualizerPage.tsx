import { useLanguage } from "../i18n";
import { useEffect, useState } from "react";
import { RefreshCw, SlidersHorizontal } from "lucide-react";

import { api } from "../api";
import { ProfileToolbar } from "../components/ProfileToolbar";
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
import { useApp } from "../store";

const MIN_DB = -12;
const MAX_DB = 12;

function sameBands(left: number[], right: number[]): boolean {
  if (left.length !== right.length) return false;
  return left.every((value, index) => value === (right[index] ?? 0));
}

export function EqualizerPage() {
  const { t } = useLanguage();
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
  const activeProfile =
    audio.profiles.find((profile) => profile.id === audio.activeProfileId) ??
    audio.profiles.find((profile) => profile.isActive) ??
    null;
  const activeBands = activeProfile?.bands ?? audio.eqGains;
  const dirty = draft.length > 0 && !sameBands(draft, activeBands);
  const activeLabel = !activeProfile
    ? t("Custom")
    : activeProfile.isBuiltin
      ? activeProfile.name === "Flat"
        ? t("Flat")
        : activeProfile.name === "Bass"
          ? t("Bass")
          : activeProfile.name === "Voice"
            ? t("Voice")
            : activeProfile.name
      : activeProfile.name;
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

        <ProfileToolbar
          icon={<SlidersHorizontal size={16} />}
          title={t("Profiles")}
          subtitle={t("Choose a profile to apply, or save the current curve as a new one.")}
          profiles={audio.profiles.map((profile) => ({
            id: profile.id,
            name: profile.name,
            isBuiltin: profile.isBuiltin,
            isActive:
              profile.id === audio.activeProfileId || profile.isActive,
          }))}
          dirty={dirty}
          onSelect={(profile) => void call(api.applyEqProfile(profile.id))}
          onSaveNew={(name) => void call(api.saveEqProfile(name, draft))}
          onEdit={(profile, name) => {
            const stored =
              audio.profiles.find((item) => item.id === profile.id)?.bands ?? draft;
            void call(api.updateEqProfile(profile.id, name, stored));
          }}
          onUpdate={() => {
            if (!activeProfile) return;
            void call(
              api.updateEqProfile(activeProfile.id, activeProfile.name, draft),
            );
          }}
          onDelete={(profile) => void call(api.deleteEqProfile(profile.id))}
          onReset={(profile) => void call(api.resetEqProfile(profile.id))}
          onRestoreDefaults={() => void call(api.restoreDefaultEqProfiles())}
        />

        <Card>
          <SectionTitle title={t("Curve")} />
          <div className="grid grid-cols-3 gap-3">
            <Metric label={t("Bands")} value={`${audio.eqBands}`} />
            <Metric label={t("Peak")} value={`${peak} dB`} />
            <Metric
              label={t("Status")}
              value={dirty ? t("Unsaved changes") : activeLabel}
            />
          </div>
          <p className="mt-3 text-[11px] leading-relaxed text-inkFaint">
            {t("Band gains range from {min} dB to +{max} dB. The curve is written to the PipeWire filter-chain configuration for this device.", { min: MIN_DB, max: MAX_DB })}
          </p>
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
