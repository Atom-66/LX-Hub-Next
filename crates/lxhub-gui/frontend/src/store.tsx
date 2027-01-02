import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useReducer,
  type Dispatch,
  type ReactNode,
} from "react";
import type { UnlistenFn } from "@tauri-apps/api/event";

import { api } from "./api";
import {
  defaultZoneSettings,
  zoneSettingsFromSnapshot,
  type ZoneSetting,
} from "./components/lighting";
import { defaultTab, isMouseCategory, supportsLighting, visibleTabs } from "./navigation";
import { readDesktopNotifications } from "./preferences";
import type {
  AutomationView,
  BootstrapView,
  DeviceView,
  Layer,
  MacroCapture,
  MacroState,
  ProfileView,
  Rgb,
  SnapshotView,
  Tab,
  UiEvent,
} from "./types";

export interface AppState {
  bootstrap: BootstrapView | null;
  device: SnapshotView | null;
  devices: DeviceView[];
  profiles: ProfileView[];
  activeProfile: number;
  diagnostics: { text: string; lines: number };
  automation: AutomationView | null;
  macros: MacroState | null;
  macroCapture: MacroCapture | null;
  spyButtons: number[];
  busy: boolean;
  toast: { message: string; error: boolean; id: number } | null;
  tab: Tab;
  selectedButton: number;
  layer: Layer;
  ledZone: number;
  /** Per-zone lighting settings for the connected device, indexed by zone. */
  zoneSettings: ZoneSetting[];
  /** Last committed lighting settings used to detect unsaved changes. */
  savedZoneSettings: ZoneSetting[];
  effect: number;
  color: Rgb;
  brightness: number;
  breathingPeriod: number;
  backupPath: string;
  desktopNotifications: boolean;
}

export type Action =
  | { type: "bootstrap"; payload: BootstrapView }
  | { type: "event"; payload: UiEvent }
  | { type: "tab"; payload: Tab }
  | { type: "selectButton"; payload: number }
  | { type: "layer"; payload: Layer }
  | { type: "ledZone"; payload: number }
  | { type: "effect"; payload: number }
  | { type: "color"; payload: Rgb }
  | { type: "brightness"; payload: number }
  | { type: "breathingPeriod"; payload: number }
  | { type: "backupPath"; payload: string }
  | { type: "desktopNotifications"; payload: boolean }
  | { type: "clearMacroCapture" }
  | { type: "dismissToast" }
  | { type: "zoneSettings"; payload: ZoneSetting[] }
  | { type: "zoneBaseline"; payload: ZoneSetting[] };

const initialState: AppState = {
  bootstrap: null,
  device: null,
  devices: [],
  profiles: [],
  activeProfile: 0,
  diagnostics: { text: "", lines: 0 },
  automation: null,
  macros: null,
  macroCapture: null,
  spyButtons: [],
  busy: false,
  toast: null,
  tab: "sensitivity",
  selectedButton: 1,
  layer: "primary",
  ledZone: 0,
  zoneSettings: [],
  savedZoneSettings: [],
  effect: 1,
  color: { r: 34, g: 211, b: 238 },
  brightness: 100,
  breathingPeriod: 4000,
  backupPath: "lxhub-backup.json",
  desktopNotifications:
    typeof window === "undefined" ? false : readDesktopNotifications(window.localStorage),
};

/** Mirror the selected zone's settings into the editor fields. */
function withZoneEditor(state: AppState, zoneSettings: ZoneSetting[], index: number): AppState {
  const zone = zoneSettings[index] ?? zoneSettings[0];
  if (!zone) return { ...state, zoneSettings, ledZone: index };
  return {
    ...state,
    zoneSettings,
    ledZone: index,
    effect: zone.effect,
    color: zone.color,
    brightness: zone.brightness,
    breathingPeriod: zone.period,
  };
}

/** Applies a patch to the selected zone and keeps the editor fields in sync. */
function patchSelectedZone(state: AppState, patch: Partial<ZoneSetting>): AppState {
  const zones = state.zoneSettings.length > 0 ? state.zoneSettings : defaultZoneSettings(1);
  const index = Math.min(Math.max(0, state.ledZone), zones.length - 1);
  const zoneSettings = zones.map((zone, i) => (i === index ? { ...zone, ...patch } : zone));
  const current = zoneSettings[index];
  return {
    ...state,
    zoneSettings,
    effect: current.effect,
    color: current.color,
    brightness: current.brightness,
    breathingPeriod: current.period,
  };
}

function applySnapshot(state: AppState, snapshot: SnapshotView): AppState {
  const deviceChanged = state.device?.modelId !== snapshot.modelId || state.device?.path !== snapshot.path;
  const zoneCount = snapshot.ledZones;
  const snapshotZones = zoneSettingsFromSnapshot(zoneCount, snapshot.lighting);
  const zoneSettings =
    deviceChanged || state.zoneSettings.length !== zoneCount
      ? (snapshotZones ?? defaultZoneSettings(zoneCount))
      : state.zoneSettings;
  const savedZoneSettings =
    deviceChanged || state.savedZoneSettings.length !== zoneCount
      ? (snapshotZones ?? defaultZoneSettings(zoneCount))
      : state.savedZoneSettings;
  let next: AppState = {
    ...state,
    device: snapshot,
    busy: false,
    zoneSettings,
    savedZoneSettings,
  };
  // Hide unsupported surfaces rather than showing dead controls.
  if (!supportsLighting(snapshot) && next.tab === "lighting") {
    next.tab = defaultTab(snapshot);
  }
  // Category-aware navigation: never leave the user on a page the category
  // does not expose (e.g. a headset after switching from a mouse).
  if (!visibleTabs(snapshot).includes(next.tab)) {
    next.tab = defaultTab(snapshot);
  }
  if (!snapshot.hasGshift && next.layer === "gshift") {
    next.layer = "primary";
  }
  if (next.ledZone >= snapshot.ledZones) {
    next.ledZone = 0;
  }
  if (zoneSettings.length > 0) {
    next = withZoneEditor(next, zoneSettings, next.ledZone);
  }
  if (!isMouseCategory(snapshot)) {
    next.layer = "primary";
  }
  if (next.selectedButton < 1 || next.selectedButton > snapshot.buttonCount) {
    next.selectedButton = 1;
  }
  return next;
}

