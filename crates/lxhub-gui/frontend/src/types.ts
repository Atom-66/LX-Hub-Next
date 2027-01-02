/** Wire types mirroring `crates/lxhub-gui/src/view.rs` (camelCase JSON). */

export type VisualStatus = "verified" | "partial" | "needs_asset";

export interface VisualZoneView {
  /** Zero-based HID++ RGB zone index this mask belongs to. */
  zone: number;
  /** Physical light description, e.g. "Rear light strip · segment 1". */
  name: string;
  /** Bundled alpha mask URL aligned with the device photo. */
  mask: string;
  /** "rgb" for controllable lighting, "indicator" for monochrome LEDs. */
  kind: "rgb" | "indicator";
}

export interface VisualCreditView {
  source: string;
  author: string;
  license: string;
  licenseUrl: string;
  sourceUrl: string;
  retrieved: string;
  modifications: string;
}

/** Device visual asset pack projected from the descriptor's `[visual]` block. */
export interface DeviceVisual {
  status: VisualStatus;
  photoUrl: string | null;
  photoWidth: number;
  photoHeight: number;
  view: string;
  credit: VisualCreditView | null;
  zonesSource: string | null;
  zones: VisualZoneView[];
  /** Optional second render (side/thumb view) and its physical hotspots. */
  sidePhotoUrl: string | null;
  sideWidth: number;
  sideHeight: number;
  sideSpots: SpotView[];
  reason: string | null;
}

export interface DeviceView {
  label: string;
  /** Human-readable device name for the switcher card. */
  name: string;
  short: string;
  path: string;
  /** HID++ device index: 255 for a direct device, 1-6 for a receiver slot. */
  deviceIndex: number;
  accessible: boolean;
  supported: boolean;
  /** Device category driving the switcher icon fallback: mouse/headset/microphone/keyboard/device. */
  category: string;
  /** Front-view thumbnail URL from the visual asset pack, when available. */
  photoUrl: string | null;
}

export interface DpiStageView {
  index: number;
  dpi: number;
  active: boolean;
  isDefault: boolean;
  isSniper: boolean;
}

export type ReleaseChannel = "stable" | "prerelease";

export interface UpdatePreferences {
  autoCheck: boolean;
  autoDownload: boolean;
  autoInstall: boolean;
  channel: ReleaseChannel;
}

export interface UpdateProgress {
  downloaded: number;
  total: number | null;
  percent: number | null;
}

export type UpdatePhase =
  | "idle"
  | "checking"
  | "available"
  | "downloading"
  | "verifying"
  | "installing"
  | "downloaded"
  | "installed_restart_required"
  | "up_to_date"
  | "failed"
  | "cancelled"
  | "rolling_back";

export interface UpdateStatus {
  phase: UpdatePhase | string;
  currentVersion: string;
  latestVersion: string | null;
  releaseUrl: string | null;
  releaseName: string | null;
  releaseNotes: string | null;
  publishedAt: string | null;
  installMethod: string;
  canInstall: boolean;
  updateCommand: string | null;
  assetName: string | null;
  canRestart: boolean;
  errorCode: string | null;
  errorDetail: string | null;
  progress: UpdateProgress;
  prefs: UpdatePreferences;
  rollbackAvailable: boolean;
  rollbackVersion: string | null;
}

/** Backwards-compatible alias kept for older imports. */
export type UpdateCheckView = UpdateStatus;

export interface RateView {
  hz: number;
  selected: boolean;
}

export interface ButtonView {
  button: number;
  label: string;
  action: string;
  /** Macro id when a software macro is bound to this button. */
  macroId?: string | null;
  /** Structured shortcut when the button is bound to a key press. */
  keyboard?: KeyboardBindingView | null;
}

/** A serde `Key` token: a named variant or a raw HID usage code. */
export type KeyToken = string | { raw: number };

