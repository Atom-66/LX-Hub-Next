import { useEffect, useState } from "react";
import { Volume2, VolumeX } from "lucide-react";

import { api } from "../api";
import { Card, SectionTitle, Switch } from "./ui";
import { useLanguage } from "../i18n";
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
  if (audio.sinks.length === 0) return null;

  const hasSink = audio.selectedSink.length > 0;
  const selectedLabel =
    audio.sinks.find((node) => node.name === audio.selectedSink)?.label ?? audio.selectedSink;
  const commitVolume = () => {
    if (hasSink && volumeDraft !== audio.outputVolume) {
      void call(api.setOutputVolume(volumeDraft));
    }
  };

  return (
    <Card className="!rounded-xl !p-3.5">
      <SectionTitle
        title={t("Playback")}
        right={
          hasSink ? (
            <div className="flex items-center gap-1.5">
              <span className="text-[11px] text-inkMuted">{t("Mute")}</span>
              <Switch
                checked={audio.outputMuted}
                onChange={(next) => void call(api.setOutputMute(next))}
                label={t("Mute output")}
              />
            </div>
          ) : undefined
        }
      />
      {hasSink ? (
        <div>
          <div className="flex items-center justify-between gap-2 text-xs">
            <span className="flex items-center gap-1.5 text-inkMuted">
              {audio.outputMuted ? <VolumeX size={13} /> : <Volume2 size={13} />}
              {t("Output volume")}
            </span>
            <span className="font-mono text-ink">{volumeDraft}%</span>
          </div>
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
            className="mt-2 w-full accent-accent"
          />
          <div className="mt-1 truncate text-[11px] text-inkFaint" title={audio.selectedSink}>
            {selectedLabel}
          </div>
        </div>
      ) : (
        <p className="text-xs leading-relaxed text-inkFaint">
          {t("Choose a playback sink in audio routing to control output.")}
        </p>
      )}
    </Card>
  );
}
