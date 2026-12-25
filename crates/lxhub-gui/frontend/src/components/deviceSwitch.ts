import type { DeviceView } from "../types";

/** Fallback icon family for a device category. */
export type DeviceThumbKind = "mouse" | "headset" | "microphone" | "keyboard" | "device";

/** Maps the wire category onto the icon family used when no photo exists. */
export function deviceThumbKind(category: string | null | undefined): DeviceThumbKind {
  switch ((category ?? "").trim().toLowerCase()) {
    case "mouse":
      return "mouse";
    case "headset":
      return "headset";
    case "microphone":
      return "microphone";
    case "keyboard":
      return "keyboard";
    default:
      return "device";
  }
}

/** Switcher label: friendly name without the vendor prefix, else the id/path. */
export function deviceSwitchName(entry: Pick<DeviceView, "name" | "short" | "path">): string {
  const raw = [entry.name, entry.short, entry.path]
    .map((value) => (value ?? "").trim())
    .find((value) => value.length > 0) ?? "";
  const stripped = raw.replace(/^logitech\s+/i, "").trim();
  return stripped || raw;
}

/** Thumbnail URL, or null when the model has no product photo yet. */
export function deviceThumbnailUrl(entry: Pick<DeviceView, "photoUrl">): string | null {
  const url = (entry.photoUrl ?? "").trim();
  return url.length > 0 ? url : null;
}
