import { useLanguage } from "../i18n";
import { useEffect, useState } from "react";
import { Volume2 } from "lucide-react";

import { api } from "../api";
import { Card, SectionTitle, Switch } from "./ui";
import { useApp } from "../store";

export function PlaybackControls() {
  const { t } = useLanguage();
  const { state, call } = useApp();
  const { device } = state;
  const audio = device?.audio;
  const [volumeDraft, setVolumeDraft] = useState(100);

  const devicePath = device?.path;
  const outputVolume = audio?.outputVolume ?? 100;
  useEffect(() => {
    setVolumeDraft(outputVolume);
  }, [devicePath, outputVolume]);

  if (!device || !device.connected || !audio) return null;
  if (audio.sinks.length === 0 && !audio.hasSurround) return null;

  const hasSink = audio.selectedSink.length > 0;
  const commitVolume = () => {
    if (hasSink && volumeDraft !== audio.outputVolume) {
      void call(api.setOutputVolume(volumeDraft));
    }
  };

  return (
    <Card>
      <SectionTitle
        icon={<Volume2 size={16} />}
        title={t("Playback")}
        subtitle={t("Output volume and mute for the selected playback sink.")}
      />
      {hasSink ? (
        <div className="mt-1">
          <div className="flex items-center justify-between text-[11px] text-inkMuted">
            <span>{t("Output volume")}</span>
            <span className="font-mono text-inkFaint">{volumeDraft}%</span>
          </div>
          <div className="mt-1.5 flex items-center gap-3">
            <input
              type="range"
              min={0}
              max={100}
              step={1}
              value={volumeDraft}
              aria-label={t("Output volume")}
              onChange={(event) => setVolumeDraft(Number(event.target.value))}
              onPointerUp={commitVolume}
              onKeyUp={commitVolume}
              className="w-full accent-accent"
            />
            <Switch
              checked={audio.outputMuted}
              onChange={(next) => void call(api.setOutputMute(next))}
              label={t("Mute output")}
            />
          </div>
          <div className="mt-1.5 truncate font-mono text-[10px] text-inkFaint">
            {audio.selectedSink}
          </div>
        </div>
      ) : (
        <p className="text-xs leading-relaxed text-inkFaint">
          {t("Choose a playback sink in audio routing to control output.")}
        </p>
      )}
      {audio.hasSurround ? (
        <div className="mt-4 flex items-center justify-between gap-3 border-t border-line/70 pt-3">
          <div className="min-w-0">
            <div className="text-sm font-medium text-ink">{t("Surround")}</div>
            <p className="mt-0.5 text-xs leading-relaxed text-inkFaint">
              {t("Enable virtual surround processing for this device.")}
            </p>
          </div>
          <Switch
            checked={audio.surroundEnabled}
            onChange={(next) => void call(api.setSurround(next))}
            label={t("Surround")}
          />
        </div>
      ) : null}
    </Card>
  );
}
