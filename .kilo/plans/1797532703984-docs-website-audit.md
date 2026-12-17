# Stage 19 — Documentation, Website, and GitHub Metadata Audit

## Goal and guardrails

Bring user-facing documentation in line with the current LX-Hub Next codebase without changing Rust or frontend application source, test files, or `devices/**/*.toml`. Preserve all visual styling, existing layout, links, external URLs, and release claims. Do not add screenshot references because the repository has no website screenshot assets. Do not modify package versions or install/build behavior.

## Confirmed source facts

Use these as the source of truth, re-checking counts and individual descriptor values before writing:

- Workspace crates: `lxhub-core`, `lxhub-hidpp`, `lxhub-audio`, `lxhub-devices`, `lxhub-daemon`, `lxhub-cli`, `lxhub-gui`.
- Descriptor totals: **31** = **19 mice** in `devices/*.toml`, **5 audio** in `devices/audio/`, **7 keyboards** in `devices/keyboards/`.
- Audio: 4 headsets plus the Blue Yeti microphone. All headset descriptors declare a 5-band hardware EQ; Blue Yeti does not (`has_eq = false`). The 5 bands are **80 / 240 / 750 / 2200 / 6600 Hz**, with bipolar **−12 to +12 dB** adjustment. PipeWire/PulseAudio mixer support covers controls not exposed over HID++ and devices without a HID++ interface.
- Keyboards: HID++ support covers Game Mode (`0x4522`), G-Keys (`0x8010`), M-Keys (`0x8020`), and brightness/effects via ColorLedEffects (`0x8070`). G213 is explicitly a non-HID++ GLightsync board: its descriptor advertises no Game Mode, no G-Keys, and no per-key RGB; it must be described honestly as descriptor-only rather than fully HID++ controllable. HID++ keyboard handlers are covered by mock-transport tests; do not claim physical-hardware verification that is not recorded in the repository.
- UI: capability-driven controls are hidden when unsupported. English is the default UI language; Polish is available through a persistent switcher stored under `lxhub.language`.
- Visual calibration is development-only: the frontend overlay is gated by `import.meta.env.DEV` (`?calibrate=1` or Ctrl+Shift+E), and the Tauri calibration commands are gated by `#[cfg(debug_assertions)]`. It is absent from production builds.
- `udev/70-lx-hub.rules` is generated from all three descriptor locations via `cargo run -p lxhub-daemon --example gen_udev`.
- `website/` is a static site with no `package.json` or build step. Do not introduce a website build system.

## Audit findings

Confirmed stale or incomplete material:

- `README.md`: presents LX-Hub as mice-only; lists only six G502 models; omits `lxhub-audio`, audio, keyboards, EN/PL localization, capability-driven UI, updated udev scope, and development calibration; says product photos imply no network activity without the CDN caveat.
- `ARCHITECTURE.md`: omits `lxhub-audio`; describes descriptors and device work as mouse-only; does not explain current device categories or localization.
- `CONTRIBUTING.md`: mostly current, but lacks localization and development-only calibration guidance.
- `docs/adding-a-mouse.md`: malformed section 7 (unclosed code fence), stale udev scope omitting keyboards, command has a trailing period, and no mention of visual calibration when editing `[visual]` data.
- `website/index.html`: mice-only metadata, nav, hero, stats, feature list, install note, and FAQ; claims six G502 models are the supported set; `devices/*.toml` paths omit audio/keyboards.
- `website/legal.html`: privacy text implies all device communication is HID++; product-photo wording is still correct.
- `.github/ISSUE_TEMPLATE/*` and `PULL_REQUEST_TEMPLATE.md`: bug form is G502-only; add-a-device template is mouse-only; feature/component lists omit audio and keyboard categories; descriptor paths are incomplete.
- `NOTICE.md` and user-facing packaging metadata (`packaging/pl.atomicmc.lxhub.metainfo.xml`, `.desktop`, `aur/PKGBUILD`) contain confirmed mice-only or HID++-only descriptions.

