# Adding a new mouse

LX-Hub-Next supports Logitech HID++ mice through **declarative descriptors**. Every model is described by a single file in `devices/<model>.toml`, loaded by the `lxhub-devices` crate. Adding a mouse needs **no changes to `lxhub-hidpp`, `lxhub-cli` or `lxhub-gui`** — just a new TOML file.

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
| `[[buttons]]` | array of tables | mice | Physical button inventory: `button`, `label`, `side`. |
| `[visual]` | table | required | Visual asset pack: licensed photo, RGB masks, hotspots and verification status (see below). |

At least one of `usb_pids`, `wireless_pids` or `receiver_pids` must be non-empty, and no PID may be `0`.

## 4. Visual asset packs (real device renders, masks + hotspots)

LX-Hub-Next never invents device artwork or guesses where lights sit. Static bundled packs live in `[visual]`; at runtime the universal asset manager (`crates/lxhub-gui/src/assets.rs`) can additionally load real G HUB device renders and button metadata for the exact model (matched by USB/wireless PID or verified variant alias) from the user's local cache — fetched from the OpenLogi asset mirror or imported from a local G HUB installation — and merges them with the original zone masks declared in `crates/lxhub-gui/assets/lighting-layouts.json`. Cached G HUB assets are never committed or redistributed; see [`device-assets.md`](device-assets.md) for sync/import, cache layout, mask coverage, audit and blockers. Both paths feed one generic renderer (no per-model UI code).

**Status values**

- `needs_asset` — no redistribution-licensed photograph and/or verified zone masks are available yet. Must carry a `reason`; the UI shows an explicit placeholder. Do not keep fake outlines, generated art or guessed hotspots for such devices.
- `partial` — a licensed real photo is bundled and aligned, but some hotspots/masks still need hardware verification (explain what in `reason`).
- `verified` — photo, RGB masks, hotspots and cited sources (`zones_source`, `buttons_source`) have been checked against the real device and in the running app. Only `verified` counts as complete in the audit.

```toml
[[buttons]]
button = 1
label = "Left Click"
side = "left"

[visual]
status = "partial"
photo_url = "/devices/mx-master-3s/photo.webp"   # local, bundled, never remote
photo_width = 844
photo_height = 1100
view = "top"                                    # top | near_top | three_quarter | ...
zones_source = "…how the lighting layout was verified…"
buttons_source = "…how the button positions were verified…"
reason = "…what still needs verification…"     # optional for partial/verified

[visual.credit]
source = "Wikimedia Commons"
author = "Photographer Name"
license = "CC-BY-SA-4.0"                        # allowlisted license only
license_url = "https://creativecommons.org/licenses/by-sa/4.0/"
source_url = "https://commons.wikimedia.org/wiki/File:…"
retrieved = "2026-12-22"
modifications = "Cropped, background removed, resized"

[[visual.spots]]                               # one per physical button (mice)
button = 1
label = "Left Click"
side = "left"
x = 29.0            # 0..100 % from the left edge of the photo
y = 38.0            # 0..100 % from the top edge of the photo
polygon = [[15, 12], [47, 9], [47, 62], [40, 64], [20, 60], [14, 45]]
badge = [29.0, 38.0]
```

**Photos** live in `crates/lxhub-gui/frontend/public/devices/<id>/photo.webp` (or `.png`) with a transparent background and exact declared `photo_width`/`photo_height`. They must be the exact model, straight top view for mice/keyboards (no perspective or rotation), with a redistributable license from the allowlist (`CC0-1.0`, `PUBLIC-DOMAIN`, `CC-BY-*`, `CC-BY-SA-*`; no ND/NC). Record the source page, author, license and every edit in `[visual.credit]`.

**RGB masks** (`rgb_zones` files, HID++ zone order): `/devices/<id>/zone-<n>.svg`, a self-contained `viewBox="0 0 100 100"` SVG whose opaque white shapes trace exactly the lit diffuser area on the photo. No gradients/scripts/external references. Masks are positioned 100 % × 100 % over the photo, so they scale with the window and stay aligned at any size. Keyboard per-key lighting uses one mask per declared zone (or per-key masks where supported). A `verified` device with RGB must have `zones.len() == rgb_zones` and cite `zones_source`.

**Hotspots** are percentages of the photo box; `polygon` optionally traces the physical button face and must contain the `(x, y)` anchor. Keyboard/audio devices currently declare no spots.

**Tests** (run automatically in CI):

```bash
cargo test -p lxhub-devices        # descriptor + asset pack validation (files, dimensions, masks, credits, spots)
cargo test -p lxhub-gui            # view projection + no-orphan assets + demo defaults
```

Old generated outline schematics under `public/mice/` are intentionally gone; the validation test fails if fabricated assets or unreferenced files reappear.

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
