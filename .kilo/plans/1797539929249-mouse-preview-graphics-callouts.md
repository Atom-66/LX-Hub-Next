# Stage 25 — Mouse Preview Graphics & Button Callout Alignment

## Audit (19 `devices/*.toml` mice)

The repo currently has **no local mouse preview assets** (`crates/lxhub-gui/frontend/public/` does not exist). Every descriptor points at a remote Logitech image. `MouseStage` accepts any `photo_url`, renders it as `<image preserveAspectRatio="none">` inside a `100 × mouseH` box, and treats all spot `x`/`y` values as percentages of that box; local public assets therefore require no UI or Rust changes.

| Descriptor | Buttons | Current `[visual]` | Classification |
|---|---:|---|---|
| `g502-hero.toml` | 11 | Remote photo, traced polygons, explicit badges, calibrated coords | Working — leave untouched |
| `g502-lightspeed.toml` | 11 | Same verified G502 shell visual | Working — leave untouched |
| `g502-proteus-spectrum.toml` | 11 | Same verified G502 shell visual | Working — leave untouched |
| `g502x.toml` | 11 | Remote G502X photo, traced polygons, explicit badges, calibrated coords | Working — leave untouched |
| `g502x-lightspeed.toml` | 11 | Remote G502X photo, traced polygons, explicit badges, calibrated coords | Working — leave untouched |
| `g502x-plus.toml` | 11 | Same verified G502X shell visual | Working — leave untouched |
| `g203-lightsync.toml` | 6 | Remote photo; spots are a generic `x=26/74` grid; no polygons/badges | Placeholder coords — replace visual + align |
| `g305-lightspeed.toml` | 6 | Same generic grid | Placeholder coords — replace visual + align |
| `g403-hero.toml` | 6 | Same generic grid | Placeholder coords — replace visual + align |
| `g604-lightspeed.toml` | 15 | Same generic grid | Placeholder coords — replace visual + align |
| `g703-lightspeed.toml` | 6 | Same generic grid | Placeholder coords — replace visual + align |
| `g903-hero.toml` | 11 | Same generic grid | Placeholder coords — replace visual + align |
| `g-pro-wireless.toml` | 8 | Same generic grid | Placeholder coords — replace visual + align |
| `g-pro-x-superlight.toml` | 5 | Same generic grid | Placeholder coords — replace visual + align |
| `g-pro-x-superlight-2.toml` | 5 | Same generic grid | Placeholder coords — replace visual + align |
| `mx-anywhere-3s.toml` | 6 | Same generic grid | Placeholder coords — replace visual + align |
| `mx-master-3.toml` | 7 | Same generic grid | Placeholder coords — replace visual + align |
| `mx-master-3s.toml` | 7 | Same generic grid | Placeholder coords — replace visual + align |
| `mx-vertical.toml` | 4 | Same generic grid | Placeholder coords — replace visual + align |

No descriptor is completely missing an image URL, but the 13 mice above have placeholder button mappings. The 6 G502-family descriptors have working remote graphics and traced hotspots; per the strict-scope rule they must not be modified.

## Decisions

- **Scope:** update only the 13 placeholder descriptors and add local graphics for them. Do not touch the six G502-family files, `MouseSvg.tsx`, `CalibrationOverlay.tsx`, calibration commands, audio/keyboard descriptors, or unrelated Rust/frontend code.
- **Asset location/naming:** create `crates/lxhub-gui/frontend/public/mice/<device-id>.svg` and set `photo_url = "/mice/<device-id>.svg"` in the matching descriptor. This mirrors descriptor IDs and is served at the web root by Vite in dev and copied to `dist/mice/` for Tauri production builds.
- **Format/aspect:** standalone SVG with `xmlns`, `width="300"`, `height="420"`, `viewBox="0 0 300 420"`, matching the built-in fallback aspect (`300/420`) so `MouseStage`'s `photo_url` path works without special handling. Transparent background, no embedded raster images, fonts, scripts, `<foreignObject>`, external URLs, or text/logos.
- **Visual style:** dark slate shell (`#111827`/`#1e293b` fills), muted seams (`#475569`/`#64748b`), subtle cyan accent (`#22d3ee`, low opacity) matching the existing vector fallback and dark UI. Keep each file small (target < 10 KB; test ceiling 16 KB).
- **Orientation:** top of the mouse (front/buttons) at the top of the SVG; top-down or slightly angled where needed for vertical/ergonomic models. Draw the silhouette, separated left/right click panels, scroll wheel, wheel tilt where applicable, thumb rest, and every physical side/DPI/extra/G-Shift button. Never draw a hotspot for a feature absent from the descriptor (for example MX Master thumb wheel, if not a listed spot, is decorative only).

