import type { SnapshotView, Tab } from "./types";

/** Returns the device category, defaulting to a mouse when no device is open. */
export function categoryOf(device: SnapshotView | null): string {
  return device?.category || "mouse";
}

/** Whether the active category is a headset or microphone. */
export function isAudioCategory(device: SnapshotView | null): boolean {
  const category = categoryOf(device);
  return category === "headset" || category === "microphone";
}

/** Whether the active category is a mouse. */
export function isMouseCategory(device: SnapshotView | null): boolean {
  return categoryOf(device) === "mouse";
}

/** Whether the active category is a keyboard. */
export function isKeyboardCategory(device: SnapshotView | null): boolean {
  return categoryOf(device) === "keyboard";
}

/** Whether the active device exposes controllable RGB lighting zones. */
export function supportsLighting(device: SnapshotView | null): boolean {
  return Boolean(device?.connected && device.hasRgb && device.rgbZones > 0);
}

/** Ordered list of pages the active device actually supports. */
export function visibleTabs(device: SnapshotView | null): Tab[] {
  const category = categoryOf(device);
  const tabs: Tab[] = [];

  if (category === "mouse") {
    tabs.push("sensitivity", "assignments", "macros");
    if (!device?.connected || device.hasOnboardProfiles) {
      tabs.push("profiles");
    }
    if (supportsLighting(device)) {
      tabs.push("lighting");
    }
  } else if (category === "headset" || category === "microphone") {
    const audio = device?.audio;
    if (audio?.hasEq) tabs.push("equalizer");
    if (audio?.hasSidetone || audio?.hasMicGain || audio?.hasMicMute) {
      tabs.push("microphone");
    }
  } else if (category === "keyboard") {
    if (supportsLighting(device)) {
      tabs.push("lighting");
    }
    if (device?.keyboard.hasGameMode) {
      tabs.push("gameMode");
    }
    if ((device?.keyboard.gKeyCount ?? 0) > 0) {
      tabs.push("gkeys");
    }
  }

  tabs.push("automation", "diagnostics", "settings", "about");
  return tabs;
}

/** Default landing page for a device category. */
export function defaultTab(device: SnapshotView | null): Tab {
  const category = categoryOf(device);
  if (category === "headset" || category === "microphone") {
    const audio = device?.audio;
    if (audio?.hasEq) return "equalizer";
    if (audio?.hasSidetone || audio?.hasMicGain || audio?.hasMicMute) {
      return "microphone";
    }
    return "settings";
  }
  if (category === "mouse") return "sensitivity";
  if (category === "keyboard") {
    if (supportsLighting(device)) return "lighting";
    if (device?.keyboard.hasGameMode) return "gameMode";
    if ((device?.keyboard.gKeyCount ?? 0) > 0) return "gkeys";
    return "settings";
  }
  return "settings";
}

/** Human-readable category label for pills and headers. */
export function categoryLabel(device: SnapshotView | null) {
  switch (categoryOf(device)) {
    case "mouse":
      return "Mouse";
    case "headset":
      return "Headset";
    case "microphone":
      return "Microphone";
    case "keyboard":
      return "Keyboard";
    default:
      return "Device";
  }
}
