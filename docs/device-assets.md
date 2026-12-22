# Device visual assets — schema, verification and audit

LX-Hub renders every device through one data-driven visual system. No model has
hand-written UI code, and **no artwork is invented**: the app shows a real,
licensed photograph with masks drawn over the physical light guides, or an
explicit “visual asset pending” placeholder. Previous generated outline SVGs
(`public/mice/*.svg`) were removed and validation fails if they reappear.

## Asset pack model

All metadata lives in the device descriptor (`devices/**.toml`):

| Field | Meaning |
|---|---|
| `[[buttons]]` | Physical button inventory (`button`, `label`, `side`) for every mouse — independent of whether a photo exists. |
| `[visual].status` | `verified`, `partial` or `needs_asset`. Only `verified` counts as complete. |
| `[visual].photo_url` | Bundled path `/devices/<id>/photo.webp` (or `.png`). Remote URLs are rejected. |
| `[visual].photo_width/height`, `view` | Real pixel dimensions (checked against the file) and honest camera view label (`top`, `near_top`, `three_quarter`, `front`, ...). |
| `[visual.credit]` | `source`, `author`, `license`, `license_url`, `source_url`, `retrieved`, `modifications`. License must be in the redistribution allowlist. |
| `[[visual.zones]]` | One entry per mapped RGB zone: `zone` (0-based HID++ index), `name`, `mask` (bundled `/devices/<id>/zone-<n>.svg`), `kind` (`rgb` / `indicator`). Verified packs must map every zone in `rgb_zones`; partial packs may map a subset. |
| `[[visual.spots]]` | Button hotspots as percentages of the photo (`x`, `y`, optional `polygon` containing the anchor, optional `badge`). Required for every physical button of a mouse with a photo. |
| `zones_source`, `buttons_source` | How the lighting layout and button positions were verified; mandatory for `verified`. |
| `reason` | What is missing (`needs_asset`) or still unverified (`partial`). |

### Allowed photograph licenses

`CC0-1.0`, `PUBLIC-DOMAIN`, `CC-BY-2.0/2.5/3.0/4.0`, `CC-BY-SA-2.0/2.5/3.0/4.0`.
`ND` and `NC` variants and unlicensed manufacturer marketing renders are rejected.
The exact author, source URL and edits are recorded in each descriptor and this
file. Masks are original SVG alpha shapes (`viewBox="0 0 100 100"`, opaque white)
placed 100 % × 100 % over the photo, so they scale with the window without drift.

### Rendering

`DeviceVisual.tsx` layers the photo and CSS-masked zone overlays (`mask-image`),
paints each zone from its own `(colour, brightness, effect, period)` setting
through `lighting.ts` (`off`, `static`, `breathing`, `cycle`, `wave`) in one
throttled 30 fps `requestAnimationFrame` loop, hit-tests clicks against
downsampled mask alpha, and outlines the selected zone from its mask bounding
box. Because everything is normalized to the photo box, resizing never changes
geometry. `MouseSvg.tsx` uses the same percent-normalized hotspots over the
photo for button assignment pages. Devices without a usable photo show
`VisualPlaceholder` instead of a stand-in drawing.

### Validation (CI)

```bash
cargo test -p lxhub-devices      # descriptor + asset-pack validation
cargo test -p lxhub-gui          # view projection, unique assets, no orphans
npm --prefix crates/lxhub-gui/frontend test   # lighting effect math
python3 scripts/audit-visuals.py # coverage report (same rules, human readable)
```

Checks include: every descriptor has `[visual]`; `needs_asset` has a reason and
no media; photo exists, is PNG/WebP and its real pixel size matches the
descriptor; license/author/source are present and allowlisted; mask files exist,
are self-contained valid masks and are indexed within `rgb_zones`; `verified`
requires full zone coverage and cited sources; mouse hotspots cover every
physical button and stay inside the photo; no unreferenced asset files and no
legacy `public/mice` schematics.

## Current audit (32 devices: 19 mice, 7 keyboards, 6 audio)

- Devices with a bundled real photo: **1**
- Verified asset packs: **0**, partial: **1**, needing a licensed asset: **31**
- Devices exposing RGB zones: **18** (44 zones declared); masks bundled: **0**

