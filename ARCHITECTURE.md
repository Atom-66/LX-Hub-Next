# LX-Hub-Next Architecture (Rust + Tauri v2)

## Workspace Crates

| Crate | Responsibility |
|---|---|
| `crates/lxhub-core` | Central brand constants, hardware-agnostic domain models (DPI, buttons, profiles, macros, capabilities) and shared audio EQ math. |
| `crates/lxhub-hidpp` | Clean-room HID++ 2.0 / 4.2 transport over Linux `/dev/hidraw*`, feature discovery, onboard memory codecs, CRC-16, mouse/keyboard feature handlers, and HID++ 1.0 receiver (LIGHTSPEED/Unifying/Bolt) slot enumeration. |
| `crates/lxhub-audio` | Audio device profiles, HID++ headset handlers, PipeWire `filter-chain` EQ generation, and `pactl` mixer fallback for controls not exposed over HID++. |
| `crates/lxhub-devices` | Declarative descriptor schema and registry loader for `devices/**/*.toml`, covering mice, audio devices and keyboards. |
| `crates/lxhub-daemon` | Shared automation/protocol library embedded by the GUI (no separate daemon binary): live lighting effects (PipeWire screen/audio sampling, Valve GSI), GSI game-name rules, macro planning and passive input capture, D-Bus notification helper, and generated udev rules. Macro playback/input grabbing is not wired into the GUI yet. |
| `crates/lxhub-cli` | Fast `lxhub` CLI binary (device listing, diagnostics, profiles, DPI, bindings, backup/restore). |
| `crates/lxhub-gui` | Native Tauri v2 desktop app (`frontend/` = Vite + React + TypeScript + Tailwind) with a 3-pane layout, capability-driven controls, EN/PL localization, mouse stage, `ipc.rs` command handlers, and a dedicated HID++ worker thread feeding `lxhub://event` updates. |

## Device Categories

- **Mice** live in `devices/*.toml` and use HID++ 2.0 / 4.2 over `/dev/hidraw*` for DPI, polling (including extended report rate `0x8061` up to 2000 Hz), assignments, onboard profiles and lighting. All nineteen supported mouse models ship bundled local SVG schematics in the GUI, including the full G502 family (Proteus Spectrum, HERO, LIGHTSPEED, G502 X, G502 X LIGHTSPEED, G502 X PLUS); a remote `photo_url` remains supported as an optional override but no descriptor uses one.
- **Audio** lives in `devices/audio/*.toml`. Headsets expose a 5-band EQ (`80 / 240 / 750 / 2200 / 6600 Hz`, `-12` to `+12 dB`) applied through a managed per-device PipeWire filter-chain graph, plus explicit sink/source routing and playback volume/mute. PipeWire/PulseAudio mixer support covers controls not exposed over HID++ and devices without a HID++ interface such as the Blue Yeti.
- **Keyboards** live in `devices/keyboards/*.toml`. HID++ support covers Game Mode (`0x4522`), G-Keys (`0x8010`), M-Keys (`0x8020`), brightness/effects through `ColorLedEffects` (`0x8070`) and basic per-key RGB (`0x8081`). Descriptors may declare non-HID++ devices such as the G213 (GLightsync, no Game Mode/G-keys/per-key RGB), which is recognized as descriptor-only rather than exposing HID++ controls.

The UI is capability-driven: unsupported features are hidden based on descriptor data and live HID++ probing. Keyboard HID++ handlers are covered by mock-transport tests; physical-hardware verification varies by model.

## Wireless receivers (LIGHTSPEED / Unifying / Bolt)

- A receiver hidraw node (`receiver_pids` such as `0xc547`, `0xc539`, `0xc53a`, `0xc548`) is not a mouse: HID++ at device index `0xFF` reaches only the dongle. `lxhub-hidpp::receiver` reads the pairing table over HID++ 1.0 RAP (`0x02` count, `0xB5` pairing and name records; Bolt uses `0x50 + slot` pairing info and `0x60 + slot` codenames) and pings each paired slot to determine online state.
- `lxhub-gui` expands each online slot into its own `DeviceEntry`/`DeviceView` with selector `receiver:<hidraw-path>:<slot>` and `device_index` `1..=6`. `Command::SelectDevice` carries the index; `Session` opens the hidraw node with that HID++ device index, resolves the descriptor from the slot's HID++ device name and reports `connection = "receiver"`. Offline/sleeping slots get short timeouts and are skipped so discovery and other slots are never blocked. Direct USB/Bluetooth devices keep index `0xFF` and their existing behaviour.
- udev rules already cover receiver PIDs through `receiver_pids` in the descriptors, so no permission change is needed for receiver nodes.

## Automation, Macros and Updates

- The GUI embeds the automation runtime: persisted rules match the Valve GSI game name (delivered as window-title context) to onboard profiles or live lighting. Process and Steam app ID triggers require focused-window detection, which is not wired yet and is disabled in the rule editor.
- Live lighting includes colour wave, DPI state, PipeWire screen/audio sampling and GSI game state; the GSI HTTP listener binds to loopback only and reports bind/port collisions in the UI.
- Macro library CRUD, passive recording and Button Spy run locally. Macro playback and input grabbing are **not implemented yet**, so stored macro button bindings are not executed.
- The update checker contacts GitHub Releases only when the user clicks it. Desktop notifications are opt-in and use the local freedesktop D-Bus service.

## UI and Development Modes

- English is the default UI language and Polish is available through a persistent switcher stored under `lxhub.language`.
- `LXHUB_DEMO_DEVICE=<model-id>` (or `1`) swaps the HID++ worker for a virtual demo device (crates/lxhub-gui/src/demo.rs) that serves the same worker commands/events from a real descriptor with synthetic profiles and DPI stages; unset or `0`/`off` keeps real hardware. Used for UI previews, screenshots and automated UI tests without a Logitech device.
- The mouse visual calibration overlay is development-only. The frontend gates it with `import.meta.env.DEV`, while the corresponding Tauri commands are gated with `#[cfg(debug_assertions)]`; neither is exposed in production builds.

## Permissions

`udev/70-lx-hub.rules` is generated from all descriptors under `devices/`, `devices/audio/` and `devices/keyboards/` using `cargo run -p lxhub-daemon --example gen_udev`. It scopes `/dev/hidraw*` access strictly to the declared Logitech VID/PIDs.

## Recommended Build Order

1. `lxhub-core` + `lxhub-devices` (domain types, TOML loader, unit tests for all categories)
2. `lxhub-hidpp` + `lxhub-audio` (HID++ transport and feature handlers, audio profiles/EQ/mixer)
3. `lxhub-cli` (end-to-end verification on available hardware)
4. `lxhub-gui` (Tauri v2 3-pane app with mouse, audio, keyboard, diagnostics, settings and about pages)
5. `lxhub-daemon` (shared live lighting, macro planner/input capture, GSI/rules, udev generation) embedded by `lxhub-gui`
