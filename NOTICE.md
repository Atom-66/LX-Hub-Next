# Legal Notices & Disclaimers

LX-Hub-Next is an independent, community-oriented project maintained by **ATOM (Atom-66)** (<https://atomcode.pl>). The project website is <https://lxhub.atomcode.pl/>. This file collects the legal and privacy notices that apply to the project.

## Trademarks

- **Logitech**, **Logitech G**, **G HUB**, **LIGHTSPEED**, **G502**, **G502 HERO**, **G502 X**, **G502 X PLUS**, **G502 Proteus Spectrum**, and other Logitech product names are trademarks or registered trademarks of **Logitech International S.A.** and its subsidiaries. LX-Hub-Next is **not affiliated with, endorsed by, or sponsored by Logitech**.
- **Valve**, **Steam**, and the Steam logo are trademarks and/or registered trademarks of **Valve Corporation**. LX-Hub-Next's optional Valve GSI integration is an unofficial interoperability feature and is not affiliated with or endorsed by Valve.
- All other trademarks are the property of their respective owners and are used only for identification and interoperability purposes.

## Clean-room implementation

Every line of Rust, TypeScript and CSS in this repository was written from scratch. LX-Hub-Next does **not** contain, copy or derive from Logitech's proprietary G HUB software or firmware.

For wire-format interoperability, we consult public HID++ 2.0 / 4.2 protocol documentation, USB VID/PID tables, button-slot mappings and onboard-memory byte-layout notes (for example Logitech's public `cpg-docs`, `libratbag`, `Solaar`, `cvuchener/hidpp`, `OpenLogi`, `OpenGHub`, `OpenRGB`, and direct hardware probes). These are used solely to speak the public protocol correctly.

The ReprogControlsV4 (`0x1b04`) protocol model in `crates/lxhub-hidpp/src/features/reprog_controls.rs` adapts the typed wire layout and control-ID conventions documented by **OpenLogi** (<https://github.com/AprilNEA/OpenLogi>, MIT / Apache-2.0, Copyright 2026 AprilNEA); its license notices and copyright remain with the OpenLogi authors.

The AdjustableDpi (`0x2201`) and ExtendedAdjustableDpi (`0x2202`) protocol models in `crates/lxhub-hidpp/src/features/{dpi,extended_dpi}.rs`, including the range-list grammar and sensor-parameter write flow, adapt the wire layout documented by **OpenLogi** (<https://github.com/AprilNEA/OpenLogi>, MIT / Apache-2.0, Copyright 2026 AprilNEA); its license notices and copyright remain with the OpenLogi authors. The G502 X LIGHTSPEED wire replies exercised in `features/extended_dpi.rs` tests and the raw-frame diagnostic format follow OpenLogi's public fixture captures (`fixtures/devices/g502-x-lightspeed-001`) and `crates/openlogi-device/src/write/dpi.rs`.

The OnboardProfiles (`0x8100`) feature and onboard profile sector codecs in `crates/lxhub-hidpp/src/features/onboard.rs` and `crates/lxhub-hidpp/src/profiles/` are original code cross-checked against byte layouts published by `libratbag` (GPL-2.0), `LibreHub`/`g502-hub` (GPL-3.0) and `omalogi` hardware captures; no source code is copied and each project's license remains with its authors.

The ColorLedEffects (`0x8070`), RgbEffects (`0x8071`) and Backlight2 (`0x1982`) protocol models in `crates/lxhub-hidpp/src/features/{color_led,rgb_effects,backlight}.rs` and the effect-discovery/software-control flow in `crates/lxhub-hidpp/src/lighting.rs` adapt the wire layout, effect-ID table and per-session RGB ownership conventions documented by **OpenLogi** (<https://github.com/AprilNEA/OpenLogi>, MIT / Apache-2.0, Copyright 2026 AprilNEA); its license notices and copyright remain with the OpenLogi authors.

The wireless receiver pairing/name register layout and slot enumeration flow in `crates/lxhub-hidpp/src/receiver.rs` adapt the HID++ 1.0 Unifying receiver register conventions documented by **OpenLogi** (`crates/openlogi-hidpp/src/receiver/{unifying,bolt}.rs` and `crates/openlogi-device/src/inventory/probe/{unifying,bolt}.rs`, <https://github.com/AprilNEA/OpenLogi>, MIT / Apache-2.0, Copyright 2026 AprilNEA) together with the public Logitech HID++ 1.0 Unifying receiver specification and Solaar; its license notices and copyright remain with the OpenLogi authors.

## Device visuals

LX-Hub-Next's device visual system uses two distinct sources:

1. **Bundled, redistribution-licensed assets** under `crates/lxhub-gui/frontend/public/devices/<id>/` (currently the MX Master 3S photograph from Wikimedia Commons, CC BY 4.0, by Hayden Schiff, with recorded author/license/source and edits in `[visual.credit]`). Only public-domain/CC0, CC BY and CC BY-SA real photographs are accepted here.
2. **User-cached G HUB device renders and button metadata.** At the user's explicit request, LX-Hub-Next downloads Logitech G HUB device pack resources from the OpenLogi asset mirror (`https://assets.openlogi.org`, a re-host of G HUB depot resources extracted from Logi Options+ / G HUB builds) or imports extracted folders/unencrypted `.depot` files from a local G HUB installation (importing encrypted G HUB capsules requires Logitech's G HUB key exchange and is reported as unsupported). Cached packs live only in the user's data directory (`$XDG_DATA_HOME/lxhub/assets`) with a `provenance.json` notice, are validated by size, SHA-256, PNG/WebP/JPEG signature and dimensions, and are served back offline via the `lxasset://` protocol. **These Logitech assets are not part of LX-Hub-Next source code, git history or release packages and remain subject to Logitech's own terms.**

RGB zone masks under `crates/lxhub-gui/frontend/public/zone-masks/<id>/` are original GPL-3.0-or-later vector/bitmap overlays authored for LX-Hub-Next against the device geometry and Logitech G HUB renders / product references, following each model's HID++ RGB zone count. Screen captures published on the project website show the running app with locally cached assets (documented in `docs/device-assets.md`). LX-Hub-Next does not generate AI device artwork or simplified outline stand-ins; models whose button markers or masks still need hardware verification are tracked openly in `docs/device-assets.md` and the project Kanban. The static landing website loads no remote images.

## Privacy

- **Zero telemetry, zero analytics, zero cookies.** LX-Hub-Next does not collect, transmit or sell any usage data.
- Device control happens locally over `/dev/hidraw*` and, for audio controls, through local PipeWire/PulseAudio (including a managed per-device filter-chain graph for the 5-band equalizer).
- The diagnostics report (`lxhub diagnose` / the Diagnostics page) is privacy-safe: it reports device presence, HID++ feature availability and onboard profile health, but **never** includes serial numbers, raw HID report-descriptor bytes, or udev rule contents.
- The optional live-lighting integrations (PipeWire screen/audio sampling and the Valve GSI HTTP server) run entirely on the local machine. The GSI server binds to `127.0.0.1` only and is disabled unless configured.
- Optional desktop notifications use the local freedesktop D-Bus notification service.
- The manual update checker contacts GitHub Releases only when the user clicks it; nothing polls in the background.
- The static website at <https://lxhub.atomcode.pl/> sets no cookies and loads no third-party trackers or analytics.
