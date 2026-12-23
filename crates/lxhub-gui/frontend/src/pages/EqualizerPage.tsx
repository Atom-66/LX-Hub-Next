import { useEffect, useMemo, useState } from "react";
import { Activity, AlertTriangle, RefreshCw, SlidersHorizontal } from "lucide-react";

import { api } from "../api";
import { AudioRoutingCard } from "../components/AudioRoutingCard";
import { EqBandSlider } from "../components/EqBandSlider";
import { EqCurve } from "../components/EqCurve";
import {
  EQ_PREAMP_MAX_DB,
  EQ_PREAMP_MIN_DB,
  autoPreampDb,
  formatFrequency,
  parseBandFrequency,
} from "../components/eqCurve";
import { PlaybackControls } from "../components/PlaybackControls";
import { ProfileToolbar } from "../components/ProfileToolbar";
import {
  Button,
  Card,
  EmptyState,
  Pill,
  SectionTitle,
  Stage,
  cn,
} from "../components/ui";
import { useLanguage } from "../i18n";
import { useApp } from "../store";

function sameBands(left: number[], right: number[]): boolean {
  if (left.length !== right.length) return false;
  return left.every((value, index) => value === (right[index] ?? 0));
}

export function EqualizerPage() {
  const { t, deviceText } = useLanguage();
  const { state, call } = useApp();
  const { device } = state;
  const [draft, setDraft] = useState<number[]>([]);
  const [activeBand, setActiveBand] = useState(0);
  const [autoPreamp, setAutoPreamp] = useState(true);
  const [manualPreampDraft, setManualPreampDraft] = useState(0);

  const devicePath = device?.path;
  const deviceGains = device?.audio.eqGains;
  const devicePreampDb = device?.audio.eqPreampDb;
  const deviceAutoPreamp = device?.audio.eqAutoPreamp;
  useEffect(() => {
    setDraft(deviceGains ?? []);
    setActiveBand(0);
  }, [devicePath, deviceGains]);
  useEffect(() => {
    if (typeof deviceAutoPreamp === "boolean") {
      setAutoPreamp(deviceAutoPreamp);
    }
    if (typeof devicePreampDb === "number" && !deviceAutoPreamp) {
      setManualPreampDraft(devicePreampDb);
    }
  }, [devicePath, devicePreampDb, deviceAutoPreamp]);

  const audio = device?.audio;
  const activeProfile = useMemo(() => {
    if (!audio) return null;
    return (
      audio.profiles.find((profile) => profile.id === audio.activeProfileId) ??
      audio.profiles.find((profile) => profile.isActive) ??
      null
    );
  }, [audio]);

  if (!device || !device.connected || !audio || !audio.hasEq) {
    return (
      <Stage className="min-h-[420px] flex-1">
        <EmptyState
          icon={<SlidersHorizontal size={22} />}
          title={t("No equalizer available")}
          hint={t("Select a headset with an equalizer in the device switcher to shape its curve.")}
        />
      </Stage>
    );
  }

  const activeBands = activeProfile?.bands ?? audio.eqGains;
  const normalizedDraft = audio.eqLabels.map((_, index) => draft[index] ?? 0);
  const dirty = normalizedDraft.length > 0 && !sameBands(normalizedDraft, activeBands);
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
  const flat = normalizedDraft.every((value) => value === 0);
  const effectivePreampDb = autoPreamp
    ? autoPreampDb(audio.eqLabels, normalizedDraft)
    : manualPreampDraft;
  const bypassed = flat && Math.abs(effectivePreampDb) < 0.05;
  const formatPreamp = (db: number) => {
    const rounded = Math.abs(db) < 0.05 ? 0 : db;
    return `${rounded > 0 ? "+" : ""}${rounded.toFixed(1)} dB`;
  };
  const commit = (index: number, value: number) => {
    const current = audio.eqGains[index] ?? 0;
    if (value !== current) {
      void call(api.setEqBand(index, value));
    }
  };
  const clearDraftFor = (bands: number[]) => {
    setDraft(audio.eqLabels.map((_, index) => bands[index] ?? 0));
  };
  const zeroBands = audio.eqLabels.map(() => 0);

  return (
    <div className="flex h-full min-h-0 flex-col overflow-y-auto lg:flex-row lg:overflow-hidden">
      <aside className="order-2 flex shrink-0 flex-col gap-3 border-t border-line bg-panel/40 p-3.5 lg:order-1 lg:w-[318px] lg:overflow-y-auto lg:border-l lg:border-r lg:border-t-0 xl:w-[330px] xl:p-4">
        <ProfileToolbar
          dense
          icon={<SlidersHorizontal size={15} />}
          title={t("Profiles")}
          profiles={audio.profiles.map((profile) => ({
            id: profile.id,
            name: profile.name,
            isBuiltin: profile.isBuiltin,
            isActive: profile.id === audio.activeProfileId || profile.isActive,
          }))}
          dirty={dirty}
          onSelect={(profile) => {
            const stored = audio.profiles.find((item) => item.id === profile.id);
            if (stored) clearDraftFor(stored.bands);
            void call(api.applyEqProfile(profile.id));
          }}
          onSaveNew={(name) => void call(api.saveEqProfile(name, normalizedDraft))}
          onEdit={(profile, name) => {
            const stored = audio.profiles.find((item) => item.id === profile.id)?.bands ?? normalizedDraft;
            void call(api.updateEqProfile(profile.id, name, stored));
          }}
          onUpdate={() => {
            if (!activeProfile) return;
            void call(api.updateEqProfile(activeProfile.id, activeProfile.name, normalizedDraft));
          }}
          onDelete={(profile) => {
            if (profile.id === audio.activeProfileId) clearDraftFor(zeroBands);
            void call(api.deleteEqProfile(profile.id));
          }}
          onReset={(profile) => {
            const stored = audio.profiles.find((item) => item.id === profile.id);
            clearDraftFor(stored?.isBuiltin ? stored.bands : zeroBands);
            void call(api.resetEqProfile(profile.id));
          }}
          onRestoreDefaults={() => {
            clearDraftFor(zeroBands);
            void call(api.restoreDefaultEqProfiles());
          }}
        />
        <PlaybackControls />
        <AudioRoutingCard />
      </aside>

      <Stage className="order-1 min-w-0 flex-none lg:order-2 lg:min-h-0 lg:flex-1 lg:overflow-y-auto">
        <div className="flex flex-col gap-4 p-3.5 sm:p-4 lg:min-h-full xl:p-5">
          <header className="flex flex-wrap items-start justify-between gap-3">
            <div className="flex items-start gap-2.5">
              <div className="icon-tile">
                <SlidersHorizontal size={17} />
              </div>
              <div>
                <h1 className="text-base font-semibold tracking-wide text-ink">{t("Equalizer")}</h1>
                <p className="mt-0.5 max-w-xl text-xs leading-relaxed text-inkMuted">
                  {t("Drag a band and release to apply it live through PipeWire to the selected output device.")}
                </p>
              </div>
            </div>
            <div className="flex flex-wrap items-center gap-2">
              <Pill tone={audio.eqActive ? "success" : "default"}>
                <Activity size={12} />
                {audio.eqActive ? t("Live") : flat ? t("Bypassed") : t("Inactive")}
              </Pill>
              <Pill tone="accent">{activeLabel}</Pill>
              {dirty ? <Pill tone="accent">{t("Unsaved changes")}</Pill> : null}
            </div>
          </header>

          {audio.eqError ? (
            <div className="rounded-xl border border-danger/40 bg-danger/10 px-3.5 py-3">
              <div className="flex items-start gap-2">
                <AlertTriangle size={15} className="mt-0.5 shrink-0 text-danger" />
                <div className="min-w-0 flex-1">
                  <p className="text-xs font-medium text-danger">{t("Equalizer graph error")}</p>
                  <p className="mt-1 break-words text-[11px] leading-relaxed text-ink">
                    {deviceText(audio.eqError)}
                  </p>
                </div>
                <Button
                  variant="ghost"
                  className="shrink-0 px-2.5 py-1 text-xs"
                  icon={<RefreshCw size={13} />}
                  onClick={() => void call(api.reloadEqGraph())}
                >
                  {t("Retry")}
                </Button>
              </div>
            </div>
          ) : null}

          <Card className="!rounded-xl !p-3.5">
            <SectionTitle
              title={t("Frequency response")}
              subtitle={t("Combined response including preamp; 0 dB line marks clipping ceiling.")}
              right={
                <span className="font-mono text-[11px] text-inkMuted">
                  {t("Preamp")}: {formatPreamp(effectivePreampDb)} · {audio.eqBands} {t("bands")}
                </span>
              }
            />
            <EqCurve
              labels={audio.eqLabels}
              gains={normalizedDraft}
              preampDb={effectivePreampDb}
              activeIndex={activeBand}
            />
            <div className="mt-3 flex flex-wrap items-center justify-between gap-3 border-t border-line/60 pt-2.5">
              <div className="flex items-center gap-2">
                <span className="text-xs font-medium text-ink">{t("Preamp")}</span>
                <button
                  type="button"
                  className={cn(
                    "rounded-md border px-2 py-0.5 text-[11px] font-medium transition-colors",
                    autoPreamp
                      ? "border-accent/50 bg-accent/15 text-accent"
                      : "border-line bg-panel text-inkMuted hover:text-ink",
                  )}
                  onClick={() => {
                    const nextAuto = !autoPreamp;
                    const nextPreamp = nextAuto ? effectivePreampDb : effectivePreampDb;
                    setAutoPreamp(nextAuto);
                    if (!nextAuto) setManualPreampDraft(nextPreamp);
                    void call(api.setEqPreamp(nextPreamp, nextAuto));
                  }}
                >
                  {autoPreamp ? t("Auto") : t("Manual")}
                </button>
                <span className="font-mono text-[11px] text-inkMuted">
                  {formatPreamp(effectivePreampDb)}
                </span>
              </div>
              {autoPreamp ? (
                <span className="text-[11px] text-inkMuted">
                  {t("Auto-preamp prevents clipping above 0 dBFS")}
                </span>
              ) : (
                <input
                  type="range"
                  min={EQ_PREAMP_MIN_DB}
                  max={EQ_PREAMP_MAX_DB}
                  step={0.5}
                  value={manualPreampDraft}
                  aria-label={t("Manual preamp gain (dB)")}
                  className="h-1.5 w-44 cursor-pointer accent-accent sm:w-56"
                  onChange={(event) => setManualPreampDraft(Number.parseFloat(event.target.value))}
                  onPointerUp={(event) =>
                    void call(api.setEqPreamp(Number.parseFloat(event.currentTarget.value), false))
                  }
                  onKeyUp={(event) =>
                    void call(api.setEqPreamp(Number.parseFloat(event.currentTarget.value), false))
                  }
                />
              )}
            </div>
          </Card>

          <Card className="flex flex-1 flex-col !rounded-xl !p-3.5">
            <div className="flex flex-1 items-center overflow-x-auto py-1">
              <div className="mx-auto flex min-w-max items-start justify-center gap-2 sm:gap-5">
                {audio.eqLabels.map((label, index) => {
                  const value = normalizedDraft[index] ?? 0;
                  const freq = parseBandFrequency(label);
                  return (
                    <div
                      key={index}
                      className="flex w-16 shrink-0 flex-col items-center gap-1.5 sm:w-20"
                      onPointerEnter={() => setActiveBand(index)}
                      onFocus={() => setActiveBand(index)}
                    >
                      <span
                        className={cn(
                          "h-4 text-center font-mono text-[11px] leading-4",
                          value === 0 ? "text-inkMuted" : "text-accent",
                        )}
                      >
                        {value > 0 ? `+${value}` : value} dB
                      </span>
                      <EqBandSlider
                        value={value}
                        active={activeBand === index}
                        label={t("{band} gain", {
                          band: audio.eqLabels[index] ?? t("Band {number}", { number: index + 1 }),
                        })}
                        onChange={(next) =>
                          setDraft((prev) =>
                            audio.eqLabels.map((_, i) => (i === index ? next : (prev[i] ?? 0))),
                          )
                        }
                        onCommit={(next) => commit(index, next)}
                      />
                      <span
                        className={cn(
                          "h-4 text-center font-mono text-[10px] leading-4",
                          activeBand === index ? "text-ink" : "text-inkMuted",
                        )}
                        title={`${formatFrequency(freq)} Hz`}
                      >
                        {formatFrequency(freq)} Hz
                      </span>
                    </div>
                  );
                })}
              </div>
            </div>
            <p className="mt-2 text-[11px] leading-relaxed text-inkMuted">
              {audio.eqActive
                ? t("Playing audio from the selected output is routed through the live filter chain; the physical device and its volume/mute controls stay unchanged.")
                : bypassed
                  ? t("A flat curve bypasses the filter chain and creates no virtual audio device.")
                  : t("The filter chain starts automatically when a band is moved above or below 0 dB.")}
            </p>
          </Card>
        </div>
      </Stage>
    </div>
  );
}