function applyEvent(state: AppState, event: UiEvent): AppState {
  switch (event.type) {
    case "busy":
      return { ...state, busy: event.busy };
    case "disconnected":
      return { ...state, device: null };
    case "devices":
      return { ...state, devices: event.devices };
    case "snapshot":
      return applySnapshot(state, event);
    case "profiles":
      return { ...state, profiles: event.profiles, activeProfile: event.active };
    case "diagnostics":
      return { ...state, diagnostics: { text: event.text, lines: event.lines } };
    case "automation":
      return { ...state, automation: event };
    case "macros":
      return {
        ...state,
        macros: event.state,
        spyButtons: event.state.spyEnabled ? state.spyButtons : [],
      };
    case "macroCapture":
      return {
        ...state,
        macroCapture: {
          steps: event.steps,
          skipped: event.skipped,
          id: Date.now(),
        },
      };
    case "buttonSpy":
      if (event.button === null) {
        return state;
      }
      return {
        ...state,
        spyButtons: event.pressed
          ? state.spyButtons.includes(event.button)
            ? state.spyButtons
            : [...state.spyButtons, event.button]
          : state.spyButtons.filter((button) => button !== event.button),
      };
    case "toast":
      return {
        ...state,
        toast: { message: event.message, error: event.error, id: Date.now() },
      };
  }
}

function reducer(state: AppState, action: Action): AppState {
  switch (action.type) {
    case "bootstrap":
      return { ...state, bootstrap: action.payload };
    case "event":
      return applyEvent(state, action.payload);
    case "tab":
      return { ...state, tab: action.payload };
    case "selectButton":
      return { ...state, selectedButton: action.payload };
    case "layer":
      return { ...state, layer: action.payload };
    case "ledZone": {
      const index = Math.min(Math.max(0, action.payload), Math.max(0, state.zoneSettings.length - 1));
      return withZoneEditor({ ...state, ledZone: index }, state.zoneSettings, index);
    }
    case "effect":
      return patchSelectedZone(state, { effect: action.payload });
    case "color":
      return patchSelectedZone(state, { color: action.payload });
    case "brightness":
      return patchSelectedZone(state, { brightness: action.payload });
    case "breathingPeriod":
      return patchSelectedZone(state, { period: action.payload });
    case "backupPath":
      return { ...state, backupPath: action.payload };
    case "desktopNotifications":
      return { ...state, desktopNotifications: action.payload };
    case "clearMacroCapture":
      return { ...state, macroCapture: null };
    case "dismissToast":
      return { ...state, toast: null };
    case "zoneSettings":
      return withZoneEditor({ ...state, zoneSettings: action.payload }, action.payload, state.ledZone);
    case "zoneBaseline":
      return { ...state, savedZoneSettings: action.payload };
  }
}

interface AppContextValue {
  state: AppState;
  dispatch: Dispatch<Action>;
  /** Runs a backend call, surfacing any transport error as an error toast. */
  call: (promise: Promise<unknown>) => Promise<void>;
  /** Runs a backend call and reports whether it succeeded. */
  callOk: (promise: Promise<unknown>) => Promise<boolean>;
}

const AppContext = createContext<AppContextValue | null>(null);

export function AppProvider({ children }: { children: ReactNode }) {
  const [state, dispatch] = useReducer(reducer, initialState);

  const callOk = useCallback(async (promise: Promise<unknown>): Promise<boolean> => {
    try {
      await promise;
      return true;
    } catch (err) {
      const message =
        typeof err === "string" ? err : err instanceof Error ? err.message : String(err);
      dispatch({ type: "event", payload: { type: "toast", message, error: true } });
      return false;
    }
  }, []);

  const call = useCallback(async (promise: Promise<unknown>) => {
    await callOk(promise);
  }, [callOk]);

  useEffect(() => {
    let active = true;
    let unlisten: UnlistenFn | undefined;

    // Subscribe first, then ask the worker to replay its full device list and
    // active snapshot. This removes the startup race where the worker emitted
    // discovery before the WebView listener existed.
    const initialize = async () => {
      try {
        const fn = await api.onEvent((event) => dispatch({ type: "event", payload: event }));
        if (!active) {
          fn();
          return;
        }
        unlisten = fn;
      } catch {
        // Still request state below; the UI shows the empty state if IPC fails.
      }
      if (!active) return;
      void call(api.getAutomationState());
      void call(api.refreshDevices());
    };
    void initialize();

    api
      .bootstrap()
      .then((payload) => {
        if (active) dispatch({ type: "bootstrap", payload });
      })
      .catch(() => {});

    return () => {
      active = false;
      unlisten?.();
    };
  }, [call]);

  const value = useMemo<AppContextValue>(
    () => ({ state, dispatch, call, callOk }),
    [state, call, callOk],
  );

  return <AppContext.Provider value={value}>{children}</AppContext.Provider>;
}

export function useApp(): AppContextValue {
  const context = useContext(AppContext);
  if (!context) {
    throw new Error("useApp must be used inside <AppProvider>");
  }
  return context;
}