`CODE_OF_CONDUCT.md`, `SECURITY.md`, and `.github/workflows/ci.yml` already match current checks/policies and need no content edits.

## Implementation checklist

### 1. Root documentation

- `README.md`
  - Broaden the introduction and requirements from mice to Logitech mice, audio devices, and G-series keyboards, while retaining honest HID++/PipeWire distinctions.
  - Add feature bullets for capability-driven UI, EN/PL persistent localization, audio PipeWire mixer + 5-band DAC EQ, keyboard controls, and expanded udev coverage. Add a short “Development” note for the dev-only visual calibration mode and its production-build exclusion.
  - Replace the six-model “Supported mice” section with “Supported devices”:
    - Show category counts **19 mice / 5 audio / 7 keyboards = 31 descriptors** and the three descriptor paths.
    - Provide tables/lists for all descriptors, sourced directly from the TOML files. Use compact columns appropriate to each category; include model, descriptor path/ID, and PIDs plus key capability notes where relevant.
    - Note Blue Yeti’s lack of hardware EQ/PipeWire fallback and G213’s non-HID++/GLightsync limits. State that mock-tested HID++ keyboard handlers are not a claim of physical testing on every keyboard.
  - Add `lxhub-audio` to the architecture table and describe audio/keyboard responsibilities accurately.
  - Change udev references to `devices/**/*.toml`, covering mice, audio, and keyboards; replug the device, not just a mouse.
  - Change “Adding a new mouse” to “Adding a device” or split by category, pointing to `devices/`, `devices/audio/`, `devices/keyboards/`, and retaining the mouse walkthrough link.
  - Adjust privacy wording so zero telemetry/no cloud control is preserved, while acknowledging optional Logitech CDN product photos and local PipeWire/GSI use.

- `ARCHITECTURE.md`
  - Add `lxhub-audio` and correct `lxhub-devices` to all descriptor categories.
  - Document the category split (mice/audio/keyboards), PipeWire/HID++ audio boundaries, HID++ keyboard features, capability-driven UI with EN/PL, generated udev scope, and debug-only calibration gate.
  - Update the build-order wording so it is not mouse-only and does not imply every category has physical verification.

- `CONTRIBUTING.md`
  - Add a brief localization rule: UI changes must keep English source strings and Polish translations in sync, with English as fallback/default.
  - Add a brief development-calibration note (dev builds only; never expose it in production).
  - Keep existing check commands exactly as `cargo test --workspace` and `npm --prefix crates/lxhub-gui/frontend run build`; retain the existing descriptor/udev instructions.

- `docs/adding-a-mouse.md`
  - Close the section 7 code fence, remove the trailing period from the `cargo run -p lxhub-daemon --example gen_udev` command, and state that generated rules cover mice, `devices/audio/`, and `devices/keyboards/`.
  - Update validation wording from `devices/*.toml` to `devices/**/*.toml` where it refers to the full registry.
  - In the visual metadata section, document the dev-only calibration workflow and production gating.
  - Update the issue-template reference if the template display name changes; keep the mouse path accurate.

- `NOTICE.md`
  - Replace HID++-only privacy wording with local `/dev/hidraw*` plus PipeWire where applicable. Keep the product-photo section accurate if limited to mice.

### 2. Website and legal page

`website/index.html` — update content in place; preserve CSS, classes, layout, external URLs, and install commands:

