<div align="center">

<img src="website/logo.svg" width="140" alt="LX-Hub-Next logo" />

# LX-Hub-Next

**A native, clean-room Logitech G HUB alternative for Linux — Rust + Tauri v2.**

[![License: GPL-3.0-or-later](https://img.shields.io/badge/license-GPL--3.0--or--later-blue.svg)](LICENSE)
[![CI](https://github.com/Atom-66/LX-Hub-Next/actions/workflows/ci.yml/badge.svg)](https://github.com/Atom-66/LX-Hub-Next/actions/workflows/ci.yml)
[![Website](https://img.shields.io/badge/website-lxhub.atomcode.pl-22d3ee.svg)](https://lxhub.atomcode.pl/)

</div>

LX-Hub-Next controls supported Logitech HID++ 2.0 / 4.2 mice, audio devices (headsets and microphones through PipeWire with a managed filter-chain EQ graph), and G-series keyboards directly on Linux — no proprietary daemon, no cloud account and no background telemetry. It ships a fast CLI (`lxhub`) and a native **Tauri v2** desktop app (`lxhub-gui`) with a 3-pane hardware-studio layout.

## Instalacja jedną komendą (Linux)

Bez klonowania repozytorium, bez ręcznego budowania i bez AUR:

```bash
curl -fsSL https://lxhub.atomcode.pl/install.sh | bash
```

Instalator pobiera najnowsze stabilne wydanie z GitHub Releases, weryfikuje podpis
Ed25519 sum kontrolnych i SHA-256 pakietu, wybiera natywny format (Arch/Garuda/CachyOS/
EndeavourOS/Manjaro: `.pkg.tar.zst` przez `pacman`; Fedora: `.rpm`; Debian/Ubuntu: `.deb`;
gdzie indziej AppImage), instaluje ikony, skróty i regułę udev, bezpiecznie migruje starsze
instalacje i zachowuje konfigurację użytkownika. Aktualizacja = ponowne uruchomienie tej
samej komendy.

```bash
# odinstalowanie (zostawia konfigurację i dane):
curl -fsSL https://lxhub.atomcode.pl/install.sh | bash -s -- --uninstall
# odinstalowanie z konfiguracją, cache i danymi:
curl -fsSL https://lxhub.atomcode.pl/install.sh | bash -s -- --uninstall --purge
```

Skrypt jest publiczny i można go przejrzeć przed uruchomieniem pod adresem
<https://lxhub.atomcode.pl/install.sh>. Polska instrukcja krok po kroku:
[`docs/instalacja.md`](docs/instalacja.md).

## Features

- **HID++ 2.0 / 4.2 transport** — clean-room short (7-byte) and long (20-byte) framing with `IRoot` / `IFeatureSet` discovery and request/response matching. **Wireless receivers (LIGHTSPEED / Unifying / Nano / Bolt)** are enumerated slot by slot: the receiver node is queried through HID++ 1.0 registers (`0x02` pairing count, `0xB5` pairing/name records, Bolt `0x50`/`0x60` sub-registers) and each paired, online slot becomes its own device entry (`receiver:<hidraw>:<slot>`) addressed with its HID++ device index `1..=6`; descriptor resolution uses the slot's HID++ name, snapshots report `connection = "receiver"`, DPI/profiles/RGB/battery work independently per slot, and offline or sleeping slots are skipped with short timeouts so they never block discovery. Direct USB/Bluetooth devices keep device index `0xFF`.
- **DPI ruler** — interactive sensitivity-stage editor with draggable glowing nodes across the sensor's full range, default and sniper markers, numeric steppers, and per-stage add/remove/reset controls. DPI and onboard-profile access follow the public HID++ wire layout (`0x2201`/`0x2202` short/long report split, sensor-0 echo checks, capability-gated X/Y/LOD writes; `0x8100` short accessor and long memory-transfer reports). On mice with writable onboard profiles (G502 X family) a DPI change is written into the current `0x8100` profile stage and applied by re-selecting the profile instead of a temporary sensor write, and macro/binding writes capture the live DPI stage first so the active sensitivity never jumps to the profile's default stage.
- **Polling rate** — read and set supported rates through `AdjustableReportRate` (`0x8060`) and extended report rate (`0x8061`), from 125 Hz up to 1000 Hz on most gaming mice and up to 2000 Hz where the descriptor/device supports it.
- **Assignments & G-Shift** — editable Primary and G-Shift layers covering mouse buttons/clicks, media keys, keyboard combos (including Numpad) and hardware DPI/profile actions. Onboard profiles are written into a sealed CRC-16 directory, verified by full readback (button bindings, DPI ladder and active stage, name, polling rate and lighting effect, plus directory CRC/terminator/entries) and reloaded by re-selecting the active profile. On a fresh mouse migration copies every available factory slot into the user catalog, and when a valid user directory already exists it is preserved — the migrated ROM profile is written to the first free slot without discarding existing entries (hopping to another enabled profile and back when one exists, otherwise a host→onboard round trip) so the mouse applies changes immediately; fresh mice are migrated automatically from the read-only factory profile to a writable user profile. Mice exposing HID++ ReprogControlsV4 (`0x1b04`) also support control-ID inspection (`lxhub controls`) and runtime remapping of mouse/media actions. Software macros can be bound to any physical button on either layer: the application stores the macro binding locally, writes a reserved trigger marker to onboard memory and restores the previous hardware action when the macro is unbound.
- **Onboard profiles** — read, decode, copy, export, import, auto-initialize empty slots, back up, restore and encode profile formats 2, 3, 4 and 5 (CRC-16/CCITT-FALSE, sector read/write, sealed and validated profile directory with allowed-sector/duplicate/enabled checks). Delete, copy, import, create, initialize and restore work on a fresh mouse by migrating it first. Every write is confirmed by readback and rolled back to the previous valid sector/directory on failure. Exported profiles use a native LX-Hub-Next file, with `.g502profile` import support.
- **Audio & PipeWire** — 5-band equalizer matching Logitech G HUB's curve (`80 / 240 / 750 / 2200 / 6600 Hz`, bipolar `-12` to `+12 dB`) loaded live into the running PipeWire daemon through `pw-cli` without overwriting user PipeWire configuration. The Equalizer page pairs a live frequency-response chart with draggable bands, an explicit on/off toggle, and a filter chain that routes playback streams from the selected physical sink only while that sink is the system default output; switching the system default to another device, disabling the equalizer, a flat curve, disconnect or exit terminates the `pw-cli` helper, removes the virtual sink and returns active streams to the current default output. Selected sink/source, EQ profile, curve and enabled state are restored after reconnect and app restart. Explicit sink/source routing, playback volume/mute, sidetone, microphone gain/mute and supported auto-sleep controls are available; a `pactl` PipeWire/PulseAudio mixer fallback covers controls not exposed over HID++ and devices without a HID++ interface.
- **G-series keyboards** — HID++ Game Mode (`0x4522`), G-Keys (`0x8010`), M-Keys (`0x8020`), RGB effects through `ColorLedEffects` (`0x8070`) / `RgbEffects` (`0x8071`), hardware brightness through `BrightnessControl` (`0x8040`, with RGB colour-scaling fallback when absent), full `Backlight2` (`0x1982` v3+ read-modify-write modes, PowerSave, fade timers, readback verification and backlight-only keyboards without RGB) and complete per-key RGB through `0x8081` (presence pages, chunked single-value frames, echo validation, Busy retry, 0x8071 software-control base/claim with 8 ms pacing/unit-ID lease) or the legacy `0x8080` raw-report fallback, with per-key colours persisted in `lighting.json`; shown only when the device exposes the capability. Unsupported effects or zones are disabled/ignored without sending invalid frames. Protocol handlers are covered by mock-transport tests; physical-hardware verification varies by model.
- **Strict capability-driven UI** — unsupported controls are hidden instead of being faked. Lighting is hidden when neither RGB zones nor per-key RGB are exposed, battery when `!has_battery`, G-Shift when `!has_gshift`, and keyboard/audio controls follow live or descriptor capabilities.
- **Universal device asset manager & live lighting preview** — real Logitech G HUB device renders, button marker metadata and model-specific RGB zone masks drive every visual surface. The app fetches packs at the user's request from the public asset mirror (`https://assets.openlogi.org`, validated by size/SHA-256 and image dimensions) into a per-user cache (`$XDG_DATA_HOME/lxhub/assets`) or imports them from a local G HUB installation, serves them offline through a restricted `lxasset://` protocol, and never redistributes them in source or release artifacts. Each RGB zone has an original mask aligned to the physical light guide; the preview paints per-zone colour, brightness, effect and period (off, static, breathing, cycle, wave) at a throttled 30 fps loop, clicking a lit area selects that zone, and SVG/PNG masks scale with the device box so window resizing never drifts. Button pages show real front + side renders with clickable hotspots taken from Logitech's button metadata; keyboards use the same engine on their Lighting page. Devices without physical lighting never show the tab. Settings → Device visuals offers **Refresh asset packs** and **Import** from a local G HUB depot/extracted folder; proxy/offline use is supported after the first sync. Models whose markers or lighting zones still need hardware verification keep `partial` status and are tracked in [`docs/device-assets.md`](docs/device-assets.md).
- **Localization** — English is the default interface language; Polish is available from a persistent switcher (saved under `lxhub.language`).
- **Automation & live lighting** — animated effects driven by color wave, DPI state, PipeWire screen/audio sampling and a Valve GSI HTTP server on `127.0.0.1`. Rules can match the GSI game name to switch onboard profiles or lighting; focused-window detection is not wired yet, so process and Steam app ID triggers are schema-only and disabled in the UI.
- **Manual save bar and dirty-state workflow** — every configuration screen shares one consistent save toolbar beneath the top bar with a status indicator (**All changes saved** / **Unsaved changes** / **Saved**), a **Save** button and a **Discard changes** button. Edits on the Sensitivity (DPI, report rate, SmartShift, wheel, DPI stages), Assignments (actions and key shortcuts), Macros (editor draft and macro button bindings), Lighting/RGB (mouse zones and keyboard zone/per-key brightness), Profiles (create/delete/copy/import/init/restore operations), Automation (enabled, live lighting, GSI and rule form), Equalizer, Microphone, Game Mode and global Settings (language, autostart, desktop notifications) screens stay staged and are only written to disk/device after pressing **Save**; **Discard changes** restores the last committed state. Switching tabs, changing device or activating another profile with unsaved edits opens a confirmation dialog with **Save**, **Discard changes** and **Cancel**, and closing the window with unsaved edits asks the same question before hiding to the tray/exiting. A successful save applies the configuration, shows a **Saved** confirmation and returns the toolbar to the inactive state.
- **Macro playback & editor** — the local library stores macros in `$XDG_CONFIG_HOME/lx-hub/macros.json` with backward-compatible legacy step migration. The editor offers all four G HUB playback modes (**No Repeat** — the default for new macros, **Repeat While Holding**, **Toggle**, **Sequence** with On Press / While Held / On Release phases), explicit Key Down / Key Up / Key Tap / Mouse Button / Scroll / Delay / Text steps, step reordering and removal, key-combination capture, inline delay editing, delay cleanup, and live recording with actual or fixed delays. Every row in the **Saved macros** list has a direct red **Delete** button; deleting a macro also persists the removal to `macros.json`, removes every matching binding from `macro-bindings.json`, restores the previous hardware action (or disables the slot) on the active profile, updates the trigger list and shows a confirmation toast. Legacy or corrupted/incomplete entries in either file are recovered tolerantly (with a **Damaged** badge) and can still be deleted without locking the library. If `macro-bindings.json` is completely unreadable, deleting a macro preserves the damaged file as a timestamped `.corrupt` backup and writes a clean empty bindings table so stale bindings cannot return after restart. Playback runs on a dedicated engine that emits real Linux input events through a virtual `/dev/uinput` device; clicks are always `DOWN → hold → UP`, pressed keys are always released on stop/release/error/shutdown, repeating modes enforce a minimum 50 ms interval plus hard iteration/duration safety caps, and the virtual devices are excluded from the trigger listener by non-Logitech vendor id, name prefix and sysfs path so a macro can never trigger itself. An emergency **Stop macros** button (top bar, Macros page and tray) and the global `Ctrl+Alt+Shift+F12` shortcut immediately stop all active macros and release every held virtual key/button; macros also stop on app exit, profile switch, macro edit/delete and device disconnect. The **Macro binding** card uses a themed physical-button picker for Primary/G-Shift, shows the currently assigned macro or hardware action, and supports assigning, replacing and unbinding without losing the previous hardware binding. Basic mouse control, DPI, lighting and button assignments use HID++ over hidraw only and never open `/dev/input/event*` or `/dev/uinput`; the optional macro listener/uinput path is probed and started only on demand when recording, Button Spy, macro trigger playback or a macro test is requested. When macro triggers are active, the listener grabs only Logitech keyboard event nodes whose `EV_KEY` bitmap can emit an active marker key; physical pointer nodes (`EV_REL` / `INPUT_PROP_POINTER`) are never grabbed, so the desktop keeps applying the mouse's per-device settings, and non-marker keys (including media keys) are forwarded through a keyboard-only virtual proxy (`EV_KEY`, no relative axes or pointer property). The packaged udev rules grant active-seat `uaccess` automatically (no `input` group membership or manual `usermod` needed); if optional macro access is missing, the UI reports the concrete permission problem without blocking basic device features or library editing.
- **Automatic updates & notifications** — checks GitHub Releases after startup and every 6 hours in the background, with stable and prerelease channels, a discreet in-app banner and a Settings update card showing current/available versions, release notes and download/install progress. Settings control automatic checking, downloading and installing; downloads are cancellable and verified. AppImage installs use the signed Tauri Updater (minisign signatures, cached package, atomic replace, previous-AppImage backup and rollback); official Arch/Deb/RPM packages installed by the one-command installer download the release package, verify its SHA-256 checksum and format, and install it through `pkexec` plus the system package manager (`pacman`/`apt-get`/`dnf`), showing clear progress/errors and the exact manual command; AUR/source installs show the package-manager command instead of bypassing it. Optional freedesktop desktop notifications via D-Bus announce profile and DPI stage changes.
- **Diagnostics** — privacy-safe hardware / HID++ / udev report with one-click copy; no serial numbers or raw descriptor dumps. Run `RUST_LOG=debug lxhub-gui` (or the CLI, e.g. `RUST_LOG=debug lxhub dpi 800`) to print every raw HID++ TX/RX frame as hex to stderr, including `0x2201`/`0x2202` DPI reads/writes and `0x8100` onboard-profile reads/writes; `assign_binding` adds `assign_binding` / `dpi` / `0x8100` summary lines so a physical G502 X can be verified frame by frame.
- **Modular TOML descriptors** — devices live in `devices/*.toml` (mice), `devices/audio/*.toml` (audio) and `devices/keyboards/*.toml` (keyboards); add a supported model without touching core code.

## Supported devices

The registry contains **32 descriptors** — **19 mice**, **6 audio devices** and **7 keyboards**. Capabilities below are read directly from the TOML descriptors; the UI hides anything a device does not advertise.

| Category | Descriptor location | Count | Notes |
|---|---|---:|---|
| Mice | `devices/*.toml` | 19 | HID++ 2.0 / 4.2 gaming and MX mice. |
| Audio | `devices/audio/*.toml` | 6 | 5 headsets with 5-band EQ plus the Blue Yeti microphone. |
| Keyboards | `devices/keyboards/*.toml` | 7 | G-series keyboards; G213 uses the legacy 0x8080 per-key stream. |

All descriptors use Logitech vendor ID `0x046d`. Polling rates come from each file: most gaming mice support `125 / 250 / 500 / 1000 Hz`, the G PRO X SUPERLIGHT 2 adds `2000 Hz` through `0x8061`, and the MX models use `125 Hz`. Every mouse descriptor declares its physical button inventory in `[[buttons]]`. Visual metadata lives under `[visual]`: either a bundled redistribution-licensed photograph with credit (`status = "partial" | "verified"`, e.g. the CC BY 4.0 MX Master 3S pack) or `status = "needs_asset"` with a reason; at runtime the asset manager resolves the matching G HUB depot by USB/wireless PID (with verified variant aliases such as `g502-proteus-spectrum` → `g502_core/g502_spectrum`) and merges its cached render, button markers and the original zone masks from `crates/lxhub-gui/assets/lighting-layouts.json`. See [`docs/device-assets.md`](docs/device-assets.md) for the asset-manager schema, cache layout, import rules, mask coverage, validation and audit.

### Mice

| Model | Descriptor | USB PID(s) | Wireless / receiver | Buttons | DPI range | Profiles | RGB | Battery | Shift |
|---|---|---|---|---|---:|---|---:|---|---|---|
| Logitech G203 LIGHTSYNC | `devices/g203-lightsync.toml` | `0xc092` | — | 6 | 200–8,000 | 1 | 1 zone | No | G-Shift |
| Logitech G305 LIGHTSPEED | `devices/g305-lightspeed.toml` | — | `0x4074` / `0xc539`, `0xc53a` | 6 | 200–12,000 | 1 | 1 zone | Yes | G-Shift |
| Logitech G403 HERO | `devices/g403-hero.toml` | `0xc08f` | — | 6 | 100–16,000 | 1 | 2 zones | No | G-Shift |
| Logitech G502 HERO | `devices/g502-hero.toml` | `0xc08b` | — | 11 | 100–25,600 | 5 | 2 zones | No | G-Shift |
| Logitech G502 LIGHTSPEED | `devices/g502-lightspeed.toml` | `0xc08d` | `0x407f` / `0xc539`, `0xc53a` | 11 | 100–25,600 | 5 | 2 zones | Yes | G-Shift |
| Logitech G502 Proteus Spectrum | `devices/g502-proteus-spectrum.toml` | `0xc332` | — | 11 | 200–12,000 | 3 | 2 zones | No | G-Shift |
| Logitech G502 X | `devices/g502x.toml` | `0xc099` | — | 11 | 100–25,600 | 5 | — | No | G-Shift |
| Logitech G502 X LIGHTSPEED | `devices/g502x-lightspeed.toml` | `0xc098` | `0x409f` / `0xc547`, `0xc53a` | 11 | 100–25,600 | 5 | — | Yes | G-Shift |
| Logitech G502 X PLUS | `devices/g502x-plus.toml` | `0xc095` | `0x4099` / `0xc547`, `0xc53a` | 11 | 100–25,600 | 5 | 8 zones | Yes | G-Shift |
| Logitech G604 LIGHTSPEED | `devices/g604-lightspeed.toml` | — | `0x4085` / `0xc539`, `0xc53a` | 15 | 100–16,000 | 1 | — | Yes | G-Shift |
| Logitech G703 LIGHTSPEED | `devices/g703-lightspeed.toml` | `0xc090` | `0x4086` / `0xc539`, `0xc53a` | 6 | 100–16,000 | 1 | 2 zones | Yes | G-Shift |
| Logitech G903 HERO | `devices/g903-hero.toml` | `0xc091` | `0x4087` / `0xc539`, `0xc53a` | 11 | 100–16,000 | 1 | 2 zones | Yes | G-Shift |
| Logitech G PRO Wireless | `devices/g-pro-wireless.toml` | `0xc088` | `0x4079` / `0xc539`, `0xc53a` | 8 | 100–16,000 | 1 | 1 zone | Yes | G-Shift |
| Logitech G PRO X SUPERLIGHT | `devices/g-pro-x-superlight.toml` | `0xc094` | `0x4093` / `0xc547`, `0xc53a` | 5 | 100–25,600 | 1 | — | Yes | G-Shift |
| Logitech G PRO X SUPERLIGHT 2 | `devices/g-pro-x-superlight-2.toml` | `0xc09b` | — / `0xc547`, `0xc53a` | 5 | 100–32,000 | 1 | — | Yes | G-Shift |
| Logitech MX Master 3 | `devices/mx-master-3.toml` | — | `0x4082` / `0xc52b`, `0xc548` | 7 | 200–4,000 | 1 | — | Yes | SmartShift |
| Logitech MX Master 3S | `devices/mx-master-3s.toml` | — | `0xb034` / `0xc548` | 7 | 200–8,000 | 1 | — | Yes | SmartShift |
| Logitech MX Anywhere 3S | `devices/mx-anywhere-3s.toml` | — | `0xb037` / `0xc548` | 6 | 200–8,000 | 1 | — | Yes | SmartShift |
| Logitech MX Vertical | `devices/mx-vertical.toml` | `0xc08a` | `0x407b` / `0xc52b` | 4 | 200–4,000 | 1 | — | Yes | — |

> Multi-interface mice expose several hidraw nodes; LX-Hub-Next parses each `device/report_descriptor` and only binds the node that carries the HID++ vendor usage page (`0xFF00`, reports `0x10`/`0x11`).

### Audio

The five headsets expose a 5-band equalizer (`80 / 240 / 750 / 2200 / 6600 Hz`, `-12` to `+12 dB`) applied through a managed per-device PipeWire filter-chain graph rather than by writing DAC firmware. The Blue Yeti is a microphone with no EQ; its microphone gain and mute are handled through the PipeWire/PulseAudio mixer.

| Model | Descriptor | Category | USB PID | Battery | EQ | Sidetone | Mic gain | Mic mute | Auto-sleep |
|---|---|---|---|---|---|---|---|---|---|
| Blue Yeti | `devices/audio/blue-yeti.toml` | Microphone | `0x0ab7` | No | — | No | Yes | Yes | No |
| Logitech G PRO X Gaming Headset | `devices/audio/g-pro-x-headset.toml` | Headset | `0x0aaa` | No | 5-band | Yes | Yes | Yes | No |
| Logitech G PRO X 2 LIGHTSPEED | `devices/audio/g-pro-x-2.toml` | Headset | `0x0af7` | No | 5-band | No | Yes | Yes | No |
| Logitech G535 LIGHTSPEED | `devices/audio/g535-lightspeed.toml` | Headset | `0x0ac4` | Yes | 5-band | Yes | Yes | Yes | Yes |
| Logitech G733 LIGHTSPEED | `devices/audio/g733-lightspeed.toml` | Headset | `0x0ab5` | Yes | 5-band | Yes | Yes | Yes | No |
| Logitech G935 Wireless | `devices/audio/g935-wireless.toml` | Headset | `0x0a87` | Yes | 5-band | Yes | Yes | Yes | No |

> G PRO X 2 LIGHTSPEED battery, sidetone and auto-sleep live behind Logitech's 64-byte Centurion bridge protocol (`0x51`), which LX-Hub-Next does not speak; only the PipeWire-backed equalizer and mixer microphone controls are advertised.

### Keyboards

| Model | Descriptor | USB PID | Receiver PID | Battery | Layout | Per-key RGB | Game Mode | G-Keys |
|---|---|---|---|---|---:|---|---|---|---:|
| Logitech G213 | `devices/keyboards/g213.toml` | `0xc336` | — | No | Full | Yes (0x8080) | No | 0 |
| Logitech G512 | `devices/keyboards/g512.toml` | `0xc342` | — | No | Full | Yes | Yes | 0 |
| Logitech G513 | `devices/keyboards/g513.toml` | `0xc33c` | — | No | Full | Yes | Yes | 0 |
| Logitech G815 LIGHTSPEED | `devices/keyboards/g815.toml` | `0xc33f` | — | No | Full | Yes | Yes | 5 |
| Logitech G915 LIGHTSPEED | `devices/keyboards/g915-lightspeed.toml` | `0xc33e` | `0xc541`, `0xc547` | Yes | Full | Yes | Yes | 5 |
| Logitech G915 TKL LIGHTSPEED | `devices/keyboards/g915-tkl.toml` | `0xc343` | `0xc545` | Yes | TKL | Yes | Yes | 0 |
| Logitech G PRO X Keyboard | `devices/keyboards/g-pro-keyboard.toml` | `0xc339` | — | No | TKL | Yes | Yes | 0 |

> The G213 is a 5-zone board whose older firmware exposes the legacy HID++ 0x8080 whole-keyboard per-key stream (no Game Mode or G-keys). The G PRO X Keyboard descriptor is shared by wired G PRO / G PRO X keyboards in the same PID family. M-Keys (`0x8020`) are implemented in the HID++ handler set and device API; descriptors do not declare an M-key count, so the live probe drives the M-key surface. Per-key RGB is exposed at runtime through 0x8081 (device-reported zones, chunked single-value frames under 0x8071 control) or the 0x8080 fallback for keyboards that expose only the older feature; descriptors with `per_key_rgb = true` declare the capability as a baseline.

## Architecture

| Crate | Responsibility |
|---|---|
| `crates/lxhub-core` | Brand constants and hardware-agnostic domain models (DPI, buttons, profiles, macros, capabilities, audio EQ math). |
| `crates/lxhub-hidpp` | Clean-room HID++ 2.0 / 4.2 transport over `/dev/hidraw*`, feature discovery, onboard memory codecs, CRC-16, and mouse/keyboard feature handlers. |
| `crates/lxhub-audio` | Audio device profiles, HID++ headset handlers, PipeWire filter-chain EQ generation, and `pactl` mixer support. |
| `crates/lxhub-devices` | Declarative descriptor schema and registry loader for `devices/**/*.toml`. |
| `crates/lxhub-daemon` | Shared automation/protocol library: live lighting effects, GSI game-name rules, Valve GSI server, macro planner/passive input capture, D-Bus notification helper and udev rule generation. Embedded by `lxhub-gui`; there is no separate daemon binary. |
| `crates/lxhub-cli` | The `lxhub` command-line tool. |
| `crates/lxhub-gui` | Tauri v2 desktop app (Vite + React + TypeScript + Tailwind) with a dedicated HID++ worker thread, capability-driven UI and EN/PL localization. |

See [`ARCHITECTURE.md`](ARCHITECTURE.md) for the full breakdown.

## Requirements

- Linux with supported Logitech hardware: an HID++ 2.0 / 4.2 mouse, a headset or microphone, or a G-series keyboard. Some descriptors (for example Blue Yeti and G213) have no HID++ control path and are handled through PipeWire or descriptor-only recognition.
- Rust — edition 2024 toolchain (1.94+).
- Node.js 20+ with `npm` (to build the GUI frontend).
- Tauri v2 system libraries: `webkit2gtk-4.1`, `gtk3`, `libappindicator-gtk3` (or `libayatana-appindicator`), `librsvg`.
- PipeWire/PulseAudio (`pipewire`, `pactl`) for explicit audio routing, the managed filter-chain EQ graph and mixer fallback. The app surfaces missing tools/errors in the Audio and Equalizer pages.

## Installation

### Prebuilt packages (GitHub Releases)

Every tagged release publishes `LX-Hub-Next_<version>_amd64.AppImage`, a Debian
package, an RPM package, an Arch `.pkg.tar.zst` package, a source archive
(`lx-hub-next-<version>-src.tar.gz`), signed `SHA256SUMS.txt`/`SHA256SUMS.txt.sig`
and `update-manifest.json` on the
[Releases page](https://github.com/Atom-66/LX-Hub-Next/releases):

```bash
# Recommended: one command on any supported Linux distribution
curl -fsSL https://lxhub.atomcode.pl/install.sh | bash

# Uninstall (keeps profiles, configuration and asset cache)
curl -fsSL https://lxhub.atomcode.pl/install.sh | bash -s -- --uninstall
# Uninstall and also delete user data/cache
curl -fsSL https://lxhub.atomcode.pl/install.sh | bash -s -- --uninstall --purge

# Manual package links (verified by SHA256SUMS.txt and its Ed25519 signature)
sudo apt install ./LX-Hub-Next_0.19.2_amd64.deb
sudo dnf install ./LX-Hub-Next-0.19.2-1.x86_64.rpm
chmod +x LX-Hub-Next_0.19.2_amd64.AppImage && ./LX-Hub-Next_0.19.2_amd64.AppImage
```

The public installer script is readable before running at
[`https://lxhub.atomcode.pl/install.sh`](https://lxhub.atomcode.pl/install.sh) and in
[`install.sh`](install.sh). It detects the distribution and architecture, installs
the native package for Arch/Garuda/CachyOS/EndeavourOS/Manjaro (`.pkg.tar.zst` via
`pacman`), Fedora (`.rpm` via `dnf`) or Debian/Ubuntu (`.deb` via `apt`), falls back
to the AppImage elsewhere, verifies the signed checksum file before installing,
restarts installed udev rules and preserves user configuration during upgrades.
No AUR package or custom Pacman repository is required.

### Build from source

```bash
git clone https://github.com/Atom-66/LX-Hub-Next.git
cd LX-Hub-Next

# 1. Build the GUI frontend
npm --prefix crates/lxhub-gui/frontend ci
npm --prefix crates/lxhub-gui/frontend run build

# 2. Build the Rust workspace
cargo build --release --workspace

# 3. Source/developer install (the public installer above uses verified release packages)
./scripts/install-garuda.sh
```

## Updates

LX-Hub-Next checks for updates in the background — once after a short delay at
startup and then every six hours — and also from the **Settings → Updates**
card. The check never blocks the UI; errors are logged to
`~/.config/lx-hub/update.log` and surfaced only in the update card. Settings
control automatic checking, automatic downloading, automatic installation and
the release channel (`stable` or `prerelease`), persisted in
`~/.config/lx-hub/updates.json`.

For **AppImage** installs, updates use the official Tauri Updater with minisign
signature verification against the release's `latest.json` and
`LX-Hub-Next_<version>_amd64.AppImage.sig`. Downloads show progress and can be
cancelled; the previous AppImage is backed up beside the running file before an
atomic replacement so a broken release can be rolled back from the update
card. User configuration, profiles and device assignments are kept untouched.

For **official Arch, Debian/Ubuntu and Fedora packages** installed by the
`curl … | install.sh` one-command installer, the app downloads the matching
package from the selected GitHub Release, verifies its SHA-256 checksum from the
release manifest/`SHA256SUMS.txt` and package format (zstd/ar/rpm), then installs
it through `pkexec` and the system package manager (`pacman -U`, `apt-get`,
`dnf`) with progress and a restart prompt. Authorization or installation errors
are shown in the card together with the exact manual command.

For **AUR, source and developer builds**, the app reports the available version
and the correct command and never silently replaces those installs. The release
workflow publishes Arch, deb, RPM, AppImage, source archive, signed
`latest.json`/AppImage `.sig`, `update-manifest.json`, checksums and
Ed25519-signed `SHA256SUMS.txt` for every stable `v<version>` tag.

Headless verification commands are available for automation:
`lxhub-gui --update-check`, `--update-install`, `--update-rollback`,
`--update-settings-get` and `--update-settings-set '<json>'`.

## udev setup

Basic mouse control — opening the device, DPI, polling rate, lighting, profiles
and button assignments (HID++ onboard profiles or `0x1b04` remapping) — uses
only `hidraw*`. The packaged [`udev/70-lx-hub.rules`](udev/70-lx-hub.rules)
grants the active-seat user (systemd-logind `uaccess`) access to Logitech
`hidraw*` nodes scoped to the VID/PIDs declared across `devices/**/*.toml`;
there is **no `input` group requirement and no manual `usermod` command**.

Both transports are covered. USB / receiver nodes match
`ATTRS{idVendor}`/`ATTRS{idProduct}` (supported PIDs only). Bluetooth HID
devices attach through the `uhid` virtual bus, which has no USB parent
(`ATTRS{idVendor}` is absent) and belongs to no logind seat, so the rule also
matches their HID kernel name vendor field with `KERNELS=="*:046D:*"` for
`hidraw*` and `event*`. Without those Bluetooth rules a Logitech mouse paired
over Bluetooth stays `root:input` and the app gets `Permission denied` unless
run as root.

The rule also includes optional `event*` (`ID_INPUT_MOUSE` for the mouse node
and `ID_INPUT_KEYBOARD` for the keyboard/consumer collection where G-series
mice emit onboard keyboard bindings and macro trigger markers) and `uinput`
(`OPTIONS+="static_node=uinput"`) `uaccess` permissions for software macros,
in both USB and Bluetooth variants. LX-Hub-Next probes and starts that
evdev/uinput listener **only on demand** when recording, Button Spy, macro
trigger playback or a macro test is requested; normal app startup, settings
changes, DPI/RGB and HID++ button assignments never open `/dev/input/event*`
or `/dev/uinput`.

### Suspend, resume and hotplug

The worker listens for systemd-logind `PrepareForSleep(false)` on the system
D-Bus and independently detects a wall-clock gap against the monotonic clock,
so wake-ups are handled even without a logind signal. After resume it closes
and reopens the active HID++ session (USB, receiver slot or Bluetooth), reloads
the snapshot and battery, re-applies the saved per-zone lighting and asks the
automation runtime to resend live lighting frames and profile rules. A timeout
or I/O error on an active session (for example after a Bluetooth drop or a
receiver slot reset) triggers the same close → reopen → retry path instead of
leaving a dead handle until restart. A udev netlink monitor wakes device
discovery early (debounced) on HID/input add/remove events and receiver slot
changes without duplicating sessions; the regular 2 s discovery poll stays as
the fallback when logind or kernel uevents are unavailable.

The udev rule is installed automatically by the `.deb`/`.rpm` packages, the
Arch binary package (`PKGBUILD` extracts it from the release `.deb`), the AUR
`PKGBUILD`, `scripts/install-garuda.sh`, and the `install.sh` installer (also
for the AppImage fallback). Package scripts reload udev after installation;
reconnect the mouse once after installing or upgrading if a device was already
plugged in.

New macros default to **No Repeat**. Click/tap steps always emit
`DOWN → delay → UP`, pressed keys/buttons are released on stop, error, profile
switch, macro edit/delete, device disconnect and app exit
(`SIGINT`/`SIGTERM`/atexit), and repeating modes enforce a 50 ms minimum
interval plus hard safety caps (600 iterations / 60 s). Virtual `uinput` devices
use a non-Logitech vendor id and are ignored by name prefix and sysfs path so a
macro can never trigger itself. Use the **Stop macros** button (top bar, Macros
page, tray) or the global `Ctrl+Alt+Shift+F12` shortcut for an immediate
emergency stop that releases every held virtual key/button.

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

## Adding a device

Most new devices need no core code changes — add a descriptor in the matching directory: `devices/<model>.toml` for mice, `devices/audio/<model>.toml` for audio, or `devices/keyboards/<model>.toml` for keyboards. See [`docs/adding-a-mouse.md`](docs/adding-a-mouse.md) for the mouse descriptor schema, polling rates including `2000 Hz`, and visual metadata guidance, and [`docs/device-assets.md`](docs/device-assets.md) for the licensed photo + RGB mask asset-pack format. After adding a descriptor, regenerate the udev rule so its PIDs are covered:

```bash
cargo run -p lxhub-daemon --example gen_udev
```

## Development

For hardware-less previews, screenshots and UI tests, launch the desktop app with a virtual demo device built from the real TOML descriptors — it never opens `/dev/hidraw*` and answers the same worker protocol as real hardware:

```bash
LXHUB_DEMO_DEVICE=1 cargo run --release -p lxhub-gui          # default: Logitech G502 X PLUS
cargo run --release -p lxhub-gui -- --assets-sync             # fetch/cache matched device asset packs (or list model ids after flag)
cargo run --release -p lxhub-gui -- --assets-status           # list cached packs and provenance
cargo run --release -p lxhub-gui -- --assets-import <path>    # import extracted G HUB folder or unencrypted .depot
LXHUB_DEMO_DEVICE=g502x cargo run --release -p lxhub-gui      # any descriptor id
RUST_LOG=debug cargo run -p lxhub-gui                         # raw HID++ TX/RX hex on stderr
RUST_LOG=debug lxhub-gui                                      # same for an installed build
```

Demo mode starts from the descriptor: buttons, DPI stages, profiles, battery, RGB zone count and the displayed model capabilities are exactly what that model declares (for example G502 X and G502 X LIGHTSPEED have no Lighting tab, while G502 X PLUS exposes 8 zones).

The GUI also includes a development-only visual calibration overlay for mouse hotspot/photo alignment. When running the frontend dev server (for example `npm --prefix crates/lxhub-gui/frontend run dev` with a debug Tauri build), open the mouse stage with `?calibrate=1` or press `Ctrl+Shift+E`. The overlay is gated by `import.meta.env.DEV`, and its Tauri commands are gated by `#[cfg(debug_assertions)]`, so it is not part of production builds.

## Privacy

LX-Hub-Next has **zero telemetry and zero analytics** and never contacts a network service for device control. Device visuals are resolved locally: bundled assets are limited to redistribution-compatible photographs and original masks (public domain/CC0, CC BY, CC BY-SA, credit recorded in the descriptor), while Logitech G HUB renders and button metadata are downloaded only when the user asks (Settings → Device visuals → Refresh asset packs, or CLI `--assets-sync`) or imported from a local G HUB installation (`--assets-import`), stored in the per-user cache and served offline from there. They are not shipped in git or release artifacts and remain subject to Logitech's terms. Runtime visuals require no network; the manual update checker contacts GitHub Releases and asset refresh contacts the asset mirror only on explicit user action. Optional desktop notifications use the local freedesktop D-Bus service, the Valve GSI server binds to `127.0.0.1` only, and audio/lighting integrations operate through local PipeWire on the same machine. See [`NOTICE.md`](NOTICE.md).

## License & non-affiliation

LX-Hub-Next is free software licensed under **GPL-3.0-or-later** (see [`LICENSE`](LICENSE)).

LX-Hub-Next is an independent project by **ATOM (Atom-66)** and is **not affiliated with, endorsed by, or sponsored by Logitech** or **Valve**. "Logitech", "G", "LIGHTSPEED", "G502" and "G HUB" are trademarks of their respective owners; "Steam" is a trademark of Valve Corporation. See [`NOTICE.md`](NOTICE.md) for details.
