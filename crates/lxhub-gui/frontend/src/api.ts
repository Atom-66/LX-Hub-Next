import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

import type {
  AssetImportResult,
  AssetSyncResult,
  AutostartView,
  CachedPackView,
  BootstrapView,
  KeyModifiers,
  KeyToken,
  LiveLightingMode,
  MacroDraft,
  RecordOptions,
  RuleDraft,
  UiEvent,
  UpdatePreferences,
  UpdateStatus,
} from "./types";

/**
 * Typed wrappers around the Rust `#[tauri::command]` handlers.
 *
 * Command arguments are camelCase in JS (Tauri's default), e.g. `period_ms` is
 * passed as `periodMs`.
 */
export const api = {
  bootstrap: () => invoke<BootstrapView>("get_bootstrap"),
  getUpdateStatus: () => invoke<UpdateStatus>("get_update_status"),
  checkForUpdates: () => invoke<UpdateStatus>("check_for_updates"),
  downloadUpdate: () => invoke<UpdateStatus>("download_update"),
  installUpdate: () => invoke<UpdateStatus>("install_update"),
  cancelUpdateDownload: () => invoke<UpdateStatus>("cancel_update_download"),
  rollbackUpdate: () => invoke<UpdateStatus>("rollback_update"),
  getUpdatePreferences: () => invoke<UpdatePreferences>("get_update_preferences"),
  setUpdatePreferences: (prefs: UpdatePreferences) =>
    invoke<UpdateStatus>("set_update_preferences", { prefs }),
  onUpdateEvent: (handler: (status: UpdateStatus) => void): Promise<UnlistenFn> =>
    listen<UpdateStatus>("lxhub://update", (event) => handler(event.payload)),
  assetsStatus: () => invoke<CachedPackView[]>("assets_status"),
  assetsSync: (force: boolean) => invoke<AssetSyncResult>("assets_sync", { force }),
  assetsImport: (path: string) => invoke<AssetImportResult>("assets_import", { path }),
  restartApp: () => invoke<void>("restart_app"),
  notifyDesktop: (summary: string, body: string) =>
    invoke<void>("notify_desktop", { summary, body }),

  refreshDevices: () => invoke<void>("refresh_devices"),
  selectDevice: (path: string, deviceIndex?: number) =>
    invoke<void>("select_device", { path, deviceIndex: deviceIndex ?? null }),
  confirmWindowClose: () => invoke<void>("confirm_window_close"),
  onCloseRequested: (handler: () => void): Promise<UnlistenFn> =>
    listen("lxhub://close-requested", () => handler()),

  setDpi: (dpi: number) => invoke<void>("set_dpi", { dpi }),
  setActiveStage: (index: number) => invoke<void>("set_active_stage", { index }),
  editStageDpi: (stage: number, dpi: number) =>
    invoke<void>("edit_stage_dpi", { stage, dpi }),
  addDpiLevel: () => invoke<void>("add_dpi_level"),
  removeDpiLevel: (index: number) => invoke<void>("remove_dpi_level", { index }),
  resetDpiLevels: () => invoke<void>("reset_dpi_levels"),
  setRate: (hz: number) => invoke<void>("set_rate", { hz }),

  assignAction: (button: number, layer: number, token: string) =>
    invoke<void>("assign_action", { button, layer, token }),

  /** Binds a keyboard shortcut. `key` is a serde `Key` name or `{ raw: usage }`. */
  assignKeybind: (
    button: number,
    layer: number,
    key: KeyToken,
    modifiers: KeyModifiers,
  ) => invoke<void>("assign_keybind", { button, layer, key, modifiers }),

  activateProfile: (slot: number) => invoke<void>("activate_profile", { slot }),
  createProfile: (name: string) => invoke<void>("create_profile", { name }),
  deleteProfile: (slot: number) => invoke<void>("delete_profile", { slot }),
  copyProfile: (source: number, target: number) =>
    invoke<void>("copy_profile", { source, target }),
  exportProfile: (slot: number, path: string) =>
    invoke<void>("export_profile", { slot, path }),
  importProfile: (slot: number, path: string) =>
    invoke<void>("import_profile", { slot, path }),
  initProfile: (slot: number) => invoke<void>("init_profile", { slot }),
  restoreDefaultProfiles: () => invoke<void>("restore_default_profiles"),
  refreshProfiles: () => invoke<void>("refresh_profiles"),
  backupProfiles: (path: string) => invoke<void>("backup_profiles", { path }),
  restoreProfiles: (path: string) => invoke<void>("restore_profiles", { path }),

  applyLighting: (
    zone: number,
    kind: number,
    r: number,
    g: number,
    b: number,
    brightness: number,
    periodMs: number,
  ) => invoke<void>("apply_lighting", { zone, kind, r, g, b, brightness, periodMs }),

  /** Sets SmartShift mode (0 adaptive, 1 free-spin, 2 ratchet) and torque threshold (0..=50). */
  setSmartShift: (mode: number, threshold: number) =>
    invoke<void>("set_smart_shift", { mode, threshold }),

  /** Toggles high-resolution scrolling and/or inverted direction on the HiRes wheel. */
  setWheelMode: (hiRes: boolean, inverted: boolean) =>
    invoke<void>("set_wheel_mode", { hiRes, inverted }),

  /** Enables or disables the equalizer (disabling tears down the virtual sink). */
  setEqEnabled: (enabled: boolean) => invoke<void>("set_eq_enabled", { enabled }),

  /** Sets one equalizer band (0-based index, gain in dB). */
  setEqBand: (band: number, gainDb: number) =>
    invoke<void>("set_eq_band", { band, gainDb }),

  /** Configures equalizer preamp mode (auto headroom or manual gain in dB). */
  setEqPreamp: (preampDb: number, autoPreamp: boolean) =>
    invoke<void>("set_eq_preamp", { preampDb, autoPreamp }),

  /** Applies a built-in equalizer preset (flat, fps, bass, voice). */
  applyEqPreset: (name: string) => invoke<void>("apply_eq_preset", { name }),

  /** Saves the current curve as a custom equalizer profile (overwrites a same-named custom). */
  saveEqProfile: (name: string, bands: number[]) =>
    invoke<void>("save_eq_profile", { name, bands }),

  /** Renames and/or updates the bands of an existing custom equalizer profile. */
  updateEqProfile: (id: string, name: string, bands: number[]) =>
    invoke<void>("update_eq_profile", { id, name, bands }),

  /** Deletes a custom equalizer profile (built-in presets are rejected). */
  deleteEqProfile: (id: string) => invoke<void>("delete_eq_profile", { id }),

  /** Applies an equalizer profile (built-in or custom) by id. */
  applyEqProfile: (id: string) => invoke<void>("apply_eq_profile", { id }),

  /** Resets an equalizer profile (built-in: factory curve; custom: flat). */
  resetEqProfile: (id: string) => invoke<void>("reset_eq_profile", { id }),

  /** Removes all custom equalizer profiles and restores factory presets. */
  restoreDefaultEqProfiles: () => invoke<void>("restore_default_eq_profiles"),

  /** Sets the headset sidetone (mic monitoring) level, 0..=100. */
  setSidetone: (level: number) => invoke<void>("set_sidetone", { level }),

  /** Sets the microphone gain as a percentage, 0..=100. */
  setMicGain: (percent: number) => invoke<void>("set_mic_gain", { percent }),

  /** Mutes or unmutes the microphone. */
  setMicMute: (muted: boolean) => invoke<void>("set_mic_mute", { muted }),

  setOutputVolume: (percent: number) => invoke<void>("set_output_volume", { percent }),
  setOutputMute: (muted: boolean) => invoke<void>("set_output_mute", { muted }),
  setSurround: (enabled: boolean) => invoke<void>("set_surround", { enabled }),
  refreshAudioNodes: () => invoke<void>("refresh_audio_nodes"),
  selectAudioNode: (kind: "sink" | "source", nodeName: string) =>
    invoke<void>("select_audio_node", { kind, nodeName }),
  reloadEqGraph: () => invoke<void>("reload_eq_graph"),

  /** Sets the headset inactivity auto-sleep timer in minutes (0 = never). */
  setAutoSleep: (minutes: number) => invoke<void>("set_auto_sleep", { minutes }),

  /** Re-probes audio state (battery / mixer) for the active device. */
  refreshAudio: () => invoke<void>("refresh_audio"),

  /** Enables or disables keyboard Game Mode (blocks the Windows/Menu keys). */
  setGameMode: (enabled: boolean) => invoke<void>("set_game_mode", { enabled }),

  /** Presses or releases one G-key (0-based index) as a software hotkey. */
  setGKey: (key: number, pressed: boolean) =>
    invoke<void>("set_g_key", { key, pressed }),

  /** Presses or releases one M-key (0-based index) as a mode key. */
  setMKey: (key: number, pressed: boolean) =>
    invoke<void>("set_m_key", { key, pressed }),

  /** Sets one per-key RGB zone and commits the frame. */
  setPerKeyColor: (zone: number, r: number, g: number, b: number) =>
    invoke<void>("set_per_key_color", { zone, r, g, b }),

  /** Sets keyboard backlight brightness, 0..=100. */
  setKeyboardBrightness: (brightness: number) =>
    invoke<void>("set_keyboard_brightness", { brightness }),

  /** Switches the 0x1982 backlight between automatic (ambient light) and held manual mode. */
  setKeyboardBacklightMode: (automatic: boolean) =>
    invoke<void>("set_keyboard_backlight_mode", { automatic }),

  /** Toggles 0x1982 battery power saving for the backlight. */
  setKeyboardBacklightPowerSave: (enabled: boolean) =>
    invoke<void>("set_keyboard_backlight_power_save", { enabled }),

  /** Sets the 0x1982 backlight fade-out duration in seconds (multiple of 5). */
  setKeyboardBacklightDuration: (seconds: number) =>
    invoke<void>("set_keyboard_backlight_duration", { seconds }),

  /** Sets hardware brightness through HID++ 0x8040 BrightnessControl, 0..=100. */
  setBrightness: (percent: number) => invoke<void>("set_brightness", { percent }),

  refreshDiagnostics: () => invoke<void>("refresh_diagnostics"),

  getAutostart: () => invoke<AutostartView>("get_autostart"),
  setAutostart: (enabled: boolean) =>
    invoke<AutostartView>("set_autostart", { enabled }),

  getAutomationState: () => invoke<void>("get_automation_state"),
  setAutomationEnabled: (enabled: boolean) =>
    invoke<void>("set_automation_enabled", { enabled }),
  listRules: () => invoke<void>("list_rules"),
  saveRule: (rule: RuleDraft) => invoke<void>("save_rule", { rule }),
  deleteRule: (id: string) => invoke<void>("delete_rule", { id }),
  setLiveLightingMode: (mode: LiveLightingMode) =>
    invoke<void>("set_live_lighting_mode", { mode }),
  setGsiEnabled: (enabled: boolean) =>
    invoke<void>("set_gsi_enabled", { enabled }),

  listMacros: () => invoke<void>("list_macros"),
  saveMacro: (draft: MacroDraft) => invoke<void>("save_macro", { draft }),
  saveMacroAndAssign: (draft: MacroDraft, button: number, layer: number) =>
    invoke<void>("save_macro_and_assign", { draft, button, layer }),
  deleteMacro: (id: string) => invoke<void>("delete_macro", { id }),
  startMacroRecording: (options: RecordOptions) =>
    invoke<void>("start_macro_recording", { options }),
  stopMacroRecording: () => invoke<void>("stop_macro_recording"),
  stopAllMacros: () => invoke<void>("stop_all_macros"),
  playMacro: (id: string) => invoke<void>("play_macro", { id }),
  unbindMacro: (button: number, layer: number) =>
    invoke<void>("unbind_macro", { button, layer }),
  setButtonSpyEnabled: (enabled: boolean) =>
    invoke<void>("set_button_spy_enabled", { enabled }),

  onEvent: (handler: (event: UiEvent) => void): Promise<UnlistenFn> =>
    listen<UiEvent>("lxhub://event", (event) => handler(event.payload)),
};
