import { useLanguage } from "../i18n";
import { RefreshCw } from "lucide-react";

import { api } from "../api";
import { Button, Card, SectionTitle } from "./ui";
import { useApp } from "../store";
import { isAudioCategory } from "../navigation";
import type { AudioNodeView } from "../types";

const selectClass =
  "mt-1.5 w-full rounded-xl border border-line bg-panel/70 px-3 py-2 text-xs text-ink outline-none transition-colors focus:border-accent/60";

function NodePicker({
  title,
  candidates,
  selected,
  onSelect,
}: {
  title: string;
  candidates: AudioNodeView[];
  selected: string;
  onSelect: (name: string) => void;
}) {
  const { t } = useLanguage();
  return (
    <div>
      <div className="text-[10px] uppercase tracking-widest text-inkFaint">{title}</div>
      {candidates.length > 1 ? (
        <select
          className={selectClass}
          value={selected}
          aria-label={title}
          onChange={(event) => {
            if (event.target.value) onSelect(event.target.value);
          }}
        >
          {!selected ? <option value="">{t("Select an audio node")}</option> : null}
          {candidates.map((node) => (
            <option key={node.name} value={node.name}>
              {node.label}
            </option>
          ))}
        </select>
      ) : candidates.length === 1 ? (
        <div className="mt-1 truncate text-xs text-inkMuted">{candidates[0].label}</div>
      ) : (
        <div className="mt-1 text-xs text-inkFaint">{t("No matching node")}</div>
      )}
    </div>
  );
}

export function AudioRoutingCard() {
  const { t, deviceText } = useLanguage();
  const { state, call } = useApp();
  const device = state.device;
  const audio = device?.audio;

  if (!device || !device.connected || !audio || !isAudioCategory(device)) return null;

  return (
    <Card>
      <SectionTitle
        icon={<RefreshCw size={16} />}
        title={t("PipeWire routing")}
        subtitle={t("Choose which Logitech sink and source this device controls.")}
        right={
          <Button
            variant="ghost"
            className="px-2.5 py-1 text-xs"
            aria-label={t("Refresh audio nodes")}
            icon={<RefreshCw size={13} />}
            onClick={() => void call(api.refreshAudioNodes())}
          />
        }
      />
      {audio.nodeError ? (
        <p className="mb-3 rounded-lg border border-danger/40 bg-danger/10 px-2.5 py-2 text-[11px] leading-relaxed text-danger">
          {t("Audio node discovery failed: {message}", { message: deviceText(audio.nodeError) })}
        </p>
      ) : null}
      <div className="flex flex-col gap-3">
        <NodePicker
          title={t("Playback sink")}
          candidates={audio.sinks}
          selected={audio.selectedSink}
          onSelect={(name) => void call(api.selectAudioNode("sink", name))}
        />
        <NodePicker
          title={t("Capture source")}
          candidates={audio.sources}
          selected={audio.selectedSource}
          onSelect={(name) => void call(api.selectAudioNode("source", name))}
        />
      </div>
    </Card>
  );
}
