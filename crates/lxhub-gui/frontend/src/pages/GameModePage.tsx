import { useEffect, useState } from "react";
import { Gamepad2, ShieldCheck, ShieldOff } from "lucide-react";
import { useLanguage } from "../i18n";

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
import { useManualSave } from "../manualSave";
import { useApp } from "../store";

export function GameModePage() {
  const { t } = useLanguage();
  const { state, callOk } = useApp();
  const device = state.device;
  const keyboard = device?.keyboard;
  const deviceGameMode = keyboard?.gameMode ?? false;
  const [gameModeDraft, setGameModeDraft] = useState(deviceGameMode);

  useEffect(() => {
    setGameModeDraft(deviceGameMode);
  }, [device?.path, deviceGameMode]);

  const dirty = Boolean(device?.connected && keyboard?.hasGameMode) && gameModeDraft !== deviceGameMode;
  useManualSave("game-mode", {
    dirty,
    canSave: dirty,
    save: async () => {
      if (!dirty) return true;
      return callOk(api.setGameMode(gameModeDraft));
    },
    discard: () => setGameModeDraft(deviceGameMode),
  });

  if (!device || !device.connected || !keyboard?.hasGameMode) {
    return (
      <Page>
        <Stage>
          <EmptyState
            icon={<Gamepad2 size={22} />}
            title={t("Game Mode unavailable")}
            hint={t("This keyboard does not expose HID++ Game Mode (0x4522).")}
          />
        </Stage>
      </Page>
    );
  }

  const enabled = gameModeDraft;
  return (
    <Page>
      <LeftPanel>
        <SectionTitle
          icon={<Gamepad2 size={18} />}
          title={t("Game Mode")}
          subtitle={t("Blocks accidental Windows/Menu key presses while gaming.")}
        />

        <Card>
          <SectionTitle
            icon={enabled ? <ShieldCheck size={16} /> : <ShieldOff size={16} />}
            title={t("Gaming lock")}
            subtitle={t("Locks the Windows and Menu keys until you switch it off.")}
            right={
              <Switch
                checked={enabled}
                onChange={(next) => setGameModeDraft(next)}
                label={t("Game Mode")}
              />
            }
          />
        </Card>
      </LeftPanel>

      <Stage>
        <div className="flex flex-1 flex-col items-center justify-center gap-6 px-8 py-8">
          <div
            className={cn(
              "grid h-32 w-32 place-items-center rounded-3xl border transition-colors",
              enabled
                ? "border-accent/60 bg-accent/10 text-accent shadow-glow"
                : "border-line bg-card/70 text-inkFaint",
            )}
          >
            {enabled ? <ShieldCheck size={56} /> : <ShieldOff size={56} />}
          </div>
          <div className="text-center">
            <p className="text-lg font-semibold text-ink">
              {enabled ? t("Game Mode on") : t("Game Mode off")}
            </p>
            <p className="mt-1 text-xs text-inkFaint">
              {enabled
                ? t("Windows and Menu keys are locked.")
                : t("Windows and Menu keys behave normally.")}
            </p>
          </div>
          <div className="grid grid-cols-2 gap-3">
            <Metric label={t("Status")} value={enabled ? t("Locked") : t("Free")} />
            <Metric label={t("Feature")} value="0x4522" />
          </div>
        </div>
      </Stage>
    </Page>
  );
}
