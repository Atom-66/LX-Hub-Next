<div align="center">

# LX-Hub

**A native, clean-room Logitech G HUB alternative for Linux — Rust + Tauri v2.**

[![License: GPL-3.0-or-later](https://img.shields.io/badge/license-GPL--3.0--or--later-blue.svg)](LICENSE)
[![CI](https://github.com/Atom-66/LX-Hub-Next/actions/workflows/ci.yml/badge.svg)](https://github.com/Atom-66/LX-Hub-Next/actions/workflows/ci.yml)
[![Website](https://img.shields.io/badge/website-atomicmc.pl-22d3ee.svg)](https://atomicmc.pl)

</div>

LX-Hub drives Logitech HID++ 2.0 / 4.2 mice directly over Linux `/dev/hidraw*` — no proprietary daemon, no cloud account and no telemetry. It ships a fast CLI (`lxhub`) and a native **Tauri v2** desktop app (`lxhub-gui`) with a 3-pane hardware-studio layout.

## Features

- **HID++ 2.0 / 4.2 transport** — clean-room short (7-byte) and long (20-byte) framing with `IRoot` / `IFeatureSet` discovery and request/response matching.
- **DPI ruler** — interactive sensitivity-stage editor with draggable glowing nodes across the sensor's full range, plus numeric steppers.
- **Polling rate** — read and set 125 / 250 / 500 / 1000 Hz through `AdjustableReportRate` (`0x8060`).
- **Assignments & G-Shift** — editable Primary and G-Shift layers covering mouse buttons/clicks, media keys, keyboard combos, macros and hardware DPI/profile actions.
- **Onboard profiles** — read, decode, back up, restore and encode profile formats 2, 3 and 4 (CRC-16/CCITT-FALSE, sector read/write).
- **Live lighting** — animated effects driven by color wave, DPI state, PipeWire screen/audio sampling and a Valve GSI HTTP server on `127.0.0.1`.
- **Diagnostics** — privacy-safe hardware / HID++ / udev report with one-click copy; no serial numbers or raw descriptor dumps.
- **Modular TOML mice** — every model lives in `devices/*.toml`; add a new Logitech mouse without touching core code.
- **Never fakes hardware** — Lighting is hidden when `rgb_zones = 0`, Battery when `!has_battery`, G-Shift when `!has_gshift`.

## Supported mice

All models share vendor ID `0x046d` (Logitech) and support 125 / 250 / 500 / 1000 Hz polling.

| Model | USB PID | Wireless / Receiver | Buttons | DPI range | Profiles | RGB | Battery | G-Shift |
|---|---|---|---|---|---|---|---|---|
| Logitech G502 HERO | `0xc08b` | — | 11 | 100–25,600 | 5 | 2 zones | No | Yes |
| Logitech G502 LIGHTSPEED | `0xc08d` | `0x407f` / `0xc539`, `0xc53a` | 11 | 100–25,600 | 5 | 2 zones | Yes | Yes |
| Logitech G502 Proteus Spectrum | `0xc332` | — | 11 | 200–12,000 | 3 | 2 zones | No | Yes |
| Logitech G502 X | `0xc099` | — | 11 | 100–25,600 | 5 | — | No | Yes |
| Logitech G502 X LIGHTSPEED | `0xc098` | `0x409f` / `0xc547`, `0xc53a` | 11 | 100–25,600 | 5 | — | Yes | Yes |
| Logitech G502 X PLUS | `0xc095` | `0x4099` / `0xc547`, `0xc53a` | 11 | 100–25,600 | 5 | 8 zones | Yes | Yes |

> Multi-interface mice expose several hidraw nodes; LX-Hub parses each `device/report_descriptor` and only binds the node that carries the HID++ vendor usage page (`0xFF00`, reports `0x10`/`0x11`).

## Architecture

| Crate | Responsibility |
|---|---|
| `crates/lxhub-core` | Brand constants and hardware-agnostic domain models (DPI, buttons, profiles, macros, capabilities). |
| `crates/lxhub-hidpp` | Clean-room HID++ 2.0 / 4.2 transport over `/dev/hidraw*`, feature discovery, onboard memory codecs, CRC-16. |
| `crates/lxhub-devices` | Declarative `devices/*.toml` schema and registry loader. |
| `crates/lxhub-daemon` | Live lighting, `uinput` macros, window/game rules, Valve GSI, D-Bus IPC and udev rule generation. |
| `crates/lxhub-cli` | The `lxhub` command-line tool. |
| `crates/lxhub-gui` | Tauri v2 desktop app (Vite + React + TypeScript + Tailwind) with a dedicated HID++ worker thread. |

See [`ARCHITECTURE.md`](ARCHITECTURE.md) for the full breakdown.

## Requirements

- Linux with a HID++ capable Logitech mouse.
- Rust — edition 2024 toolchain (1.94+).
- Node.js 20+ with `npm` (to build the GUI frontend).
- Tauri v2 system libraries: `webkit2gtk-4.1`, `gtk3`, `libappindicator-gtk3` (or `libayatana-appindicator`), `librsvg`.

## Installation

### Arch Linux (AUR)

```bash
yay -S lxhub-git
```

### One-line installer

```bash
curl -fsSL https://raw.githubusercontent.com/Atom-66/LX-Hub-Next/main/install.sh | bash
```

The installer builds `lxhub` and `lxhub-gui`, installs the desktop entry and icon, and installs the scoped udev rules. Run it from a checkout to build locally, or pass `--uninstall` to remove everything:

```bash
./install.sh --uninstall
```

### Build from source

```bash
git clone https://github.com/Atom-66/LX-Hub-Next.git
cd LX-Hub-Next

# 1. Build the GUI frontend
npm --prefix crates/lxhub-gui/frontend ci
npm --prefix crates/lxhub-gui/frontend run build

# 2. Build the Rust workspace
cargo build --release --workspace

# 3. Install
./install.sh --no-build
```

## udev setup

HID++ access needs read/write permission on the matching `hidraw*` nodes. The rule set in [`udev/70-lx-hub.rules`](udev/70-lx-hub.rules) is scoped strictly to the VID/PIDs declared in `devices/*.toml`, so unrelated HID hardware is never touched:

```bash
sudo install -Dm644 udev/70-lx-hub.rules /etc/udev/rules.d/70-lx-hub.rules
sudo udevadm control --reload-rules
sudo udevadm trigger
# Replug the mouse (or log out/in) to apply the new group and uaccess permissions.
```

## CLI examples

```bash
lxhub devices                      # list hidraw nodes, HID++ capability and matched model
lxhub diagnose                     # privacy-safe hardware / HID++ / udev report
lxhub info                         # name, firmware, battery, onboard profile descriptor
lxhub dpi --list                   # list supported DPI values
lxhub dpi 1600                     # set sensor DPI
lxhub rate 1000                    # set polling rate (Hz)
lxhub profiles                     # list onboard profile sectors
lxhub profiles --sector 0x0001     # decode a single profile sector as JSON
lxhub backup mouse-backup.json     # back up onboard profiles
lxhub restore mouse-backup.json    # restore onboard profiles
```

Pass `--device /dev/hidraw3` to target a specific node.

## Adding a new mouse

No core code changes are required — drop a descriptor into `devices/<model>.toml`. See [`docs/adding-a-mouse.md`](docs/adding-a-mouse.md) for the full walkthrough.

## Privacy

LX-Hub has **zero telemetry and zero analytics** and never contacts a network service for normal operation. The optional Valve GSI server binds to `127.0.0.1` only. See [`NOTICE.md`](NOTICE.md).

## License & non-affiliation

LX-Hub is free software licensed under **GPL-3.0-or-later** (see [`LICENSE`](LICENSE)).

LX-Hub is an independent project by **ATOM (Atom-66)** and is **not affiliated with, endorsed by, or sponsored by Logitech** or **Valve**. "Logitech", "G", "LIGHTSPEED", "G502" and "G HUB" are trademarks of their respective owners; "Steam" is a trademark of Valve Corporation. See [`NOTICE.md`](NOTICE.md) for details.
