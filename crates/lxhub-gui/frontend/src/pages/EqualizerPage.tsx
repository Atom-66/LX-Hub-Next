import { useEffect, useMemo, useState } from "react";
import { Activity, AlertTriangle, Power, RefreshCw, SlidersHorizontal } from "lucide-react";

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
import { useManualSave } from "../manualSave";
import { useApp } from "../store";

function sameBands(left: number[], right: number[]): boolean {
  if (left.length !== right.length) return false;
  return left.every((value, index) => value === (right[index] ?? 0));
}

export function EqualizerPage() {
  const { t, deviceText } = useLanguage();
  const { state, call, callOk } = useApp();
  const { device } = state;
  const initialAudio = device?.audio;
  const [draft, setDraft] = useState<number[]>(() => initialAudio?.eqGains ?? []);
  const [activeBand, setActiveBand] = useState(0);
  const [autoPreamp, setAutoPreamp] = useState(() => initialAudio?.eqAutoPreamp ?? true);
  const [manualPreampDraft, setManualPreampDraft] = useState(
    () => initialAudio?.eqPreampDb ?? 0,
  );
  const [enabledDraft, setEnabledDraft] = useState(() => initialAudio?.eqEnabled ?? false);

  const devicePath = device?.path;
  const deviceGains = device?.audio.eqGains;
  const deviceGainsKey = deviceGains?.join(",") ?? "";
  const devicePreampDb = device?.audio.eqPreampDb;
  const deviceAutoPreamp = device?.audio.eqAutoPreamp;
  // Only resync when the selected device or the stored curve actually changes,
  // never on unrelated snapshots while a slider or preamp is being edited.
  useEffect(() => {
    setDraft(deviceGains ?? []);
  }, [devicePath, deviceGainsKey]);
  useEffect(() => {
    setActiveBand(0);
  }, [devicePath]);
  useEffect(() => {
    if (typeof deviceAutoPreamp === "boolean") {
      setAutoPreamp(deviceAutoPreamp);
    }
    if (typeof devicePreampDb === "number" && deviceAutoPreamp === false) {
      setManualPreampDraft(devicePreampDb);
    }
  }, [devicePath, deviceAutoPreamp, devicePreampDb]);

  useEffect(() => {
    if (typeof initialAudio?.eqEnabled === "boolean") {
      setEnabledDraft(initialAudio.eqEnabled);
    }
  }, [devicePath, initialAudio?.eqEnabled]);

  const audio = device?.audio;
  const activeProfile = useMemo(() => {
    if (!audio) return null;
    return (
      audio.profiles.find((profile) => profile.id === audio.activeProfileId) ??
      audio.profiles.find((profile) => profile.isActive) ??
      null
    );
  }, [audio]);

  const activeBands = activeProfile?.bands ?? audio?.eqGains ?? [];
  const normalizedDraft = audio?.eqLabels.map((_, index) => draft[index] ?? 0) ?? [];
  const bandsDirty =
    normalizedDraft.length > 0 && !sameBands(normalizedDraft, activeBands);
  const preampDirty =
    autoPreamp !== (deviceAutoPreamp ?? true) ||
    (!autoPreamp && manualPreampDraft !== (devicePreampDb ?? 0));
  const dirty =
    Boolean(device?.connected && audio) &&
    (enabledDraft !== Boolean(audio?.eqEnabled) || bandsDirty || preampDirty);
  useManualSave("equalizer", {
    dirty,
    canSave: dirty,
    save: async () => {
      if (!audio) return false;
      if (enabledDraft !== audio.eqEnabled) {
        if (!(await callOk(api.setEqEnabled(enabledDraft)))) return false;
      }
      if (audio.eqGains) {
        for (let index = 0; index < normalizedDraft.length; index += 1) {
          const nextValue = normalizedDraft[index] ?? 0;
          const stored = audio.eqGains[index] ?? 0;
          if (nextValue !== stored) {
            if (!(await callOk(api.setEqBand(index, nextValue)))) return false;
          }
        }
      }
      if (preampDirty) {
        const nextPreamp = autoPreamp
          ? autoPreampDb(audio.eqLabels, normalizedDraft)
          : manualPreampDraft;
        if (!(await callOk(api.setEqPreamp(nextPreamp, autoPreamp)))) return false;
      }
      return true;
    },
    discard: () => {
      setDraft(audio?.eqGains ?? []);
      setAutoPreamp(deviceAutoPreamp ?? true);
      setManualPreampDraft(devicePreampDb ?? 0);
      setEnabledDraft(audio?.eqEnabled ?? false);
    },
  });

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
    setDraft((prev) =>
      audio.eqLabels.map((_, i) => (i === index ? value : (prev[i] ?? 0))),
    );
  };
  const clearDraftFor = (bands: number[]) => {
    setDraft(audio.eqLabels.map((_, index) => bands[index] ?? 0));
  };
  const zeroBands = audio.eqLabels.map(() => 0);

  return (
    <div className="scrollbar-stable flex h-full min-h-0 flex-col overflow-y-auto lg:flex-row lg:overflow-hidden">
      <aside className="scrollbar-stable order-2 flex shrink-0 flex-col gap-3 border-t border-line bg-panel/40 p-3.5 lg:order-1 lg:w-[318px] lg:overflow-y-auto lg:border-l lg:border-r lg:border-t-0 xl:w-[330px] xl:p-4">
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

      <Stage className="scrollbar-stable order-1 min-w-0 flex-none lg:order-2 lg:min-h-0 lg:flex-1 lg:overflow-y-auto">
        <div className="flex flex-col gap-4 p-3.5 sm:p-4 lg:min-h-full xl:p-5">
          <header className="flex flex-wrap items-start justify-between gap-3">
            <div className="flex min-w-0 items-start gap-2.5">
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
            <div className="flex shrink-0 items-center gap-2">
              <Pill
                tone={audio.eqActive ? "success" : "default"}
                className="min-w-[7.5rem] justify-center whitespace-nowrap"
              >
                <Activity size={12} />
                {audio.eqActive
                  ? t("Live")
                  : !audio.eqEnabled
                    ? t("Disabled")
                    : flat
                      ? t("Bypassed")
                      : t("Inactive")}
              </Pill>
              <button
                type="button"
                aria-pressed={enabledDraft}
                title={t("Turn the equalizer on or off")}
                className={cn(
                  "inline-flex h-7 items-center gap-1.5 rounded-md border px-2.5 text-[11px] font-medium transition-colors",
                  enabledDraft
                    ? "border-accent/50 bg-accent/15 text-accent"
                    : "border-line bg-panel text-inkMuted hover:text-ink",
                )}
                onClick={() => setEnabledDraft((current) => !current)}
              >
                <Power size={12} />
                {enabledDraft ? t("Equalizer on") : t("Equalizer off")}
              </button>
              <Pill tone="accent" className="w-[8rem] justify-center">
                <span className="min-w-0 truncate" title={activeLabel}>
                  {activeLabel}
                </span>
              </Pill>
              <Pill tone="accent" className={dirty ? undefined : "invisible"} aria-hidden={!dirty}>
                {t("Unsaved changes")}
              </Pill>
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
                <span className="shrink-0 whitespace-nowrap font-mono text-[11px] tabular-nums text-inkMuted">
                  {t("Preamp")}:{" "}
                  <span className="inline-block w-[4rem] text-right">
                    {formatPreamp(effectivePreampDb)}
                  </span>
                  {" · "}
                  {audio.eqBands} {t("bands")}
                </span>
              }
            />
            <EqCurve
              labels={audio.eqLabels}
              gains={normalizedDraft}
              preampDb={effectivePreampDb}
              activeIndex={activeBand}
            />
            <div className="mt-3 border-t border-line/60 pt-2.5">
              <div className="flex h-8 items-center justify-between gap-3">
                <div className="flex shrink-0 items-center gap-2">
                  <span className="text-xs font-medium text-ink">{t("Preamp")}</span>
                  <button
                    type="button"
                    className={cn(
                      "inline-flex h-6 w-[4.5rem] items-center justify-center rounded-md border px-2 text-[11px] font-medium transition-colors",
                      autoPreamp
                        ? "border-accent/50 bg-accent/15 text-accent"
                        : "border-line bg-panel text-inkMuted hover:text-ink",
                    )}
                    onClick={() => {
                      const nextAuto = !autoPreamp;
                      const nextPreamp = effectivePreampDb;
                      setAutoPreamp(nextAuto);
                      if (!nextAuto) setManualPreampDraft(nextPreamp);
                    }}
                  >
                    {autoPreamp ? t("Auto") : t("Manual")}
                  </button>
                  <span className="inline-block w-[4rem] text-right font-mono text-[11px] tabular-nums text-inkMuted">
                    {formatPreamp(effectivePreampDb)}
                  </span>
                </div>
                <div className="flex h-8 min-w-0 flex-1 items-center justify-end">
                  {autoPreamp ? (
                    <span
                      className="truncate text-[11px] text-inkMuted"
                      title={t("Auto-preamp prevents clipping above 0 dBFS")}
                    >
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
                      className="h-1.5 w-44 min-w-0 cursor-pointer accent-accent sm:w-56"
                      onChange={(event) => setManualPreampDraft(Number.parseFloat(event.target.value))}
                    />
                  )}
                </div>
              </div>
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
                          "block h-4 w-full whitespace-nowrap text-center font-mono text-[11px] leading-4 tabular-nums",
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
                          "block h-4 w-full whitespace-nowrap text-center font-mono text-[10px] leading-4 tabular-nums",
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
            <div className="mt-2 grid text-[11px] leading-relaxed text-inkMuted">
              <span
                className={cn(
                  "col-start-1 row-start-1",
                  audio.eqActive ? undefined : "invisible",
                )}
                aria-hidden={!audio.eqActive}
              >
                {t("Playing audio from the selected output is routed through the live filter chain; the physical device and its volume/mute controls stay unchanged.")}
              </span>
              <span
                className={cn(
                  "col-start-1 row-start-1",
                  !audio.eqActive && !audio.eqEnabled ? undefined : "invisible",
                )}
                aria-hidden={audio.eqActive || audio.eqEnabled}
              >
                {t("Equalizer is off. No virtual audio device is loaded and playback stays on the system default output.")}
              </span>
              <span
                className={cn(
                  "col-start-1 row-start-1",
                  !audio.eqActive && audio.eqEnabled && bypassed ? undefined : "invisible",
                )}
                aria-hidden={audio.eqActive || !audio.eqEnabled || !bypassed}
              >
                {t("A flat curve bypasses the filter chain and creates no virtual audio device.")}
              </span>
              <span
                className={cn(
                  "col-start-1 row-start-1",
                  !audio.eqActive && audio.eqEnabled && !bypassed ? undefined : "invisible",
                )}
                aria-hidden={audio.eqActive || !audio.eqEnabled || bypassed}
              >
                {t("The filter chain starts automatically when the selected output is the system default and a band is above or below 0 dB.")}
              </span>
            </div>
          </Card>
        </div>
      </Stage>
    </div>
  );
}
