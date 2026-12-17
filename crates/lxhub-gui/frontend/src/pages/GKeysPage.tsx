import { useLanguage } from "../i18n";
import { KeyRound, MousePointerClick } from "lucide-react";

import { api } from "../api";
import {
  Card,
  cn,
  EmptyState,
  LeftPanel,
  Metric,
  Page,
  SectionTitle,
  Stage,
  Switch,
} from "../components/ui";
import { useApp } from "../store";

export function GKeysPage() {
  const { t } = useLanguage();
  const { state, call } = useApp();
  const device = state.device;
  const keyboard = device?.keyboard;

  if (!device || !device.connected || !keyboard || keyboard.gKeyCount === 0) {
    return (
      <Page>
        <Stage>
          <EmptyState
            icon={<KeyRound size={22} />}
            title={t("No G-Keys")}
            hint={t("This keyboard does not expose dedicated G-keys (0x8010).")}
          />
        </Stage>
      </Page>
    );
  }

  const count = keyboard.gKeyCount;
  const keys = Array.from({ length: count }, (_, index) => ({
    index,
    label: `G${index + 1}`,
    pressed: keyboard.gKeyStates[index] ?? false,
  }));
  const activeCount = keys.filter((entry) => entry.pressed).length;

  return (
    <Page>
      <LeftPanel>
        <SectionTitle
          icon={<KeyRound size={18} />}
          title={t("G-Keys")}
          subtitle={t("Dedicated macro keys exposed through HID++ GKey (0x8010).")}
        />

        <Card>
          <div className="flex flex-col gap-2">
            {keys.map((entry) => (
              <div
                key={entry.index}
                className="flex items-center justify-between rounded-xl border border-line bg-panel/50 px-3 py-2"
              >
                <span className="font-mono text-sm font-semibold text-ink">
                  {entry.label}
                </span>
                <Switch
                  checked={entry.pressed}
                  onChange={(next) => void call(api.setGKey(entry.index, next))}
                  label={t("{key} state", { key: entry.label })}
                />
              </div>
            ))}
          </div>
        </Card>
      </LeftPanel>

      <Stage>
        <div className="flex flex-1 flex-col items-center justify-center gap-6 px-8 py-8">
          <div className="grid grid-cols-5 gap-3">
            {keys.map((entry) => (
              <button
                key={entry.index}
                type="button"
                onClick={() => void call(api.setGKey(entry.index, !entry.pressed))}
                className={cn(
                  "flex h-20 w-20 flex-col items-center justify-center gap-1 rounded-2xl border text-sm font-semibold transition-colors",
                  entry.pressed
                    ? "border-accent/70 bg-accent/15 text-accent shadow-glow"
                    : "border-line bg-card/70 text-inkMuted hover:border-lineStrong hover:text-ink",
                )}
              >
                <MousePointerClick size={18} />
                {entry.label}
              </button>
            ))}
          </div>
          <div className="grid grid-cols-2 gap-3">
            <Metric label={t("G-Keys")} value={String(count)} />
            <Metric label={t("Pressed")} value={String(activeCount)} />
          </div>
        </div>
      </Stage>
    </Page>
  );
}
