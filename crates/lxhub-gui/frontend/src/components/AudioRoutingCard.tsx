import { RefreshCw } from "lucide-react";

import { api } from "../api";
import { isAudioCategory } from "../navigation";
import { useLanguage } from "../i18n";
import { useApp } from "../store";
import type { AudioNodeView } from "../types";
import { Button, Card, SectionTitle } from "./ui";

const selectClass =
  "mt-1 w-full rounded-lg border border-line bg-panel/70 px-2.5 py-1.5 text-xs text-ink outline-none transition-colors focus:border-accent/70";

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
      <div className="text-[10px] font-semibold uppercase tracking-widest text-inkMuted">{title}</div>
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
        <div className="mt-1 break-words text-[11px] leading-snug text-ink" title={candidates[0].label}>
          {candidates[0].label}
        </div>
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
    <Card className="!rounded-xl !p-3.5">
      <SectionTitle
        title={t("Output & input routing")}
        right={
          <Button
            variant="ghost"
            className="px-2 py-1 text-xs"
            aria-label={t("Refresh audio nodes")}
            title={t("Refresh audio nodes")}
            icon={<RefreshCw size={13} />}
            onClick={() => void call(api.refreshAudioNodes())}
          />
        }
      />
      {audio.nodeError ? (
        <p className="mb-2 rounded-lg border border-danger/40 bg-danger/10 px-2.5 py-2 text-[11px] leading-relaxed text-danger">
          {t("Audio node discovery failed: {message}", { message: deviceText(audio.nodeError) })}
        </p>
      ) : null}
      <div className="flex flex-col gap-2.5">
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
