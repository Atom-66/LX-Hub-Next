# Legal Notices & Disclaimers

LX-Hub is an independent, community-oriented project maintained by **ATOM (Atom-66)** (<https://atomicmc.pl>). The project website is <https://lxhub.atomicmc.pl/>. This file collects the legal and privacy notices that apply to the project.

## Trademarks

- **Logitech**, **Logitech G**, **G HUB**, **LIGHTSPEED**, **G502**, **G502 HERO**, **G502 X**, **G502 X PLUS**, **G502 Proteus Spectrum**, and other Logitech product names are trademarks or registered trademarks of **Logitech International S.A.** and its subsidiaries. LX-Hub is **not affiliated with, endorsed by, or sponsored by Logitech**.
- **Valve**, **Steam**, and the Steam logo are trademarks and/or registered trademarks of **Valve Corporation**. LX-Hub's optional Valve GSI integration is an unofficial interoperability feature and is not affiliated with or endorsed by Valve.
- All other trademarks are the property of their respective owners and are used only for identification and interoperability purposes.

## Clean-room implementation

Every line of Rust, TypeScript and CSS in this repository was written from scratch. LX-Hub does **not** contain, copy or derive from Logitech's proprietary G HUB software or firmware.

For wire-format interoperability, we consult public HID++ 2.0 / 4.2 protocol documentation, USB VID/PID tables, button-slot mappings and onboard-memory byte-layout notes (for example Logitech's public `cpg-docs`, `libratbag`, `Solaar`, `cvuchener/hidpp`, `OpenRGB`, and direct hardware probes). These are used solely to speak the public protocol correctly.

## Device visuals

Device photographs and RGB zone masks are bundled locally under `crates/lxhub-gui/frontend/public/devices/<id>/` and loaded offline; no remote images are fetched at runtime. Only real photographs with a redistribution-compatible license are accepted (public domain/CC0, CC BY, CC BY-SA); each descriptor records the source, author, license, license URL and what was changed in its `[visual.credit]` table, and the license text/attribution travels with the asset (see `docs/device-assets.md`). RGB zone masks are original vector mask files drawn to match the physical light guides shown in the licensed reference photo and the device's HID++ zone order.

Models for which no suitable licensed photograph is available are marked `status = "needs_asset"` and the GUI shows an explicit placeholder; LX-Hub does not ship AI-generated or hand-invented device artwork, simplified outline stand-ins, or guessed lighting positions. The bundled coverage audit lives in `docs/device-assets.md`. The static landing website loads no remote images either.

## Privacy

- **Zero telemetry, zero analytics, zero cookies.** LX-Hub does not collect, transmit or sell any usage data.
- Device control happens locally over `/dev/hidraw*` and, for audio controls, through local PipeWire/PulseAudio (including a managed per-device filter-chain graph for the 5-band equalizer).
- The diagnostics report (`lxhub diagnose` / the Diagnostics page) is privacy-safe: it reports device presence, HID++ feature availability and onboard profile health, but **never** includes serial numbers, raw HID report-descriptor bytes, or udev rule contents.
- The optional live-lighting integrations (PipeWire screen/audio sampling and the Valve GSI HTTP server) run entirely on the local machine. The GSI server binds to `127.0.0.1` only and is disabled unless configured.
- Optional desktop notifications use the local freedesktop D-Bus notification service.
- The manual update checker contacts GitHub Releases only when the user clicks it; nothing polls in the background.
- The static website at <https://lxhub.atomicmc.pl/> sets no cookies and loads no third-party trackers or analytics.