/** Structured keyboard shortcut attached to a physical button. */
export interface KeyboardBindingView {
  key: KeyToken;
  modifiers: KeyModifiers;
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
  /** Group heading the picker files this option under. */
  category: string;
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

export interface AudioProfileView {
  id: string;
  name: string;
  isBuiltin: boolean;
  isActive: boolean;
  /** Stored per-band gains in dB, length-matched to `eqBands`. */
  bands: number[];
}

export interface AudioNodeView {
  name: string;
  description: string;
  label: string;
}

export interface AudioView {
  /** Whether a live PipeWire equalizer graph is loaded and routed. */
  eqActive: boolean;
  /** Whether the equalizer is enabled by the user. */
  eqEnabled: boolean;
  hasEq: boolean;
  eqBands: number;
  /** Per-band gains in dB, always length-matched to `eqBands`. */
  eqGains: number[];
  /** Effective broadband preamp gain in dB applied ahead of the EQ chain. */
  eqPreampDb: number;
  /** Whether automatic headroom attenuation (auto-preamp) is active. */
  eqAutoPreamp: boolean;
  /** Centre-frequency labels ("80 Hz", "1 kHz", ...) for each band. */
  eqLabels: string[];
  /** Available equalizer profiles: built-in presets plus user custom profiles. */
  profiles: AudioProfileView[];
  /** Id of the active equalizer profile (empty when no equalizer is present). */
  activeProfileId: string;
  hasSidetone: boolean;
  hasMicGain: boolean;
  hasMicMute: boolean;
  hasAutoSleep: boolean;
  hasSurround: boolean;
  sidetone: number;
  micGain: number;
  micMuted: boolean;
  outputVolume: number;
  outputMuted: boolean;
  surroundEnabled: boolean;
  sinks: AudioNodeView[];
  sources: AudioNodeView[];
  selectedSink: string;
  selectedSource: string;
  nodeError: string;
  eqError: string;
  autoSleepMinutes: number;
}

export interface KeyboardView {
  hasPerKeyRgb: boolean;
  hasGameMode: boolean;
  gameMode: boolean;
  gKeyCount: number;
  /** Per-G-key pressed states, always length-matched to `gKeyCount`. */
  gKeyStates: boolean[];
  /** Live M-key count from feature 0x8020; 0 hides the M-key surface. */
  mKeyCount: number;
  /** Per-M-key pressed states, always length-matched to `mKeyCount`. */
  mKeyStates: boolean[];
  layout: string;
  brightness: number;
  /** Whether the keyboard exposes software-adjustable backlight brightness. */
  hasBacklight: boolean;
  backlightEnabled: boolean;
  /** 0 none, 1 automatic, 2 temporary manual, 3 permanent manual. */
  backlightMode: number;
  backlightStatus: number;
  backlightLevel: number;
  backlightLevels: number;
  backlightPowerSave: boolean;
  backlightSupportsAuto: boolean;
  backlightSupportsLevel: boolean;
  backlightSupportsPowerSave: boolean;
  backlightSupportsDuration: boolean;
  backlightDurationSeconds: number;
  /** Present per-key zone IDs reported by the device (0 = legacy whole keyboard). */
  perKeyZones: number[];
  /** Saved per-key colours from lighting.json. */
  perKeyColors: PerKeyColorView[];
}

/** Saved colour of one per-key zone. */
export interface PerKeyColorView {
  zone: number;
  color: Rgb;
}

export type DeviceCategoryKind = "mouse" | "headset" | "microphone" | "keyboard";

export interface BatteryView {
  percent: number | null;
  status: string;
  isCharging: boolean;
}

/** Per-zone RGB setting and the effects the hardware advertises for it. */
export interface LightingZoneView {
  /** UI effect kind: 0 off, 1 static, 2 breathing, 3 cycle, 4 wave. */
  effect: number;
  color: Rgb;
  /** Brightness percentage 0..=100 applied to the colour. */
  brightness: number;
  /** Animation period in milliseconds. */
  period: number;
  /** Effect kinds this zone advertises. */
  supportedEffects: number[];
}

export interface SnapshotView {
  connected: boolean;
  path: string;
  deviceName: string;
  modelId: string;
  modelName: string;
  connection: string;
  firmware: string;
  /** Product category driving category-aware navigation. */
  category: DeviceCategoryKind | string;
  hasBattery: boolean;
  battery: BatteryView | null;
  batteryText: string;
  hasRgb: boolean;
  /** Live probed RGB zone count (mirrors `ledZones`). */
  rgbZones: number;
  /** True when the device exposes HID++ BrightnessControl (0x8040). */
  hasBrightnessControl: boolean;
  /** Current hardware brightness percentage from 0x8040 (0 when absent). */
  hardwareBrightness: number;
  hasGshift: boolean;
  /** True when the device exposes SmartShift (0x2110/0x2111). */
  hasSmartshift: boolean;
  /** True when the device advertises HiResWheel (0x2121). */
  hasHiResWheel: boolean;
  /** True when the device exposes OnboardProfiles (0x8100). */
  hasOnboardProfiles: boolean;
  /** True when empty slots can be initialized from factory defaults. */
  supportsProfileAutoInit: boolean;
  /** True when the device exposes AdjustableDpi (0x2201). */
  hasDpi: boolean;
  /** True when the device exposes Adjustable/Extended Report Rate (0x8060/0x8061). */
  hasReportRate: boolean;
  /** Maximum DPI stages the onboard profile format can store. */
  maxDpiStages: number;
  /** Maximum number of onboard profiles the device advertises. */
  maxProfiles: number;
  /** SmartShift mode: 0 adaptive, 1 free-spin, 2 ratchet. */
  smartshiftMode: number;
  /** SmartShift torque threshold (0..=50, higher = ratchet engages sooner). */
  smartshiftThreshold: number;
  wheelHiRes: boolean;
  wheelInverted: boolean;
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
  /** Per-zone lighting state and advertised effects for the connected device. */
  lighting: LightingZoneView[];
  dpiStages: DpiStageView[];
  rates: RateView[];
  buttons: ButtonView[];
  /** Bindings for the G-Shift layer, parallel to `buttons`. */
  gshiftButtons: ButtonView[];
  spots: SpotView[];
  photoUrl: string | null;
  /** Visual asset pack: licensed photo, RGB zone masks and provenance. */
  visual: DeviceVisual;
  actions: ActionOptionView[];
  audio: AudioView;
  keyboard: KeyboardView;
}

export interface BootstrapView {
  appName: string;
  appVersion: string;
  appId: string;
  maintainer: string;
  siteUrl: string;
  repoUrl: string;
  license: string;
  actions: ActionOptionView[];
}

export interface AutostartView {
  enabled: boolean;
  supported: boolean;
  trayAvailable: boolean;
}

export type LiveLightingMode = "off" | "screen" | "audio" | "wave" | "dpi" | "game";

export interface AutomationRuleView {
  id: string;
  name: string;
  enabled: boolean;
  process: string | null;
  windowTitle: string | null;
  steamAppId: number | null;
  target: "profile" | "lighting" | string;
  profileSlot: number | null;
  lightingMode: LiveLightingMode | null;
}

export interface RuleDraft {
  id: string;
  name: string;
  enabled: boolean;
  process: string | null;
  windowTitle: string | null;
  steamAppId: number | null;
  target: "profile" | "lighting";
  profileSlot: number | null;
  lightingMode: LiveLightingMode | null;
}

export interface GsiStatusView {
  enabled: boolean;
  listening: boolean;
  bind: string;
  port: number;
  lastGame: string | null;
  error: string | null;
}

export interface AutomationView {
  enabled: boolean;
  running: boolean;
  rules: AutomationRuleView[];
  liveLighting: LiveLightingMode;
  effectiveLighting: LiveLightingMode;
  activeRuleId: string | null;
  activeRuleName: string | null;
  activeGame: string | null;
  gsi: GsiStatusView;
  contextAvailable: boolean;
  contextSource: string | null;
  contextError: string | null;
  samplerActive: boolean;
  samplerAvailable: boolean;
  samplerError: string | null;
  warnings: string[];
  error: string | null;
}

export type MacroMode = "once" | "repeat" | "toggle" | "sequence";

export type MacroMouseButton =
  | "left"
  | "right"
  | "middle"
  | "back"
  | "forward"
  | "scroll_up"
  | "scroll_down"
  | "scroll_left"
  | "scroll_right";

export type MacroKey = KeyToken;

export interface MacroStepKey {
  kind: "key" | "keyDown" | "keyUp";
  binding: {
    modifiers: KeyModifiers;
    key: MacroKey;
  };
  delayMs: number;
}

export interface MacroStepButton {
  kind: "button";
  action: MacroMouseButton;
  delayMs: number;
}

export interface MacroStepText {
  kind: "text";
  text: string;
  delayMs: number;
}

export interface MacroStepDelay {
  kind: "delay";
  delayMs: number;
}

export type MacroStep =
  | MacroStepKey
  | MacroStepButton
  | MacroStepText
  | MacroStepDelay;

export interface MacroSequence {
  onPress: MacroStep[];
  onHold: MacroStep[];
  onRelease: MacroStep[];
}

export interface MacroDefinition {
  id: string;
  name: string;
  mode: MacroMode;
  steps: MacroStep[];
  sequence?: MacroSequence | null;
}

export interface MacroDraft {
  /** Empty string creates a new macro. */
  id: string;
  name: string;
  mode: MacroMode;
  steps: MacroStep[];
  sequence?: MacroSequence | null;
}

export type RecordDelayMode = "actual" | { fixed: number };

export interface RecordOptions {
  delayMode: RecordDelayMode;
}

export interface MacroInputStatus {
  available: boolean;
  devices: number;
  denied: number;
  permissionDenied: boolean;
  message: string | null;
}

export interface MacroUinputStatus {
  available: boolean;
  message: string | null;
}

export interface MacroTriggerStatus {
  ready: boolean;
  grabActive: boolean;
  boundTriggers: number;
  message: string | null;
}

export interface MacroState {
  macros: MacroDefinition[];
  issues?: Record<string, string>;
  recording: boolean;
  spyEnabled: boolean;
  input: MacroInputStatus;
  uinput: MacroUinputStatus;
  trigger: MacroTriggerStatus;
  error: string | null;
  libraryLocked: boolean;
}

export interface MacroCapture {
  steps: MacroStep[];
  skipped: number;
  id: number;
}

export type UiEvent =
  | { type: "disconnected" }
  | { type: "busy"; busy: boolean }
  | { type: "devices"; devices: DeviceView[] }
  | ({ type: "snapshot" } & SnapshotView)
  | { type: "profiles"; profiles: ProfileView[]; active: number }
  | { type: "diagnostics"; text: string; lines: number }
  | ({ type: "automation" } & AutomationView)
  | { type: "macros"; state: MacroState }
  | { type: "macroCapture"; steps: MacroStep[]; skipped: number }
  | { type: "buttonSpy"; button: number | null; code: number; pressed: boolean }
  | { type: "toast"; message: string; error: boolean };

export type Tab =
  | "sensitivity"
  | "assignments"
  | "macros"
  | "profiles"
  | "lighting"
  | "gameMode"
  | "gkeys"
  | "equalizer"
  | "microphone"
  | "automation"
  | "diagnostics"
  | "settings"
  | "about";

export type EqPreset = "flat" | "fps" | "bass" | "voice";

export type Layer = "primary" | "gshift";

/** Modifier state for a keyboard shortcut, mirroring `lxhub_core::KeyModifiers`. */
export interface KeyModifiers {
  ctrl: boolean;
  shift: boolean;
  alt: boolean;
  gui: boolean;
}

export interface Rgb {
  r: number;
  g: number;
  b: number;
}

export interface CachedPackView {
  modelId: string;
  source: string;
  depot: string;
  displayName: string;
  fetchedAt: number;
  front: string | null;
  side: string | null;
  frontWidth: number | null;
  frontHeight: number | null;
  notice: string;
}

export interface AssetSyncResult {
  cacheDir: string;
  indexSource: string;
  indexRefreshed: boolean;
  offline: boolean;
  matched: number;
  downloaded: number;
  failed: number;
  devices: Array<{
    modelId: string;
    modelName: string;
    status: string;
    depot: string | null;
    displayName: string | null;
    matchedBy: string[];
    frontSha256: string | null;
    error: string | null;
  }>;
  error: string | null;
}

export interface AssetImportResult {
  root: string;
  imported: string[];
  skipped: string[];
  errors: string[];
}