## Per-model graphic and button requirements

Preserve every existing `button` number and `label`; do not renumber, add, or drop entries. For models whose labels are semantic (`Left`, `Right`, `Wheel`, `Back`, `Forward`, `Mode Shift`, `Gesture`, `Speed Switch`), place each label on the matching physical control. For `Gx`-labelled gaming mice, map button numbers to the model's physical controls in Logitech HID++ order; verify ambiguous multi-button models against a reference diagram/HID++ button map and mark them estimated if no hardware check is possible.

| Descriptor | Graphic must distinguish | Button mapping notes |
|---|---|---|
| `g203-lightsync` | Compact wired symmetric shell, cable, 2 left-side buttons, DPI button behind wheel | 1 left, 2 right, 3 wheel, 4 back, 5 forward, 6 DPI |
| `g305-lightspeed` | Wireless G305 shell, no cable, 2 left-side buttons, DPI button behind wheel | Same as G203 |
| `g403-hero` | Wired right-handed ergonomic shell, thumb rest, 2 left-side buttons, DPI button behind wheel | Same mapping: 1 left, 2 right, 3 wheel, 4 back, 5 forward, 6 DPI |
| `g703-lightspeed` | Wireless G403-family shell, no cable, thumb rest, 2 left-side buttons, DPI button behind wheel | Same as G403 |
| `g-pro-wireless` | Symmetric ambidextrous shell, 2 side buttons on **each** side, DPI button behind wheel | 1 left, 2 right, 3 wheel, 4/5 left-side rear/front, 6 DPI, 7/8 right-side rear/front; verify right-side numbering against HID++/reference |
| `g-pro-x-superlight` | Symmetric wireless shell, no cable, 2 left-side buttons only, no extra buttons | 1 left, 2 right, 3 wheel, 4 back, 5 forward |
| `g-pro-x-superlight-2` | Same category with SL2-specific shell refinements; 2 left-side buttons only | 1 left, 2 right, 3 wheel, 4 back, 5 forward |
| `g604-lightspeed` | Right-handed MMO shell, thumb rest, 6 side buttons (2 columns × 3 rows), dedicated G-Shift button, tilt wheel, top mode-shift and DPI controls | Map all 15 numbered buttons to physical order from a G604 HID++/reference layout; verify the 6 side and G-Shift ordering with Button Spy/calibration and mark estimated if unverified |
| `g903-hero` | Symmetric ambidextrous wireless shell, 2 side buttons on each side, tilt wheel, top DPI controls | Map all 11 numbered buttons to physical order from a G903 HID++/reference layout; verify side-pair and tilt numbering |
| `mx-anywhere-3s` | Compact right-handed wireless shell, no thumb rest, 2 left-side buttons, mode-shift button behind wheel | `Left`/`Right`, `Wheel`, `Back`/`Forward` on left side, `Mode Shift` behind wheel |
| `mx-master-3` | Large right-handed ergonomic shell with thumb rest, thumb wheel as decorative detail, back/forward buttons, gesture button area, mode-shift button behind wheel | `Left`/`Right`, `Wheel`, `Mode Shift`, `Back`/`Forward`, `Gesture` on thumb rest; do not add a spot for decorative thumb wheel |
| `mx-master-3s` | Same MX Master family with 3S-specific shell refinements; same physical controls | Same semantic mapping as MX Master 3 |
| `mx-vertical` | Angled vertical shell with steep left/right button plane, scroll wheel, speed-switch button | `Left`/`Right` on front plane, `Wheel`, `Speed Switch` behind wheel |

## Coordinate/callout rules (`[visual]`)

For each new SVG, define coordinates against the `300 × 420` viewBox and convert to percentages:

- `x = svg_x / 300 × 100`
- `y = svg_y / 420 × 100`

For every spot in the 13 updated descriptors:

