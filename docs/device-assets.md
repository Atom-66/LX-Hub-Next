# Device visual assets — asset manager, masks, verification and audit

LX-Hub-Next renders every supported device through one data-driven visual
pipeline: a real Logitech G HUB device render plus original RGB zone masks and
button hotspots. No model has hand-written UI code, and no artwork is invented.

## 1. Architecture

### Descriptor metadata (`devices/**.toml`)

| Field | Meaning |
|---|---|
| `[[buttons]]` | Physical button inventory (`button`, `label`, `side`) for every mouse, independent of whether a photo exists. Button numbers follow Logitech G-numbers (`gN`). |
| `[visual]` | Optional **bundled** pack: `status` (`needs_asset`, `partial`, `verified`), `photo_url` (`/devices/<id>/photo.webp|png`), dimensions, `view`, `[visual.credit]` (author, source, redistribution allowlist CC0/PD/CC-BY/CC-BY-SA), `[[visual.zones]]` (per-zone masks), `[[visual.spots]]`, optional side render, `zones_source`, `buttons_source`, `reason`. |
| `rgb_zones` | HID++-addressable RGB zone count. |

Static bundled packs are strictly validated by `cargo test -p lxhub-devices`
(file existence, PNG/WebP dimensions, credit/license allowlist, mask coverage,
hotspot coordinates, no legacy schematics under `public/mice`).

### Runtime asset manager (`crates/lxhub-gui/src/assets.rs`)

At runtime, `effective_visual(descriptor)` resolves a visual in this order:

1. **User-cached G HUB asset pack** in `$XDG_DATA_HOME/lxhub/assets/<descriptor-id>/`
   (override with `LXHUB_ASSET_CACHE`): `front.<png|webp|jpg>`, optional
   `side.*`, `metadata.json`, `provenance.json`.
2. **Bundled descriptor pack** (`[visual]` with `photo_url`, e.g. the CC BY 4.0
   MX Master 3S photo).
3. `needs_asset` only when neither exists; the UI shows an explicit placeholder.

Runtime visuals are merged into `SnapshotView.visual` / `spots` so every page
(`AssignmentsPage`, `MacrosPage`, `LightingPage`, `KeyboardLighting`,
`DeviceVisual`, `MouseSvg`) consumes them without per-model code.

Auto-load and marker coverage:

- The GUI worker requests a full device replay after its event listener is
  registered (`RefreshDevices`), so startup discovery/snapshot/profile events
  are never lost to a WebView boot race. Periodic discovery retries an
  accessible but not-yet-ready device with 2→30 s backoff and no toast spam;
  disconnects and reconnects re-sync the view and automation state.
- When a resolved model has no usable runtime pack, the worker starts one
  background `assets::sync` for that model (`--if-missing` semantics, cached
  index friendly), then recomputes `visual`, `photo_url`, `spots`, `button_defs`
  and emits an updated snapshot. User settings and device RAM profiles are
  never written during discovery or asset sync.
- G HUB button assignments map `gN` slots directly to physical G-numbers and
  map named MX control slots (`slotName`/`c82` middle, `c196` mode shift,
  `c86` forward, `c83` back, `c195` gesture, `c253` DPI) by matching the
  descriptor's declared physical labels (never guessed geometry/depends on
  glyph aliases). G604 `scroll1`/`scroll2` map to buttons 15/14.
- Physical button labels come from descriptor `[[buttons]]` and override any
  generic metadata label; raw HID key bindings are rendered as human names
  (`Keypad +`, `Keypad -`, …) instead of `Raw(87)`/`Raw(86)`.

Physical verification record: `lxhub-gui --diagnose-device` gives a read-only
hardware probe (model IDs, DPI, polling rate, profiles, physical button →
action list, visual/hotspot status) for attaching to bug reports. Demo/Xvfb
runs and unit tests are simulated and do not replace a physical G502 X check;
the blocked hardware verification card tracks that remaining gate.

**Matching:** descriptor `usb_pids` / `wireless_pids` are compared with the
G HUB index `modelIds` (hex, leading zeros ignored), supplemented by normalized
depot/display-name matching and verified variant aliases:

