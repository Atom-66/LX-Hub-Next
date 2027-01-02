import { useLanguage } from "../i18n";
import { useEffect, useState } from "react";
import { Battery, Mic, MicOff, Moon } from "lucide-react";

import { api } from "../api";
import { AudioRoutingCard } from "../components/AudioRoutingCard";
import { PlaybackControls } from "../components/PlaybackControls";
import {
  Card,
  EmptyState,
  Pill,
  SectionTitle,
  Segmented,
  Stage,
  Switch,
  cn,
} from "../components/ui";
import { useManualSave } from "../manualSave";
import { useApp } from "../store";

export function MicrophonePage() {
  const { deviceText, t } = useLanguage();
  const SLEEP_OPTIONS = [
    { value: 0, label: t("Never") },
    { value: 5, label: "5 min" },
    { value: 10, label: "10 min" },
    { value: 15, label: "15 min" },
    { value: 30, label: "30 min" },
    { value: 60, label: "60 min" },
  ];
  const { state, callOk } = useApp();
  const { device } = state;
  const [gainDraft, setGainDraft] = useState(100);
  const [sidetoneDraft, setSidetoneDraft] = useState(0);
  const [micMutedDraft, setMicMutedDraft] = useState(false);
  const [autoSleepDraft, setAutoSleepDraft] = useState(0);

  const devicePath = device?.path;
  const audio = device?.audio;
  const deviceGain = audio?.micGain ?? 100;
  const deviceSidetone = audio?.sidetone ?? 0;
  const deviceMicMuted = audio?.micMuted ?? false;
  const deviceAutoSleep = audio?.autoSleepMinutes ?? 0;
  useEffect(() => {
    setGainDraft(deviceGain);
    setSidetoneDraft(deviceSidetone);
    setMicMutedDraft(deviceMicMuted);
    setAutoSleepDraft(deviceAutoSleep);
  }, [devicePath, deviceGain, deviceSidetone, deviceMicMuted, deviceAutoSleep]);

  const audio2 = device?.audio;
  const dirty =
    Boolean(device?.connected && audio2) &&
    ((Boolean(audio2?.hasMicGain) && gainDraft !== deviceGain) ||
      (Boolean(audio2?.hasSidetone) && sidetoneDraft !== deviceSidetone) ||
      (Boolean(audio2?.hasMicMute) && micMutedDraft !== deviceMicMuted) ||
      (Boolean(audio2?.hasAutoSleep) && autoSleepDraft !== deviceAutoSleep));
  useManualSave("microphone", {
    dirty,
    canSave: dirty,
    save: async () => {
      if (!audio2) return false;
      if (audio2.hasMicGain && gainDraft !== deviceGain) {
        if (!(await callOk(api.setMicGain(gainDraft)))) return false;
      }
      if (audio2.hasSidetone && sidetoneDraft !== deviceSidetone) {
        if (!(await callOk(api.setSidetone(sidetoneDraft)))) return false;
      }
      if (audio2.hasMicMute && micMutedDraft !== deviceMicMuted) {
        if (!(await callOk(api.setMicMute(micMutedDraft)))) return false;
      }
      if (audio2.hasAutoSleep && autoSleepDraft !== deviceAutoSleep) {
        if (!(await callOk(api.setAutoSleep(autoSleepDraft)))) return false;
      }
      return true;
    },
    discard: () => {
      setGainDraft(deviceGain);
      setSidetoneDraft(deviceSidetone);
      setMicMutedDraft(deviceMicMuted);
      setAutoSleepDraft(deviceAutoSleep);
    },
  });

  const hasAny =
    Boolean(audio && (audio.hasMicGain || audio.hasMicMute || audio.hasSidetone || audio.hasAutoSleep));

  if (!device || !device.connected || !hasAny || !audio) {
    return (
      <Stage className="min-h-[420px] flex-1">
        <EmptyState
          icon={<Mic size={22} />}
          title={t("No microphone controls")}
          hint={t("Select a headset or microphone in the device switcher to adjust gain and mute.")}
        />
      </Stage>
    );
  }

  const commitGain = () => {};
  const commitSidetone = () => {};

  return (
    <div className="flex h-full min-h-0 flex-col overflow-y-auto lg:flex-row lg:overflow-hidden">
      <Stage className="order-1 min-w-0 flex-none lg:order-2 lg:min-h-0 lg:flex-1 lg:overflow-y-auto">
        <div className="flex flex-col gap-4 p-3.5 sm:p-4 lg:min-h-full xl:p-5">
          <header className="flex flex-wrap items-start justify-between gap-3">
            <div className="flex items-start gap-2.5">
              <div className="icon-tile">
                <Mic size={17} />
              </div>
              <div>
                <h1 className="text-base font-semibold tracking-wide text-ink">{t("Microphone")}</h1>
                <p className="mt-0.5 max-w-xl text-xs leading-relaxed text-inkMuted">
                  {t("Capture gain, mute and headset monitoring use the selected PipeWire capture source.")}
                </p>
              </div>
            </div>
            <div className="flex flex-wrap items-center gap-2">
              {audio.hasMicMute ? (
                <Pill tone={micMutedDraft ? "danger" : "success"}>
                  {micMutedDraft ? <MicOff size={12} /> : <Mic size={12} />}
                  {micMutedDraft ? t("Muted") : t("Live")}
                </Pill>
              ) : null}
              {device.hasBattery && device.batteryText ? (
                <Pill>
                  <Battery size={12} />
                  {deviceText(device.batteryText)}
                </Pill>
              ) : null}
            </div>
          </header>

          {audio.hasMicGain ? (
            <Card className="!rounded-xl !p-3.5">
              <SectionTitle
                title={t("Input gain")}
                subtitle={t("Adjusts the capture source volume through PipeWire.")}
                right={<span className="font-mono text-xs text-ink">{gainDraft}%</span>}
              />
              <input
                type="range"
                min={0}
                max={100}
                step={1}
                value={gainDraft}
                aria-label={t("Microphone gain")}
                onChange={(event) => setGainDraft(Number(event.target.value))}
                onPointerUp={commitGain}
                onKeyUp={commitGain}
                className="w-full accent-accent"
              />
              <div className="mt-1 flex justify-between font-mono text-[10px] text-inkFaint">
                <span>0%</span>
                <span>100%</span>
              </div>
            </Card>
          ) : null}

          {audio.hasSidetone ? (
            <Card className="!rounded-xl !p-3.5">
              <SectionTitle
                title={t("Sidetone")}
                subtitle={t("Mic monitoring level in the headset speakers.")}
                right={<span className="font-mono text-xs text-ink">{sidetoneDraft}%</span>}
              />
              <input
                type="range"
                min={0}
                max={100}
                step={1}
                value={sidetoneDraft}
                aria-label={t("Sidetone level")}
                onChange={(event) => setSidetoneDraft(Number(event.target.value))}
                onPointerUp={commitSidetone}
                onKeyUp={commitSidetone}
                className="w-full accent-accent"
              />
              <div className="mt-1 flex justify-between font-mono text-[10px] text-inkFaint">
                <span>0%</span>
                <span>100%</span>
              </div>
            </Card>
          ) : null}

          {audio.hasAutoSleep ? (
            <Card className="!rounded-xl !p-3.5">
              <SectionTitle
                title={t("Auto-sleep")}
                subtitle={t("Turn the headset off after this much inactivity.")}
                right={
                  <Moon size={15} className={cn("text-inkFaint", audio.autoSleepMinutes > 0 && "text-accent")} />
                }
              />
              <Segmented<number>
                value={autoSleepDraft}
                options={SLEEP_OPTIONS}
                onChange={(minutes) => setAutoSleepDraft(minutes)}
              />
            </Card>
          ) : null}

        </div>
      </Stage>

      <aside className="order-2 flex shrink-0 flex-col gap-3 border-t border-line bg-panel/40 p-3.5 lg:order-1 lg:w-[318px] lg:overflow-y-auto lg:border-r lg:border-t-0 xl:w-[330px] xl:p-4">
        {audio.hasMicMute ? (
          <Card className="!rounded-xl !p-3.5">
            <SectionTitle
              title={t("Microphone")}
              subtitle={t("Mute the selected capture source.")}
              right={
                <Switch
                  checked={micMutedDraft}
                  onChange={(next) => setMicMutedDraft(next)}
                  label={t("Microphone mute")}
                />
              }
            />
          </Card>
        ) : null}
        <PlaybackControls />
        <AudioRoutingCard />
      </aside>
    </div>
  );
}
