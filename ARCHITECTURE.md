# LX-Hub Next Architecture (Rust + Tauri v2)

## Workspace Crates

| Crate | Responsibility |
|---|---|
| `crates/lxhub-core` | Central brand constants, hardware-agnostic domain models (DPI, buttons, profiles, macros, capabilities). |
| `crates/lxhub-hidpp` | Clean-room HID++ 2.0 / 4.2 transport over Linux `/dev/hidraw*`, feature discovery, onboard memory codecs & CRC-16. |
| `crates/lxhub-devices` | Declarative `devices/*.toml` schema & loader so any Logitech/HID++ mouse family can be added without modifying core code. |
| `crates/lxhub-daemon` | Background engine: live lighting effects (PipeWire screen, audio, Valve GSI, Proton bridge), app macros (`uinput`), active-window/Steam rules, D-Bus IPC. |
| `crates/lxhub-cli` | Fast `lxhub` CLI binary (device listing, diagnostics, profiles, DPI, bindings, backup/restore). |
| `crates/lxhub-gui` | Native Tauri v2 desktop app (`frontend/` = Vite + React + TypeScript + Tailwind) with a 3-pane layout, vector mouse stage, `ipc.rs` command handlers, and a dedicated HID++ worker thread feeding `lxhub://event` updates. |

## Recommended Build Order (for DeepSeek)
1. `lxhub-core` + `lxhub-devices` (domain types, TOML loader, unit tests)
2. `lxhub-hidpp` (hidraw transport, IRoot/IFeatureSet, DPI/report rate/battery/onboard memory)
3. `lxhub-cli` (end-to-end verification on real mouse hardware)
4. `lxhub-gui` (Tauri v2 3-pane app: Sensitivity, Assignments, Profiles, Lighting, Diagnostics, Devices, About)
5. `lxhub-daemon` (live lighting, macros, window/game rules, tray/autostart)
