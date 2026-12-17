# Contributing to LX-Hub Next

LX-Hub Next is a native Logitech HID++ control panel for Linux, written in Rust with a Tauri v2 desktop app. Contributions are welcome in English: code, comments, commit messages, and documentation.

## Prerequisites

- Linux with a supported Logitech HID++ device for hardware testing.
- Rust 1.94+ with the edition 2024 toolchain.
- Node.js 20+ and `npm` for the GUI frontend.
- Tauri v2 system libraries: `webkit2gtk-4.1`, GTK 3, `libappindicator-gtk3` (or `libayatana-appindicator`), and `librsvg`.

HID++ access requires read/write permission on the matching `/dev/hidraw*` nodes. Install `udev/70-lx-hub.rules`, reload udev, and replug the device or log out and back in to apply the `input` group and `uaccess` permissions. The rule is scoped to product IDs from `devices/**/*.toml`. Do not run the app or CLI with `sudo`; fix permissions through the udev rule instead.

## Repository Layout

| Path | Purpose |
|---|---|
| `crates/lxhub-core` | Shared domain models (DPI, buttons, profiles, macros, capabilities). |
| `crates/lxhub-hidpp` | HID++ 2.0 / 4.2 transport, feature discovery, and onboard-memory codecs. |
| `crates/lxhub-devices` | Descriptor schema and registry loader for `devices/**/*.toml`. |
| `crates/lxhub-audio` | Audio device profiles, equalizer, and mixer support. |
| `crates/lxhub-daemon` | Shared lighting/GSI/rules, macro planning/input capture, D-Bus notification helper, and udev generation library embedded by the GUI. |
| `crates/lxhub-cli` | The `lxhub` command-line tool. |
| `crates/lxhub-gui` | Tauri v2 desktop app and its Vite/React frontend. |
| `devices/**/*.toml` | Declarative descriptors for mice, keyboards, audio, and other supported devices. |
| `udev/70-lx-hub.rules` | Generated hidraw and uinput permissions rule. |

## Adding a Device Descriptor

Most new devices need only a TOML descriptor, with no changes to core crates. For mice, follow [`docs/adding-a-mouse.md`](docs/adding-a-mouse.md) for all fields and validation rules. Place descriptors in the matching directory: `devices/` for mice, `devices/keyboards/` for keyboards, or `devices/audio/` for audio devices.

1. Add the descriptor, using an existing file in that category as a template.
2. Validate the registry with:
   ```bash
   cargo test -p lxhub-devices
   ```
3. Regenerate the udev rule so the new product IDs are covered:
   ```bash
   cargo run -p lxhub-daemon --example gen_udev
   ```
   Keep `udev/70-lx-hub.rules` in sync with `devices/**/*.toml`; `crates/lxhub-daemon/tests/udev_rules_parity.rs` checks this byte-for-byte.

## Localization

English is the default interface language. User-facing UI strings are keyed by their English source text in `crates/lxhub-gui/frontend/src/locales/en.ts` and translated in `pl.ts`; update both catalogs when adding or changing UI text. Backend worker/error messages displayed in the UI are translated through `locales/devicePl.ts`, so add Polish entries there for new user-visible Rust strings. The language switcher persists the selection under `lxhub.language`.

## Development-Only Tools

The mouse visual calibration overlay is available only in development: the frontend gates it with `import.meta.env.DEV` and the Tauri commands are compiled only with `#[cfg(debug_assertions)]`. Keep it gated out of production builds; do not expose calibration commands or UI in release mode.

## Local Checks Before Opening a PR

From the repository root, install and build the frontend, then run the Rust checks:

```bash
npm --prefix crates/lxhub-gui/frontend ci
npm --prefix crates/lxhub-gui/frontend run build
cargo test --workspace
cargo clippy --workspace --all-targets
```

Report the commands you ran and whether hardware testing was performed.

## Commit and PR Expectations

- Keep each pull request focused on one crate or one logical change; split unrelated refactors and cleanups into separate PRs.
- Add or update tests for behavior changes, and keep all existing unit and integration tests. Do not delete, skip, or comment out tests to make a change pass.
- Write code, comments, and documentation in English.
- Include a concise summary, affected crates or `devices/` paths, test results, and hardware details when device behavior changed.
- Do not include serial numbers, raw HID descriptors, or other personal data in diagnostics pasted into issues or PRs.