- Keep `button`, `label`, and `side`; set `x`/`y` to the center of the physical control as drawn in the SVG.
- Add a non-empty `polygon` tracing the physical button outline (minimum 3 points, all within `0..100`), using the same geometry as the SVG.
- Add an explicit `badge` for every spot so `MouseStage` never falls back to the automatic `26/74` layout or heuristic side placement.
- Keep anchors inside `0..100`, on the silhouette, and not overlapping another anchor.
- On-body badges may equal the anchor for isolated buttons. For closely packed controls (DPI pairs, tilt left/right, G604/G903 side clusters), offset badges enough that no two badge circles overlap.
- For side/thumb buttons, place badges in the gutters: left gutter near `x = -11`, right gutter near `x = 103`. Keep badge centers within the stage bounds (`x ∈ [-21.3, 103.3]`, `y ∈ [2.7, 97.3]`) and keep same-gutter badges at least ~9.5 percentage-points apart vertically (`9.2` is the existing automatic minimum spacing).
- Keep leader lines within their own side/gutter and avoid crossings; do not let a callout badge sit on top of another button's anchor.
- Do not change button counts or labels, and do not create spots for non-assignable decorative controls.

## Implementation steps

1. **Create local assets** under `crates/lxhub-gui/frontend/public/mice/` for the 13 descriptors above. Prefer a small consistent internal SVG grammar (reusable path patterns, explicit button outlines) while keeping each file standalone. Files may share family geometry, but each must show the model-specific cable/no-cable, side-button count, thumb rest, tilt wheel, and extra controls listed above.
2. **Update the 13 descriptors only:** replace the remote `photo_url` with `/mice/<id>.svg`, replace the placeholder spots with aligned `x`/`y`, `polygon`, and `badge` values, and leave all other descriptor fields and the six G502-family descriptors untouched.
3. **Update/add tests in `crates/lxhub-devices/tests/load_devices.rs`** without deleting or skipping existing tests:
   - Adapt `every_model_exposes_visual_photo_and_spots` so a photo is valid if it is either `https://` (existing G502 files) or a local `/mice/<id>.svg` path; retain all existing spot/count/range/side assertions.
   - Add a local-asset test that resolves `/mice/...` under `crates/lxhub-gui/frontend/public`, asserts the file exists, checks for the `300 × 420` SVG root (`width="300"`, `height="420"`, `viewBox="0 0 300 420"`), rejects external URLs/embedded images, and checks the size ceiling and unique image paths.
   - Add a layout test for local-SVG mice: every spot has a polygon and explicit badge, each anchor lies inside its own polygon, badge centers are in the allowed stage bounds, and distinct badge centers are at least ~5.6 viewBox units apart (accounting for `y` being scaled by `1.4`). Ensure every `public/mice/*.svg` asset is referenced by a descriptor.
   - Leave existing descriptor validation tests and unrelated GUI tests intact.
4. **No UI/source changes:** keep `MouseSvg.tsx` and `CalibrationOverlay.tsx` as-is; calibration remains gated by `import.meta.env.DEV` and debug-only Tauri commands.

## Verification

- Run `cargo test -p lxhub-devices`; all descriptors must parse and existing plus new visual tests must pass.
- Run `npm --prefix crates/lxhub-gui/frontend run build`; confirm the build succeeds and `dist/mice/*.svg` contains all 13 new assets.
- Optionally run `cargo test -p lxhub-gui calibration` if local paths affect calibration loading tests (they should remain unique per model and pass).
- For visual review, use the dev-only overlay (`npm --prefix crates/lxhub-gui/frontend run dev`, open the mouse stage with `?calibrate=1` or `Ctrl+Shift+E`) to inspect each new mouse. Final report must include a table for the 13 updated mice with: descriptor file, asset created, button count mapped, and calibration status (all new geometry is estimated from the authored schematic unless actually checked in the overlay; flag G604, G903, and G Pro Wireless for a hardware/reference check of numbered button order). Mention the six untouched G502-family mice separately.

## Residual risks / out of scope

- The six untouched G502-family descriptors still use remote Logitech images and retain the existing offline vector fallback; converting them is outside the strict-scope guardrail because they already have working graphics and traced hotspots.
- Schematic SVGs are authored technical illustrations rather than licensed product photographs; they are intentionally simplified but must preserve model-defining physical controls so hotspot positions remain meaningful.
- No production calibration UI is introduced or changed.
