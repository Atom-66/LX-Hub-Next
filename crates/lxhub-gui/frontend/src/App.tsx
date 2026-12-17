import { Rail } from "./components/Rail";
import { Toast } from "./components/Toast";
import { TopBar } from "./components/TopBar";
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

  return (
    <div className="flex h-screen w-screen overflow-hidden bg-void text-ink">
      <Rail
        active={state.tab}
        device={state.device}
        onSelect={(tab) => dispatch({ type: "tab", payload: tab })}
      />
      <div className="flex min-w-0 flex-1 flex-col">
        <TopBar />
        <main className="min-h-0 flex-1 overflow-hidden">
          <CurrentPage />
        </main>
      </div>
      <Toast />
    </div>
  );
}
