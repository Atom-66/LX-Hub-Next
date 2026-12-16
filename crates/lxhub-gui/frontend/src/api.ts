import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

import type { BootstrapView, UiEvent } from "./types";

/**
 * Typed wrappers around the Rust `#[tauri::command]` handlers.
 *
 * Command arguments are camelCase in JS (Tauri's default), e.g. `period_ms` is
 * passed as `periodMs`.
 */
export const api = {
  bootstrap: () => invoke<BootstrapView>("get_bootstrap"),

  refreshDevices: () => invoke<void>("refresh_devices"),
  selectDevice: (path: string) => invoke<void>("select_device", { path }),

  setDpi: (dpi: number) => invoke<void>("set_dpi", { dpi }),
  setActiveStage: (index: number) => invoke<void>("set_active_stage", { index }),
  editStageDpi: (stage: number, dpi: number) =>
    invoke<void>("edit_stage_dpi", { stage, dpi }),
  setRate: (hz: number) => invoke<void>("set_rate", { hz }),

  assignAction: (button: number, token: string) =>
    invoke<void>("assign_action", { button, token }),

  activateProfile: (slot: number) => invoke<void>("activate_profile", { slot }),
  refreshProfiles: () => invoke<void>("refresh_profiles"),
  backupProfiles: (path: string) => invoke<void>("backup_profiles", { path }),
  restoreProfiles: (path: string) => invoke<void>("restore_profiles", { path }),

  applyLighting: (
    zone: number,
    kind: number,
    r: number,
    g: number,
    b: number,
    periodMs: number,
  ) => invoke<void>("apply_lighting", { zone, kind, r, g, b, periodMs }),

  refreshDiagnostics: () => invoke<void>("refresh_diagnostics"),

  onEvent: (handler: (event: UiEvent) => void): Promise<UnlistenFn> =>
    listen<UiEvent>("lxhub://event", (event) => handler(event.payload)),
};
