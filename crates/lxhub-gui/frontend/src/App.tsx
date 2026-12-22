import { useEffect, useRef } from "react";

import { api } from "./api";
import { Rail } from "./components/Rail";
import { Toast } from "./components/Toast";
import { TopBar } from "./components/TopBar";
import { UpdateBanner } from "./components/UpdateBanner";
import { AboutPage } from "./pages/AboutPage";
import { AssignmentsPage } from "./pages/AssignmentsPage";
import { AutomationPage } from "./pages/AutomationPage";
import { DiagnosticsPage } from "./pages/DiagnosticsPage";
import { EqualizerPage } from "./pages/EqualizerPage";
import { GameModePage } from "./pages/GameModePage";
import { GKeysPage } from "./pages/GKeysPage";
import { LightingPage } from "./pages/LightingPage";
import { MacrosPage } from "./pages/MacrosPage";
import { MicrophonePage } from "./pages/MicrophonePage";
import { ProfilesPage } from "./pages/ProfilesPage";
import { SensitivityPage } from "./pages/SensitivityPage";
import { SettingsPage } from "./pages/SettingsPage";
import { useLanguage } from "./i18n";
import { supportsLighting } from "./navigation";
import { useApp } from "./store";

function CurrentPage() {
  const { state } = useApp();
  switch (state.tab) {
    case "assignments":
      return <AssignmentsPage />;
    case "macros":
      return <MacrosPage />;
    case "profiles":
      return <ProfilesPage />;
    case "lighting":
      return supportsLighting(state.device) ? <LightingPage /> : <SensitivityPage />;
    case "gameMode":
      return <GameModePage />;
    case "gkeys":
      return <GKeysPage />;
    case "equalizer":
      return <EqualizerPage />;
    case "microphone":
      return <MicrophonePage />;
    case "automation":
      return <AutomationPage />;
    case "diagnostics":
      return <DiagnosticsPage />;
    case "settings":
      return <SettingsPage />;
    case "about":
      return <AboutPage />;
    case "sensitivity":
    default:
      return <SensitivityPage />;
  }
}

export function App() {
  const { state, dispatch } = useApp();
  const { t, profileName } = useLanguage();
  const previousDevice = useRef<{ path: string; slot: number; stage: number } | null>(null);

  useEffect(() => {
    const device = state.device;
    if (!device || !device.connected) {
      previousDevice.current = null;
      return;
    }
    const current = {
      path: device.path,
      slot: device.activeProfileSlot,
      stage: device.activeStage,
    };
    const previous = previousDevice.current;
    previousDevice.current = current;
    if (!previous || previous.path !== current.path) {
      return;
    }
    if (!state.desktopNotifications) {
      return;
    }
    const profileChanged = previous.slot !== current.slot;
    const stageChanged = previous.stage !== current.stage;
    if (profileChanged) {
      const name = profileName(device.activeProfileName).trim();
      const slot = t("Slot {number}", { number: device.activeProfileSlot + 1 });
      const body = name ? `${name} · ${slot}` : slot;
      void api.notifyDesktop(t("Profile changed"), body).catch(() => {});
    } else if (stageChanged) {
      const stage = device.dpiStages.find((entry) => entry.index === device.activeStage);
      if (!stage) return;
      const role = stage.isSniper ? t("Sniper") : stage.isDefault ? t("Default") : "";
      const base = t("Stage {number}: {dpi} DPI", {
        number: device.activeStage + 1,
        dpi: stage.dpi,
      });
      void api
        .notifyDesktop(t("DPI stage changed"), role ? `${base} · ${role}` : base)
        .catch(() => {});
    }
  }, [state.device, state.desktopNotifications, t, profileName]);

  return (
    <div className="flex h-screen w-screen overflow-hidden bg-void text-ink">
      <Rail
        active={state.tab}
        device={state.device}
        onSelect={(tab) => dispatch({ type: "tab", payload: tab })}
      />
      <div className="flex min-w-0 flex-1 flex-col">
        <TopBar />
        <UpdateBanner />
        <main className="min-h-0 flex-1 overflow-hidden">
          <CurrentPage />
        </main>
      </div>
      <Toast />
    </div>
  );
}