- Broaden `<meta name="description">`, `og:description`, nav label, hero headline/lead, and hero stats from mice-only to mice/audio/keyboards; replace “6 G502 models” with the exact **31 device descriptors** (or an equally clear **19 / 5 / 7** breakdown).
- Replace the “Six G502 models” supported section with a category overview showing **19 mice / 5 audio / 7 keyboards**, the descriptor directories, Blue Yeti/G213 limitations, and a note that compatibility is capability-driven. Retain the six G502 cards only under an explicit “G502 family (6 of 19 mouse descriptors)” subheading; never present them as the full support list. Update the section anchor and every internal `href` consistently.
- Broaden the feature grid: add audio/PipeWire + 5-band bipolar EQ, keyboard HID++ controls with honest mock/physical-verification wording, capability-driven UI, and EN/PL localization. Replace the absolute “Everything G HUB does” heading with an accurate non-overclaiming phrase.
- Update install/udev note to `devices/**/*.toml` and all device categories; still replug the relevant device. Keep the three install methods unchanged.
- Update FAQ entries for supported devices/counts, G213/Blue Yeti boundaries, offline/local behavior, and HID++/PipeWire distinction. Avoid implying all communication is HID++ or that all 31 descriptors are physically verified.
- Do not add screenshots, remote assets, new pages, or nonexistent release links.

`website/legal.html`:

- Update privacy bullet to cover local `/dev/hidraw*` and PipeWire audio control. Keep product-photo wording scoped to mice and all existing legal/trademark/license links unchanged.

### 3. GitHub templates

- `.github/ISSUE_TEMPLATE/bug_report.yml`
  - Add a required device-category dropdown: **Mouse / Audio / Keyboard**.
  - Replace the G502-only model dropdown with a model input/description that accepts any descriptor and references `devices/**/*.toml` (including audio and keyboard directories).
  - Add audio/keyboard components as appropriate and retain privacy-safe diagnostics text.

- `.github/ISSUE_TEMPLATE/add_mouse.yml`
  - Keep the filename to avoid unnecessary churn, but rename the displayed template to cover adding a device and add the **Mouse / Audio / Keyboard** category dropdown.
  - Change description/instructions to use `devices/**/*.toml` and the correct category directory.
  - Make capability fields usable across categories (for example, required category/model/descriptor details plus optional mouse-specific fields or a capability textarea) without inventing unsupported hardware facts.
  - Retain `docs/adding-a-mouse.md` for mouse guidance and link it conditionally in text.

- `.github/ISSUE_TEMPLATE/feature_request.yml`
  - Add audio/keyboard components and change descriptor references to `devices/**/*.toml`; mention the device-addition template for any category.

- `.github/PULL_REQUEST_TEMPLATE.md`
  - Change descriptor path to `devices/**/*.toml` and add device-category checkboxes/field (**Mouse / Audio / Keyboard**). Keep the two current check commands exactly:
    - `cargo test --workspace`
    - `npm --prefix crates/lxhub-gui/frontend run build`
  - Keep the guardrail checklist intact.

### 4. User-facing packaging descriptions

Update only descriptive strings, not packaging behavior/version:

- `packaging/pl.atomicmc.lxhub.metainfo.xml`: broaden summary, description, and feature list to mice/audio/keyboards, EQ, localization, and capability-driven behavior.
- `packaging/pl.atomicmc.lxhub.desktop`: update `GenericName`, `Comment`, and keywords/description from mouse-only to supported device categories.
- `packaging/aur/PKGBUILD`: update `pkgdesc` only.

## Verification

- Confirm `git diff --name-only` contains no Rust/frontend source, tests, or `devices/**/*.toml` changes.
- Recount descriptors and verify every documented count/model/PID/capability matches the TOML source.
- Check all relative Markdown links and file references resolve (including `ARCHITECTURE.md`, `docs/adding-a-mouse.md`, `udev/70-lx-hub.rules`, `NOTICE.md`, `LICENSE`).
- Check local website links, fragment anchors (`#devices`, `#features`, `#install`, `#faq`), and `/legal.html` targets; ensure no broken internal references. Because `website/` has no build, validate with a dependency-free HTML/link check rather than adding a package.
- Verify Markdown fenced blocks are balanced (especially `docs/adding-a-mouse.md`) and run `git diff --check`.
- If packaging XML was edited, run `xmllint --noout packaging/pl.atomicmc.lxhub.metainfo.xml`.
- Do not remove, skip, or alter any tests.