| Device | Category | Status | RGB zones | Photo license | View | Reason / notes |
|---|---|---|---:|---|---|---|
| `blue-yeti` | microphone | needs_asset | 0 | — | — | No redistribution-licensed real photograph and verified RGB zone masks are available for this model yet. |
| `g-pro-x-2` | headset | needs_asset | 0 | — | — | No redistribution-licensed real photograph and verified RGB zone masks are available for this model yet. |
| `g-pro-x-headset` | headset | needs_asset | 0 | — | — | No redistribution-licensed real photograph and verified RGB zone masks are available for this model yet. |
| `g535-lightspeed` | headset | needs_asset | 0 | — | — | No redistribution-licensed real photograph and verified RGB zone masks are available for this model yet. |
| `g733-lightspeed` | headset | needs_asset | 2 | — | — | No redistribution-licensed real photograph and verified RGB zone masks are available for this model yet. |
| `g935-wireless` | headset | needs_asset | 2 | — | — | No redistribution-licensed real photograph and verified RGB zone masks are available for this model yet. |
| `g-pro-wireless` | mouse | needs_asset | 2 | — | — | No redistribution-licensed real photograph and verified RGB zone masks are available for this model yet. |
| `g-pro-x-superlight-2` | mouse | needs_asset | 0 | — | — | No redistribution-licensed real photograph and verified RGB zone masks are available for this model yet. |
| `g-pro-x-superlight` | mouse | needs_asset | 0 | — | — | No redistribution-licensed real photograph and verified RGB zone masks are available for this model yet. |
| `g203-lightsync` | mouse | needs_asset | 3 | — | — | No redistribution-licensed real photograph and verified RGB zone masks are available for this model yet. |
| `g305-lightspeed` | mouse | needs_asset | 0 | — | — | No redistribution-licensed real photograph and verified RGB zone masks are available for this model yet. |
| `g403-hero` | mouse | needs_asset | 2 | — | — | No redistribution-licensed real photograph and verified RGB zone masks are available for this model yet. |
| `g502-hero` | mouse | needs_asset | 2 | — | — | No redistribution-licensed real photograph and verified RGB zone masks are available for this model yet. |
| `g502-lightspeed` | mouse | needs_asset | 2 | — | — | No redistribution-licensed real photograph and verified RGB zone masks are available for this model yet. |
| `g502-proteus-spectrum` | mouse | needs_asset | 2 | — | — | No redistribution-licensed real photograph and verified RGB zone masks are available for this model yet. |
| `g502x-lightspeed` | mouse | needs_asset | 0 | — | — | No redistribution-licensed real photograph and verified RGB zone masks are available for this model yet. |
| `g502x-plus` | mouse | needs_asset | 8 | — | — | No redistribution-licensed real photograph and verified RGB zone masks are available for this model yet. |
| `g502x` | mouse | needs_asset | 0 | — | — | No redistribution-licensed real photograph and verified RGB zone masks are available for this model yet. |
| `g604-lightspeed` | mouse | needs_asset | 0 | — | — | No redistribution-licensed real photograph and verified RGB zone masks are available for this model yet. |
| `g703-lightspeed` | mouse | needs_asset | 2 | — | — | No redistribution-licensed real photograph and verified RGB zone masks are available for this model yet. |
| `g903-hero` | mouse | needs_asset | 2 | — | — | No redistribution-licensed real photograph and verified RGB zone masks are available for this model yet. |
| `g-pro-keyboard` | keyboard | needs_asset | 2 | — | — | No redistribution-licensed real photograph and verified RGB zone masks are available for this model yet. |
| `g213` | keyboard | needs_asset | 5 | — | — | No redistribution-licensed real photograph and verified RGB zone masks are available for this model yet. |
| `g512` | keyboard | needs_asset | 1 | — | — | No redistribution-licensed real photograph and verified RGB zone masks are available for this model yet. |
| `g513` | keyboard | needs_asset | 1 | — | — | No redistribution-licensed real photograph and verified RGB zone masks are available for this model yet. |
| `g815` | keyboard | needs_asset | 2 | — | — | No redistribution-licensed real photograph and verified RGB zone masks are available for this model yet. |
| `g915-lightspeed` | keyboard | needs_asset | 2 | — | — | No redistribution-licensed real photograph and verified RGB zone masks are available for this model yet. |
| `g915-tkl` | keyboard | needs_asset | 2 | — | — | No redistribution-licensed real photograph and verified RGB zone masks are available for this model yet. |
| `mx-anywhere-3s` | mouse | needs_asset | 0 | — | — | No redistribution-licensed real photograph and verified RGB zone masks are available for this model yet. |
| `mx-master-3` | mouse | needs_asset | 0 | — | — | No redistribution-licensed real photograph and verified RGB zone masks are available for this model yet. |
| `mx-master-3s` | mouse | partial | 0 | CC-BY-4.0 | near_top | Photo is a near top view (slight perspective) and side thumb controls are partly hidden by the thumb wing; verify hotspots on hardware. |
| `mx-vertical` | mouse | needs_asset | 0 | — | — | No redistribution-licensed real photograph and verified RGB zone masks are available for this model yet. |

