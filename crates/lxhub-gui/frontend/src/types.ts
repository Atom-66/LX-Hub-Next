/** Wire types mirroring `crates/lxhub-gui/src/view.rs` (camelCase JSON). */

export interface DeviceView {
  label: string;
  short: string;
  path: string;
  accessible: boolean;
  supported: boolean;
}

export interface DpiStageView {
  index: number;
  dpi: number;
  active: boolean;
}

export interface RateView {
  hz: number;
  selected: boolean;
}

export interface ButtonView {
  button: number;
  label: string;
  action: string;
}

export interface SpotView {
  button: number;
  /** Horizontal position as a percentage (0..100) of the mouse stage. */
  x: number;
  /** Vertical position as a percentage (0..100) of the mouse stage. */
  y: number;
  /** Gutter the callout badge is anchored on. */
  side: "left" | "right";
  label: string;
  /** Physical button outline traced as [x%, y%] vertices; empty means badge-only. */
  polygon: [number, number][];
  /** Explicit [x%, y%] badge centre (negative x anchors side thumbs in the gutter). */
  badge: [number, number] | null;
}

export interface ActionOptionView {
  token: string;
  label: string;
}

export interface ProfileView {
  index: number;
  name: string;
  summary: string;
  dpi: number;
  activeDpi: number;
  dpiLevels: number[];
  rate: string;
  active: boolean;
}

export interface SnapshotView {
  connected: boolean;
  path: string;
  deviceName: string;
  modelId: string;
  modelName: string;
  connection: string;
  firmware: string;
  hasBattery: boolean;
  batteryText: string;
  hasRgb: boolean;
  hasGshift: boolean;
  buttonCount: number;
  dpiMin: number;
  dpiMax: number;
  dpiStep: number;
  currentDpi: number;
  currentRate: number;
  activeStage: number;
  activeProfileSlot: number;
  activeProfileName: string;
  ledZones: number;
  dpiStages: DpiStageView[];
  rates: RateView[];
  buttons: ButtonView[];
  spots: SpotView[];
  photoUrl: string | null;
  actions: ActionOptionView[];
}

export interface BootstrapView {
  appName: string;
  appVersion: string;
  appId: string;
  maintainer: string;
  siteUrl: string;
  repoUrl: string;
  license: string;
  gshiftNote: string;
  actions: ActionOptionView[];
}

export type UiEvent =
  | { type: "busy"; busy: boolean }
  | { type: "devices"; devices: DeviceView[] }
  | ({ type: "snapshot" } & SnapshotView)
  | { type: "profiles"; profiles: ProfileView[]; active: number }
  | { type: "diagnostics"; text: string; lines: number }
  | { type: "toast"; message: string; error: boolean };

export type Tab =
  | "sensitivity"
  | "assignments"
  | "profiles"
  | "lighting"
  | "diagnostics"
  | "settings"
  | "about";

export type Layer = "primary" | "gshift";

export interface Rgb {
  r: number;
  g: number;
  b: number;
}
