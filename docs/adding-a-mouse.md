# Adding a new mouse

LX-Hub supports Logitech HID++ mice through **declarative descriptors**. Every model is described by a single file in `devices/<model>.toml`, loaded by the `lxhub-devices` crate. Adding a mouse needs **no changes to `lxhub-hidpp`, `lxhub-cli` or `lxhub-gui`** — just a new TOML file.

## 1. Create the descriptor

Copy an existing descriptor as a starting point:

```bash
cp devices/g502x-plus.toml devices/my-mouse.toml
```

The file name is just a convenience; the identity is the `id` field inside the file.

## 2. Fill in the required fields

```toml
id = "my-mouse"                      # unique slug (kebab-case)
name = "Logitech My Mouse"          # human-readable product name
vendor_id = 0x046d                  # Logitech = 0x046d
usb_pids = [0xc123]                 # wired USB product IDs

button_count = 11                   # assignable physical buttons
onboard_profiles = 5                # onboard profile slots

dpi = { min = 100, max = 25600, step = 50 }
polling_rates = [125, 250, 500, 1000]  # 2000 requires extended report rate support (0x8061)
```

### Optional fields

```toml
wireless_pids = [0x4099]            # direct wireless / Bluetooth product IDs
receiver_pids = [0xc547, 0xc53a]    # LIGHTSPEED / Bolt receiver product IDs
has_gshift = true                   # exposes a G-Shift layer
rgb_zones = 8                       # 0 = no lighting (Lighting tab is hidden)
has_battery = true                  # true for rechargeable/battery-powered mice
profile_format = 4                  # onboard layout: 2, 3 or 4
sector_size = 255                   # onboard flash sector size in bytes
max_macros = 0                      # onboard macro slots (0 = none)
```

## 3. Field reference

| Field | Type | Required | Notes |
|---|---|---|---|
| `id` | string | yes | Unique, kebab-case. Duplicate ids are rejected. |
| `name` | string | yes | Display name shown in the UI. |
| `vendor_id` | integer | yes | `0x046d` for Logitech. Must be non-zero. |
| `usb_pids` | array | one of the PID lists | Wired USB product IDs. Must not duplicate another model's USB PIDs. |
| `wireless_pids` | array | optional | Direct wireless product IDs. Must not duplicate another model's wireless PIDs. |
| `receiver_pids` | array | optional | Receiver PIDs. **Shared** across models (allowed to repeat). |
| `button_count` | integer | yes | Assignable buttons, `> 0`. |
| `onboard_profiles` | integer | yes | Profile slots, `> 0`. |
| `has_gshift` | bool | optional | Enables the G-Shift layer. |
| `dpi` | table | yes | `{ min, max, step }`; `max >= min`, `step > 0`. |
| `polling_rates` | array | yes | Non-empty; each must be one of 125/250/500/1000, plus 2000 for devices with extended report rate (`0x8061`). |
| `rgb_zones` | integer | optional | `0` hides all lighting controls. |
| `has_battery` | bool | optional | `false` hides battery indicators. |
| `profile_format` | integer | optional | Onboard profile format (default `4`). |
| `sector_size` | integer | optional | Onboard sector size (default `255`). |
| `max_macros` | integer | optional | Onboard macro slots (default `0`). |
| `[visual]` | table | optional | Photo URL + button hotspots (see below). |

At least one of `usb_pids`, `wireless_pids` or `receiver_pids` must be non-empty, and no PID may be `0`.

## 4. Optional visual metadata

`[visual]` drives the mouse stage in the GUI. Use a bundled offline schematic at `/mice/<id>.svg` under `crates/lxhub-gui/frontend/public/mice/` (all 19 mouse models ship this way); Vite copies `public/` into `dist/mice/` at build time. A remote product photo is still accepted via `visual.photo_url` (https) for local experiments, but bundled schematics are preferred because the app stays fully offline. If `visual` is omitted or an image fails to load, LX-Hub falls back to a bundled generic vector illustration and generic hotspot layout.

Each schematic should declare one SVG layer per lighting zone, matching `rgb_zones` in the descriptor:

```xml
<g class="rgb-zone" data-zone="0" data-zone-label="Logo">
  <g class="rgb-glow" fill="currentColor" opacity="0">…glow shapes…</g>
  <g class="rgb-core" fill="currentColor">…light shapes…</g>
</g>
```

Models with `rgb_zones = 0` (no physical lighting) must not declare any `.rgb-zone` layer. The GUI recolours the selected layer with `currentColor` in the Lighting page, so the layer count is always visible and testable.

```toml
[visual]
photo_url = "/mice/my-mouse.svg"    # local bundle preferred; CDN URL also allowed

[[visual.spots]]
button = 1
label = "G1"
x = 37.9          # 0..100 % from the left edge of the photo
y = 29.7          # 0..100 % from the top edge of the photo
side = "left"     # callout badge side: "left" or "right"
polygon = [[28.1, 8.8], [47.4, 5.2], [49.9, 5.4], [49.9, 50.3]]
badge = [37.9, 29.7]
```

Each spot needs a unique `button`, non-empty `label`, `x`/`y` within `0..100` and `side` of `left` or `right`. If you provide `polygon`, it must contain at least 3 `[x, y]` vertices within `0..100`.

To adjust spots interactively, use the development-only calibration overlay: run the frontend dev server (for example `npm --prefix crates/lxhub-gui/frontend run dev` with a debug Tauri build), open the mouse stage with `?calibrate=1` or press `Ctrl+Shift+E`, and save the resulting coordinates. The overlay is gated by `import.meta.env.DEV` and its commands by `#[cfg(debug_assertions)]`, so it is not available in production builds.

## 5. Find the product IDs

Run the CLI while the mouse is plugged in (or paired through its receiver):

```bash
lxhub devices
```

Each line shows `vid:pid` for every hidraw node. The `HID++` marker tells you which node speaks HID++ — use that node's PID in the descriptor. On Linux you can also inspect sysfs:

```bash
ls /sys/class/hidraw/hidraw*/device/uevent
grep -H PRODUCT /sys/class/hidraw/hidraw*/device/uevent
```

For LIGHTSPEED/Bolt receivers, list the receiver's `idProduct` under `receiver_pids` and the mouse's wireless PID under `wireless_pids`.

## 6. Validate and test

```bash
# Rebuild the registry tests — this loads and validates every devices/**/*.toml
cargo test -p lxhub-devices

# Verify the mouse is discovered and matched
lxhub devices
lxhub diagnose
```

If a descriptor is malformed, `cargo test -p lxhub-devices` prints the exact validation error (missing PIDs, bad DPI range, unsupported polling rate, duplicate id/PID, invalid visual spot, etc.).

## 7. Update the udev rule

The packaged `udev/70-lx-hub.rules` is generated strictly from the descriptors under `devices/`, `devices/audio/` and `devices/keyboards/`. After adding a mouse, regenerate it so the new PID is covered:

```bash
cargo run -p lxhub-daemon --example gen_udev
```

## 8. Submit a pull request

Attach the new `devices/<model>.toml`, confirm `cargo test --workspace` passes, and include the `lxhub diagnose` output (privacy-safe) so we can verify the feature set. You can also open an issue with the **Add a device model** template.
