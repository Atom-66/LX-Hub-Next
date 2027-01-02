# Legal Notices & Disclaimers

LX-Hub-Next is an independent, community-oriented project maintained by **ATOM (Atom-66)** (<https://atomcode.pl>). The project website is <https://lxhub.atomcode.pl/>. This file collects the legal and privacy notices that apply to the project.

## Trademarks

- **Logitech**, **Logitech G**, **G HUB**, **LIGHTSPEED**, **G502**, **G502 HERO**, **G502 X**, **G502 X PLUS**, **G502 Proteus Spectrum**, and other Logitech product names are trademarks or registered trademarks of **Logitech International S.A.** and its subsidiaries. LX-Hub-Next is **not affiliated with, endorsed by, or sponsored by Logitech**.
- **Valve**, **Steam**, and the Steam logo are trademarks and/or registered trademarks of **Valve Corporation**. LX-Hub-Next's optional Valve GSI integration is an unofficial interoperability feature and is not affiliated with or endorsed by Valve.
- All other trademarks are the property of their respective owners and are used only for identification and interoperability purposes.

## Clean-room implementation

Every line of Rust, TypeScript and CSS in this repository was written from scratch for LX-Hub-Next. LX-Hub-Next does **not** contain, copy or derive from Logitech's proprietary G HUB software or firmware, and it does **not** incorporate or adapt third-party source code, comments, data files or fixture files.

For wire-format interoperability, the implementation relies only on public protocol facts: HID++ 2.0 / 4.2 feature and function identifiers, report sizes, byte order, field offsets, enumerated control/effect IDs, USB VID/PID numbers, onboard-memory byte layouts, and protocol replies captured from hardware owned or accessed by the project (for example the G502 X LIGHTSPEED replies replayed in unit tests). Facts of that kind are not copyrightable expression; the code that implements them here is original to this repository.

The protocol models in `crates/lxhub-hidpp/src/features/` (`0x1b04` ReprogControlsV4, `0x2201` AdjustableDpi, `0x2202` ExtendedAdjustableDpi, `0x8100` OnboardProfiles, `0x8070` ColorLedEffects, `0x8071` RgbEffects and `0x1982` Backlight2), the onboard-profile codecs in `crates/lxhub-hidpp/src/profiles/`, the lighting engine in `crates/lxhub-hidpp/src/lighting.rs` and the receiver register helpers in `crates/lxhub-hidpp/src/receiver.rs` are original implementations and require no third-party source-code attribution.

Third-party Rust crates and npm packages are used as libraries under the terms of their own licenses; their notices travel with the source distributions and lockfiles. The bundled MX Master 3S photograph is credited under **Device visuals** below.

## Device visuals

LX-Hub-Next's device visual system uses two distinct sources:

1. **Bundled, redistribution-licensed assets** under `crates/lxhub-gui/frontend/public/devices/<id>/` (currently the MX Master 3S photograph from Wikimedia Commons, CC BY 4.0, by Hayden Schiff, with recorded author/license/source and edits in `[visual.credit]`). Only public-domain/CC0, CC BY and CC BY-SA real photographs are accepted here.
2. **User-cached G HUB device renders and button metadata.** At the user's explicit request, LX-Hub-Next downloads Logitech G HUB device pack resources from the public asset mirror (`https://assets.openlogi.org`, a community re-host of G HUB depot resources extracted from Logi Options+ / G HUB builds) or imports extracted folders/unencrypted `.depot` files from a local G HUB installation (importing encrypted G HUB capsules requires Logitech's G HUB key exchange and is reported as unsupported). Cached packs live only in the user's data directory (`$XDG_DATA_HOME/lxhub/assets`) with a `provenance.json` notice, are validated by size, SHA-256, PNG/WebP/JPEG signature and dimensions, and are served back offline via the `lxasset://` protocol. **These Logitech assets are not part of LX-Hub-Next source code, git history or release packages and remain subject to Logitech's own terms.**

RGB zone masks under `crates/lxhub-gui/frontend/public/zone-masks/<id>/` are original GPL-3.0-or-later vector/bitmap overlays authored for LX-Hub-Next against the device geometry and Logitech G HUB renders / product references, following each model's HID++ RGB zone count. Screen captures published on the project website show the running app with locally cached assets (documented in `docs/device-assets.md`). LX-Hub-Next does not generate AI device artwork or simplified outline stand-ins; models whose button markers or masks still need hardware verification are tracked openly in `docs/device-assets.md` and the project Kanban. The static landing website loads no remote images.

## Privacy

- **Zero telemetry, zero analytics, zero cookies.** LX-Hub-Next does not collect, transmit or sell any usage data.
- Device control happens locally over `/dev/hidraw*` and, for audio controls, through local PipeWire/PulseAudio (including a managed per-device filter-chain graph for the 5-band equalizer).
- The diagnostics report (`lxhub diagnose` / the Diagnostics page) is privacy-safe: it reports device presence, HID++ feature availability and onboard profile health, but **never** includes serial numbers, raw HID report-descriptor bytes, or udev rule contents.
- The optional live-lighting integrations (PipeWire screen/audio sampling and the Valve GSI HTTP server) run entirely on the local machine. The GSI server binds to `127.0.0.1` only and is disabled unless configured.
- Optional desktop notifications use the local freedesktop D-Bus notification service.
- The manual update checker contacts GitHub Releases only when the user clicks it; nothing polls in the background.
- The static website at <https://lxhub.atomcode.pl/> sets no cookies and loads no third-party trackers or analytics.
