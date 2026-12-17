import { useLanguage } from "../i18n";
import { useEffect, useState } from "react";
import { Mic, MicOff, Moon, Volume2 } from "lucide-react";

import { api } from "../api";
import { PlaybackControls } from "../components/PlaybackControls";
import {
  Card,
  EmptyState,
  LeftPanel,
  Metric,
  Page,
  SectionTitle,
  Segmented,
  Stage,
  Switch,
} from "../components/ui";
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
  const { state, call } = useApp();
  const { device } = state;
  const [gainDraft, setGainDraft] = useState(100);
  const [sidetoneDraft, setSidetoneDraft] = useState(0);

  const devicePath = device?.path;
  const deviceGain = device?.audio.micGain ?? 100;
  const deviceSidetone = device?.audio.sidetone ?? 0;
  useEffect(() => {
    setGainDraft(deviceGain);
  }, [devicePath, deviceGain]);
  useEffect(() => {
    setSidetoneDraft(deviceSidetone);
  }, [devicePath, deviceSidetone]);

  const audio = device?.audio;
  const hasMic = Boolean(audio && (audio.hasMicGain || audio.hasMicMute));
  const hasAny =
    Boolean(audio && (audio.hasMicGain || audio.hasMicMute || audio.hasSidetone || audio.hasAutoSleep));

  if (!device || !device.connected || !hasAny || !audio) {
    return (
      <Page>
        <Stage>
          <EmptyState
            icon={<Mic size={22} />}
            title={t("No microphone controls")}
            hint={t("Select a headset or microphone in the device switcher to adjust gain and mute.")}
          />
        </Stage>
      </Page>
    );
  }

  const commitGain = () => {
    if (gainDraft !== audio.micGain) {
      void call(api.setMicGain(gainDraft));
    }
  };
  const commitSidetone = () => {
    if (sidetoneDraft !== audio.sidetone) {
      void call(api.setSidetone(sidetoneDraft));
    }
  };

  return (
    <Page>
      <LeftPanel>
        <SectionTitle
          icon={<Mic size={18} />}
          title={t("Microphone")}
          subtitle={t("Capture gain, mute state, and headset monitoring.")}
        />

        {hasMic ? (
          <Card>
            <SectionTitle
              icon={audio.hasMicMute && audio.micMuted ? <MicOff size={16} /> : <Mic size={16} />}
              title={t("Microphone")}
              subtitle={
                audio.hasMicMute ? t("Mutes the capture source through the system mixer.") : undefined
              }
              right={
                audio.hasMicMute ? (
                  <Switch
                    checked={audio.micMuted}
                    onChange={(next) => void call(api.setMicMute(next))}
                    label={t("Microphone mute")}
                  />
                ) : undefined
              }
            />
            {audio.hasMicGain ? (
              <div className="mt-2">
                <div className="flex items-center justify-between text-[11px] text-inkMuted">
                  <span>{t("Input gain")}</span>
                  <span className="font-mono text-inkFaint">{gainDraft}%</span>
                </div>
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
                  className="mt-1.5 w-full accent-accent"
                />
              </div>
            ) : null}
          </Card>
        ) : null}

        {audio.hasSidetone ? (
          <Card>
            <SectionTitle
              icon={<Volume2 size={16} />}
              title={t("Sidetone")}
              subtitle={t("Mic monitoring level in the headset speakers.")}
            />
            <div className="flex items-center justify-between text-[11px] text-inkMuted">
              <span>{t("Monitoring")}</span>
              <span className="font-mono text-inkFaint">{sidetoneDraft}%</span>
            </div>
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
              className="mt-1.5 w-full accent-accent"
            />
          </Card>
        ) : null}

        {audio.hasAutoSleep ? (
          <Card>
            <SectionTitle
              icon={<Moon size={16} />}
              title={t("Auto-sleep")}
              subtitle={t("Turn the headset off after this much inactivity.")}
            />
            <Segmented<number>
              value={audio.autoSleepMinutes}
              options={SLEEP_OPTIONS}
              onChange={(minutes) => void call(api.setAutoSleep(minutes))}
            />
          </Card>
        ) : null}

        <PlaybackControls />
      </LeftPanel>

      <Stage>
        <div className="flex flex-1 flex-col justify-center gap-6 px-10 py-8">
          <SectionTitle
            icon={<Mic size={18} />}
            title={t("Capture overview")}
            subtitle={t("Live audio state for the active device.")}
          />
          <div className="grid grid-cols-2 gap-3 lg:grid-cols-4">
            {audio.hasMicGain ? (
              <Metric label={t("Gain")} value={`${audio.micGain}%`} />
            ) : null}
            {audio.hasMicMute ? (
              <Metric label={t("Mute")} value={audio.micMuted ? t("Muted") : t("Live")} />
            ) : null}
            {audio.hasSidetone ? (
              <Metric label={t("Sidetone")} value={`${audio.sidetone}%`} />
            ) : null}
            {audio.hasAutoSleep ? (
              <Metric
                label={t("Auto-sleep")}
                value={audio.autoSleepMinutes === 0 ? t("Never") : `${audio.autoSleepMinutes} min`}
              />
            ) : null}
            {device.hasBattery && device.batteryText ? (
              <Metric label={t("Battery")} value={deviceText(device.batteryText)} />
            ) : null}
          </div>
        </div>
      </Stage>
    </Page>
  );
}