- `g502-proteus-spectrum` → depot `g502_core`, manifest model `g502_spectrum`
  (`front_spectrum.png`, `side_spectrum.png`, `spectrum_metadata.json`)
- `g-pro-x-headset` → depot `pro_headset`, manifest model
  `pro_71_gaming_headset` (device `front.png`)

**Sync (`--assets-sync`, Settings → Device visuals → Refresh asset packs):**
downloads `index.json` from `https://assets.openlogi.org` (override
`LXHUB_ASSET_INDEX_URL`), verifies each entry's file byte size and SHA-256 from
the index, resolves `device_image`/`device_side`/`image_metadata` through the
depot manifest, validates PNG/WebP/JPEG headers and dimensions (≤ 8192 px),
stores `provenance.json` with source URL, depot, matched modelIds, file hashes
and the notice that cached Logitech assets are NOT part of LX-Hub-Next and remain
subject to Logitech's terms. Packs install atomically (staging dir + rename).
The cached `index.json` is used as an offline fallback; already cached packs
are served without network (`--if-missing`).

**Import (`--assets-import <path>`):** scans a local G HUB extraction
(`manifest.json` + `metadata.json` + PNG files) or an unencrypted G HUB
`.depot` (magic `0x20170110`, header + sequential length-prefixed files with
SHA checks) and installs matching models into the same cache. Encrypted G HUB
capsules (`0x20210506`) need Logitech's capsule key exchange via G HUB; they
are reported precisely and can be supplied via the online refresh or an
extracted folder instead.

**Serving & offline use:** `lxasset://localhost/<model>/front.png?v=…` is a
Tauri URI protocol restricted to the cache directory (path traversal rejected,
correct MIME, `no-cache`); the app works fully offline after a pack is cached.
The Settings card lists cached packs and dimensions.

**Runtime visuals are never redistributed:** only code, original masks and the
bundled CC BY photograph live in git/releases; G HUB renders stay in the
user's cache.

### RGB masks (original work, GPL-3.0-or-later)

`crates/lxhub-gui/assets/lighting-layouts.json` maps each RGB model to its
physical zones; masks live in
`crates/lxhub-gui/frontend/public/zone-masks/<model>/`. SVG masks use
`viewBox="0 0 100 100" preserveAspectRatio="none"` so CSS
`mask-size: 100% 100%` stretches coordinates to the photo box; PNG masks are
pixel-aligned to the cached render. `DeviceVisual.tsx` paints per-zone
colour/brightness/effect/period from `lighting.ts` (`off`, `static`,
`breathing`, `cycle`, `wave`) in one throttled 30 fps rAF loop, hit-tests clicks
against downsampled mask alpha, and outlines the selected zone from its mask
bounding box. Percent-normalized geometry means window resizing never shifts
masks or hotspots. `KeyboardLighting.tsx` uses the same `DeviceVisual` engine
for all RGB keyboards (zone and per-key modes).

**Coverage:** 18 RGB devices / 44 zones are mapped (every descriptor with
`rgb_zones > 0`):

| Model(s) | Zones | Mask source / verification |
|---|---:|---|
| `g502x-plus` | 8 | Rim contour band derived from the G HUB render silhouette (8 equal-arc sectors around the rear/side strip); verified on the render with per-zone colours. Continuous segment boundaries are an approximation (individual LED spacing not measured). |
| `g502-hero`, `g502-lightspeed`, `g502-proteus-spectrum` | 2 | 3-LED left-flank strip (individual LED window centres measured from the HERO render grid) + palm G logo ring. |
| `g903-hero` | 2 | Palm G logo ring + scroll-wheel RGB ring (render-verified; DPI LEDs are non-RGB status indicators). |
| `g403-hero`, `g703-lightspeed` | 2 | Palm G logo ring + scroll-wheel RGB ring. |
| `g203-lightsync` | 3 | Two perimeter U-band halves derived from the silhouette contour + palm G logo. |
| `g-pro-wireless` | 2 | Palm G logo ring + center status/primary LED (second HID++ zone mapped to the tiny center LED per render). |
| `g915-lightspeed`, `g915-tkl`, `g815`, `g-pro-keyboard` | 2 | Per-key key-field rectangle + G logo ring. Block masks cover the key area uniformly rather than per-key geometry. |
| `g512`, `g513` | 1 | RGB key-field rectangle. |
| `g213` | 5 | Key field split into five left-to-right blocks (Logitech G213 5-zone layout). |
| `g935-wireless`, `g733-lightspeed` | 2 | Earcup RGB rings/strips on the headset render (no headset lighting UI page yet). |