## Lighting/button truth fixes from the hardware audit

Corrected `rgb_zones` (authoritative sources: Logitech setup guides/spec sheets,
OpenRGB, libratbag, Solaar, G-Lite HID++ dumps):

- `g203-lightsync`: 1 → **3** (three-zone rear/base light band + lit logo; G203 LIGHTSYNC guide, IGN/rtings). Prodigy was the 1-zone predecessor.
- `g305-lightspeed`: 1 → **0** (no RGB; single status LED; Logitech spec, libratbag).
- `g-pro-wireless`: 1 → **2** (HID++ 0x8070: PRIMARY 3-LED strip + LOGO; Logitech spec lists only the decorative logo).
- `g512`, `g513`: 2 → **1** (single 0x8070 cluster + per-key 0x8080; the “2” was not a lighting zone).
- `g733-lightspeed`, `g935-wireless`: 0 → **2** (two RGB zones; descriptors omitted `rgb_zones`).
- Button label order fixed where Logitech numbers them differently: G203, G305, G PRO X SUPERLIGHT, SUPERLIGHT 2 (4 = Forward, 5 = Back); G203/G305/GPW button 6 = DPI Cycle.

Lighting layouts confirmed:

- **G502 X PLUS**: 8 addressable RGB zones, all in the continuous curved rear/side light strip; front DPI LED is a monochrome functional LED; palm G logo is printed/unlit. Reference photos confirm the strip path and the non-RGB status LED.
- **G502 HERO / LIGHTSPEED / Proteus Spectrum**: 2 RGB zones — three-LED DPI indicator strip on the left flank (RGB-addressable) + palm G logo.
- **G403/G703**: scroll-wheel ring RGB + palm G logo. **G903**: three DPI LEDs + G logo. **G203**: 3-zone light band + logo. **GPW**: primary 3-LED strip + logo. Non-RGB: G305, G502 X/LIGHTSPEED, G604, GPX, GPX 2, all MX (0 RGB; status LED only).
- Keyboards: G213 = 5 zones (membrane, non-HID++); G815/G915/G915 TKL/G PRO class = 2 logical zones (lit logo + keys, per-key RGB); G512/G513 = 1 zone + per-key. Audio: G733 and G935 carry 2 RGB zones; other headsets/mics none.

## Missing-material list (marked `needs_asset`)

A licensed-photo census of Wikimedia Commons, Openverse/Flickr CC and Pexels
(2026-12-22) found:

- 19/32 devices have at least one license-verified real photo (17 exact + 2 visually identical sibling: `g502-proteus-spectrum` via G502 Proteus Core, `mx-anywhere-3s` via MX Anywhere 3). Most are angled/desk/boxed shots that do not meet the top-down, clean-studio requirement, so they are **not** shipped as verified assets.
- Only `mx-master-3s` (CC BY 4.0, Hayden Schiff, Wikimedia Commons) has a clean top/near-top studio set; it is bundled as `partial` (side thumb hotspots inferred).
- 13/32 have **no** license-verified photo at all: `g203-lightsync`, `g502-lightspeed`, `g502x-lightspeed`, `g502x`, `g213`, `g512`, `g513`, `g815`, `g915-lightspeed`, `g915-tkl`, `g-pro-x-2`, `g535-lightspeed`, `g935-wireless`.
- The owner-supplied G502 HERO / G502 X PLUS reference renders attached to the task are Logitech marketing images with no redistribution license; they were used only to confirm physical lighting geometry (logo + 3-LED left strip; rear 8-zone strip, non-RGB front DPI LED, unlit logo) and are not bundled. They can be added immediately if the project owner confirms a distribution license for them.

All remaining models need: a redistribution-licensed clean top/front real photo
(transparent background), verified zone masks aligned to the physical diffusers,
and hotspot calibration — then set `status = "partial"`/`"verified"` with the
required credit and sources.

## Adding a new device

1. Add `[[buttons]]` and `[visual]` to the descriptor (use `needs_asset` with a `reason` if no licensed photo yet).
2. Put `photo.webp`/`photo.png` and `zone-<n>.svg` masks under `crates/lxhub-gui/frontend/public/devices/<id>/`.
3. Record `[visual.credit]` and, for verified packs, `zones_source`/`buttons_source`.
4. Run the validation commands above and check the device in demo mode (`LXHUB_DEMO_DEVICE=<id>`), including window resizing and animated effects.
