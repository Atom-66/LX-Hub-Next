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

  if (
    !device ||
    !device.connected ||
    !keyboard ||
    (keyboard.gKeyCount === 0 && keyboard.mKeyCount === 0)
  ) {
    return (
      <Page>
        <Stage>
          <EmptyState
            icon={<KeyRound size={22} />}
            title={t("No G-Keys or M-Keys")}
            hint={t(
              "This keyboard does not expose dedicated G-keys (0x8010) or M-keys (0x8020).",
            )}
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
  const mCount = keyboard.mKeyCount;
  const mKeys = Array.from({ length: mCount }, (_, index) => ({
    index,
    label: `M${index + 1}`,
    pressed: keyboard.mKeyStates[index] ?? false,
  }));
  const mActiveCount = mKeys.filter((entry) => entry.pressed).length;
  const hasGKeys = count > 0;
  const hasMKeys = mCount > 0;

  return (
    <Page>
      <LeftPanel>
        <SectionTitle
          icon={<KeyRound size={18} />}
          title={
            hasGKeys && hasMKeys
              ? t("G-Keys & M-Keys")
              : hasGKeys
                ? t("G-Keys")
                : t("M-Keys")
          }
          subtitle={t("Dedicated keys exposed through HID++ GKey (0x8010) and MKey (0x8020).")}
        />

        {hasGKeys ? (
          <Card>
            <SectionTitle
              icon={<KeyRound size={16} />}
              title={t("G-Keys")}
              subtitle={t("Dedicated macro keys exposed through HID++ GKey (0x8010).")}
            />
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
        ) : null}

        {hasMKeys ? (
          <Card>
            <SectionTitle
              icon={<KeyRound size={16} />}
              title={t("M-Keys")}
              subtitle={t("Mode keys exposed through HID++ MKey (0x8020).")}
            />
            <div className="flex flex-col gap-2">
              {mKeys.map((entry) => (
                <div
                  key={entry.index}
                  className="flex items-center justify-between rounded-xl border border-line bg-panel/50 px-3 py-2"
                >
                  <span className="font-mono text-sm font-semibold text-ink">
                    {entry.label}
                  </span>
                  <Switch
                    checked={entry.pressed}
                    onChange={(next) => void call(api.setMKey(entry.index, next))}
                    label={t("{key} state", { key: entry.label })}
                  />
                </div>
              ))}
            </div>
          </Card>
        ) : null}
      </LeftPanel>

      <Stage>
        <div className="flex flex-1 flex-col items-center justify-center gap-6 px-8 py-8">
          {hasGKeys ? (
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
          ) : null}
          {hasMKeys ? (
            <div className="grid grid-cols-5 gap-3">
              {mKeys.map((entry) => (
                <button
                  key={entry.index}
                  type="button"
                  onClick={() => void call(api.setMKey(entry.index, !entry.pressed))}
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
          ) : null}
          <div
            className={cn(
              "grid gap-3",
              hasGKeys && hasMKeys ? "grid-cols-4" : "grid-cols-2",
            )}
          >
            {hasGKeys ? (
              <>
                <Metric label={t("G-Keys")} value={String(count)} />
                <Metric label={t("Pressed")} value={String(activeCount)} />
              </>
            ) : null}
            {hasMKeys ? (
              <>
                <Metric label={t("M-Keys")} value={String(mCount)} />
                <Metric label={t("Pressed")} value={String(mActiveCount)} />
              </>
            ) : null}
          </div>
        </div>
      </Stage>
    </Page>
  );
}