## 2. Audit — 32 devices (19 mice, 7 keyboards, 6 audio)

- **Device render coverage:** all 32 descriptors match a G HUB depot
  (`--assets-sync` over the full index: matched 32, failed 0, downloaded 0
  when cached, index SHA-256 verified). Each receives its own real transparent
  render, not a sibling's art. The two former lookup gaps are handled by
  verified manifest variants (`g502-proteus-spectrum`, `g-pro-x-headset`).
- **Button hotspots from G HUB metadata** (`device_image` + `device_side`;
  pixel/percent auto-detection, origin-bbox centering, side render drawn next
  to the front for side thumb buttons):
  - Complete for all 11 buttons: G502 HERO/LIGHTSPEED/X/X LIGHTSPEED/X PLUS,
    Proteus Spectrum, G903 HERO, G305, GPX, GPX 2, G203, G403, G703.
  - `g-pro-wireless`: 7/8 markers — button 6 lives on `device_bottom`
    (underside view not rendered) → partial, task open.
  - `g604-lightspeed`: 15/15 coverage after mapping `scroll1`/`scroll2` to
    buttons 15/14 from `device_image` (physical verification still pending).
  - MX family (`mx-anywhere-3s`, `mx-master-3`, `mx-vertical`): named control
    slots are mapped to physical buttons via descriptor labels (middle/mode
    shift/forward/back/gesture/DPI); scroll/thumb-wheel assignments are not
    physical button hotspots. Left/right primary buttons remain without G HUB
    metadata markers (shown in the button list instead of invented hotspots);
    `mx-master-3s` continues to use its bundled CC BY 4.0 photo with 7
    calibrated hotspots. → partial, tasks open.
- **Visual verification performed on the running app (Xvfb, real binary,
  1600×1000):** G502 HERO (LEDs + logo aligned after mask refinement), G502 X,
  G502 X LIGHTSPEED, G502 X PLUS (front+side hotspots, all labels semantic,
  8-zone magenta/violet/cyan glow responding per zone), G903 HERO (all 11
  hotspots on render after gutter fix; logo + wheel ring glow), G915
  LIGHTSPEED, G915 TKL, G815, G213, G512, G513, G PRO X keyboard (all seven RGB
  keyboard pages show real renders with zone masks), G502 Proteus Spectrum,
  G PRO Wireless (logo + center LED), MX Anywhere 3S. Resize test (1600×1000 →
  1180×760) showed masks/hotspots staying registered.
- **Remaining open items (also Kanban `lx-hub-next`, left open — not marked
  complete):**
  1. Physical G502 X verification of startup detection, reconnects, 11 button
     labels/assignments and icon in KDE (blocked: no physical device attached
     in this environment; use `--diagnose-device` output and the blocked card).
  2. MX-family left/right primary-button G HUB markers and GPW bottom-button
     hotspot (needs bottom view support).
  3. Hardware-in-the-loop verification of mask coordinates/zone order on
     physical devices (no physical Logitech hardware attached to this
     environment): G502 X PLUS segment spacing, G203 contour halves, keyboard
     block masks vs per-key LEDs, audio earcup rings, GPW second zone.
  4. Headset/microphone pages do not yet display a device render or lighting
     preview surface (assets + masks are cached/prepared; UI surface pending).
  5. Encrypted G HUB capsule `.depot` import requires Logitech capsule key
     exchange (not implemented; use online refresh or extracted folder).

## 3. Postmortem: why the previous update (v0.3.0) passed verification

The v0.3.0 gates checked **schema and files**, not acceptance criteria:

- Tests asserted `needs_asset` had a reason and allowed 31/32 devices to ship
  placeholders; nothing required the default demo device (G502 X PLUS) or the
  published website screenshots to show a working visual.
- The release smoke test only launched the app under Xvfb; placeholders were
  treated as "honest" instead of "unfinished", and website screenshots of
  placeholders were published as representative.
- Verification was a self-assessment of “all gates green” rather than a visual
  comparison against the requested outcome (real device render, aligned
  hotspots, physical RGB zones, dynamic preview).

Guardrails added with 0.4.0:

- Unit test `lighting_layouts_match_descriptors_and_mask_files` fails if any
  layout mask is missing/invalid, if SVG masks lack `preserveAspectRatio="none"`,
  or if the default demo model (`g502x-plus`) loses its 8-zone layout or
  11-button inventory.
- `DeviceVisual` / `MouseSvg` no longer use guessed generic hotspot geometry
  when a real render exists (photo without verified hotspots renders without
  invented badges).
- Screenshots on the site are captured from the final binary with the runtime
  cache present and were visually inspected for every published tab; placeholder
  copy was removed from marketing pages.
- The release checklist requires visual inspection of the actual render,
  hotspots and live lighting preview for the default demo model before
  publishing.

## 4. Using the asset manager

```bash
# Settings → Device visuals: Refresh asset packs / Import from G HUB folder
lxhub-gui --assets-sync                 # fetch/refresh matched packs (all or listed model ids)
lxhub-gui --assets-sync --if-missing    # only missing packs; works offline from cache
lxhub-gui --assets-sync g502x-plus,g903-hero
lxhub-gui --assets-status               # cached packs + dimensions + provenance
lxhub-gui --assets-import /path/to/GHUB-depots-or-extracted-folder
```

Environment overrides: `LXHUB_ASSET_CACHE` (cache root),
`LXHUB_ASSET_INDEX_URL` (mirror index), `LXHUB_DEMO_DEVICE` (demo model id).

Cache layout: `$XDG_DATA_HOME/lxhub/assets/{index.json,index-meta.json,<id>/…}`.

## 5. Hardware truth corrections recorded from the audit

- `g203-lightsync`: 3 RGB zones (two perimeter band halves + palm G logo; the
  Prodigy predecessor had 1 zone).
- `g305-lightspeed`: 0 RGB zones (status LED only).
- `g-pro-wireless`: 2 HID++ RGB zones (palm logo + center LED).
- `g512`, `g513`: 1 zone (+ per-key where supported); `g815`/`g915`/`g915-tkl`/
  `g-pro-keyboard`: 2 zones (key field + logo light); `g213`: 5 left-to-right
  blocks; `g733-lightspeed`, `g935-wireless`: 2 zones.
- `g903-hero`: palm G logo + scroll-wheel RGB ring (DPI LEDs are non-RGB).
- `g502x-plus`: 8 zones all in the rear/side strip; front DPI LED is a
  monochrome status LED; palm logo is unlit.
- `g502-hero` / `g502-lightspeed` / `g502-proteus-spectrum`: 3-LED DPI
  indicator strip on the left flank + palm G logo.
- Button order fixed where Logitech numbers them differently (G203, G305,
  G PRO X SUPERLIGHT, SUPERLIGHT 2: 4 = Forward, 5 = Back; G203/G305/GPW
  button 6 = DPI Cycle).

## 6. Adding a new device

1. Add `[[buttons]]`, `rgb_zones` and `[visual]` (use `needs_asset` with a
   reason when no bundled redistribution-licensed photo exists). The runtime
   asset manager will pick up its G HUB depot by PID automatically when the
   mirror contains it.
2. For RGB devices add zone entries to
   `crates/lxhub-gui/assets/lighting-layouts.json` and original masks under
   `crates/lxhub-gui/frontend/public/zone-masks/<id>/` (SVG masks require
   `preserveAspectRatio="none"`).
3. Run `cargo test -p lxhub-devices -p lxhub-gui`, `npm test` and
   `lxhub-gui --assets-sync <id>`, then inspect the running demo
   (`LXHUB_DEMO_DEVICE=<id>`) including window resizing and animated effects.
